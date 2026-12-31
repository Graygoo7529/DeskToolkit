use crate::config::{resolve_omnibox_input, AppConfig, BrowserPreferences};
use crate::desktop_host::HostActionOutcome;
use crate::providers::types::{
    ActionTempo, BrowserElementRef, BrowserReadV1, BrowserTrack, CanonicalAction, FormFieldEntry,
    MouseButton, ObservationFrame, ObservationTarget, ViewportPoint,
};
use crate::window_choreographer::{
    copilot_physical_rect_on_primary, BROWSER_CHROME_WEBVIEW, BROWSER_MAIN_WINDOW, COPILOT_WINDOW,
};
use base64::Engine;
use image::{GenericImageView, Rgba, RgbaImage};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use tauri::{
    webview::WebviewBuilder, AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Webview,
    WebviewUrl,
};

pub const CHROME_COLLAPSED_HEIGHT: f64 = 84.0;
pub const CHROME_DRAWER_HEIGHT: f64 = 156.0;

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "phase", rename_all = "snake_case")]
pub enum OmniboxAnimEvent {
    GlideTo {
        target: &'static str,
        from_u: f64,
        from_bottom: bool,
        duration_ms: u64,
        badge: String,
    },
    Typing {
        text: String,
        is_new_tab: bool,
    },
    Submit {
        final_url: String,
    },
    Idle,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowserTabInfo {
    pub id: u32,
    pub webview_label: String,
    pub title: String,
    pub url: String,
    pub is_loading: bool,
    pub can_go_back: bool,
    pub can_go_forward: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct BrowserStateSnapshot {
    pub tabs: Vec<BrowserTabInfo>,
    pub active_tab_id: u32,
    pub chrome_drawer_open: bool,
    pub prefs: BrowserPreferences,
}

struct BrowserManagerInner {
    tabs: Vec<BrowserTabInfo>,
    active_tab_id: u32,
    next_tab_id: u32,
    chrome_drawer_open: bool,
    prefs: BrowserPreferences,
}

pub struct BrowserTabManager {
    config: AppConfig,
    inner: Mutex<BrowserManagerInner>,
}

impl BrowserTabManager {
    pub fn new(config: AppConfig) -> Arc<Self> {
        let prefs = config.load_browser_prefs();
        Arc::new(Self {
            config,
            inner: Mutex::new(BrowserManagerInner {
                tabs: Vec::new(),
                active_tab_id: 0,
                next_tab_id: 1,
                chrome_drawer_open: false,
                prefs,
            }),
        })
    }

    pub fn snapshot(&self) -> BrowserStateSnapshot {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        BrowserStateSnapshot {
            tabs: g.tabs.clone(),
            active_tab_id: g.active_tab_id,
            chrome_drawer_open: g.chrome_drawer_open,
            prefs: g.prefs.clone(),
        }
    }

    pub fn emit_state(&self, app: &AppHandle) -> BrowserStateSnapshot {
        let snap = self.snapshot();
        let _ = app.emit("cua://browser-tabs", &snap);
        snap
    }

    pub fn active_url(&self) -> Option<String> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        g.tabs
            .iter()
            .find(|t| t.id == g.active_tab_id)
            .map(|t| t.url.clone())
    }

    pub fn active_webview(&self, app: &AppHandle) -> Result<Webview, String> {
        let label = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.tabs
                .iter()
                .find(|t| t.id == g.active_tab_id)
                .or_else(|| g.tabs.first())
                .map(|t| t.webview_label.clone())
        }
        .ok_or_else(|| "浏览器当前没有打开任何标签页".to_string())?;

        app.get_webview(&label)
            .ok_or_else(|| format!("Browser tab webview '{label}' unavailable"))
    }

    pub fn webview_by_tab_id(
        &self,
        app: &AppHandle,
        tab_id: u32,
    ) -> Result<(BrowserTabInfo, Webview, bool), String> {
        let (info, is_active) = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let found = if tab_id == 0 {
                g.tabs
                    .iter()
                    .find(|t| t.id == g.active_tab_id)
                    .or_else(|| g.tabs.first())
                    .cloned()
            } else {
                g.tabs.iter().find(|t| t.id == tab_id).cloned()
            }
            .ok_or_else(|| format!("未找到标签页 #{tab_id}"))?;
            let act = found.id == g.active_tab_id;
            (found, act)
        };
        let wv = app
            .get_webview(&info.webview_label)
            .ok_or_else(|| format!("标签页 #{} WebView 实例不可用", info.id))?;
        Ok((info, wv, is_active))
    }

    /// Zero-flicker background tab reader via WebView2 CDP `Runtime.evaluate` (`WP80`):
    /// reads any open tab's readable Markdown, tables, title, and URL WITHOUT switching the user's visible tab!
    pub async fn read_tab_markdown_silently(
        &self,
        app: &AppHandle,
        tab_id: u32,
        selector: Option<&str>,
        max_chars: usize,
    ) -> Result<Value, String> {
        let (info, wv, is_active) = self.webview_by_tab_id(app, tab_id)?;
        let raw_md = extract_structured_page_content(&wv, selector).await?;
        let limit = max_chars.clamp(300, 12_000);
        let total_chars = raw_md.chars().count();
        let clipped: String = raw_md.chars().take(limit).collect();
        Ok(json!({
            "tab_id": info.id,
            "is_active": is_active,
            "title": info.title,
            "url": info.url,
            "total_chars": total_chars,
            "truncated": total_chars > limit,
            "content_markdown": clipped,
        }))
    }

    pub fn tabs_telemetry_summary(&self) -> Option<String> {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if g.tabs.is_empty() {
            return None;
        }
        let items: Vec<String> = g
            .tabs
            .iter()
            .take(8)
            .map(|t| {
                let star = if t.id == g.active_tab_id { "*" } else { "" };
                let title_short: String = if t.title.trim().is_empty() {
                    t.url.chars().take(28).collect()
                } else {
                    t.title.chars().take(24).collect()
                };
                format!("#{}{star} {title_short}", t.id)
            })
            .collect();
        Some(items.join(" | "))
    }

    pub fn ensure_initial_tab(
        self: &Arc<Self>,
        app: &AppHandle,
    ) -> Result<BrowserStateSnapshot, String> {
        let has_tabs = !self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .tabs
            .is_empty();
        if has_tabs {
            return Ok(self.emit_state(app));
        }
        self.open_tab(app, None, true)
    }

    pub fn open_tab(
        self: &Arc<Self>,
        app: &AppHandle,
        raw_input: Option<&str>,
        activate: bool,
    ) -> Result<BrowserStateSnapshot, String> {
        let win = app
            .get_window(BROWSER_MAIN_WINDOW)
            .ok_or_else(|| "Browser main window is not initialized".to_string())?;

        let (tab_id, label, resolved_url, chrome_h) = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let id = g.next_tab_id;
            g.next_tab_id += 1;
            let url_str = match raw_input.map(str::trim).filter(|s| !s.is_empty()) {
                Some(input) => resolve_omnibox_input(input, &g.prefs.search_engine_template),
                None => g.prefs.homepage_url.clone(),
            };
            let ch_h = if g.chrome_drawer_open {
                CHROME_DRAWER_HEIGHT
            } else {
                CHROME_COLLAPSED_HEIGHT
            };
            (id, format!("browser-tab-{id}"), url_str, ch_h)
        };

        let parsed_url = url::Url::parse(&resolved_url)
            .or_else(|_| url::Url::parse("https://www.bing.com"))
            .map_err(|e| format!("Invalid tab URL: {e}"))?;

        let scale = win.scale_factor().unwrap_or(1.0).max(0.5);
        let phys = win
            .inner_size()
            .unwrap_or(tauri::PhysicalSize::new(1380, 860));
        let total_w = (phys.width as f64 / scale).max(360.0);
        let content_h = ((phys.height as f64 / scale) - chrome_h).max(120.0);

        let wv = win
            .add_child(
                WebviewBuilder::new(&label, WebviewUrl::External(parsed_url.clone()))
                    .data_directory(self.config.browser_profile_dir()),
                LogicalPosition::new(0.0, chrome_h),
                LogicalSize::new(total_w, content_h),
            )
            .map_err(|e| format!("Create browser tab webview failed: {e}"))?;

        let initial_title = parsed_url.host_str().unwrap_or("新标签页").to_string();

        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.tabs.push(BrowserTabInfo {
                id: tab_id,
                webview_label: label,
                title: initial_title,
                url: parsed_url.to_string(),
                is_loading: true,
                can_go_back: false,
                can_go_forward: false,
            });
            if activate || g.active_tab_id == 0 {
                g.active_tab_id = tab_id;
            }
        }

        attach_webview2_tab_listeners(Arc::clone(self), app.clone(), tab_id, &wv);
        let _ = self.sync_layout(app);
        Ok(self.emit_state(app))
    }

    /// Run `open_tab` on Tokio's dedicated blocking pool so `Window::add_child`
    /// (`run_on_main_thread_with_event_loop_blocking`) never deadlocks the Win32 STA UI thread
    /// or blocks an async Tokio worker thread.
    pub async fn open_tab_async(
        self: &Arc<Self>,
        app: &AppHandle,
        raw_input: Option<String>,
        activate: bool,
    ) -> Result<BrowserStateSnapshot, String> {
        let mgr = Arc::clone(self);
        let app_h = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            mgr.open_tab(&app_h, raw_input.as_deref(), activate)
        })
        .await
        .map_err(|e| format!("Spawn open_tab blocking task failed: {e}"))?
    }

    pub fn switch_tab(&self, app: &AppHandle, tab_id: u32) -> Result<BrowserStateSnapshot, String> {
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !g.tabs.iter().any(|t| t.id == tab_id) {
                return Err(format!("未找到标签页 #{tab_id}"));
            }
            g.active_tab_id = tab_id;
        }
        let _ = self.sync_layout(app);
        Ok(self.emit_state(app))
    }

    pub fn close_tab(
        self: &Arc<Self>,
        app: &AppHandle,
        tab_id: Option<u32>,
    ) -> Result<BrowserStateSnapshot, String> {
        let (closed_label, need_fresh_home) = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let target = tab_id.unwrap_or(g.active_tab_id);
            let Some(pos) = g.tabs.iter().position(|t| t.id == target) else {
                return Err(format!("未找到待关闭标签页 #{target}"));
            };
            let removed = g.tabs.remove(pos);
            if g.tabs.is_empty() {
                g.active_tab_id = 0;
                (removed.webview_label, true)
            } else {
                if g.active_tab_id == target {
                    let next_idx = pos.min(g.tabs.len() - 1);
                    g.active_tab_id = g.tabs[next_idx].id;
                }
                (removed.webview_label, false)
            }
        };

        if let Some(wv) = app.get_webview(&closed_label) {
            let _ = wv.hide();
            let _ = wv.close();
        }

        if need_fresh_home {
            return self.open_tab(app, None, true);
        }

        let _ = self.sync_layout(app);
        Ok(self.emit_state(app))
    }

    pub async fn close_tab_async(
        self: &Arc<Self>,
        app: &AppHandle,
        tab_id: Option<u32>,
    ) -> Result<BrowserStateSnapshot, String> {
        let mgr = Arc::clone(self);
        let app_h = app.clone();
        tauri::async_runtime::spawn_blocking(move || mgr.close_tab(&app_h, tab_id))
            .await
            .map_err(|e| format!("Spawn close_tab blocking task failed: {e}"))?
    }

    pub fn resolve_input(&self, raw_input: &str) -> String {
        let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        resolve_omnibox_input(raw_input, &g.prefs.search_engine_template)
    }

    /// Explicitly close all child WebView2 instances (`browser-tab-*` and `browser-chrome`)
    /// during graceful application shutdown so Chromium releases `Chrome_WidgetWin_0` cleanly.
    pub fn close_all_webviews(&self, app: &AppHandle) {
        let labels: Vec<String> = {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let list = g.tabs.iter().map(|t| t.webview_label.clone()).collect();
            g.tabs.clear();
            g.active_tab_id = 0;
            list
        };
        for label in labels {
            if let Some(wv) = app.get_webview(&label) {
                let _ = wv.hide();
                let _ = wv.close();
            }
        }
        if let Some(chrome_wv) = app.get_webview(BROWSER_CHROME_WEBVIEW) {
            let _ = chrome_wv.hide();
            let _ = chrome_wv.close();
        }
    }

    pub fn navigate_active(
        &self,
        app: &AppHandle,
        raw_input: &str,
    ) -> Result<BrowserStateSnapshot, String> {
        let resolved = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            resolve_omnibox_input(raw_input, &g.prefs.search_engine_template)
        };
        let parsed =
            url::Url::parse(&resolved).map_err(|e| format!("Invalid URL '{resolved}': {e}"))?;
        let wv = self.active_webview(app)?;
        wv.navigate(parsed.clone())
            .map_err(|e| format!("Browser navigate failed: {e}"))?;

        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let active = g.active_tab_id;
            if let Some(tab) = g.tabs.iter_mut().find(|t| t.id == active) {
                tab.url = parsed.to_string();
                tab.is_loading = true;
            }
        }
        Ok(self.emit_state(app))
    }

    pub fn go_home_active(&self, app: &AppHandle) -> Result<BrowserStateSnapshot, String> {
        let home = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prefs
            .homepage_url
            .clone();
        self.navigate_active(app, &home)
    }

    pub fn reload_active(&self, app: &AppHandle) -> Result<BrowserStateSnapshot, String> {
        let wv = self.active_webview(app)?;
        #[cfg(target_os = "windows")]
        {
            let _ = wv.with_webview(|platform_wv| unsafe {
                if let Ok(core) = platform_wv.controller().CoreWebView2() {
                    let _ = core.Reload();
                }
            });
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = wv.eval("window.location.reload();");
        }
        Ok(self.emit_state(app))
    }

    pub fn go_back_active(&self, app: &AppHandle) -> Result<BrowserStateSnapshot, String> {
        let wv = self.active_webview(app)?;
        #[cfg(target_os = "windows")]
        {
            let _ = wv.with_webview(|platform_wv| unsafe {
                if let Ok(core) = platform_wv.controller().CoreWebView2() {
                    let _ = core.GoBack();
                }
            });
        }
        Ok(self.emit_state(app))
    }

    pub fn go_forward_active(&self, app: &AppHandle) -> Result<BrowserStateSnapshot, String> {
        let wv = self.active_webview(app)?;
        #[cfg(target_os = "windows")]
        {
            let _ = wv.with_webview(|platform_wv| unsafe {
                if let Ok(core) = platform_wv.controller().CoreWebView2() {
                    let _ = core.GoForward();
                }
            });
        }
        Ok(self.emit_state(app))
    }

    pub fn set_chrome_drawer(
        &self,
        app: &AppHandle,
        open: bool,
    ) -> Result<BrowserStateSnapshot, String> {
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.chrome_drawer_open = open;
        }
        let _ = self.sync_layout(app);
        Ok(self.emit_state(app))
    }

    pub fn update_preferences(
        &self,
        app: &AppHandle,
        homepage_url: String,
        search_engine_template: String,
    ) -> Result<BrowserStateSnapshot, String> {
        let cur = self
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .prefs
            .clone();
        let saved = self.config.save_browser_prefs(&BrowserPreferences {
            homepage_url,
            search_engine_template,
            capture_visibility: cur.capture_visibility,
            safety_level: cur.safety_level,
            playbooks_auto_learn: cur.playbooks_auto_learn,
            default_max_steps: cur.default_max_steps,
        })?;
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.prefs = saved;
            g.chrome_drawer_open = false;
        }
        let _ = self.sync_layout(app);
        Ok(self.emit_state(app))
    }

    pub fn update_full_preferences(
        &self,
        app: &AppHandle,
        next_prefs: BrowserPreferences,
    ) -> Result<BrowserStateSnapshot, String> {
        let saved = self.config.save_browser_prefs(&next_prefs)?;
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            g.prefs = saved;
        }
        Ok(self.emit_state(app))
    }

    pub fn sync_layout(&self, app: &AppHandle) -> Result<(), String> {
        let Some(win) = app.get_window(BROWSER_MAIN_WINDOW) else {
            return Ok(());
        };
        if win.is_minimized().unwrap_or(false) {
            return Ok(());
        }
        let scale = win.scale_factor().map_err(|e| e.to_string())?.max(0.5);
        let phys = win.inner_size().map_err(|e| e.to_string())?;
        if phys.width == 0 || phys.height == 0 {
            return Ok(());
        }
        let total_w = (phys.width as f64 / scale).max(320.0);
        let total_h = (phys.height as f64 / scale).max(160.0);

        let (active_id, labels, drawer_open) = {
            let g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let list: Vec<(u32, String)> = g
                .tabs
                .iter()
                .map(|t| (t.id, t.webview_label.clone()))
                .collect();
            (g.active_tab_id, list, g.chrome_drawer_open)
        };

        let chrome_h = if drawer_open {
            CHROME_DRAWER_HEIGHT
        } else {
            CHROME_COLLAPSED_HEIGHT
        }
        .min((total_h - 80.0).max(CHROME_COLLAPSED_HEIGHT));
        let content_h = (total_h - chrome_h).max(80.0);

        if let Some(chrome_wv) = app.get_webview(BROWSER_CHROME_WEBVIEW) {
            let _ = chrome_wv.set_position(LogicalPosition::new(0.0, 0.0));
            let _ = chrome_wv.set_size(LogicalSize::new(total_w, chrome_h));
        }

        // First hide all inactive tabs WITHOUT shrinking them to 1x1 so background tabs
        // preserve their exact CSS viewport width, layout, and scroll position!
        for (id, label) in &labels {
            if *id != active_id {
                if let Some(wv) = app.get_webview(label) {
                    let _ = wv.hide();
                }
            }
        }

        // Then position, size, and show the active tab cleanly on top
        for (id, label) in &labels {
            if *id == active_id {
                if let Some(wv) = app.get_webview(label) {
                    let _ = wv.set_position(LogicalPosition::new(0.0, chrome_h));
                    let _ = wv.set_size(LogicalSize::new(total_w, content_h));
                    let _ = wv.show();
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn update_tab_meta(
        &self,
        app: &AppHandle,
        tab_id: u32,
        url: Option<String>,
        title: Option<String>,
        is_loading: Option<bool>,
        can_go_back: Option<bool>,
        can_go_forward: Option<bool>,
    ) {
        let mut changed = false;
        {
            let mut g = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(tab) = g.tabs.iter_mut().find(|t| t.id == tab_id) {
                if let Some(u) = url.filter(|s| !s.is_empty()) {
                    if tab.url != u {
                        tab.url = u;
                        changed = true;
                    }
                }
                if let Some(ti) = title.filter(|s| !s.trim().is_empty()) {
                    if tab.title != ti {
                        tab.title = ti;
                        changed = true;
                    }
                }
                if let Some(ld) = is_loading {
                    if tab.is_loading != ld {
                        tab.is_loading = ld;
                        changed = true;
                    }
                }
                if let Some(b) = can_go_back {
                    if tab.can_go_back != b {
                        tab.can_go_back = b;
                        changed = true;
                    }
                }
                if let Some(f) = can_go_forward {
                    if tab.can_go_forward != f {
                        tab.can_go_forward = f;
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.emit_state(app);
        }
    }
}

#[cfg(target_os = "windows")]
fn attach_webview2_tab_listeners(
    manager: Arc<BrowserTabManager>,
    app: AppHandle,
    tab_id: u32,
    wv: &Webview,
) {
    use webview2_com::{
        take_pwstr, DocumentTitleChangedEventHandler, HistoryChangedEventHandler,
        NavigationCompletedEventHandler, NavigationStartingEventHandler,
        NewWindowRequestedEventHandler, SourceChangedEventHandler,
    };
    use windows_core::PWSTR;

    let _ = wv.with_webview(move |platform_wv| unsafe {
        let Ok(core) = platform_wv.controller().CoreWebView2() else {
            return;
        };

        // 1. Intercept `target="_blank"` & `window.open(...)` -> open seamlessly as a new internal tab!
        //    CRITICAL: WebView2 invokes COM callbacks synchronously on the Win32 main UI thread (`tao`
        //    message pump), where NO thread-local Tokio reactor is entered! Always use
        //    `tauri::async_runtime::spawn_blocking` (global runtime handle) + `catch_unwind` across FFI!
        {
            let mgr = Arc::clone(&manager);
            let app_h = app.clone();
            let handler = NewWindowRequestedEventHandler::create(Box::new(move |_sender, args| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if let Some(args) = args {
                        let mut uri_pw = PWSTR::null();
                        if args.Uri(&mut uri_pw).is_ok() {
                            let target_uri = take_pwstr(uri_pw);
                            let _ = args.SetHandled(true);
                            if !target_uri.trim().is_empty() {
                                let m = Arc::clone(&mgr);
                                let a = app_h.clone();
                                std::mem::drop(tauri::async_runtime::spawn_blocking(move || {
                                    let _ = m.open_tab(&a, Some(&target_uri), true);
                                }));
                            }
                        }
                    }
                }));
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_NewWindowRequested(&handler, &mut token);
        }

        let sync_core_state =
            move |mgr: &BrowserTabManager,
                  app_h: &AppHandle,
                  c: &webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2,
                  loading: Option<bool>| {
                let mut src_pw = PWSTR::null();
                let src = if c.Source(&mut src_pw).is_ok() {
                    Some(take_pwstr(src_pw))
                } else {
                    None
                };
                let mut title_pw = PWSTR::null();
                let title = if c.DocumentTitle(&mut title_pw).is_ok() {
                    Some(take_pwstr(title_pw))
                } else {
                    None
                };
                let mut back_b = Default::default();
                let can_back = c.CanGoBack(&mut back_b).ok().map(|()| back_b.into());
                let mut fwd_b = Default::default();
                let can_fwd = c.CanGoForward(&mut fwd_b).ok().map(|()| fwd_b.into());
                mgr.update_tab_meta(app_h, tab_id, src, title, loading, can_back, can_fwd);
            };

        // 2. NavigationStarting
        {
            let mgr = Arc::clone(&manager);
            let app_h = app.clone();
            let handler = NavigationStartingEventHandler::create(Box::new(move |sender, args| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let uri = args.and_then(|a| {
                        let mut pw = PWSTR::null();
                        a.Uri(&mut pw).ok().map(|()| take_pwstr(pw))
                    });
                    if let Some(ref c) = sender {
                        sync_core_state(&mgr, &app_h, c, Some(true));
                    }
                    if uri.is_some() {
                        mgr.update_tab_meta(&app_h, tab_id, uri, None, Some(true), None, None);
                    }
                }));
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_NavigationStarting(&handler, &mut token);
        }

        // 3. NavigationCompleted
        {
            let mgr = Arc::clone(&manager);
            let app_h = app.clone();
            let handler =
                NavigationCompletedEventHandler::create(Box::new(move |sender, _args| {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if let Some(ref c) = sender {
                            sync_core_state(&mgr, &app_h, c, Some(false));
                        } else {
                            mgr.update_tab_meta(
                                &app_h,
                                tab_id,
                                None,
                                None,
                                Some(false),
                                None,
                                None,
                            );
                        }
                    }));
                    Ok(())
                }));
            let mut token = 0i64;
            let _ = core.add_NavigationCompleted(&handler, &mut token);
        }

        // 4. SourceChanged (SPA pushState / hashchange)
        {
            let mgr = Arc::clone(&manager);
            let app_h = app.clone();
            let handler = SourceChangedEventHandler::create(Box::new(move |sender, _args| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if let Some(ref c) = sender {
                        sync_core_state(&mgr, &app_h, c, None);
                    }
                }));
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_SourceChanged(&handler, &mut token);
        }

        // 5. DocumentTitleChanged
        {
            let mgr = Arc::clone(&manager);
            let app_h = app.clone();
            let handler =
                DocumentTitleChangedEventHandler::create(Box::new(move |sender, _args| {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        if let Some(ref c) = sender {
                            sync_core_state(&mgr, &app_h, c, None);
                        }
                    }));
                    Ok(())
                }));
            let mut token = 0i64;
            let _ = core.add_DocumentTitleChanged(&handler, &mut token);
        }

        // 6. HistoryChanged (CanGoBack / CanGoForward)
        {
            let mgr = Arc::clone(&manager);
            let app_h = app.clone();
            let handler = HistoryChangedEventHandler::create(Box::new(move |sender, _args| {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    if let Some(ref c) = sender {
                        sync_core_state(&mgr, &app_h, c, None);
                    }
                }));
                Ok(())
            }));
            let mut token = 0i64;
            let _ = core.add_HistoryChanged(&handler, &mut token);
        }
    });
}

#[cfg(not(target_os = "windows"))]
fn attach_webview2_tab_listeners(
    _manager: Arc<BrowserTabManager>,
    _app: AppHandle,
    _tab_id: u32,
    _wv: &Webview,
) {
}

/// Persist normalized `(u, v)` virtual cursor position in Rust so even across full-page
/// navigations or tab switches, the comet cursor glides smoothly from its last viewport point.
static LAST_BROWSER_CURSOR_UV: OnceLock<Mutex<(f64, f64)>> = OnceLock::new();

fn cursor_uv_slot() -> &'static Mutex<(f64, f64)> {
    LAST_BROWSER_CURSOR_UV.get_or_init(|| Mutex::new((0.18, 0.22)))
}

fn peek_cursor_uv() -> (f64, f64) {
    *cursor_uv_slot().lock().unwrap_or_else(|e| e.into_inner())
}

fn take_and_update_cursor_uv(next_u: f64, next_v: f64) -> (f64, f64) {
    let mut guard = cursor_uv_slot().lock().unwrap_or_else(|e| e.into_inner());
    let prev = *guard;
    *guard = (next_u.clamp(0.02, 0.98), next_v.clamp(0.02, 0.98));
    prev
}

/// Zero-DOM-flicker observation capture on the active browser tab:
/// - Never mounts or removes Set-of-Marks DOM elements on the visible webpage;
/// - In `HybridSom` mode, renders crisp `[e1]..[e55]` Set-of-Marks boxes & bitmap pills
///   directly onto the off-screen Rust `RgbaImage` buffer before Base64 encoding for the model.
pub async fn capture_browser_observation(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    track: BrowserTrack,
) -> Result<ObservationFrame, String> {
    capture_browser_view(app, tabs, track, true).await
}

pub async fn capture_browser_preview(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    track: BrowserTrack,
) -> Result<ObservationFrame, String> {
    capture_browser_view(app, tabs, track, false).await
}

async fn capture_browser_view(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    track: BrowserTrack,
    actionable: bool,
) -> Result<ObservationFrame, String> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let tab = tabs.snapshot().active_tab_id;
    let wv = tabs.active_webview(app)?;
    let id = NEXT.fetch_add(1, Ordering::Relaxed).to_string();
    let a11y = if actionable || track != BrowserTrack::VisionPixel {
        Some(extract_browser_read_v1(&wv, actionable.then_some(id.as_str())).await?)
    } else {
        None
    };
    let current_url = a11y
        .as_ref()
        .map(|s| s.url.clone())
        .or_else(|| tabs.active_url())
        .or_else(|| wv.url().ok().map(|u| u.to_string()));
    let title = a11y.as_ref().map(|s| s.title.clone());
    let scroll_summary = a11y.as_ref().map(|s| s.scroll_ruler.clone());
    let focused_element = a11y.as_ref().and_then(|s| s.focused_element.clone());
    let gate_detected = a11y.as_ref().and_then(|s| s.gate_detected.clone());
    let tabs_summary = tabs.tabs_telemetry_summary();

    let (screenshot_b64, image_width, image_height) = if track != BrowserTrack::A11yRef {
        let shot = call_cdp(&wv, "Page.captureScreenshot", json!({ "format": "png" })).await?;
        let raw_b64 = shot["data"]
            .as_str()
            .ok_or_else(|| "CDP Page.captureScreenshot returned empty data".to_string())?;
        let raw_bytes = base64::engine::general_purpose::STANDARD
            .decode(raw_b64)
            .map_err(|e| format!("Invalid base64 PNG from CDP: {e}"))?;
        let dyn_img = image::load_from_memory(&raw_bytes)
            .map_err(|e| format!("Decode CDP screenshot failed: {e}"))?;
        let (w, h) = dyn_img.dimensions();

        let final_b64 = if track == BrowserTrack::HybridSom {
            if let Some(ref snap) = a11y {
                let mut rgba = dyn_img.to_rgba8();
                render_offscreen_som_overlay(&mut rgba, &snap.elements);
                let mut out = Cursor::new(Vec::with_capacity(raw_bytes.len() + 16 * 1024));
                rgba.write_to(&mut out, image::ImageFormat::Png)
                    .map_err(|e| format!("Encode off-screen SoM PNG failed: {e}"))?;
                base64::engine::general_purpose::STANDARD.encode(out.into_inner())
            } else {
                raw_b64.to_string()
            }
        } else {
            raw_b64.to_string()
        };
        (Some(final_b64), w, h)
    } else {
        (None, 1280, 800)
    };

    if tabs.snapshot().active_tab_id != tab {
        return Err("采集期间活动标签页已切换，请重新观察".into());
    }
    Ok(ObservationFrame {
        target: actionable.then_some(ObservationTarget::Browser {
            tab,
            observation: id,
        }),
        screenshot_b64,
        image_width,
        image_height,
        current_url,
        window_title: title,
        tabs_summary,
        scroll_summary,
        focused_element,
        foreground_window: None,
        a11y_snapshot: a11y,
        region_crop_b64: None,
        extracted_content: None,
        gate_detected,
    })
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct BrowserSelectionAndHover {
    pub selected_text: String,
    pub hovered_summary: Option<String>,
}

pub fn is_point_inside_physical_rect(pt: (i32, i32), rect: (i32, i32, i32, i32)) -> bool {
    let (cx, cy) = pt;
    let (rx, ry, rw, rh) = rect;
    rw > 0 && rh > 0 && cx >= rx && cx < rx + rw && cy >= ry && cy < ry + rh
}

/// Resolve the user's real physical mouse cursor inside the active browser tab's CSS viewport `[0..1, 0..1]`,
/// returning `Some(pt)` only when the mouse pointer is currently hovering inside the webpage area
/// (and NOT hovering on top of the floating `copilot-pod` window!).
pub fn active_tab_cursor_uv(app: &AppHandle, tabs: &BrowserTabManager) -> Option<ViewportPoint> {
    let (cx, cy) = crate::desktop_host::win32_raw_cursor_pos()?;
    if let Some(pod) = app.get_webview_window(COPILOT_WINDOW) {
        if let Some(pod_rect) = copilot_physical_rect_on_primary(&pod) {
            if is_point_inside_physical_rect((cx, cy), pod_rect) {
                return None;
            }
        }
    }
    let br_win = app.get_window(BROWSER_MAIN_WINDOW)?;
    if !br_win.is_visible().unwrap_or(false) || br_win.is_minimized().unwrap_or(false) {
        return None;
    }
    let wv = tabs.active_webview(app).ok()?;
    let inner_pos = br_win.inner_position().ok()?;
    let wv_pos = wv.position().ok()?;
    let wv_size = wv.size().ok()?;
    if wv_size.width == 0 || wv_size.height == 0 {
        return None;
    }
    let ox = inner_pos.x + wv_pos.x;
    let oy = inner_pos.y + wv_pos.y;
    let u = f64::from(cx - ox) / f64::from(wv_size.width);
    let v = f64::from(cy - oy) / f64::from(wv_size.height);
    if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
        Some(ViewportPoint::clamped(u, v))
    } else {
        None
    }
}

/// Read any user-highlighted text (`window.getSelection()`) and the DOM element directly underneath
/// `cursor_uv` (`document.elementFromPoint`) without requiring any pre-injected listeners.
pub async fn read_active_selection_and_hover(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    cursor_uv: Option<ViewportPoint>,
) -> BrowserSelectionAndHover {
    let Ok(wv) = tabs.active_webview(app) else {
        return BrowserSelectionAndHover::default();
    };
    let (has_pt, u, v) = cursor_uv
        .map(|p| (true, p.u, p.v))
        .unwrap_or((false, 0.5, 0.5));
    let js = format!(
        r#"(() => {{
            const sel = (window.getSelection?.()?.toString() || "").trim().slice(0, 1600);
            let hover = null;
            if ({has_pt}) {{
                const vw = Math.max(window.innerWidth || 1, 1);
                const vh = Math.max(window.innerHeight || 1, 1);
                const el = document.elementFromPoint({u:.5} * vw, {v:.5} * vh);
                if (el) {{
                    const tag = (el.tagName || "").toLowerCase();
                    const role = el.getAttribute?.("role") || "";
                    const aria = el.getAttribute?.("aria-label") || el.getAttribute?.("title") || "";
                    const txt = (el.innerText || (el.type !== "password" && el.value) || el.textContent || "")
                        .replace(/\s+/g, " ")
                        .trim()
                        .slice(0, 240);
                    hover = `<${{tag}}${{role ? " role=" + role : ""}}>${{aria ? " [" + aria + "]" : ""}} ${{txt}}`.trim();
                }}
            }}
            return {{ selected_text: sel, hovered_summary: hover }};
        }})()"#
    );
    let Ok(val) =
        tokio::time::timeout(std::time::Duration::from_millis(650), eval_js(&wv, &js)).await
    else {
        return BrowserSelectionAndHover::default();
    };
    let Ok(v) = val else {
        return BrowserSelectionAndHover::default();
    };
    BrowserSelectionAndHover {
        selected_text: crate::desktop_host::sanitize_shared_snippet(
            v["selected_text"].as_str().unwrap_or(""),
        ),
        hovered_summary: v["hovered_summary"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned),
    }
}

/// Capture a `1:1` native-pixel `1080x640` lossless PNG centered at the user's cursor inside the
/// active browser tab (or full crisp HD page when `full_screen_hd = true`), paired with highlighted text.
pub async fn capture_browser_cursor_closeup(
    app: &AppHandle,
    tabs: &BrowserTabManager,
) -> Result<
    (
        String,
        ViewportPoint,
        BrowserSelectionAndHover,
        Option<String>,
    ),
    String,
> {
    capture_browser_cursor_or_hd_screen(app, tabs, false).await
}

pub async fn capture_browser_cursor_or_hd_screen(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    full_screen_hd: bool,
) -> Result<
    (
        String,
        ViewportPoint,
        BrowserSelectionAndHover,
        Option<String>,
    ),
    String,
> {
    capture_browser_cursor_or_hd_screen_with_bounds(app, tabs, full_screen_hd)
        .await
        .map(|(b64, pt, sh, url, _)| (b64, pt, sh, url))
}

pub async fn capture_browser_cursor_or_hd_screen_with_bounds(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    full_screen_hd: bool,
) -> Result<
    (
        String,
        ViewportPoint,
        BrowserSelectionAndHover,
        Option<String>,
        [f64; 4],
    ),
    String,
> {
    let wv = tabs.active_webview(app)?;
    let real_pt = active_tab_cursor_uv(app, tabs);
    let target_pt = real_pt.unwrap_or_else(|| {
        let (u, v) = peek_cursor_uv();
        ViewportPoint::clamped(u, v)
    });
    let sel_hover = read_active_selection_and_hover(app, tabs, real_pt).await;
    let shot = call_cdp(&wv, "Page.captureScreenshot", json!({ "format": "png" })).await?;
    let raw_b64 = shot["data"]
        .as_str()
        .ok_or_else(|| "CDP Page.captureScreenshot returned empty data".to_string())?;
    let raw_bytes = base64::engine::general_purpose::STANDARD
        .decode(raw_b64)
        .map_err(|e| format!("Decode CDP base64 failed: {e}"))?;
    let rgba = image::load_from_memory(&raw_bytes)
        .map_err(|e| format!("Decode browser PNG failed: {e}"))?
        .to_rgba8();
    let (img_b64, bounds) = if full_screen_hd {
        (
            crate::desktop_host::encode_hd_full_frame_with_cursor(&rgba, Some(target_pt))?,
            [0.0, 0.0, 1.0, 1.0],
        )
    } else {
        crate::desktop_host::crop_closeup_around_point_with_bounds(&rgba, target_pt, 1080, 640)?
    };
    Ok((img_b64, target_pt, sel_hover, tabs.active_url(), bounds))
}

/// Non-intrusively illuminate a single target element/coordinate inside the active browser tab
/// ("指给我看，别替我点") without moving the mouse or clicking.
pub async fn show_browser_spotlight(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    point: ViewportPoint,
    label: &str,
    duration_ms: u64,
) -> Result<(), String> {
    let steps = [crate::desktop_host::SpotlightStep {
        point: [point.u.clamp(0.02, 0.98), point.v.clamp(0.02, 0.98)],
        end_point: None,
        style: crate::desktop_host::SpotlightStyle::Ring,
        tone: crate::desktop_host::SpotlightTone::Info,
        pre_revealed: false,
        step_num: None,
        label: label.to_string(),
    }];
    show_browser_spotlight_steps(app, tabs, &steps, duration_ms).await
}

/// Fast `0ms` DOM text-line / block locator for `underline` (fluorescent marker + glowing baseline)
/// and compact `box` annotations on the active webpage (`WP73` line-first anti-big-box).
pub async fn try_locate_browser_visual_span(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    target: &str,
    preferred_style: crate::desktop_host::SpotlightStyle,
    label: &str,
) -> Option<crate::desktop_host::SpotlightStep> {
    let needle = target.trim();
    if needle.chars().count() < 2 {
        return None;
    }
    let wv = tabs.active_webview(app).ok()?;
    let needle_json = serde_json::to_string(needle).ok()?;
    let want_box = preferred_style == crate::desktop_host::SpotlightStyle::Box;

    let js = format!(
        r##"(() => {{
            const rawNeedle = String({needle_json}).trim();
            if (!rawNeedle) return null;
            const lowNeedle = rawNeedle.toLowerCase();
            const vw = Math.max(window.innerWidth || 1, 1);
            const vh = Math.max(window.innerHeight || 1, 1);
            const wantBox = {want_box};

            // 1. Exact/substring text-node Range match via TreeWalker for crisp line-level underline!
            if (!wantBox && document.body) {{
                const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
                let node;
                while ((node = walker.nextNode())) {{
                    const parent = node.parentElement;
                    if (!parent) continue;
                    const tag = parent.tagName;
                    if (tag === "SCRIPT" || tag === "STYLE" || tag === "NOSCRIPT") continue;
                    if (parent.closest?.("#__cua_virtual_hud__,#__cua_spotlight_canvas__")) continue;
                    const txt = node.nodeValue || "";
                    const idx = txt.toLowerCase().indexOf(lowNeedle);
                    if (idx < 0) continue;
                    const pr = parent.getBoundingClientRect();
                    if (pr.bottom < 8 || pr.top > vh - 8 || pr.width < 12 || pr.height < 6) continue;
                    try {{
                        const range = document.createRange();
                        range.setStart(node, idx);
                        range.setEnd(node, Math.min(txt.length, idx + rawNeedle.length));
                        const rects = Array.from(range.getClientRects()).filter(r => r.width > 8 && r.height > 6);
                        if (rects.length > 0) {{
                            const r = rects[0];
                            if (r.bottom >= 8 && r.top <= vh - 6) {{
                                return {{
                                    found: true,
                                    kind: "underline",
                                    u1: Math.max(0.02, Math.min(0.96, r.left / vw)),
                                    v1: Math.max(0.03, Math.min(0.98, r.bottom / vh)),
                                    u2: Math.max(0.05, Math.min(0.98, r.right / vw)),
                                    v2: Math.max(0.03, Math.min(0.98, r.bottom / vh)),
                                    snippet: txt.trim().slice(0, 24)
                                }};
                            }}
                        }}
                    }} catch (_e) {{}}
                }}
            }}

            // 2. Semantic block / row / code element match with Anti-Big-Box clamp!
            const candidates = document.querySelectorAll("code,pre,h1,h2,h3,h4,li,tr,td,th,p,blockquote,section,article,a,button,label,span");
            let best = null;
            let bestArea = Infinity;
            for (const el of candidates) {{
                if (el.closest?.("#__cua_virtual_hud__,#__cua_spotlight_canvas__")) continue;
                const t = (el.innerText || el.textContent || "").trim();
                if (!t || !t.toLowerCase().includes(lowNeedle)) continue;
                const r = el.getBoundingClientRect();
                if (r.bottom < 10 || r.top > vh - 10 || r.width < 18 || r.height < 8) continue;
                if (r.width > vw * 0.94 && r.height > vh * 0.65) continue;
                const area = r.width * r.height;
                if (area < bestArea) {{
                    bestArea = area;
                    best = r;
                }}
            }}
            if (!best) return null;
            const isCompactBoxAllowed = wantBox && best.width <= vw * 0.52 && best.height <= vh * 0.30;
            if (!isCompactBoxAllowed) {{
                // Prefer crisp lead-line underline rather than slapping a big box over multi-line paragraphs!
                const lineBottom = best.height <= 48 ? best.bottom : Math.min(best.bottom, best.top + 24);
                const rightSpan = Math.min(best.right, best.left + Math.min(best.width, vw * 0.46));
                return {{
                    found: true,
                    kind: "underline",
                    u1: Math.max(0.02, Math.min(0.95, best.left / vw)),
                    v1: Math.max(0.03, Math.min(0.98, lineBottom / vh)),
                    u2: Math.max(0.06, Math.min(0.98, rightSpan / vw)),
                    v2: Math.max(0.03, Math.min(0.98, lineBottom / vh)),
                }};
            }}
            return {{
                found: true,
                kind: "box",
                u1: Math.max(0.02, Math.min(0.95, best.left / vw)),
                v1: Math.max(0.02, Math.min(0.95, best.top / vh)),
                u2: Math.max(0.06, Math.min(0.98, best.right / vw)),
                v2: Math.max(0.05, Math.min(0.98, best.bottom / vh)),
            }};
        }})()"##
    );

    let val = tokio::time::timeout(std::time::Duration::from_millis(320), eval_js(&wv, &js))
        .await
        .ok()?
        .ok()?;
    if !val["found"].as_bool().unwrap_or(false) {
        return None;
    }
    let u1 = val["u1"].as_f64()?;
    let v1 = val["v1"].as_f64()?;
    let u2 = val["u2"].as_f64()?;
    let v2 = val["v2"].as_f64()?;
    let style = if val["kind"].as_str() == Some("box") {
        crate::desktop_host::SpotlightStyle::Box
    } else {
        crate::desktop_host::SpotlightStyle::Underline
    };
    let disp_lbl = if label.trim().is_empty() {
        needle.chars().take(16).collect()
    } else {
        label.trim().to_string()
    };
    Some(crate::desktop_host::SpotlightStep {
        point: [u1, v1],
        end_point: Some([u2, v2]),
        style,
        tone: crate::desktop_host::SpotlightTone::Info,
        pre_revealed: false,
        step_num: None,
        label: disp_lbl,
    })
}

/// Non-intrusively illuminate 1..8 guided annotations (`ring` / `underline` / `box` + `① → … → ⑧` + 4 tones)
/// inside the active browser tab with staggered reveal, speech-pinned hold, and reactive auto-dismiss (`WP71`–`WP72`).
pub async fn show_browser_spotlight_steps(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    steps: &[crate::desktop_host::SpotlightStep],
    duration_ms: u64,
) -> Result<(), String> {
    show_browser_spotlight_steps_ext(app, tabs, steps, duration_ms, false).await
}

pub async fn show_browser_spotlight_steps_ext(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    steps: &[crate::desktop_host::SpotlightStep],
    duration_ms: u64,
    pinned_for_gate: bool,
) -> Result<(), String> {
    if steps.is_empty() {
        return Ok(());
    }
    let wv = tabs.active_webview(app)?;
    let max_cap = if pinned_for_gate { 180_000 } else { 45_000 };
    let dur = duration_ms.clamp(1_500, max_cap);
    let steps_json = serde_json::to_string(steps).unwrap_or_else(|_| "[]".to_string());

    let js = format!(
        r##"(() => {{
            const vw = Math.max(window.innerWidth || 1, 1);
            const vh = Math.max(window.innerHeight || 1, 1);
            const dpr = Math.min(window.devicePixelRatio || 1, 2);
            let spot = document.getElementById("__cua_spotlight_canvas__");
            if (!spot) {{
                spot = document.createElement("canvas");
                spot.id = "__cua_spotlight_canvas__";
                spot.style.cssText = "position:fixed;inset:0;width:100%;height:100%;pointer-events:none;z-index:2147483646;";
                (document.documentElement || document.body)?.appendChild(spot);
            }}
            spot.width = Math.round(vw * dpr);
            spot.height = Math.round(vh * dpr);
            const ctx = spot.getContext("2d");
            if (!ctx) return true;
            if (window.__cuaSpotRaf) cancelAnimationFrame(window.__cuaSpotRaf);
            if (window.__cuaSpotCleanup) {{
                try {{ window.__cuaSpotCleanup(); }} catch (_e) {{}}
                window.__cuaSpotCleanup = null;
            }}

            const items = {steps_json};
            const pinnedGate = {pinned_for_gate};
            const circled = ["①", "②", "③", "④", "⑤", "⑥", "⑦", "⑧"];
            const t0 = performance.now();
            window.__cuaSpotStartMs = t0;
            window.__cuaSpotMaxEnd = t0 + {max_cap};
            window.__cuaSpotHoldUntil = t0 + {dur};
            window.__cuaSpotDismissAt = null;
            window.__cuaSpotActive = true;

            const PALETTES = {{
                info: {{ stroke: "94, 234, 212", b0: "45, 212, 191", b1: "56, 189, 248", acc: "129, 140, 248", glow: "rgba(45, 212, 191, 0.88)", border: "rgba(94, 234, 212, 0.72)", txt: "#ecfeff" }},
                warn: {{ stroke: "252, 211, 77", b0: "245, 158, 11", b1: "251, 191, 36", acc: "253, 224, 71", glow: "rgba(245, 158, 11, 0.88)", border: "rgba(251, 191, 36, 0.80)", txt: "#fef3c7" }},
                error: {{ stroke: "253, 164, 175", b0: "244, 63, 94", b1: "251, 113, 133", acc: "251, 146, 60", glow: "rgba(244, 63, 94, 0.88)", border: "rgba(251, 113, 133, 0.78)", txt: "#ffe4e6" }},
                ok: {{ stroke: "110, 231, 183", b0: "16, 185, 129", b1: "52, 211, 153", acc: "56, 189, 248", glow: "rgba(16, 185, 129, 0.86)", border: "rgba(52, 211, 153, 0.76)", txt: "#d1fae5" }},
            }};

            const dismissNow = () => {{
                if (window.__cuaSpotDismissAt === null) {{
                    window.__cuaSpotDismissAt = performance.now();
                }}
            }};
            window.__cuaDismissSpotlight = dismissNow;

            if (!pinnedGate) {{
                const baseSX = window.scrollX || 0;
                const baseSY = window.scrollY || 0;
                const baseHref = window.location.href;
                let wheelAcc = 0;
                const onScroll = () => {{
                    if (Math.hypot((window.scrollX || 0) - baseSX, (window.scrollY || 0) - baseSY) > 22) dismissNow();
                }};
                const onWheel = (e) => {{
                    wheelAcc += Math.abs(e.deltaY || 0) + Math.abs(e.deltaX || 0);
                    if (wheelAcc > 28) dismissNow();
                }};
                const onPointerDown = () => dismissNow();
                const onKeyDown = (e) => {{
                    if (e.key === "Escape" || e.key === "Enter" || (e.key && e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey)) dismissNow();
                }};
                const onNav = () => {{
                    if (window.location.href !== baseHref) dismissNow();
                }};
                window.addEventListener("scroll", onScroll, {{ passive: true, capture: true }});
                window.addEventListener("wheel", onWheel, {{ passive: true }});
                window.addEventListener("pointerdown", onPointerDown, {{ passive: true, capture: true }});
                window.addEventListener("keydown", onKeyDown, {{ passive: true, capture: true }});
                window.addEventListener("popstate", onNav, {{ passive: true }});
                window.addEventListener("hashchange", onNav, {{ passive: true }});
                window.__cuaSpotCleanup = () => {{
                    window.removeEventListener("scroll", onScroll, {{ capture: true }});
                    window.removeEventListener("wheel", onWheel);
                    window.removeEventListener("pointerdown", onPointerDown, {{ capture: true }});
                    window.removeEventListener("keydown", onKeyDown, {{ capture: true }});
                    window.removeEventListener("popstate", onNav);
                    window.removeEventListener("hashchange", onNav);
                }};
            }}

            const itemAnchor = (it) => {{
                if (it.end_point && (it.style === "underline" || it.style === "box")) {{
                    return [((it.point[0] + it.end_point[0]) * 0.5) * vw, ((it.point[1] + it.end_point[1]) * 0.5) * vh];
                }}
                return [it.point[0] * vw, it.point[1] * vh];
            }};

            const overlapArea = (a, b) => {{
                const ox = Math.max(0, Math.min(a.x + a.w, b.x + b.w) - Math.max(a.x, b.x));
                const oy = Math.max(0, Math.min(a.y + a.h, b.y + b.h) - Math.max(a.y, b.y));
                return ox * oy;
            }};

            const drawSmartPill = (prefCenterX, prefTopY, anchorX, anchorY, shapeL, shapeR, labelText, alpha, pal, occupied) => {{
                ctx.save();
                ctx.font = '600 12px "Segoe UI", "PingFang SC", system-ui, sans-serif';
                const shortLbl = labelText.length > 34 ? labelText.slice(0, 33) + "…" : labelText;
                const pw = ctx.measureText(shortLbl).width + 22;
                const ph = 26;
                const clampX = (x) => Math.min(vw - pw - 12, Math.max(12, x));
                const clampY = (y) => Math.min(vh - ph - 12, Math.max(10, y));

                const cands = [
                    [clampX(prefCenterX - pw * 0.5), clampY(prefTopY)],
                    [clampX(shapeR + 12), clampY(anchorY - ph * 0.5)],
                    [clampX(shapeL - pw - 12), clampY(anchorY - ph * 0.5)],
                    [clampX(prefCenterX - pw * 0.5), clampY(anchorY + 18)],
                    [clampX(prefCenterX - pw * 0.5), clampY(prefTopY - 30)],
                    [clampX(prefCenterX - pw * 0.5), clampY(prefTopY + 32)],
                ];
                let best = {{ x: cands[0][0], y: cands[0][1], w: pw, h: ph }};
                let bestOv = Infinity;
                for (const [cx, cy] of cands) {{
                    const r = {{ x: cx, y: cy, w: pw, h: ph }};
                    let ov = 0;
                    for (const occ of occupied) ov += overlapArea(r, occ);
                    if (ov <= 1) {{ best = r; bestOv = 0; break; }}
                    if (ov < bestOv) {{ bestOv = ov; best = r; }}
                }}
                occupied.push({{ x: best.x - 3, y: best.y - 3, w: best.w + 6, h: best.h + 6 }});

                const nearX = Math.max(best.x, Math.min(best.x + best.w, anchorX));
                const nearY = Math.max(best.y, Math.min(best.y + best.h, anchorY));
                if (Math.hypot(nearX - anchorX, nearY - anchorY) > 20) {{
                    ctx.save();
                    ctx.setLineDash([4, 3]);
                    ctx.strokeStyle = `rgba(${{pal.stroke}}, ${{(0.56 * alpha).toFixed(3)}})`;
                    ctx.lineWidth = 1.1;
                    ctx.beginPath();
                    ctx.moveTo(nearX, nearY);
                    ctx.lineTo(anchorX, anchorY);
                    ctx.stroke();
                    ctx.fillStyle = `rgba(${{pal.stroke}}, ${{(0.82 * alpha).toFixed(3)}})`;
                    ctx.beginPath();
                    ctx.arc(anchorX, anchorY, 2.2, 0, Math.PI * 2);
                    ctx.fill();
                    ctx.restore();
                }}

                ctx.globalAlpha = alpha * 0.96;
                ctx.fillStyle = "rgba(8, 13, 22, 0.93)";
                ctx.strokeStyle = pal.border;
                ctx.lineWidth = 1.25;
                ctx.beginPath();
                ctx.roundRect(best.x, best.y, best.w, best.h, 8);
                ctx.fill();
                ctx.stroke();

                ctx.fillStyle = pal.txt;
                ctx.textBaseline = "middle";
                ctx.fillText(shortLbl, best.x + 11, best.y + best.h / 2 + 0.5);
                ctx.restore();
            }};

            const draw = (now) => {{
                const elapsed = now - t0;
                const endMs = window.__cuaSpotDismissAt !== null
                    ? window.__cuaSpotDismissAt + 220
                    : Math.min(window.__cuaSpotMaxEnd, window.__cuaSpotHoldUntil);
                if (now >= endMs) {{
                    ctx.clearRect(0, 0, spot.width, spot.height);
                    window.__cuaSpotActive = false;
                    if (window.__cuaSpotCleanup) {{
                        try {{ window.__cuaSpotCleanup(); }} catch (_e) {{}}
                        window.__cuaSpotCleanup = null;
                    }}
                    return;
                }}
                const fadeIn = Math.min(1, elapsed / 180);
                const fadeOut = window.__cuaSpotDismissAt !== null
                    ? Math.max(0, 1 - (now - window.__cuaSpotDismissAt) / 220)
                    : Math.min(1, (endMs - now) / 450);
                const baseAlpha = Math.max(0, Math.min(fadeIn, fadeOut));
                const pulse = 1 + 0.12 * Math.sin(elapsed * 0.008);

                let newSeq = 0;
                const locElapsedArr = items.map((it) => {{
                    if (it.pre_revealed) return elapsed + 2400;
                    const d = newSeq * 240;
                    newSeq += 1;
                    return elapsed - d;
                }});

                ctx.save();
                ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
                ctx.clearRect(0, 0, vw, vh);

                const occupied = [];
                items.forEach((it, idx) => {{
                    if (locElapsedArr[idx] < 0) return;
                    const st = it.style || "ring";
                    if (st === "underline") {{
                        const rx0 = it.point[0] * vw;
                        const rx1 = (it.end_point ? it.end_point[0] : Math.min(0.95, it.point[0] + 0.22)) * vw;
                        const yB = it.point[1] * vh;
                        occupied.push({{ x: Math.min(rx0, rx1) - 4, y: yB - 18, w: Math.max(40, Math.abs(rx1 - rx0) + 8), h: 22 }});
                    }} else if (st === "box") {{
                        const rx0 = it.point[0] * vw;
                        const ry0 = it.point[1] * vh;
                        const rx1 = (it.end_point ? it.end_point[0] : Math.min(0.95, it.point[0] + 0.24)) * vw;
                        const ry1 = (it.end_point ? it.end_point[1] : Math.min(0.93, it.point[1] + 0.12)) * vh;
                        occupied.push({{ x: Math.min(rx0, rx1), y: Math.min(ry0, ry1), w: Math.abs(rx1 - rx0), h: Math.abs(ry1 - ry0) }});
                    }} else {{
                        occupied.push({{ x: it.point[0] * vw - 22, y: it.point[1] * vh - 22, w: 44, h: 44 }});
                    }}
                }});

                if (items.length >= 2) {{
                    for (let i = 0; i < items.length - 1; i++) {{
                        if (locElapsedArr[i + 1] <= 40) continue;
                        const linkRev = Math.min(1, (locElapsedArr[i + 1] - 40) / 260);
                        const [x0, y0] = itemAnchor(items[i]);
                        const [x1, y1] = itemAnchor(items[i + 1]);
                        const mx = (x0 + x1) * 0.5 - (y1 - y0) * 0.11;
                        const my = (y0 + y1) * 0.5 + (x1 - x0) * 0.11;
                        const pal = PALETTES[items[i + 1].tone || "info"] || PALETTES.info;
                        ctx.save();
                        ctx.setLineDash([8, 6]);
                        ctx.lineDashOffset = -elapsed * 0.038;
                        ctx.strokeStyle = `rgba(${{pal.b1}}, ${{(0.66 * baseAlpha * linkRev).toFixed(3)}})`;
                        ctx.lineWidth = 1.9;
                        ctx.beginPath();
                        ctx.moveTo(x0, y0);
                        ctx.quadraticCurveTo(mx, my, x1, y1);
                        ctx.stroke();
                        ctx.restore();
                    }}
                }}

                const nSteps = items.length;
                const focusPhase = nSteps >= 2 ? ((elapsed * 0.00068) % nSteps) : 0;

                items.forEach((it, idx) => {{
                    const locEl = locElapsedArr[idx];
                    if (locEl < 0) return;
                    const stepFade = Math.min(1, locEl / 220);
                    const sweep = 1 - Math.pow(1 - Math.min(1, locEl / 360), 3);
                    let focusBoost = 1.0;
                    if (nSteps >= 2) {{
                        const rawD = Math.abs(focusPhase - idx);
                        const circD = Math.min(rawD, nSteps - rawD);
                        focusBoost = 0.80 + 0.20 * Math.max(0, 1 - circD / 1.15);
                    }}
                    const alpha = baseAlpha * stepFade * focusBoost;
                    const pal = PALETTES[it.tone || "info"] || PALETTES.info;
                    const stStyle = it.style || "ring";
                    const stepPrefix =
                        items.length > 1 || it.step_num
                            ? (circled[(it.step_num ? it.step_num - 1 : idx)] || `${{idx + 1}}.`) + " "
                            : pinnedGate
                              ? "⚠ "
                              : stStyle === "underline"
                                ? "✎ "
                                : stStyle === "box"
                                  ? "▣ "
                                  : "✦ ";
                    const rawLbl = String(it.label || "重点标注").replace(/^[✦✎▣⚠]\s*/, "");
                    const labelText = stepPrefix + rawLbl;

                    if (stStyle === "underline") {{
                        const rx0 = it.point[0] * vw;
                        const ry0 = it.point[1] * vh;
                        const rx1 = (it.end_point ? it.end_point[0] : Math.min(0.95, it.point[0] + 0.22)) * vw;
                        const ry1 = (it.end_point ? it.end_point[1] : it.point[1]) * vh;
                        const x0 = Math.max(14, Math.min(rx0, rx1));
                        const x1 = Math.min(vw - 14, Math.max(x0 + 40, Math.max(rx0, rx1)));
                        const yBase = Math.max(22, Math.min(vh - 14, (ry0 + ry1) * 0.5));
                        const curX1 = x0 + (x1 - x0) * sweep;

                        ctx.save();
                        const hlGrad = ctx.createLinearGradient(x0, yBase - 18, curX1, yBase);
                        hlGrad.addColorStop(0, `rgba(${{pal.b0}}, ${{(0.22 * alpha).toFixed(3)}})`);
                        hlGrad.addColorStop(0.6, `rgba(${{pal.b1}}, ${{(0.18 * alpha).toFixed(3)}})`);
                        hlGrad.addColorStop(1, `rgba(${{pal.acc}}, ${{(0.13 * alpha).toFixed(3)}})`);
                        ctx.fillStyle = hlGrad;
                        ctx.beginPath();
                        ctx.roundRect(x0 - 3, yBase - 17, Math.max(8, curX1 - x0 + 6), 18, 5);
                        ctx.fill();

                        ctx.strokeStyle = `rgba(${{pal.stroke}}, ${{(0.96 * alpha).toFixed(3)}})`;
                        ctx.lineWidth = 2.9;
                        ctx.lineCap = "round";
                        ctx.shadowColor = pal.glow;
                        ctx.shadowBlur = 12;
                        ctx.beginPath();
                        ctx.moveTo(x0, yBase + 1.5);
                        ctx.quadraticCurveTo(
                            (x0 + curX1) * 0.5,
                            yBase + 1.5 + Math.sin(elapsed * 0.007 + idx) * 1.2,
                            curX1,
                            yBase + 1.5
                        );
                        ctx.stroke();

                        ctx.fillStyle = `rgba(240, 249, 255, ${{(0.95 * alpha).toFixed(3)}})`;
                        ctx.beginPath();
                        ctx.arc(curX1, yBase + 1.5, 3.1 * pulse, 0, Math.PI * 2);
                        ctx.fill();
                        ctx.restore();

                        const by = yBase > 62 ? yBase - 46 : yBase + 10;
                        drawSmartPill((x0 + x1) * 0.5, by, (x0 + x1) * 0.5, yBase - 6, x0, x1, labelText, alpha, pal, occupied);
                    }} else if (stStyle === "box") {{
                        const rx0 = it.point[0] * vw;
                        const ry0 = it.point[1] * vh;
                        const rx1 = (it.end_point ? it.end_point[0] : Math.min(0.95, it.point[0] + 0.24)) * vw;
                        const ry1 = (it.end_point ? it.end_point[1] : Math.min(0.93, it.point[1] + 0.12)) * vh;
                        const bx = Math.max(10, Math.min(rx0, rx1) - 6);
                        const by = Math.max(10, Math.min(ry0, ry1) - 5);
                        const bw = Math.min(vw - bx - 10, Math.max(52, Math.abs(rx1 - rx0) + 12));
                        const bh = Math.min(vh - by - 10, Math.max(28, Math.abs(ry1 - ry0) + 10));

                        ctx.save();
                        ctx.fillStyle = `rgba(${{pal.b1}}, ${{(0.085 * alpha).toFixed(3)}})`;
                        ctx.strokeStyle = `rgba(${{pal.stroke}}, ${{(0.88 * alpha).toFixed(3)}})`;
                        ctx.lineWidth = 2.0;
                        ctx.shadowColor = pal.glow;
                        ctx.shadowBlur = 13;
                        ctx.beginPath();
                        ctx.roundRect(bx, by, bw, bh, 8);
                        ctx.fill();
                        ctx.stroke();

                        ctx.shadowBlur = 0;
                        ctx.setLineDash([7, 5]);
                        ctx.lineDashOffset = -elapsed * 0.03;
                        ctx.strokeStyle = `rgba(${{pal.acc}}, ${{(0.60 * alpha).toFixed(3)}})`;
                        ctx.lineWidth = 1.2;
                        ctx.beginPath();
                        ctx.roundRect(bx + 2, by + 2, Math.max(8, bw - 4), Math.max(8, bh - 4), 6);
                        ctx.stroke();
                        ctx.restore();

                        const pillY = by > 42 ? by - 31 : by + bh + 6;
                        drawSmartPill(bx + Math.min(bw * 0.5, 95), pillY, bx + Math.min(36, bw * 0.35), by > 42 ? by : by + bh, bx, bx + bw, labelText, alpha, pal, occupied);
                    }} else {{
                        const tx = Math.max(16, Math.min(vw - 16, it.point[0] * vw));
                        const ty = Math.max(16, Math.min(vh - 16, it.point[1] * vh));

                        const grad = ctx.createRadialGradient(tx, ty, 4, tx, ty, 50 * pulse);
                        grad.addColorStop(0, `rgba(${{pal.b0}}, ${{(0.28 * alpha).toFixed(3)}})`);
                        grad.addColorStop(0.55, `rgba(${{pal.b1}}, ${{(0.13 * alpha).toFixed(3)}})`);
                        grad.addColorStop(1, `rgba(${{pal.b1}}, 0)`);
                        ctx.fillStyle = grad;
                        ctx.beginPath();
                        ctx.arc(tx, ty, 52 * pulse, 0, Math.PI * 2);
                        ctx.fill();

                        ctx.save();
                        ctx.strokeStyle = `rgba(${{pal.stroke}}, ${{(0.95 * alpha).toFixed(3)}})`;
                        ctx.lineWidth = 2.4;
                        ctx.shadowColor = pal.glow;
                        ctx.shadowBlur = 14;
                        ctx.beginPath();
                        ctx.arc(tx, ty, 18 * pulse, 0, Math.PI * 2);
                        ctx.stroke();
                        ctx.restore();

                        ctx.save();
                        ctx.translate(tx, ty);
                        ctx.rotate(elapsed * 0.0016 + idx * 0.7);
                        ctx.setLineDash([7, 5]);
                        ctx.strokeStyle = `rgba(${{pal.b1}}, ${{(0.82 * alpha).toFixed(3)}})`;
                        ctx.lineWidth = 1.7;
                        ctx.beginPath();
                        ctx.arc(0, 0, 30 * pulse, 0, Math.PI * 2);
                        ctx.stroke();
                        ctx.restore();

                        const by = ty > 74 ? ty - 64 : ty + 38;
                        drawSmartPill(tx, by, tx, ty > 74 ? ty - 20 : ty + 20, tx - 24, tx + 24, labelText, alpha, pal, occupied);
                    }}
                }});

                ctx.restore();
                window.__cuaSpotRaf = requestAnimationFrame(draw);
            }};
            window.__cuaSpotRaf = requestAnimationFrame(draw);
            return true;
        }})()"##
    );
    let _ = tokio::time::timeout(std::time::Duration::from_millis(600), eval_js(&wv, &js)).await;
    Ok(())
}

/// Extend active webpage spotlight hold while Live Copilot is speaking or delegating (`WP72`).
pub async fn extend_browser_spotlight_hold(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    hold_ms: u64,
) {
    let Ok(wv) = tabs.active_webview(app) else {
        return;
    };
    let clamped = hold_ms.clamp(1_500, 45_000);
    let js = format!(
        "(() => {{ if (window.__cuaSpotActive && window.__cuaSpotDismissAt === null) {{ window.__cuaSpotHoldUntil = Math.min(window.__cuaSpotMaxEnd || (performance.now() + 45000), Math.max(window.__cuaSpotHoldUntil || 0, performance.now() + {clamped})); return true; }} return false; }})()"
    );
    let _ = tokio::time::timeout(std::time::Duration::from_millis(250), eval_js(&wv, &js)).await;
}

/// Smoothly fade out any active webpage spotlight (`220ms`) when CUA begins acting (`WP72`).
pub async fn dismiss_browser_spotlight_gracefully(app: &AppHandle, tabs: &BrowserTabManager) {
    let Ok(wv) = tabs.active_webview(app) else {
        return;
    };
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(250),
        eval_js(
            &wv,
            "(() => { if (typeof window.__cuaDismissSpotlight === 'function') { window.__cuaDismissSpotlight(); return true; } return false; })()",
        ),
    )
    .await;
}

/// Flash a non-blocking `680ms` converging cyan micro-lens shutter bracket around `point` inside
/// the active browser tab right after capturing a `1:1` cursor closeup!
pub async fn show_browser_lens_shutter(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    point: ViewportPoint,
    duration_ms: u64,
) -> Result<(), String> {
    let wv = tabs.active_webview(app)?;
    let dur = duration_ms.clamp(380, 1500);
    let u = point.u.clamp(0.02, 0.98);
    let v = point.v.clamp(0.02, 0.98);
    let js = format!(
        r##"(() => {{
            const vw = Math.max(window.innerWidth || 1, 1);
            const vh = Math.max(window.innerHeight || 1, 1);
            const dpr = Math.min(window.devicePixelRatio || 1, 2);
            let cvs = document.getElementById("__cua_shutter_canvas__");
            if (!cvs) {{
                cvs = document.createElement("canvas");
                cvs.id = "__cua_shutter_canvas__";
                cvs.style.cssText = "position:fixed;inset:0;width:100%;height:100%;pointer-events:none;z-index:2147483647;";
                (document.documentElement || document.body)?.appendChild(cvs);
            }}
            cvs.width = Math.round(vw * dpr);
            cvs.height = Math.round(vh * dpr);
            const ctx = cvs.getContext("2d");
            if (!ctx) return true;
            if (window.__cuaShutterRaf) cancelAnimationFrame(window.__cuaShutterRaf);

            const cx = {u:.5} * vw;
            const cy = {v:.5} * vh;
            const totalDur = {dur};
            const t0 = performance.now();

            const draw = (now) => {{
                const elapsed = now - t0;
                if (elapsed >= totalDur) {{
                    ctx.clearRect(0, 0, cvs.width, cvs.height);
                    return;
                }}
                const t = Math.min(1, elapsed / totalDur);
                const snap = 1 - Math.pow(1 - Math.min(1, elapsed / 240), 3);
                const fade = t < 0.58 ? 1 : Math.max(0, 1 - (t - 0.58) / 0.42);
                const hw = 42 - 14 * snap;
                const hh = 29 - 9 * snap;
                const arm = 9;

                ctx.save();
                ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
                ctx.clearRect(0, 0, vw, vh);

                ctx.strokeStyle = `rgba(56, 189, 248, ${{(0.95 * fade).toFixed(3)}})`;
                ctx.lineWidth = 2.2;
                ctx.shadowColor = "rgba(56, 189, 248, 0.85)";
                ctx.shadowBlur = 10;

                const corners = [
                    [-1, -1],
                    [1, -1],
                    [-1, 1],
                    [1, 1],
                ];
                for (const [sx, sy] of corners) {{
                    const x = cx + sx * hw;
                    const y = cy + sy * hh;
                    ctx.beginPath();
                    ctx.moveTo(x - sx * arm, y);
                    ctx.lineTo(x, y);
                    ctx.lineTo(x, y - sy * arm);
                    ctx.stroke();
                }}

                // Subtle 1:1 badge
                ctx.shadowBlur = 0;
                ctx.font = '600 10.5px "Segoe UI", "PingFang SC", system-ui, sans-serif';
                const txt = "1:1 微距取景";
                const pw = ctx.measureText(txt).width + 14;
                const ph = 19;
                const bx = Math.min(vw - pw - 8, Math.max(8, cx - pw / 2));
                const by = cy > 52 ? cy - hh - ph - 7 : cy + hh + 7;
                ctx.globalAlpha = fade * 0.92;
                ctx.fillStyle = "rgba(8, 13, 22, 0.9)";
                ctx.strokeStyle = "rgba(56, 189, 248, 0.55)";
                ctx.lineWidth = 1;
                ctx.beginPath();
                ctx.roundRect(bx, by, pw, ph, 6);
                ctx.fill();
                ctx.stroke();
                ctx.fillStyle = "#bae6fd";
                ctx.textBaseline = "middle";
                ctx.fillText(txt, bx + 7, by + ph / 2 + 0.5);

                ctx.restore();
                window.__cuaShutterRaf = requestAnimationFrame(draw);
            }};
            window.__cuaShutterRaf = requestAnimationFrame(draw);
            return true;
        }})()"##
    );
    let _ = tokio::time::timeout(std::time::Duration::from_millis(500), eval_js(&wv, &js)).await;
    Ok(())
}

async fn sleep_abortable(total_ms: u64, abort_signal: Option<&AtomicBool>) -> bool {
    let mut waited = 0u64;
    while waited < total_ms {
        if abort_signal.is_some_and(|f| f.load(Ordering::SeqCst)) {
            return false;
        }
        let slice = (total_ms - waited).min(45);
        tokio::time::sleep(std::time::Duration::from_millis(slice)).await;
        waited += slice;
    }
    !abort_signal.is_some_and(|f| f.load(Ordering::SeqCst))
}

/// Stage 1 of Cross-WebView Chrome Flight:
/// Smoothly launch the virtual comet cursor inside the active webpage UP to the top boundary
/// `(cross_u * vw, -8px)` so it visually exits the top of the webpage right into `browser-chrome`!
async fn animate_webpage_cursor_exit_top(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    target_anchor_u: f64,
    label: &str,
    tempo: ActionTempo,
) -> f64 {
    let (prev_u, prev_v) = peek_cursor_uv();
    let cross_u = ((prev_u * 0.35) + (target_anchor_u * 0.65)).clamp(0.18, 0.72);
    let _ = take_and_update_cursor_uv(cross_u, 0.04);

    if tempo == ActionTempo::Turbo || prev_v <= 0.05 {
        return cross_u;
    }
    let Ok(wv) = tabs.active_webview(app) else {
        return cross_u;
    };
    let duration_ms = match tempo {
        ActionTempo::Showcase => 290u64,
        ActionTempo::Brisk => 165u64,
        ActionTempo::Turbo => 0u64,
    };
    let label_json = serde_json::to_string(label).unwrap_or_else(|_| "\"\"".to_string());
    let js = format!(
        r##"new Promise((resolve) => {{
            const vw = Math.max(window.innerWidth || 1, 1);
            const vh = Math.max(window.innerHeight || 1, 1);
            const dpr = Math.min(window.devicePixelRatio || 1, 2);

            let root = document.getElementById("__cua_virtual_hud__");
            if (!root) {{
                root = document.createElement("div");
                root.id = "__cua_virtual_hud__";
                root.style.cssText = "position:fixed;inset:0;pointer-events:none;z-index:2147483647;overflow:hidden;";
                root.innerHTML = `
                    <canvas id="__cua_trail_canvas__" style="position:absolute;inset:0;width:100%;height:100%;"></canvas>
                    <div id="__cua_cursor_ptr__" style="position:absolute;left:0;top:0;will-change:transform;">
                        <svg width="26" height="26" viewBox="0 0 26 26" style="filter:drop-shadow(0 2px 10px rgba(56,189,248,0.85));">
                            <defs>
                                <linearGradient id="__cua_ptr_grad" x1="0" y1="0" x2="1" y2="1">
                                    <stop offset="0%" stop-color="#e0f2fe"/>
                                    <stop offset="48%" stop-color="#38bdf8"/>
                                    <stop offset="100%" stop-color="#818cf8"/>
                                </linearGradient>
                            </defs>
                            <path d="M3.5 2.5L21 10.8L12.6 13.4L9.8 21.8L3.5 2.5Z" fill="url(#__cua_ptr_grad)" stroke="#060709" stroke-width="1.65" stroke-linejoin="round"/>
                        </svg>
                        <div id="__cua_cursor_tag__" style="position:absolute;left:20px;top:17px;background:rgba(10,12,18,0.92);color:#e0f2fe;border:1px solid rgba(129,140,248,0.52);border-radius:999px;padding:3px 10px;font:600 11px/1.35 'Inter','Segoe UI',system-ui,sans-serif;white-space:nowrap;box-shadow:0 6px 18px rgba(0,0,0,0.48),0 0 14px rgba(56,189,248,0.22);"></div>
                    </div>
                `;
                (document.documentElement || document.body)?.appendChild(root);
            }}
            const canvas = document.getElementById("__cua_trail_canvas__");
            const ptr = document.getElementById("__cua_cursor_ptr__");
            const tag = document.getElementById("__cua_cursor_tag__");
            if (!canvas || !ptr) {{ resolve(true); return; }}
            if (canvas.width !== Math.round(vw * dpr) || canvas.height !== Math.round(vh * dpr)) {{
                canvas.width = Math.round(vw * dpr);
                canvas.height = Math.round(vh * dpr);
            }}
            const ctx = canvas.getContext("2d");
            if (window.__cuaFadeTimer) clearTimeout(window.__cuaFadeTimer);
            if (window.__cuaAnimId) cancelAnimationFrame(window.__cuaAnimId);

            ptr.style.opacity = "1";
            if (tag) {{
                tag.textContent = {label_json};
                tag.style.opacity = "1";
            }}

            const startX = Number.isFinite(window.__cuaLastX) ? window.__cuaLastX : ({prev_u:.4} * vw);
            const startY = Number.isFinite(window.__cuaLastY) ? window.__cuaLastY : ({prev_v:.4} * vh);
            const endX = {cross_u:.4} * vw;
            const endY = -10;
            const dx = endX - startX;
            const dy = endY - startY;
            const dist = Math.hypot(dx, dy);
            const nx = dist > 8 ? -dy / dist : 0;
            const ny = dist > 8 ? dx / dist : 0;
            const arc = Math.min(48, Math.max(10, dist * 0.14));
            const ctrlX = startX + dx * 0.5 + nx * arc;
            const ctrlY = startY + dy * 0.5 + ny * arc;
            const dur = {duration_ms};
            const t0 = performance.now();
            const trail = [];

            const step = (now) => {{
                const rawT = Math.min(1, (now - t0) / dur);
                const s = rawT * rawT * (3 - 2 * rawT);
                const inv = 1 - s;
                const cx = inv * inv * startX + 2 * inv * s * ctrlX + s * s * endX;
                const cy = inv * inv * startY + 2 * inv * s * ctrlY + s * s * endY;
                window.__cuaLastX = cx;
                window.__cuaLastY = Math.max(8, cy);
                ptr.style.transform = `translate3d(${{cx.toFixed(1)}}px, ${{cy.toFixed(1)}}px, 0)`;
                trail.push([cx, cy]);
                while (trail.length > 20) trail.shift();

                if (ctx) {{
                    ctx.save();
                    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
                    ctx.clearRect(0, 0, vw, vh);
                    if (trail.length >= 2) {{
                        for (let i = 1; i < trail.length; i++) {{
                            const frac = i / trail.length;
                            ctx.beginPath();
                            ctx.moveTo(trail[i - 1][0] + 4, trail[i - 1][1] + 3);
                            ctx.lineTo(trail[i][0] + 4, trail[i][1] + 3);
                            ctx.lineWidth = 1.2 + frac * 4.0;
                            ctx.lineCap = "round";
                            ctx.strokeStyle = frac > 0.55
                                ? `rgba(56, 189, 248, ${{(frac * 0.72).toFixed(3)}})`
                                : `rgba(129, 140, 248, ${{(frac * 0.54).toFixed(3)}})`;
                            ctx.stroke();
                        }}
                    }}
                    ctx.restore();
                }}

                if (rawT < 1) {{
                    window.__cuaAnimId = requestAnimationFrame(step);
                }} else {{
                    ptr.style.opacity = "0";
                    if (tag) tag.style.opacity = "0";
                    const fade0 = performance.now();
                    const dissolve = (tNow) => {{
                        const k = 1 - Math.min(1, (tNow - fade0) / 160);
                        if (ctx) {{
                            ctx.save();
                            ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
                            ctx.clearRect(0, 0, vw, vh);
                            if (k > 0.04 && trail.length >= 2) {{
                                for (let i = 1; i < trail.length; i++) {{
                                    const frac = (i / trail.length) * k;
                                    ctx.beginPath();
                                    ctx.moveTo(trail[i - 1][0] + 4, trail[i - 1][1] + 3);
                                    ctx.lineTo(trail[i][0] + 4, trail[i][1] + 3);
                                    ctx.lineWidth = 1 + frac * 3.4;
                                    ctx.lineCap = "round";
                                    ctx.strokeStyle = `rgba(56, 189, 248, ${{(frac * 0.58).toFixed(3)}})`;
                                    ctx.stroke();
                                }}
                                window.__cuaAnimId = requestAnimationFrame(dissolve);
                            }}
                            ctx.restore();
                        }}
                    }};
                    window.__cuaAnimId = requestAnimationFrame(dissolve);
                    resolve(true);
                }}
            }};
            window.__cuaAnimId = requestAnimationFrame(step);
        }})"##
    );
    let _ = tokio::time::timeout(
        std::time::Duration::from_millis(duration_ms + 220),
        eval_js(&wv, &js),
    )
    .await;
    cross_u
}

/// Animate gliding the comet cursor across into the top browser Omnibox, clicking to focus it
/// with an aurora sheath, streaming the target URL/query at a calm human typing cadence,
/// flashing an Enter pulse, and then navigating the active tab.
/// Halts with zero leakage if `abort_signal` fires at any stage!
pub async fn animate_omnibox_and_navigate(
    app: &AppHandle,
    tabs: &Arc<BrowserTabManager>,
    raw_input: &str,
    tempo: ActionTempo,
    is_new_tab: bool,
    pre_crossed_u: Option<f64>,
    abort_signal: Option<&AtomicBool>,
) -> Result<Option<BrowserStateSnapshot>, String> {
    let original_tab = tabs.snapshot().active_tab_id;
    let is_aborted = || {
        abort_signal.is_some_and(|f| f.load(Ordering::SeqCst))
            || tabs.snapshot().active_tab_id != original_tab
    };
    if is_aborted() {
        let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
        return Ok(None);
    }

    let trimmed = raw_input.trim();
    if trimmed.is_empty() {
        let snap = tabs.go_home_active(app)?;
        return Ok(Some(snap));
    }

    if tempo != ActionTempo::Turbo {
        // 1. Cross-WebView Comet Glide into Top Omnibox!
        let (cross_u, from_bottom) = match pre_crossed_u {
            Some(u) => (u, false),
            None => {
                let u =
                    animate_webpage_cursor_exit_top(app, tabs, 0.38, "移向顶部地址栏...", tempo)
                        .await;
                (u, true)
            }
        };
        if is_aborted() {
            let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
            return Ok(None);
        }

        let chrome_glide_ms = match tempo {
            ActionTempo::Showcase => 300u64,
            ActionTempo::Brisk => 170u64,
            ActionTempo::Turbo => 0u64,
        };
        let _ = app.emit(
            "cua://omnibox-anim",
            &OmniboxAnimEvent::GlideTo {
                target: "omnibox",
                from_u: cross_u,
                from_bottom,
                duration_ms: chrome_glide_ms,
                badge: if is_new_tab {
                    "聚焦新标签地址栏".to_string()
                } else {
                    "点击顶部地址栏".to_string()
                },
            },
        );
        if !sleep_abortable(chrome_glide_ms + 115, abort_signal).await {
            let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
            return Ok(None);
        }

        // 2. Calm, unhurried character-by-character URL / search query typing
        let chars: Vec<char> = trimmed.chars().collect();
        let (max_steps, step_ms) = match tempo {
            ActionTempo::Showcase => (26usize, 56u64),
            ActionTempo::Brisk => (22usize, 28u64),
            ActionTempo::Turbo => (1usize, 0u64),
        };
        let chunk_size = chars.len().div_ceil(max_steps).max(1);

        let mut built = String::with_capacity(trimmed.len());
        for chunk in chars.chunks(chunk_size) {
            if is_aborted() {
                let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
                return Ok(None);
            }
            built.extend(chunk.iter());
            let _ = app.emit(
                "cua://omnibox-anim",
                &OmniboxAnimEvent::Typing {
                    text: built.clone(),
                    is_new_tab,
                },
            );
            if step_ms > 0 && !sleep_abortable(step_ms, abort_signal).await {
                let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
                return Ok(None);
            }
        }

        if is_aborted() {
            let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
            return Ok(None);
        }

        // 3. Deliberate Enter keycap pulse before firing navigation
        let resolved = tabs.resolve_input(trimmed);
        let _ = app.emit(
            "cua://omnibox-anim",
            &OmniboxAnimEvent::Submit {
                final_url: resolved,
            },
        );
        let enter_hold_ms = match tempo {
            ActionTempo::Showcase => 300,
            ActionTempo::Brisk => 170,
            ActionTempo::Turbo => 0,
        };
        if enter_hold_ms > 0 && !sleep_abortable(enter_hold_ms, abort_signal).await {
            let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
            return Ok(None);
        }
    }

    if is_aborted() {
        return Ok(None);
    }
    let snap = tabs.navigate_active(app, trimmed)?;
    let _ = take_and_update_cursor_uv(0.38, 0.08);
    if tempo != ActionTempo::Turbo {
        tokio::time::sleep(std::time::Duration::from_millis(95)).await;
        let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
    }
    Ok(Some(snap))
}

pub async fn execute_browser_action(
    app: &AppHandle,
    tabs: &Arc<BrowserTabManager>,
    target: Option<&ObservationTarget>,
    action: &CanonicalAction,
    tempo: ActionTempo,
    abort_signal: Option<Arc<AtomicBool>>,
) -> Result<HostActionOutcome, String> {
    let is_aborted = || {
        abort_signal
            .as_ref()
            .is_some_and(|f| f.load(Ordering::SeqCst))
    };
    if is_aborted() {
        return Ok(HostActionOutcome::InterruptedByPause);
    }

    let Some(ObservationTarget::Browser { tab, .. }) = target else {
        return Err("缺少网页观察".into());
    };
    let wv = tabs.active_webview(app)?;
    let verify = || async { Ok::<_, String>(!is_aborted()) };
    if is_aborted() {
        return Ok(HostActionOutcome::InterruptedByPause);
    }
    if !matches!(
        action,
        CanonicalAction::OpenTab { .. }
            | CanonicalAction::SwitchTab { .. }
            | CanonicalAction::CloseTab { .. }
            | CanonicalAction::Navigate { .. }
    ) && tabs.snapshot().active_tab_id != *tab
    {
        return Ok(HostActionOutcome::Executed(
            "active_tab_changed_refreshing_observation".to_string(),
        ));
    }
    if !matches!(
        action,
        CanonicalAction::Screenshot
            | CanonicalAction::A11yReadPage
            | CanonicalAction::ExtractPageContent { .. }
            | CanonicalAction::InspectRegion { .. }
            | CanonicalAction::Wait { .. }
    ) {
        dismiss_browser_spotlight_gracefully(app, tabs).await;
    }
    let badge = action.human_badge();

    match action {
        CanonicalAction::OpenTab { url } => {
            let snap = if tempo != ActionTempo::Turbo && !url.trim().is_empty() {
                // 1) Glide cursor UP out of active webpage into Tab Strip `+` button and click it!
                let cross_u = animate_webpage_cursor_exit_top(
                    app,
                    tabs,
                    0.30,
                    "移向顶部新建标签 +...",
                    tempo,
                )
                .await;
                if is_aborted() {
                    let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                let plus_glide_ms = match tempo {
                    ActionTempo::Showcase => 270u64,
                    ActionTempo::Brisk => 155u64,
                    ActionTempo::Turbo => 0u64,
                };
                let _ = app.emit(
                    "cua://omnibox-anim",
                    &OmniboxAnimEvent::GlideTo {
                        target: "new_tab",
                        from_u: cross_u,
                        from_bottom: true,
                        duration_ms: plus_glide_ms,
                        badge: "点击新建标签 +".to_string(),
                    },
                );
                if !sleep_abortable(plus_glide_ms + 75, abort_signal.as_deref()).await {
                    let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
                    return Ok(HostActionOutcome::InterruptedByPause);
                }

                // 2) Pop open blank new tab pill right as the `+` click ripple lands!
                if !verify().await? {
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                let blank_snap = tabs
                    .open_tab_async(app, Some("about:blank".to_string()), true)
                    .await?;
                if !sleep_abortable(110, abort_signal.as_deref()).await {
                    let _ = app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
                    return Ok(HostActionOutcome::InterruptedByPause);
                }

                // 3) Glide inside `browser-chrome` from `+` button into Omnibox & type URL!
                match animate_omnibox_and_navigate(
                    app,
                    tabs,
                    url,
                    tempo,
                    true,
                    Some(cross_u),
                    abort_signal.as_deref(),
                )
                .await?
                {
                    Some(nav_snap) => nav_snap,
                    None => return Ok(HostActionOutcome::InterruptedByPause),
                }
                .tabs
                .into_iter()
                .find(|t| t.id == blank_snap.active_tab_id)
                .map(|_| tabs.snapshot())
                .unwrap_or(blank_snap)
            } else {
                tabs.open_tab_async(app, Some(url.clone()), true).await?
            };
            tokio::time::sleep(std::time::Duration::from_millis(450)).await;
            if let Ok(wv) = tabs.active_webview(app) {
                let _ = wait_for_dom_settle(&wv, 1500).await;
            }
            Ok(HostActionOutcome::Executed(format!(
                "opened_tab(#{},url={url})",
                snap.active_tab_id
            )))
        }
        CanonicalAction::SwitchTab { tab_id } => {
            tabs.switch_tab(app, *tab_id)?;
            tokio::time::sleep(std::time::Duration::from_millis(220)).await;
            Ok(HostActionOutcome::Executed(format!(
                "switched_to_tab(#{tab_id})"
            )))
        }
        CanonicalAction::CloseTab { tab_id } => {
            let snap = tabs.close_tab_async(app, *tab_id).await?;
            tokio::time::sleep(std::time::Duration::from_millis(180)).await;
            Ok(HostActionOutcome::Executed(format!(
                "closed_tab_now_active(#{})",
                snap.active_tab_id
            )))
        }
        CanonicalAction::Navigate { url } => {
            let Some(_) = animate_omnibox_and_navigate(
                app,
                tabs,
                url,
                tempo,
                false,
                None,
                abort_signal.as_deref(),
            )
            .await?
            else {
                return Ok(HostActionOutcome::InterruptedByPause);
            };
            tokio::time::sleep(std::time::Duration::from_millis(420)).await;
            if let Ok(wv) = tabs.active_webview(app) {
                let _ = wait_for_dom_settle(&wv, 1500).await;
            }
            Ok(HostActionOutcome::Executed(format!("navigated_to:{url}")))
        }
        _ => {
            let wv = wv.clone();
            match action {
                CanonicalAction::Screenshot | CanonicalAction::A11yReadPage => Ok(
                    HostActionOutcome::Executed("refreshed_browser_state".to_string()),
                ),
                CanonicalAction::Wait { ms } => {
                    let capped = (*ms).min(5000);
                    let mut waited = 0u64;
                    while waited < capped {
                        if is_aborted() {
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        let slice = (capped - waited).min(50);
                        tokio::time::sleep(std::time::Duration::from_millis(slice)).await;
                        waited += slice;
                    }
                    Ok(HostActionOutcome::Executed(format!("waited_{ms}ms")))
                }
                CanonicalAction::GoBack => {
                    let _ = tabs.go_back_active(app);
                    let _ = wait_for_dom_settle(&wv, 1200).await;
                    Ok(HostActionOutcome::Executed("history_back".to_string()))
                }
                CanonicalAction::GoForward => {
                    let _ = tabs.go_forward_active(app);
                    let _ = wait_for_dom_settle(&wv, 1200).await;
                    Ok(HostActionOutcome::Executed("history_forward".to_string()))
                }
                CanonicalAction::Click {
                    point,
                    button,
                    double,
                    modifiers,
                } => {
                    if *button == MouseButton::Back {
                        let _ = tabs.go_back_active(app);
                        let _ = wait_for_dom_settle(&wv, 1000).await;
                        return Ok(HostActionOutcome::Executed("mouse_back".to_string()));
                    }
                    if *button == MouseButton::Forward {
                        let _ = tabs.go_forward_active(app);
                        let _ = wait_for_dom_settle(&wv, 1000).await;
                        return Ok(HostActionOutcome::Executed("mouse_forward".to_string()));
                    }
                    let tabs_before = tabs.snapshot().tabs.len();
                    let (css_x, css_y, vw, vh) = resolve_css_coords(&wv, *point).await?;
                    animate_comet_cursor(
                        &wv,
                        css_x / vw,
                        css_y / vh,
                        css_x,
                        css_y,
                        &badge,
                        true,
                        tempo,
                        abort_signal.as_deref(),
                    )
                    .await;
                    let mod_mask = cdp_modifier_bitmask(modifiers);
                    if !verify().await? {
                        return Ok(HostActionOutcome::InterruptedByPause);
                    }
                    dispatch_cdp_click(
                        &wv,
                        css_x,
                        css_y,
                        *button,
                        *double,
                        mod_mask,
                        abort_signal.as_deref(),
                    )
                    .await?;
                    tokio::time::sleep(std::time::Duration::from_millis(
                        tempo.post_click_ripple_ms(),
                    ))
                    .await;
                    // If clicking a link triggered `NewWindowRequested` and spawned a new tab, wait on the newly active tab!
                    let settle_wv = if tabs.snapshot().tabs.len() > tabs_before {
                        tokio::time::sleep(std::time::Duration::from_millis(380)).await;
                        tabs.active_webview(app).unwrap_or(wv)
                    } else {
                        wv
                    };
                    let _ = wait_for_dom_settle(&settle_wv, 1200).await;
                    Ok(HostActionOutcome::Executed(format!(
                        "cdp_click({css_x:.0},{css_y:.0},mod={mod_mask})"
                    )))
                }
                CanonicalAction::Move { point } => {
                    let (css_x, css_y, vw, vh) = resolve_css_coords(&wv, *point).await?;
                    animate_comet_cursor(
                        &wv,
                        css_x / vw,
                        css_y / vh,
                        css_x,
                        css_y,
                        &badge,
                        false,
                        tempo,
                        abort_signal.as_deref(),
                    )
                    .await;
                    if !verify().await? {
                        return Ok(HostActionOutcome::InterruptedByPause);
                    }
                    let _ = call_cdp(
                        &wv,
                        "Input.dispatchMouseEvent",
                        json!({
                            "type": "mouseMoved",
                            "x": css_x,
                            "y": css_y,
                        }),
                    )
                    .await?;
                    tokio::time::sleep(std::time::Duration::from_millis(140)).await;
                    Ok(HostActionOutcome::Executed(format!(
                        "cdp_hover({css_x:.0},{css_y:.0})"
                    )))
                }
                CanonicalAction::Drag { from, to } => {
                    let (x1, y1, vw, vh) = resolve_css_coords(&wv, *from).await?;
                    let (x2, y2, _, _) = resolve_css_coords(&wv, *to).await?;
                    animate_comet_cursor(
                        &wv,
                        x1 / vw,
                        y1 / vh,
                        x1,
                        y1,
                        "按住拖拽起点...",
                        true,
                        tempo,
                        abort_signal.as_deref(),
                    )
                    .await;
                    if !verify().await? {
                        return Ok(HostActionOutcome::InterruptedByPause);
                    }
                    let _ = call_cdp(
                        &wv,
                        "Input.dispatchMouseEvent",
                        json!({"type": "mousePressed", "x": x1, "y": y1, "button": "left", "buttons": 1, "clickCount": 1}),
                    )
                    .await?;

                    let steps = match tempo {
                        ActionTempo::Showcase => 24,
                        ActionTempo::Brisk => 14,
                        ActionTempo::Turbo => 6,
                    };
                    for i in 1..=steps {
                        if is_aborted() {
                            let _ = call_cdp(
                                &wv,
                                "Input.dispatchMouseEvent",
                                json!({"type": "mouseReleased", "x": x1, "y": y1, "button": "left", "buttons": 0, "clickCount": 1}),
                            )
                            .await;
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        let t = (i as f64) / (steps as f64);
                        let s = t * t * (3.0 - 2.0 * t);
                        let cx = x1 + (x2 - x1) * s;
                        let cy = y1 + (y2 - y1) * s;
                        let _ = move_virtual_cursor_step(&wv, cx, cy, &badge).await;
                        let _ = call_cdp(
                            &wv,
                            "Input.dispatchMouseEvent",
                            json!({"type": "mouseMoved", "x": cx, "y": cy, "button": "left", "buttons": 1}),
                        )
                        .await?;
                        tokio::time::sleep(std::time::Duration::from_millis(18)).await;
                    }
                    let _ = take_and_update_cursor_uv(x2 / vw, y2 / vh);
                    let _ = call_cdp(
                        &wv,
                        "Input.dispatchMouseEvent",
                        json!({"type": "mouseReleased", "x": x2, "y": y2, "button": "left", "buttons": 0, "clickCount": 1}),
                    )
                    .await?;
                    let _ = wait_for_dom_settle(&wv, 900).await;
                    Ok(HostActionOutcome::Executed(format!(
                        "cdp_smooth_drag(({x1:.0},{y1:.0})->({x2:.0},{y2:.0}))"
                    )))
                }
                CanonicalAction::Scroll {
                    point,
                    delta_x,
                    delta_y,
                } => {
                    let (css_x, css_y, vw, vh) = resolve_css_coords(&wv, *point).await?;
                    animate_comet_cursor(
                        &wv,
                        css_x / vw,
                        css_y / vh,
                        css_x,
                        css_y,
                        &badge,
                        false,
                        tempo,
                        abort_signal.as_deref(),
                    )
                    .await;
                    if is_aborted() {
                        return Ok(HostActionOutcome::InterruptedByPause);
                    }
                    let ticks = match tempo {
                        ActionTempo::Showcase => 6,
                        ActionTempo::Brisk => 4,
                        ActionTempo::Turbo => 2,
                    };
                    let step_x = *delta_x / ticks;
                    let step_y = *delta_y / ticks;
                    for i in 0..ticks {
                        if is_aborted() {
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        let dx = if i + 1 == ticks {
                            *delta_x - step_x * (ticks - 1)
                        } else {
                            step_x
                        };
                        let dy = if i + 1 == ticks {
                            *delta_y - step_y * (ticks - 1)
                        } else {
                            step_y
                        };
                        let _ = call_cdp(
                            &wv,
                            "Input.dispatchMouseEvent",
                            json!({
                                "type": "mouseWheel",
                                "x": css_x,
                                "y": css_y,
                                "deltaX": dx,
                                "deltaY": dy,
                            }),
                        )
                        .await?;
                        tokio::time::sleep(std::time::Duration::from_millis(52)).await;
                    }
                    let _ = wait_for_dom_settle(&wv, 600).await;
                    Ok(HostActionOutcome::Executed(format!(
                        "cdp_smooth_scroll(dy={delta_y})"
                    )))
                }
                CanonicalAction::TypeText {
                    text,
                    point,
                    clear_first,
                    press_enter,
                } => {
                    if let Some(pt) = point {
                        let (css_x, css_y, vw, vh) = resolve_css_coords(&wv, *pt).await?;
                        animate_comet_cursor(
                            &wv,
                            css_x / vw,
                            css_y / vh,
                            css_x,
                            css_y,
                            &badge,
                            true,
                            tempo,
                            abort_signal.as_deref(),
                        )
                        .await;
                        if !verify().await? {
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        dispatch_cdp_click(
                            &wv,
                            css_x,
                            css_y,
                            MouseButton::Left,
                            false,
                            0,
                            abort_signal.as_deref(),
                        )
                        .await?;
                        tokio::time::sleep(std::time::Duration::from_millis(90)).await;
                    }
                    if *clear_first {
                        if !verify().await? {
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        clear_active_editable(&wv).await;
                    }
                    if !verify().await?
                        || !insert_text_with_cadence(
                            &wv,
                            text,
                            tempo,
                            abort_signal.as_deref(),
                            None,
                        )
                        .await?
                    {
                        return Ok(HostActionOutcome::InterruptedByPause);
                    }
                    if *press_enter {
                        if is_aborted() {
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(
                            tempo.post_click_ripple_ms(),
                        ))
                        .await;
                        if is_aborted() {
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        dispatch_cdp_key_chord(&wv, &["ENTER".to_string()]).await?;
                        let _ = wait_for_dom_settle(&wv, 1200).await;
                    } else {
                        tokio::time::sleep(std::time::Duration::from_millis(120)).await;
                    }
                    Ok(HostActionOutcome::Executed(format!(
                        "cdp_insert_text(len={})",
                        text.chars().count()
                    )))
                }
                CanonicalAction::PressKeys { keys } => {
                    dispatch_cdp_key_chord(&wv, keys).await?;
                    let _ = wait_for_dom_settle(&wv, 900).await;
                    Ok(HostActionOutcome::Executed(format!("cdp_keys({:?})", keys)))
                }
                CanonicalAction::A11yClick { target_ref } => {
                    let tabs_before = tabs.snapshot().tabs.len();
                    let Some(eff) = click_ref_with_comet_cursor(
                        &wv,
                        target_ref,
                        &badge,
                        tempo,
                        abort_signal.as_deref(),
                    )
                    .await?
                    else {
                        return Ok(HostActionOutcome::InterruptedByPause);
                    };
                    let settle_wv = if tabs.snapshot().tabs.len() > tabs_before {
                        tokio::time::sleep(std::time::Duration::from_millis(380)).await;
                        tabs.active_webview(app).unwrap_or(wv)
                    } else {
                        wv
                    };
                    let _ = wait_for_dom_settle(&settle_wv, 1200).await;
                    Ok(HostActionOutcome::Executed(eff))
                }
                CanonicalAction::A11yType {
                    target_ref,
                    text,
                    press_enter,
                } => {
                    let Some(eff) = fill_single_ref(
                        &wv,
                        target_ref,
                        text,
                        &badge,
                        tempo,
                        abort_signal.as_deref(),
                    )
                    .await?
                    else {
                        return Ok(HostActionOutcome::InterruptedByPause);
                    };
                    if *press_enter {
                        if is_aborted() {
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        tokio::time::sleep(std::time::Duration::from_millis(
                            tempo.post_click_ripple_ms(),
                        ))
                        .await;
                        if is_aborted() {
                            return Ok(HostActionOutcome::InterruptedByPause);
                        }
                        dispatch_cdp_key_chord(&wv, &["ENTER".to_string()]).await?;
                        let _ = wait_for_dom_settle(&wv, 1200).await;
                    }
                    Ok(HostActionOutcome::Executed(eff))
                }
                CanonicalAction::FillForm { fields, submit_ref } => {
                    let Some(eff) = execute_batch_fill_form(
                        &wv,
                        fields,
                        submit_ref.as_deref(),
                        tempo,
                        abort_signal.as_deref(),
                    )
                    .await?
                    else {
                        return Ok(HostActionOutcome::InterruptedByPause);
                    };
                    let _ = wait_for_dom_settle(&wv, 1200).await;
                    Ok(HostActionOutcome::Executed(eff))
                }
                CanonicalAction::ExtractPageContent { selector } => {
                    if let Some(rest) = selector.as_deref().and_then(|s| s.strip_prefix("@tab:")) {
                        let (id_part, css_opt) = match rest.split_once('|') {
                            Some((a, b)) => (a.trim(), Some(b.trim()).filter(|s| !s.is_empty())),
                            None => (rest.trim(), None),
                        };
                        let tid: u32 = id_part.parse().unwrap_or(0);
                        let res = tabs
                            .read_tab_markdown_silently(app, tid, css_opt, 8_000)
                            .await?;
                        let content = format!(
                            "[Silent Background Tab #{} · {} ({})]:\n{}",
                            res["tab_id"].as_u64().unwrap_or(0),
                            res["title"].as_str().unwrap_or(""),
                            res["url"].as_str().unwrap_or(""),
                            res["content_markdown"].as_str().unwrap_or("")
                        );
                        return Ok(HostActionOutcome::ExtractedContent {
                            note: format!(
                                "silently_extracted_tab(#{},chars={})",
                                res["tab_id"].as_u64().unwrap_or(0),
                                content.chars().count()
                            ),
                            content,
                        });
                    }
                    let content = extract_structured_page_content(&wv, selector.as_deref()).await?;
                    Ok(HostActionOutcome::ExtractedContent {
                        note: format!("extracted_chars({})", content.chars().count()),
                        content,
                    })
                }
                CanonicalAction::InspectRegion {
                    top_left,
                    bottom_right,
                } => crop_browser_region(&wv, *top_left, *bottom_right).await,
                _ => Ok(HostActionOutcome::Executed("browser_noop".to_string())),
            }
        }
    }
}

async fn resolve_css_coords(
    wv: &Webview,
    pt: ViewportPoint,
) -> Result<(f64, f64, f64, f64), String> {
    let vp = eval_js(
        wv,
        "({ w: Math.max(window.innerWidth || 1, 1), h: Math.max(window.innerHeight || 1, 1) })",
    )
    .await?;
    let w = vp["w"].as_f64().unwrap_or(960.0).max(1.0);
    let h = vp["h"].as_f64().unwrap_or(720.0).max(1.0);
    Ok(((pt.u * w).round(), (pt.v * h).round(), w, h))
}

/// Stream text into the focused element with natural visual typing cadence so the user
/// sees characters flow smoothly into inputs rather than appearing in a 0ms flash.
/// Returns `Ok(false)` immediately if `abort_signal` fires mid-stream.
async fn insert_text_with_cadence(
    wv: &Webview,
    text: &str,
    tempo: ActionTempo,
    abort_signal: Option<&AtomicBool>,
    target_ref: Option<&str>,
) -> Result<bool, String> {
    let is_aborted = || abort_signal.is_some_and(|f| f.load(Ordering::SeqCst));
    if is_aborted() {
        return Ok(false);
    }
    let step_ms = tempo.typing_step_ms();
    let chars: Vec<char> = text.chars().collect();
    let _ = target_ref;
    // Cap total typing duration to ~24 steps (~1.2s in Showcase) while typing short queries char-by-char
    let max_steps = 24usize;
    let chunk_size = if step_ms == 0 {
        chars.len().max(1)
    } else {
        chars.len().div_ceil(max_steps).max(1)
    };
    for chunk in chars.chunks(chunk_size) {
        if is_aborted() {
            return Ok(false);
        }
        let piece: String = chunk.iter().collect();
        let _ = call_cdp(wv, "Input.insertText", json!({ "text": piece })).await?;
        tokio::time::sleep(std::time::Duration::from_millis(step_ms)).await;
    }
    Ok(true)
}

/// Animate a genuine curved quadratic-Bezier comet wake (`<canvas>`) + glowing SVG pointer
/// + destination bullseye halo inside `browser-pane`. Never flickers or steals OS physical mouse!
#[allow(clippy::too_many_arguments)]
async fn animate_comet_cursor(
    wv: &Webview,
    target_u: f64,
    target_v: f64,
    to_x: f64,
    to_y: f64,
    label: &str,
    pulse: bool,
    tempo: ActionTempo,
    abort: Option<&AtomicBool>,
) {
    if abort.is_some_and(|a| a.load(Ordering::SeqCst)) {
        return;
    }
    let (from_u, from_v) = take_and_update_cursor_uv(target_u, target_v);
    let duration_ms = tempo.browser_glide_ms();
    if duration_ms <= 50 {
        return;
    }
    let label_json = serde_json::to_string(label).unwrap_or_else(|_| "\"\"".to_string());
    let js = format!(
        r##"new Promise((resolve) => {{
            const vw = Math.max(window.innerWidth || 1, 1);
            const vh = Math.max(window.innerHeight || 1, 1);
            const dpr = Math.min(window.devicePixelRatio || 1, 2);

            let root = document.getElementById("__cua_virtual_hud__");
            if (!root) {{
                root = document.createElement("div");
                root.id = "__cua_virtual_hud__";
                root.style.cssText = "position:fixed;inset:0;pointer-events:none;z-index:2147483647;overflow:hidden;";
                root.innerHTML = `
                    <style>
                        @keyframes __cuaDualRipple {{
                            0% {{ transform: translate(-50%, -50%) scale(0.32); opacity: 0.95; }}
                            100% {{ transform: translate(-50%, -50%) scale(2.55); opacity: 0; }}
                        }}
                    </style>
                    <canvas id="__cua_trail_canvas__" style="position:absolute;inset:0;width:100%;height:100%;"></canvas>
                    <div id="__cua_cursor_ptr__" style="position:absolute;left:0;top:0;will-change:transform;">
                        <svg width="26" height="26" viewBox="0 0 26 26" style="filter:drop-shadow(0 2px 10px rgba(56,189,248,0.85));">
                            <defs>
                                <linearGradient id="__cua_ptr_grad" x1="0" y1="0" x2="1" y2="1">
                                    <stop offset="0%" stop-color="#e0f2fe"/>
                                    <stop offset="48%" stop-color="#38bdf8"/>
                                    <stop offset="100%" stop-color="#818cf8"/>
                                </linearGradient>
                            </defs>
                            <path d="M3.5 2.5L21 10.8L12.6 13.4L9.8 21.8L3.5 2.5Z" fill="url(#__cua_ptr_grad)" stroke="#060709" stroke-width="1.65" stroke-linejoin="round"/>
                        </svg>
                        <div id="__cua_cursor_tag__" style="position:absolute;left:20px;top:17px;background:rgba(10,12,18,0.90);color:#e0f2fe;border:1px solid rgba(129,140,248,0.52);border-radius:999px;padding:3px 10px;font:600 11px/1.35 'Inter','Segoe UI',system-ui,sans-serif;white-space:nowrap;box-shadow:0 6px 18px rgba(0,0,0,0.48),0 0 14px rgba(56,189,248,0.22);transition:opacity 320ms ease;"></div>
                    </div>
                `;
                (document.documentElement || document.body)?.appendChild(root);
            }}

            const canvas = document.getElementById("__cua_trail_canvas__");
            const ptr = document.getElementById("__cua_cursor_ptr__");
            const tag = document.getElementById("__cua_cursor_tag__");
            if (!canvas || !ptr) {{ resolve(true); return; }}

            if (canvas.width !== Math.round(vw * dpr) || canvas.height !== Math.round(vh * dpr)) {{
                canvas.width = Math.round(vw * dpr);
                canvas.height = Math.round(vh * dpr);
            }}
            const ctx = canvas.getContext("2d");
            if (window.__cuaFadeTimer) clearTimeout(window.__cuaFadeTimer);
            if (window.__cuaAnimId) cancelAnimationFrame(window.__cuaAnimId);

            ptr.style.opacity = "1";
            if (tag) {{
                tag.textContent = {label_json};
                tag.style.opacity = "1";
                // Clamp tag horizontally so it doesn't clip off right edge
                tag.style.left = ({to_x:.1} > vw - 185) ? "-155px" : "20px";
            }}

            const startX = Number.isFinite(window.__cuaLastX) ? window.__cuaLastX : ({from_u:.4} * vw);
            const startY = Number.isFinite(window.__cuaLastY) ? window.__cuaLastY : ({from_v:.4} * vh);
            const endX = {to_x:.1};
            const endY = {to_y:.1};
            const dx = endX - startX;
            const dy = endY - startY;
            const dist = Math.hypot(dx, dy);

            // Perpendicular control point for graceful curved Bezier flight path
            const nx = dist > 8 ? -dy / dist : 0;
            const ny = dist > 8 ? dx / dist : 0;
            const arc = Math.min(68, Math.max(14, dist * 0.16));
            const ctrlX = startX + dx * 0.48 + nx * arc;
            const ctrlY = startY + dy * 0.48 + ny * arc;

            const dur = dist < 12 ? 90 : {duration_ms};
            const t0 = performance.now();
            const trail = [];

            const bezier = (s) => {{
                const inv = 1 - s;
                return [
                    inv * inv * startX + 2 * inv * s * ctrlX + s * s * endX,
                    inv * inv * startY + 2 * inv * s * ctrlY + s * s * endY,
                ];
            }};

            const step = (now) => {{
                const rawT = Math.min(1, (now - t0) / dur);
                // Minimum-jerk quintic easing: gentle launch, swift middle, calm precision landing
                const s = rawT * rawT * rawT * (10 + rawT * (-15 + 6 * rawT));
                const [cx, cy] = bezier(s);
                window.__cuaLastX = cx;
                window.__cuaLastY = cy;
                ptr.style.transform = `translate3d(${{cx.toFixed(1)}}px, ${{cy.toFixed(1)}}px, 0)`;

                trail.push([cx, cy, now]);
                while (trail.length > 22 || (trail.length > 2 && now - trail[0][2] > 260)) {{
                    trail.shift();
                }}

                if (ctx) {{
                    ctx.save();
                    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
                    ctx.clearRect(0, 0, vw, vh);

                    // Predictive target breathing halo ring so human eyes lock onto destination early
                    if (rawT < 0.98 && dist >= 24) {{
                        const haloAlpha = Math.sin(rawT * Math.PI) * 0.62;
                        const haloR = 11 + (1 - rawT) * 9;
                        ctx.beginPath();
                        ctx.arc(endX, endY, haloR, 0, Math.PI * 2);
                        ctx.strokeStyle = `rgba(56, 189, 248, ${{haloAlpha.toFixed(3)}})`;
                        ctx.lineWidth = 1.6;
                        ctx.stroke();
                    }}

                    // Tapered glowing aurora comet ribbon behind cursor tip
                    if (trail.length >= 2) {{
                        for (let i = 1; i < trail.length; i++) {{
                            const frac = i / trail.length;
                            ctx.beginPath();
                            ctx.moveTo(trail[i - 1][0] + 4, trail[i - 1][1] + 3);
                            ctx.lineTo(trail[i][0] + 4, trail[i][1] + 3);
                            ctx.lineWidth = 1.2 + frac * 4.2;
                            ctx.lineCap = "round";
                            ctx.strokeStyle = frac > 0.55
                                ? `rgba(56, 189, 248, ${{(frac * 0.72).toFixed(3)}})`
                                : `rgba(129, 140, 248, ${{(frac * 0.55).toFixed(3)}})`;
                            ctx.stroke();
                        }}
                    }}
                    ctx.restore();
                }}

                if (rawT < 1) {{
                    window.__cuaAnimId = requestAnimationFrame(step);
                }} else {{
                    // Dissolve comet tail smoothly over 180ms after landing
                    const fadeStart = performance.now();
                    const dissolve = (tNow) => {{
                        const k = 1 - Math.min(1, (tNow - fadeStart) / 180);
                        if (ctx) {{
                            ctx.save();
                            ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
                            ctx.clearRect(0, 0, vw, vh);
                            if (k > 0.04 && trail.length >= 2) {{
                                for (let i = 1; i < trail.length; i++) {{
                                    const frac = (i / trail.length) * k;
                                    ctx.beginPath();
                                    ctx.moveTo(trail[i - 1][0] + 4, trail[i - 1][1] + 3);
                                    ctx.lineTo(trail[i][0] + 4, trail[i][1] + 3);
                                    ctx.lineWidth = 1 + frac * 3.6;
                                    ctx.lineCap = "round";
                                    ctx.strokeStyle = `rgba(56, 189, 248, ${{(frac * 0.6).toFixed(3)}})`;
                                    ctx.stroke();
                                }}
                                window.__cuaAnimId = requestAnimationFrame(dissolve);
                            }}
                            ctx.restore();
                        }}
                    }};
                    window.__cuaAnimId = requestAnimationFrame(dissolve);

                    if ({pulse}) {{
                        for (const delay of [0, 95]) {{
                            setTimeout(() => {{
                                const ring = document.createElement("div");
                                ring.style.cssText = `position:absolute;left:${{endX.toFixed(1)}}px;top:${{endY.toFixed(1)}}px;width:30px;height:30px;border-radius:50%;border:2px solid ${{delay === 0 ? '#38bdf8' : '#a78bfa'}};background:rgba(99,102,241,0.14);animation:__cuaDualRipple 540ms cubic-bezier(0.22,1,0.36,1) forwards;`;
                                root.appendChild(ring);
                                setTimeout(() => ring.remove(), 580);
                            }}, delay);
                        }}
                    }}

                    // Gently fade text tag after action settles so idle view & next screenshot stay clean
                    window.__cuaFadeTimer = setTimeout(() => {{
                        if (tag) tag.style.opacity = "0";
                    }}, 720);

                    resolve(true);
                }}
            }};

            window.__cuaAnimId = requestAnimationFrame(step);
        }})"##
    );
    let aborted = tokio::select! {
        biased;
        _ = async {
            loop {
                if abort.is_some_and(|a| a.load(Ordering::SeqCst)) {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        }, if abort.is_some() => true,
        _ = eval_js(wv, &js) => false,
    };
    if aborted {
        let _ = eval_js(
            wv,
            r#"(() => {
                if (window.__cuaAnimId) { cancelAnimationFrame(window.__cuaAnimId); window.__cuaAnimId = 0; }
                if (window.__cuaFadeTimer) { clearTimeout(window.__cuaFadeTimer); window.__cuaFadeTimer = 0; }
                const c = document.getElementById("__cua_trail_canvas__");
                c?.getContext?.("2d")?.clearRect(0, 0, c.width, c.height);
                const tag = document.getElementById("__cua_cursor_tag__");
                if (tag) tag.style.opacity = "0";
                return true;
            })()"#,
        )
        .await;
    }
}

async fn move_virtual_cursor_step(wv: &Webview, x: f64, y: f64, label: &str) {
    let label_json = serde_json::to_string(label).unwrap_or_else(|_| "\"\"".to_string());
    let js = format!(
        r#"(() => {{
            window.__cuaLastX = {x:.1};
            window.__cuaLastY = {y:.1};
            const ptr = document.getElementById("__cua_cursor_ptr__");
            const tag = document.getElementById("__cua_cursor_tag__");
            if (ptr) ptr.style.transform = `translate3d(${{{x:.1}}}px, ${{{y:.1}}}px, 0)`;
            if (tag) {{ tag.textContent = {label_json}; tag.style.opacity = "1"; }}
            return true;
        }})()"#
    );
    let _ = eval_js(wv, &js).await;
}

/// Wait until DOM mutations & layout animations settle for 140ms (capped at `max_wait_ms`).
async fn wait_for_dom_settle(wv: &Webview, max_wait_ms: u64) -> Result<(), String> {
    let js = format!(
        r##"new Promise((resolve) => {{
            const deadline = performance.now() + {max_wait_ms};
            let quietTimer = null;
            let obs = null;
            const finish = () => {{
                if (obs) obs.disconnect();
                if (quietTimer) clearTimeout(quietTimer);
                requestAnimationFrame(() => requestAnimationFrame(() => resolve(true)));
            }};
            const bump = () => {{
                if (performance.now() >= deadline) {{
                    finish();
                    return;
                }}
                if (quietTimer) clearTimeout(quietTimer);
                quietTimer = setTimeout(() => {{
                    if (document.readyState === "loading" && performance.now() < deadline) {{
                        bump();
                    }} else {{
                        finish();
                    }}
                }}, 140);
            }};
            if (document.documentElement) {{
                obs = new MutationObserver((records) => {{
                    for (const r of records) {{
                        if (r.target && (r.target.id === "__cua_virtual_hud__" || r.target.closest?.("#__cua_virtual_hud__"))) continue;
                        bump();
                        return;
                    }}
                }});
                obs.observe(document.documentElement, {{ childList: true, subtree: true, attributes: true }});
            }}
            setTimeout(finish, {max_wait_ms});
            bump();
        }})"##
    );
    let _ = eval_js(wv, &js).await;
    Ok(())
}

async fn click_ref_with_comet_cursor(
    wv: &Webview,
    target_ref: &str,
    badge: &str,
    tempo: ActionTempo,
    abort: Option<&AtomicBool>,
) -> Result<Option<String>, String> {
    let escaped = serde_json::to_string(target_ref).unwrap_or_else(|_| "\"\"".to_string());
    let prep_js = format!(
        r#"(() => {{
            const vw = Math.max(window.innerWidth || 1, 1);
            const vh = Math.max(window.innerHeight || 1, 1);
            const el = window.__cuaObserved?.get({escaped});
            if (el) {{
                let r = el.getBoundingClientRect();
                if (r.bottom < 4 || r.top > vh - 4) {{
                    el.scrollIntoView?.({{ block: "center", behavior: "instant" }});
                    r = el.getBoundingClientRect();
                }}
                return {{
                    ok: true,
                    viaDom: true,
                    x: Math.max(4, Math.min(vw - 4, r.left + r.width / 2)),
                    y: Math.max(4, Math.min(vh - 4, r.top + r.height / 2)),
                    vw,
                    vh,
                }};
            }}
            const fb = window.__cuaObserved?.fallback?.({escaped});
            if (fb && Number.isFinite(fb.u) && Number.isFinite(fb.v)) {{
                return {{
                    ok: true,
                    viaDom: false,
                    x: Math.round(fb.u * vw),
                    y: Math.round(fb.v * vh),
                    vw,
                    vh,
                }};
            }}
            return {{ ok: false }};
        }})()"#
    );
    let info = eval_js(wv, &prep_js).await?;
    if !info["ok"].as_bool().unwrap_or(false) {
        return Ok(Some(format!(
            "ref_not_found({target_ref}): requesting fresh page observation"
        )));
    }
    let cx = info["x"].as_f64().unwrap_or(120.0);
    let cy = info["y"].as_f64().unwrap_or(120.0);
    let vw = info["vw"].as_f64().unwrap_or(960.0).max(1.0);
    let vh = info["vh"].as_f64().unwrap_or(720.0).max(1.0);
    animate_comet_cursor(wv, cx / vw, cy / vh, cx, cy, badge, true, tempo, abort).await;

    if abort.is_some_and(|a| a.load(Ordering::SeqCst)) {
        return Ok(None);
    }
    let click_js = format!(
        r#"(() => {{
            const el = window.__cuaObserved?.get({escaped});
            if (!el) return false;
            el.focus?.();
            el.click();
            return true;
        }})()"#
    );
    if eval_js(wv, &click_js).await.unwrap_or(Value::Bool(false)) != true {
        // Smooth fallback to CDP coordinate click when SPA re-mounted the DOM node
        dispatch_cdp_click(wv, cx, cy, MouseButton::Left, false, 0, abort).await?;
    }
    tokio::time::sleep(std::time::Duration::from_millis(
        tempo.post_click_ripple_ms(),
    ))
    .await;
    Ok(Some(format!("a11y_click({target_ref})@{cx:.0},{cy:.0}")))
}

async fn fill_single_ref(
    wv: &Webview,
    target_ref: &str,
    text: &str,
    badge: &str,
    tempo: ActionTempo,
    abort_signal: Option<&AtomicBool>,
) -> Result<Option<String>, String> {
    let is_aborted = || abort_signal.is_some_and(|f| f.load(Ordering::SeqCst));
    if is_aborted() {
        return Ok(None);
    }
    let ref_json = serde_json::to_string(target_ref).unwrap_or_else(|_| "\"\"".to_string());
    let focus_js = format!(
        r#"(() => {{
            const vw = Math.max(window.innerWidth || 1, 1);
            const vh = Math.max(window.innerHeight || 1, 1);
            const el = window.__cuaObserved?.get({ref_json});
            if (el) {{
                let r = el.getBoundingClientRect();
                if (r.bottom < 4 || r.top > vh - 4) {{
                    el.scrollIntoView?.({{ block: "center", behavior: "instant" }});
                    r = el.getBoundingClientRect();
                }}
                return {{
                    ok: true,
                    viaDom: true,
                    x: Math.max(4, Math.min(vw - 4, r.left + r.width / 2)),
                    y: Math.max(4, Math.min(vh - 4, r.top + r.height / 2)),
                    vw,
                    vh,
                    isSelect: el instanceof HTMLSelectElement,
                    isContentEditable: Boolean(el.isContentEditable)
                }};
            }}
            const fb = window.__cuaObserved?.fallback?.({ref_json});
            if (fb && Number.isFinite(fb.u) && Number.isFinite(fb.v)) {{
                return {{
                    ok: true,
                    viaDom: false,
                    x: Math.round(fb.u * vw),
                    y: Math.round(fb.v * vh),
                    vw,
                    vh,
                    isSelect: false,
                    isContentEditable: false
                }};
            }}
            return {{ ok: false }};
        }})()"#
    );
    let info = eval_js(wv, &focus_js).await?;
    if !info["ok"].as_bool().unwrap_or(false) {
        return Ok(Some(format!(
            "input_ref_stale({target_ref}): requesting fresh page observation"
        )));
    }
    let cx = info["x"].as_f64().unwrap_or(100.0);
    let cy = info["y"].as_f64().unwrap_or(100.0);
    let vw = info["vw"].as_f64().unwrap_or(960.0).max(1.0);
    let vh = info["vh"].as_f64().unwrap_or(720.0).max(1.0);

    animate_comet_cursor(
        wv,
        cx / vw,
        cy / vh,
        cx,
        cy,
        badge,
        true,
        tempo,
        abort_signal,
    )
    .await;
    if is_aborted() {
        return Ok(None);
    }

    if info["isSelect"].as_bool().unwrap_or(false) {
        let txt_json = serde_json::to_string(text).unwrap_or_else(|_| "\"\"".to_string());
        let sel_js = format!(
            r#"(() => {{
                const el = window.__cuaObserved?.get({ref_json});
                if (!el) return false;
                el.value = {txt_json};
                el.dispatchEvent(new Event("change", {{ bubbles: true }}));
                return true;
            }})()"#
        );
        let _ = eval_js(wv, &sel_js).await;
    } else {
        // Focus & clear cleanly (falling back to CDP click + clear_active_editable if SPA re-mounted node)
        let prep_input_js = format!(
            r#"(() => {{
                const el = window.__cuaObserved?.get({ref_json});
                if (!el) return false;
                el.focus?.();
                const prevOutline = el.style.boxShadow;
                el.style.boxShadow = "0 0 0 2px rgba(56, 189, 248, 0.65)";
                setTimeout(() => {{ el.style.boxShadow = prevOutline; }}, 850);
                if (el.isContentEditable) {{
                    document.execCommand("selectAll", false, null);
                    document.execCommand("delete", false, null);
                }} else if ("value" in el) {{
                    const proto = el instanceof HTMLTextAreaElement
                        ? HTMLTextAreaElement.prototype
                        : HTMLInputElement.prototype;
                    const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
                    if (setter) setter.call(el, "");
                    else el.value = "";
                    el.dispatchEvent(new Event("input", {{ bubbles: true }}));
                }}
                return document.activeElement === el;
            }})()"#
        );
        if eval_js(wv, &prep_input_js)
            .await
            .unwrap_or(Value::Bool(false))
            != true
        {
            dispatch_cdp_click(wv, cx, cy, MouseButton::Left, false, 0, abort_signal).await?;
            tokio::time::sleep(std::time::Duration::from_millis(65)).await;
            clear_active_editable(wv).await;
        }
        if !insert_text_with_cadence(wv, text, tempo, abort_signal, Some(target_ref)).await? {
            return Ok(None);
        }
        if is_aborted() {
            return Ok(None);
        }
        let fire_change_js = format!(
            r#"(() => {{
                const el = window.__cuaObserved?.get({ref_json}) || document.activeElement;
                el?.dispatchEvent?.(new Event("change", {{ bubbles: true }}));
                return true;
            }})()"#
        );
        let _ = eval_js(wv, &fire_change_js).await;
    }

    Ok(Some(format!(
        "a11y_type({target_ref},len={})",
        text.chars().count()
    )))
}

async fn execute_batch_fill_form(
    wv: &Webview,
    fields: &[FormFieldEntry],
    submit_ref: Option<&str>,
    tempo: ActionTempo,
    abort_signal: Option<&AtomicBool>,
) -> Result<Option<String>, String> {
    let is_aborted = || abort_signal.is_some_and(|f| f.load(Ordering::SeqCst));
    let mut notes = Vec::with_capacity(fields.len() + 1);
    let pause_ms = tempo.batch_pause_ms();
    for (idx, field) in fields.iter().enumerate() {
        if is_aborted() {
            return Ok(None);
        }
        let badge = format!("填入 [{}] ({}/{})", field.target_ref, idx + 1, fields.len());
        let Some(res) = fill_single_ref(
            wv,
            &field.target_ref,
            &field.text,
            &badge,
            tempo,
            abort_signal,
        )
        .await?
        else {
            return Ok(None);
        };
        notes.push(res);
        if (idx + 1 < fields.len() || submit_ref.is_some()) && pause_ms > 0 {
            let mut waited = 0u64;
            while waited < pause_ms {
                if is_aborted() {
                    return Ok(None);
                }
                let slice = (pause_ms - waited).min(45);
                tokio::time::sleep(std::time::Duration::from_millis(slice)).await;
                waited += slice;
            }
        }
    }
    if let Some(sub) = submit_ref.filter(|s| !s.is_empty()) {
        if is_aborted() {
            return Ok(None);
        }
        let badge = format!("提交表单 [{sub}]");
        let Some(res) = click_ref_with_comet_cursor(wv, sub, &badge, tempo, abort_signal).await?
        else {
            return Ok(None);
        };
        notes.push(res);
    }
    Ok(Some(format!("batch_fill_form({})", notes.join(", "))))
}

async fn clear_active_editable(wv: &Webview) {
    let js = r#"(() => {
        const el = document.activeElement;
        if (!el) return false;
        if (el.isContentEditable) {
            document.execCommand("selectAll", false, null);
            document.execCommand("delete", false, null);
            return true;
        }
        if ("value" in el) {
            const proto = el instanceof HTMLTextAreaElement
                ? HTMLTextAreaElement.prototype
                : HTMLInputElement.prototype;
            const setter = Object.getOwnPropertyDescriptor(proto, "value")?.set;
            if (setter) setter.call(el, "");
            else el.value = "";
            el.dispatchEvent(new Event("input", { bubbles: true }));
            return true;
        }
        return false;
    })()"#;
    let _ = eval_js(wv, js).await;
}

async fn extract_structured_page_content(
    wv: &Webview,
    selector: Option<&str>,
) -> Result<String, String> {
    let sel_json =
        serde_json::to_string(selector.unwrap_or("")).unwrap_or_else(|_| "\"\"".to_string());
    let js = format!(
        r##"(() => {{
            const sel = {sel_json};
            const root = (sel && document.querySelector(sel)) || document.querySelector("main, article, [role='main']") || document.body;
            if (!root) return "";
            const out = [];
            for (const node of root.querySelectorAll("h1,h2,h3,h4,p,li,tr,pre")) {{
                const tag = node.tagName.toLowerCase();
                const txt = (node.innerText || "").replace(/\s+/g, " ").trim();
                if (!txt) continue;
                if (tag.startsWith("h")) out.push(`#${{tag === "h1" ? "" : "#"}} ${{txt}}`);
                else if (tag === "tr") {{
                    const cells = Array.from(node.querySelectorAll("th,td")).map(c => (c.innerText || "").replace(/\s+/g, " ").trim());
                    if (cells.length) out.push("| " + cells.join(" | ") + " |");
                }} else if (tag === "li") out.push("- " + txt);
                else out.push(txt);
                if (out.join("\n").length > 5600) break;
            }}
            const res = out.join("\n");
            return (res || (root.innerText || "")).slice(0, 6000);
        }})()"##
    );
    let val = eval_js(wv, &js).await?;
    Ok(val.as_str().unwrap_or("").to_string())
}

async fn crop_browser_region(
    wv: &Webview,
    tl: ViewportPoint,
    br: ViewportPoint,
) -> Result<HostActionOutcome, String> {
    let shot = call_cdp(wv, "Page.captureScreenshot", json!({ "format": "png" })).await?;
    let b64 = shot["data"]
        .as_str()
        .ok_or_else(|| "Empty browser screenshot for crop".to_string())?;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| format!("Decode PNG failed: {e}"))?;
    let img = image::load_from_memory(&raw).map_err(|e| format!("Load PNG failed: {e}"))?;
    let (w, h) = img.dimensions();
    let x1 = ((tl.u.min(br.u) * f64::from(w)).floor() as u32).min(w.saturating_sub(1));
    let y1 = ((tl.v.min(br.v) * f64::from(h)).floor() as u32).min(h.saturating_sub(1));
    let x2 = ((tl.u.max(br.u) * f64::from(w)).ceil() as u32)
        .clamp(x1.saturating_add(16), w)
        .min(w);
    let y2 = ((tl.v.max(br.v) * f64::from(h)).ceil() as u32)
        .clamp(y1.saturating_add(16), h)
        .min(h);
    let sub = img.crop_imm(x1, y1, (x2 - x1).max(1), (y2 - y1).max(1));
    let mut out = Cursor::new(Vec::with_capacity(48 * 1024));
    sub.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("Write browser crop PNG failed: {e}"))?;
    Ok(HostActionOutcome::RegionCropped {
        note: format!("browser_region_crop({x1},{y1}..{x2},{y2})"),
        crop_b64: base64::engine::general_purpose::STANDARD.encode(out.into_inner()),
    })
}

/// Pure-Rust off-screen Set-of-Marks renderer (`< 0.5ms`, zero webpage DOM mutation, zero flicker!).
/// Draws a crisp 1px element outline and a compact indigo/cyan `[eN]` pill badge using a built-in
/// 5x7 bitmap glyph table for `'e'` and `'0'..'9'`.
pub fn render_offscreen_som_overlay(img: &mut RgbaImage, elements: &[BrowserElementRef]) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    if w < 16 || h < 16 {
        return;
    }
    let border_col = Rgba([99, 102, 241, 215]);
    let pill_bg = Rgba([67, 56, 202, 242]);
    let pill_rim = Rgba([103, 232, 249, 245]);
    let glyph_fg = Rgba([255, 255, 255, 255]);

    for el in elements.iter().take(55) {
        let Some([u1, v1, u2, v2]) = el.bbox else {
            continue;
        };
        let x1 = ((u1 * f64::from(w)).round() as i32).clamp(0, w - 1);
        let y1 = ((v1 * f64::from(h)).round() as i32).clamp(0, h - 1);
        let x2 = ((u2 * f64::from(w)).round() as i32).clamp(x1, w - 1);
        let y2 = ((v2 * f64::from(h)).round() as i32).clamp(y1, h - 1);
        if x2 - x1 < 4 || y2 - y1 < 4 {
            continue;
        }

        // 1px element highlight frame
        draw_rect_outline(img, x1, y1, x2, y2, border_col);

        // Pill dimensions for label (e.g. "e12"): 6px per char + 6px horizontal padding, height 13px
        let label = el.ref_id.as_str();
        let char_count = label.chars().count() as i32;
        if char_count == 0 || char_count > 5 {
            continue;
        }
        let pw = char_count * 6 + 5;
        let ph = 12;
        let px = x1.min((w - pw - 1).max(0));
        let py = if y1 > ph { y1 - ph } else { y1 };

        fill_rect(img, px, py, px + pw, py + ph, pill_bg);
        draw_rect_outline(img, px, py, px + pw, py + ph, pill_rim);

        let mut cursor_x = px + 3;
        for ch in label.chars() {
            if let Some(rows) = som_glyph_5x7(ch) {
                for (ry, &bits) in rows.iter().enumerate() {
                    for rx in 0..5 {
                        if (bits >> (4 - rx)) & 1 == 1 {
                            put_px(img, cursor_x + rx, py + 3 + (ry as i32), glyph_fg);
                        }
                    }
                }
            }
            cursor_x += 6;
        }
    }
}

fn som_glyph_5x7(ch: char) -> Option<[u8; 7]> {
    match ch {
        'e' | 'E' => Some([
            0b00000, 0b01110, 0b10001, 0b11111, 0b10000, 0b01111, 0b00000,
        ]),
        '0' => Some([
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ]),
        '1' => Some([
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ]),
        '2' => Some([
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ]),
        '3' => Some([
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ]),
        '4' => Some([
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ]),
        '5' => Some([
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ]),
        '6' => Some([
            0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110,
        ]),
        '7' => Some([
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ]),
        '8' => Some([
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ]),
        '9' => Some([
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ]),
        _ => None,
    }
}

fn put_px(img: &mut RgbaImage, x: i32, y: i32, col: Rgba<u8>) {
    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
        img.put_pixel(x as u32, y as u32, col);
    }
}

fn fill_rect(img: &mut RgbaImage, x1: i32, y1: i32, x2: i32, y2: i32, col: Rgba<u8>) {
    for y in y1..=y2 {
        for x in x1..=x2 {
            put_px(img, x, y, col);
        }
    }
}

fn draw_rect_outline(img: &mut RgbaImage, x1: i32, y1: i32, x2: i32, y2: i32, col: Rgba<u8>) {
    for x in x1..=x2 {
        put_px(img, x, y1, col);
        put_px(img, x, y2, col);
    }
    for y in y1..=y2 {
        put_px(img, x1, y, col);
        put_px(img, x2, y, col);
    }
}

pub fn cdp_modifier_bitmask(keys: &[String]) -> i32 {
    let mut mask = 0;
    for k in keys {
        match k.trim().to_ascii_uppercase().as_str() {
            "ALT" | "OPTION" => mask |= 1,
            "CTRL" | "CONTROL" => mask |= 2,
            "META" | "CMD" | "COMMAND" | "WIN" | "SUPER" => mask |= 4,
            "SHIFT" => mask |= 8,
            _ => {}
        }
    }
    mask
}

async fn dispatch_cdp_click(
    wv: &Webview,
    x: f64,
    y: f64,
    button: MouseButton,
    double: bool,
    modifiers: i32,
    abort: Option<&AtomicBool>,
) -> Result<(), String> {
    let btn_str = match button {
        MouseButton::Right => "right",
        MouseButton::Middle => "middle",
        _ => "left",
    };
    let clicks = if double { 2 } else { 1 };
    for count in 1..=clicks {
        if abort.is_some_and(|a| a.load(Ordering::SeqCst)) {
            break;
        }
        let _ = call_cdp(
            wv,
            "Input.dispatchMouseEvent",
            json!({
                "type": "mousePressed",
                "x": x,
                "y": y,
                "button": btn_str,
                "modifiers": modifiers,
                "clickCount": count
            }),
        )
        .await?;
        let _ = call_cdp(
            wv,
            "Input.dispatchMouseEvent",
            json!({
                "type": "mouseReleased",
                "x": x,
                "y": y,
                "button": btn_str,
                "modifiers": modifiers,
                "clickCount": count
            }),
        )
        .await?;
    }
    Ok(())
}

async fn dispatch_cdp_key_chord(wv: &Webview, keys: &[String]) -> Result<(), String> {
    let modifiers = cdp_modifier_bitmask(keys);
    let non_mod_keys: Vec<&String> = keys
        .iter()
        .filter(|k| {
            !matches!(
                k.trim().to_ascii_uppercase().as_str(),
                "ALT"
                    | "OPTION"
                    | "CTRL"
                    | "CONTROL"
                    | "META"
                    | "CMD"
                    | "COMMAND"
                    | "WIN"
                    | "SUPER"
                    | "SHIFT"
            )
        })
        .collect();

    if non_mod_keys.is_empty() {
        return Ok(());
    }

    if modifiers == 2 && non_mod_keys.len() == 1 {
        let ch = non_mod_keys[0].trim().to_ascii_uppercase();
        if ch == "A" {
            let _ = eval_js(
                wv,
                "(() => { const el = document.activeElement; if (el && typeof el.select === 'function') { el.select(); return true; } document.execCommand('selectAll', false, null); return true; })()",
            )
            .await;
            return Ok(());
        }
    }

    for raw in non_mod_keys {
        let (key, code, vk, text) = resolve_cdp_key_spec(raw);
        let mut down = json!({
            "type": if text.is_some() && modifiers == 0 { "keyDown" } else { "rawKeyDown" },
            "key": key,
            "code": code,
            "modifiers": modifiers,
            "windowsVirtualKeyCode": vk,
            "nativeVirtualKeyCode": vk,
        });
        if let Some(t) = text {
            if modifiers == 0 {
                down["text"] = json!(t);
            }
        }
        let _ = call_cdp(wv, "Input.dispatchKeyEvent", down).await?;
        let _ = call_cdp(
            wv,
            "Input.dispatchKeyEvent",
            json!({
                "type": "keyUp",
                "key": key,
                "code": code,
                "modifiers": modifiers,
                "windowsVirtualKeyCode": vk,
                "nativeVirtualKeyCode": vk,
            }),
        )
        .await?;
    }
    Ok(())
}

fn resolve_cdp_key_spec(raw: &str) -> (String, String, i32, Option<String>) {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "ENTER" | "RETURN" => ("Enter".into(), "Enter".into(), 13, Some("\r".into())),
        "BACKSPACE" => ("Backspace".into(), "Backspace".into(), 8, None),
        "TAB" => ("Tab".into(), "Tab".into(), 9, None),
        "ESCAPE" | "ESC" => ("Escape".into(), "Escape".into(), 27, None),
        "DELETE" | "DEL" => ("Delete".into(), "Delete".into(), 46, None),
        "SPACE" | "SPACEBAR" => (" ".into(), "Space".into(), 32, Some(" ".into())),
        "ARROWUP" | "UP" => ("ArrowUp".into(), "ArrowUp".into(), 38, None),
        "ARROWDOWN" | "DOWN" => ("ArrowDown".into(), "ArrowDown".into(), 40, None),
        "ARROWLEFT" | "LEFT" => ("ArrowLeft".into(), "ArrowLeft".into(), 37, None),
        "ARROWRIGHT" | "RIGHT" => ("ArrowRight".into(), "ArrowRight".into(), 39, None),
        "HOME" => ("Home".into(), "Home".into(), 36, None),
        "END" => ("End".into(), "End".into(), 35, None),
        "PAGEUP" | "PGUP" => ("PageUp".into(), "PageUp".into(), 33, None),
        "PAGEDOWN" | "PGDN" => ("PageDown".into(), "PageDown".into(), 34, None),
        s if s.len() == 1 => {
            let ch = raw.trim().chars().next().unwrap_or('a');
            let b = s.as_bytes()[0];
            let code = if b.is_ascii_alphabetic() {
                format!("Key{}", s)
            } else if b.is_ascii_digit() {
                format!("Digit{}", s)
            } else {
                s.to_string()
            };
            (ch.to_string(), code, i32::from(b), Some(ch.to_string()))
        }
        _ => (raw.trim().to_string(), raw.trim().to_string(), 0, None),
    }
}

async fn extract_browser_read_v1(wv: &Webview, id: Option<&str>) -> Result<BrowserReadV1, String> {
    let script = r##"(() => {
        const hasCaptcha = Boolean(
            document.querySelector(
                'iframe[src*="recaptcha"], iframe[src*="turnstile"], iframe[src*="hcaptcha"], .cf-turnstile, .g-recaptcha, .h-captcha'
            )
        );
        const bodyTxt = (document.body?.innerText || "").slice(0, 2600);
        const antiBotChallenge = hasCaptcha || /verify you are human|完成人机验证|security check required/i.test(document.title + " " + bodyTxt.slice(0, 400));

        const vw = Math.max(window.innerWidth || 1, 1);
        const vh = Math.max(window.innerHeight || 1, 1);
        const sy = Math.round(window.scrollY || 0);
        const totalH = Math.max(document.documentElement?.scrollHeight || vh, vh);
        const startPct = Math.min(100, Math.round((sy / totalH) * 100));
        const endPct = Math.min(100, Math.round(((sy + vh) / totalH) * 100));
        const scroll_ruler = `${sy}..${Math.min(totalH, sy + vh)}px / ${totalH}px (${startPct}%..${endPct}% visible)`;

        let focused_element = null;
        const ae = document.activeElement;
        if (ae && ae !== document.body && ae !== document.documentElement) {
            const tag = ae.tagName.toLowerCase();
            const ph = ae.getAttribute("placeholder") || ae.getAttribute("aria-label") || "";
            const vinfo = ("value" in ae && typeof ae.value === "string")
                ? (ae.type === "password" ? `len=${ae.value.length}` : `"${ae.value.slice(0, 36)}"`)
                : "";
            focused_element = `${tag}${ph ? "(" + ph.slice(0, 24) + ")" : ""}${vinfo ? "=" + vinfo : ""}`;
        }

        const headings_outline = Array.from(document.querySelectorAll("h1, h2, h3"))
            .slice(0, 12)
            .map(h => `${h.tagName}: ${(h.innerText || "").replace(/\s+/g, " ").trim().slice(0, 70)}`)
            .filter(Boolean);

        const has_canvas = Boolean(document.querySelector("canvas"));
        const mediaParts = [];
        Array.from(document.querySelectorAll("video")).slice(0, 4).forEach((v, idx) => {
            const dur = Number.isFinite(v.duration) ? `${Math.round(v.duration)}s` : "live/unknown";
            const src = (v.currentSrc || v.src || "").slice(0, 64);
            mediaParts.push(`video#${idx}(${dur}${src ? "," + src : ""})`);
        });
        Array.from(document.querySelectorAll("audio")).slice(0, 4).forEach((a, idx) => {
            const dur = Number.isFinite(a.duration) ? `${Math.round(a.duration)}s` : "unknown";
            const src = (a.currentSrc || a.src || "").slice(0, 64);
            mediaParts.push(`audio#${idx}(${dur}${src ? "," + src : ""})`);
        });
        const media_summary = mediaParts.length ? mediaParts.join(" | ") : null;

        const selector = 'a[href], button, input, textarea, select, [role="button"], [role="link"], [role="textbox"], [role="checkbox"], [role="tab"], [role="combobox"], [contenteditable="true"]';
        const nodes = Array.from(document.querySelectorAll(selector));
        const elements = [];
        const visible = [];
        let seq = 0;
        for (const el of nodes) {
            if (elements.length >= 90) break;
            if (el.closest?.("#__cua_virtual_hud__")) continue;
            const rect = el.getBoundingClientRect();
            if (rect.width < 4 || rect.height < 4) continue;
            if (rect.bottom < 0 || rect.top > vh || rect.right < 0 || rect.left > vw) continue;
            const style = window.getComputedStyle(el);
            if (style.visibility === "hidden" || style.display === "none") continue;
            seq += 1;
            const ref = "e" + seq;
            visible.push(el);
            const role = el.getAttribute("role") || el.type || el.tagName.toLowerCase();
            const label = (
                el.getAttribute("aria-label") ||
                el.placeholder ||
                el.innerText ||
                el.getAttribute("title") ||
                el.name ||
                ""
            ).replace(/\s+/g, " ").trim().slice(0, 96);
            const val = ("value" in el && typeof el.value === "string" && el.type !== "password")
                ? el.value.slice(0, 80)
                : undefined;
            const cu = Number(((rect.left + rect.width / 2) / vw).toFixed(4));
            const cv = Number(((rect.top + rect.height / 2) / vh).toFixed(4));
            const u1 = Number((Math.max(0, rect.left) / vw).toFixed(4));
            const v1 = Number((Math.max(0, rect.top) / vh).toFixed(4));
            const u2 = Number((Math.min(vw, rect.right) / vw).toFixed(4));
            const v2 = Number((Math.min(vh, rect.bottom) / vh).toFixed(4));
            elements.push({
                ref,
                role,
                label,
                center: [cu, cv],
                bbox: [u1, v1, u2, v2],
                ...(val ? { value: val } : {})
            });
        }
        /*OBSERVE*/
        return {
            version: 1,
            url: window.location.href,
            title: document.title || "",
            gate_detected: antiBotChallenge ? "human_verification_or_captcha_gate" : null,
            scroll_ruler,
            focused_element,
            headings_outline,
            has_canvas,
            media_summary,
            text: bodyTxt.replace(/\s+/g, " ").trim().slice(0, 1600),
            elements
        };
    })()"##;
    let install = id
        .map(|id| format!("{}(visible,{id:?});", include_str!("observation.js")))
        .unwrap_or_default();
    let val = eval_js(wv, &script.replace("/*OBSERVE*/", &install)).await?;
    serde_json::from_value(val).map_err(|e| format!("Parse BrowserReadV1 failed: {e}"))
}

pub(crate) async fn eval_active_tab_js(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    expression: &str,
) -> Result<Value, String> {
    let wv = tabs.active_webview(app)?;
    eval_js(&wv, expression).await
}

pub(crate) async fn cdp_active_tab(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    method: &str,
    params: Value,
) -> Result<Value, String> {
    let wv = tabs.active_webview(app)?;
    call_cdp(&wv, method, params).await
}

async fn eval_js(wv: &Webview, expression: &str) -> Result<Value, String> {
    let res = call_cdp(
        wv,
        "Runtime.evaluate",
        json!({
            "expression": expression,
            "returnByValue": true,
            "awaitPromise": true
        }),
    )
    .await?;
    if let Some(exc) = res.get("exceptionDetails") {
        return Err(format!("JS evaluation exception: {exc}"));
    }
    Ok(res["result"]["value"].clone())
}

#[cfg(target_os = "windows")]
async fn call_cdp(wv: &Webview, method: &str, params: Value) -> Result<Value, String> {
    use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
    use windows_core::PCWSTR;

    let method_utf16: Vec<u16> = method.encode_utf16().chain(std::iter::once(0)).collect();
    let params_str = params.to_string();
    let params_utf16: Vec<u16> = params_str
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<String, String>>();
    let tx_slot = Arc::new(Mutex::new(Some(tx)));
    let tx_cb = Arc::clone(&tx_slot);

    wv.with_webview(move |platform_wv| {
        let send_err = |msg: String| {
            if let Ok(mut guard) = tx_slot.lock() {
                if let Some(sender) = guard.take() {
                    let _ = sender.send(Err(msg));
                }
            }
        };

        unsafe {
            let core = match platform_wv.controller().CoreWebView2() {
                Ok(c) => c,
                Err(e) => {
                    send_err(format!("CoreWebView2 unavailable: {e}"));
                    return;
                }
            };

            let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(
                move |hr: windows_core::Result<()>, json_str: String| {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let outcome = match hr {
                            Ok(()) => Ok(if json_str.is_empty() {
                                "{}".to_string()
                            } else {
                                json_str
                            }),
                            Err(e) => Err(format!("CDP method error: {e}")),
                        };
                        if let Ok(mut guard) = tx_cb.lock() {
                            if let Some(sender) = guard.take() {
                                let _ = sender.send(outcome);
                            }
                        }
                    }));
                    Ok(())
                },
            ));

            if let Err(e) = core.CallDevToolsProtocolMethod(
                PCWSTR(method_utf16.as_ptr()),
                PCWSTR(params_utf16.as_ptr()),
                &handler,
            ) {
                send_err(format!("Invoke CallDevToolsProtocolMethod failed: {e}"));
            }
        }
    })
    .map_err(|e| format!("with_webview dispatch failed: {e}"))?;

    let raw = tokio::time::timeout(std::time::Duration::from_secs(15), rx)
        .await
        .map_err(|_| format!("CDP method '{method}' timed out"))?
        .map_err(|_| format!("CDP channel dropped for '{method}'"))??;

    serde_json::from_str(&raw).map_err(|e| format!("CDP invalid JSON response: {e}"))
}

#[cfg(not(target_os = "windows"))]
async fn call_cdp(_wv: &Webview, method: &str, _params: Value) -> Result<Value, String> {
    Err(format!(
        "In-process WebView2 CDP '{method}' is implemented specifically for Windows WebView2"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cdp_modifier_bitmask_combines_chords_accurately() {
        assert_eq!(
            cdp_modifier_bitmask(&["CTRL".into(), "SHIFT".into(), "K".into()]),
            10
        );
        assert_eq!(cdp_modifier_bitmask(&["Alt".into()]), 1);
    }

    #[test]
    fn offscreen_som_renderer_draws_crisp_badges_without_dom_mutation() {
        let mut img = RgbaImage::from_pixel(400, 300, Rgba([255, 255, 255, 255]));
        let elems = vec![
            BrowserElementRef {
                ref_id: "e1".into(),
                role: "textbox".into(),
                label: "Search".into(),
                value: None,
                center: Some([0.3, 0.25]),
                bbox: Some([0.1, 0.2, 0.5, 0.3]),
            },
            BrowserElementRef {
                ref_id: "e29".into(),
                role: "button".into(),
                label: "Submit".into(),
                value: None,
                center: Some([0.85, 0.03]),
                bbox: Some([0.75, 0.01, 0.98, 0.08]),
            },
        ];
        render_offscreen_som_overlay(&mut img, &elems);
        // Verify border pixel at (40, 60) was painted non-white
        assert_ne!(*img.get_pixel(40, 60), Rgba([255, 255, 255, 255]));
    }

    #[test]
    fn omnibox_anim_event_serializes_discriminated_phases() {
        let glide = serde_json::to_value(OmniboxAnimEvent::GlideTo {
            target: "omnibox",
            from_u: 0.38,
            from_bottom: true,
            duration_ms: 300,
            badge: "点击顶部地址栏".into(),
        })
        .expect("serialize glide_to");
        assert_eq!(glide["phase"], "glide_to");
        assert_eq!(glide["target"], "omnibox");

        let typing = serde_json::to_value(OmniboxAnimEvent::Typing {
            text: "https://www.bing.com".into(),
            is_new_tab: true,
        })
        .expect("serialize typing");
        assert_eq!(typing["phase"], "typing");
        assert_eq!(typing["text"], "https://www.bing.com");
        assert_eq!(typing["is_new_tab"], true);

        let submit = serde_json::to_value(OmniboxAnimEvent::Submit {
            final_url: "https://www.bing.com/".into(),
        })
        .expect("serialize submit");
        assert_eq!(submit["phase"], "submit");
        assert_eq!(submit["final_url"], "https://www.bing.com/");

        let idle = serde_json::to_value(OmniboxAnimEvent::Idle).expect("serialize idle");
        assert_eq!(idle["phase"], "idle");
    }

    #[test]
    fn point_in_pod_rect_excludes_copilot_hover_from_webpage_cursor() {
        let pod_rect = (1400, 480, 428, 560);
        assert!(is_point_inside_physical_rect((1520, 620), pod_rect));
        assert!(!is_point_inside_physical_rect((980, 420), pod_rect));
        assert!(!is_point_inside_physical_rect((1828, 1040), pod_rect));
    }
}
