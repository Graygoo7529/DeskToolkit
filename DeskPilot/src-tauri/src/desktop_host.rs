use crate::providers::types::{
    ActionTempo, CanonicalAction, MouseButton, ObservationFrame, ObservationTarget, ViewportPoint,
};
use crate::window_choreographer::{
    copilot_physical_rect_on_primary, set_desktop_fx_visible_no_activate, COPILOT_WINDOW,
    DESKTOP_FX_WINDOW,
};
use base64::Engine;
use image::{imageops::FilterType, GenericImageView, ImageBuffer, Rgba};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

const MAX_UPLOAD_WIDTH: u32 = 1440;
static LAST_EXTERNAL_TARGET_HWND: AtomicIsize = AtomicIsize::new(0);

#[derive(Debug, Clone)]
pub enum HostActionOutcome {
    Executed(String),
    InterruptedByPause,
    RegionCropped { note: String, crop_b64: String },
    ExtractedContent { note: String, content: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpotlightStyle {
    #[default]
    Ring,
    Underline,
    Box,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpotlightTone {
    #[default]
    Info,
    Warn,
    Error,
    Ok,
}

impl SpotlightTone {
    pub fn from_opt_str(raw: Option<&str>) -> Self {
        match raw.unwrap_or("info").trim().to_ascii_lowercase().as_str() {
            "warn" | "warning" | "amber" => Self::Warn,
            "error" | "err" | "danger" | "coral" => Self::Error,
            "ok" | "success" | "emerald" => Self::Ok,
            _ => Self::Info,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpotlightStep {
    pub point: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_point: Option<[f64; 2]>,
    #[serde(default)]
    pub style: SpotlightStyle,
    #[serde(default)]
    pub tone: SpotlightTone,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pre_revealed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_num: Option<u32>,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChalkboardItem {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heading: Option<String>,
    pub markdown: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy_payload: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChalkboardSnapshot {
    pub visible: bool,
    pub title: String,
    pub pinned_to_screen: bool,
    pub screen_anchor: String,
    pub revision: u32,
    pub items: Vec<ChalkboardItem>,
}

impl Default for ChalkboardSnapshot {
    fn default() -> Self {
        Self {
            visible: false,
            title: "副驾板书".to_string(),
            pinned_to_screen: false,
            screen_anchor: "top_left".to_string(),
            revision: 0,
            items: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DesktopSelectionAndFocus {
    pub selected_text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub focused_summary: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hovered_summary: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DesktopFxEvent {
    Glide {
        from: [f64; 2],
        to: [f64; 2],
        duration_ms: u64,
        badge: String,
        will_click: bool,
    },
    Drag {
        from: [f64; 2],
        to: [f64; 2],
        duration_ms: u64,
        badge: String,
    },
    Ripple {
        point: [f64; 2],
        button: String,
        double: bool,
    },
    Scroll {
        point: [f64; 2],
        delta_y: i32,
    },
    KeyToast {
        label: String,
    },
    Spotlight {
        point: [f64; 2],
        label: String,
        duration_ms: u64,
    },
    SpotlightSteps {
        steps: Vec<SpotlightStep>,
        duration_ms: u64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pinned_for_gate: bool,
    },
    SpotlightHold {
        hold_ms: u64,
    },
    SpotlightDismiss,
    LensShutter {
        point: [f64; 2],
        duration_ms: u64,
    },
    Chalkboard {
        board: Option<ChalkboardSnapshot>,
    },
    Clear,
}

fn emit_fx(app: Option<&AppHandle>, ev: DesktopFxEvent) {
    if let Some(a) = app {
        let _ = a.emit("cua://desktop-fx", &ev);
    }
}

static DESKTOP_FX_HIDE_SEQ: AtomicU64 = AtomicU64::new(0);
static DESKTOP_ACTIVE_ACTIONS: AtomicU64 = AtomicU64::new(0);
static DESKTOP_SPOTLIGHT_ACTIVE: AtomicBool = AtomicBool::new(false);
static DESKTOP_SPOTLIGHT_PINNED_GATE: AtomicBool = AtomicBool::new(false);
static DESKTOP_SPOTLIGHT_SEQ: AtomicU64 = AtomicU64::new(0);
static DESKTOP_CHALKBOARD_PINNED: AtomicBool = AtomicBool::new(false);
static ACTIVE_DESKTOP_SPOTLIGHT_RECTS: OnceLock<std::sync::Mutex<Vec<[f64; 4]>>> = OnceLock::new();
static ACTIVE_DESKTOP_CHALKBOARD_RECT: OnceLock<std::sync::Mutex<Option<[f64; 4]>>> =
    OnceLock::new();

fn active_spotlight_rects_slot() -> &'static std::sync::Mutex<Vec<[f64; 4]>> {
    ACTIVE_DESKTOP_SPOTLIGHT_RECTS.get_or_init(|| std::sync::Mutex::new(Vec::new()))
}

fn active_chalkboard_rect_slot() -> &'static std::sync::Mutex<Option<[f64; 4]>> {
    ACTIVE_DESKTOP_CHALKBOARD_RECT.get_or_init(|| std::sync::Mutex::new(None))
}

pub fn chalkboard_normalized_bounds(anchor: &str) -> [f64; 4] {
    match anchor {
        "top_right" => [0.58, 0.0, 1.0, 0.65],
        "bottom_left" => [0.0, 0.34, 0.42, 1.0],
        _ => [0.0, 0.0, 0.42, 0.65],
    }
}

pub fn sync_screen_chalkboard_overlay(app: &AppHandle, board: Option<&ChalkboardSnapshot>) {
    let should_show = board.is_some_and(|b| b.visible && b.pinned_to_screen && !b.items.is_empty());
    if should_show {
        let b = board.unwrap();
        if let Ok(mut g) = active_chalkboard_rect_slot().lock() {
            *g = Some(chalkboard_normalized_bounds(&b.screen_anchor));
        }
        DESKTOP_CHALKBOARD_PINNED.store(true, Ordering::SeqCst);
        if let Some(fx_win) = app.get_webview_window(DESKTOP_FX_WINDOW) {
            set_desktop_fx_visible_no_activate(&fx_win, true);
        }
        emit_fx(
            Some(app),
            DesktopFxEvent::Chalkboard {
                board: Some(b.clone()),
            },
        );
    } else {
        if let Ok(mut g) = active_chalkboard_rect_slot().lock() {
            *g = None;
        }
        let was_pinned = DESKTOP_CHALKBOARD_PINNED.swap(false, Ordering::SeqCst);
        emit_fx(Some(app), DesktopFxEvent::Chalkboard { board: None });
        if was_pinned && !DESKTOP_SPOTLIGHT_ACTIVE.load(Ordering::SeqCst) {
            schedule_ephemeral_desktop_fx_hide(app, 220);
        }
    }
}

struct ActiveDesktopActionGuard;
impl ActiveDesktopActionGuard {
    fn acquire() -> Self {
        DESKTOP_ACTIVE_ACTIONS.fetch_add(1, Ordering::SeqCst);
        Self
    }
}
impl Drop for ActiveDesktopActionGuard {
    fn drop(&mut self) {
        DESKTOP_ACTIVE_ACTIONS.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Automatically hide `desktop-fx` (`SW_HIDE`) once an ephemeral overlay animation (`LensShutter`
/// or `Spotlight`) finishes and no desktop CUA action is actively running.
pub fn schedule_ephemeral_desktop_fx_hide(app: &AppHandle, after_ms: u64) {
    let seq = DESKTOP_FX_HIDE_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let app_h = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(after_ms)).await;
        if DESKTOP_FX_HIDE_SEQ.load(Ordering::SeqCst) == seq
            && DESKTOP_ACTIVE_ACTIONS.load(Ordering::SeqCst) == 0
            && !DESKTOP_CHALKBOARD_PINNED.load(Ordering::SeqCst)
        {
            if let Some(fx_win) = app_h.get_webview_window(DESKTOP_FX_WINDOW) {
                set_desktop_fx_visible_no_activate(&fx_win, false);
            }
        }
    });
}

fn apply_raw_hwnd_capture_stealth(
    raw_hwnd_ptr: *mut core::ffi::c_void,
    enable: bool,
) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
        };
        let raw_hwnd = raw_hwnd_ptr as windows_sys::Win32::Foundation::HWND;
        let affinity = if enable {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        let ok = unsafe { SetWindowDisplayAffinity(raw_hwnd, affinity) };
        Ok(ok != 0)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (raw_hwnd_ptr, enable);
        Ok(false)
    }
}

/// Enable or disable Windows DWM capture-exclusion (`WDA_EXCLUDEFROMCAPTURE = 0x11`) on a `tauri::Window`.
pub fn apply_window_capture_stealth(win: &tauri::Window, enable: bool) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        let tauri_hwnd = win.hwnd().map_err(|e| format!("Read HWND failed: {e}"))?;
        apply_raw_hwnd_capture_stealth(tauri_hwnd.0, enable)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (win, enable);
        Ok(false)
    }
}

/// Enable or disable Windows DWM capture-exclusion (`WDA_EXCLUDEFROMCAPTURE = 0x11`) on a `tauri::WebviewWindow`.
pub fn apply_webview_window_capture_stealth(
    win: &tauri::WebviewWindow,
    enable: bool,
) -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        let tauri_hwnd = win.hwnd().map_err(|e| format!("Read HWND failed: {e}"))?;
        apply_raw_hwnd_capture_stealth(tauri_hwnd.0, enable)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (win, enable);
        Ok(false)
    }
}

pub fn foreground_window_signature() -> (isize, Option<String>) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
        };
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return (0, None);
            }
            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != 0 && pid != std::process::id() && IsWindowVisible(hwnd) != 0 {
                LAST_EXTERNAL_TARGET_HWND.store(hwnd as isize, Ordering::Relaxed);
            }
            let mut buf = [0u16; 256];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            let title = if len > 0 {
                let s = String::from_utf16_lossy(&buf[..len as usize])
                    .trim()
                    .to_string();
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            } else {
                None
            };
            (hwnd as isize, title)
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        (0, None)
    }
}

#[cfg(target_os = "windows")]
pub fn is_own_process_hwnd(hwnd: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    if hwnd == 0 {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd as _, &mut pid);
    }
    pid == std::process::id()
}

#[cfg(not(target_os = "windows"))]
pub fn is_own_process_hwnd(_hwnd: isize) -> bool {
    false
}

#[cfg(target_os = "windows")]
fn hwnd_belongs_to_current_process(hwnd: isize) -> bool {
    is_own_process_hwnd(hwnd)
}

#[cfg(target_os = "windows")]
fn restore_last_external_target_focus() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        IsWindow, IsWindowVisible, SetForegroundWindow,
    };
    let target = LAST_EXTERNAL_TARGET_HWND.load(Ordering::Relaxed);
    if target == 0 || hwnd_belongs_to_current_process(target) {
        return false;
    }
    unsafe {
        let raw = target as windows_sys::Win32::Foundation::HWND;
        if IsWindow(raw) != 0 && IsWindowVisible(raw) != 0 {
            let _ = SetForegroundWindow(raw);
            return true;
        }
    }
    false
}

/// Keep only the executable name, never a user-specific path or document title.
#[cfg(windows)]
fn application_name(hwnd: isize) -> Option<String> {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::WindowsAndMessaging::GetWindowThreadProcessId,
    };
    if hwnd == 0 {
        return None;
    }
    let mut pid = 0;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe {
        GetWindowThreadProcessId(hwnd as _, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return None;
        }
    }
    let name = String::from_utf16(&buf[..len as usize]).ok()?;
    std::path::Path::new(&name)
        .file_stem()?
        .to_str()
        .map(str::to_owned)
}

/// Generate a smooth Minimum-Jerk (`10t^3 - 15t^4 + 6t^5`) trajectory with a natural human-like
/// perpendicular quadratic Bezier arc in normalized `[0.0, 1.0]` viewport coordinates.
pub fn sample_minimum_jerk_arc(
    from: ViewportPoint,
    to: ViewportPoint,
    steps: usize,
) -> Vec<ViewportPoint> {
    let n = steps.max(2);
    let du = to.u - from.u;
    let dv = to.v - from.v;
    let dist = (du * du + dv * dv).sqrt();
    let (nu, nv) = if dist > 0.015 {
        (-dv / dist, du / dist)
    } else {
        (0.0, 0.0)
    };
    let arc_amp = (0.036 * dist).min(0.044);

    let mut pts = Vec::with_capacity(n);
    for i in 1..=n {
        let tau = (i as f64) / (n as f64);
        let s = tau * tau * tau * (10.0 + tau * (-15.0 + 6.0 * tau));
        let bell = 4.0 * s * (1.0 - s);
        let u = from.u + du * s + nu * arc_amp * bell;
        let v = from.v + dv * s + nv * arc_amp * bell;
        pts.push(ViewportPoint::clamped(u, v));
    }
    pts
}

pub async fn capture_desktop_observation() -> Result<ObservationFrame, String> {
    capture_desktop_observation_masked(None).await
}

pub async fn capture_desktop_observation_masked(
    mask_rect_px: Option<(i32, i32, i32, i32)>,
) -> Result<ObservationFrame, String> {
    tokio::task::spawn_blocking(move || capture_primary_monitor_png_with_mask(mask_rect_px, true))
        .await
        .map_err(|e| format!("Desktop capture task panicked: {e}"))?
}

/// Draw a clean off-screen dark slate mask over `copilot-pod`'s physical screen rectangle
/// so OBS / remote desktop can see the real Floating Pod (`WDA_NONE`) while the LLM screenshot
/// never sees or self-targets the Copilot HUD.
pub fn apply_offscreen_pod_mask(
    img: &mut ImageBuffer<Rgba<u8>, Vec<u8>>,
    rect_px: (i32, i32, i32, i32),
) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    if w <= 8 || h <= 8 {
        return;
    }
    let (rx, ry, rw, rh) = rect_px;
    if rw <= 4 || rh <= 4 {
        return;
    }
    let x1 = (rx - 4).clamp(0, w - 1);
    let y1 = (ry - 4).clamp(0, h - 1);
    let x2 = (rx + rw + 4).clamp(x1, w - 1);
    let y2 = (ry + rh + 4).clamp(y1, h - 1);
    let fill = Rgba([13, 17, 26, 255]);
    let rim = Rgba([58, 72, 98, 255]);
    for py in y1..=y2 {
        let on_y_edge = py == y1 || py == y2 || py == y1 + 1 || py == y2 - 1;
        for px in x1..=x2 {
            let on_x_edge = px == x1 || px == x2 || px == x1 + 1 || px == x2 - 1;
            let col = if on_x_edge || on_y_edge { rim } else { fill };
            img.put_pixel(px as u32, py as u32, col);
        }
    }
}

pub fn point_hits_physical_rect(
    pt: ViewportPoint,
    screen_size: (i32, i32),
    rect_px: (i32, i32, i32, i32),
) -> bool {
    let (sw, sh) = (screen_size.0.max(1), screen_size.1.max(1));
    let px = (pt.u.clamp(0.0, 1.0) * f64::from(sw)).round() as i32;
    let py = (pt.v.clamp(0.0, 1.0) * f64::from(sh)).round() as i32;
    let (rx, ry, rw, rh) = rect_px;
    px >= rx - 4 && px <= rx + rw + 4 && py >= ry - 4 && py <= ry + rh + 4
}

pub async fn execute_desktop_action(
    app: Option<&AppHandle>,
    target: Option<&ObservationTarget>,
    action: &CanonicalAction,
    tempo: ActionTempo,
    abort_signal: Option<Arc<AtomicBool>>,
) -> Result<HostActionOutcome, String> {
    let _action_guard = ActiveDesktopActionGuard::acquire();
    // Gracefully fade out any active teaching/preview spotlight right as physical CUA action begins (`WP72`)
    if !matches!(
        action,
        CanonicalAction::InspectRegion { .. } | CanonicalAction::Wait { .. }
    ) && DESKTOP_SPOTLIGHT_ACTIVE.load(Ordering::SeqCst)
    {
        if let Some(a) = app {
            dismiss_desktop_spotlight_gracefully(a);
        }
    }
    if abort_signal
        .as_ref()
        .is_some_and(|a| a.load(Ordering::SeqCst))
    {
        return Ok(HostActionOutcome::InterruptedByPause);
    }
    let Some(ObservationTarget::Desktop { hwnd, raw, .. }) = target else {
        return Err("缺少桌面观察".into());
    };
    let hwnd = *hwnd;
    let raw = raw.clone();
    #[cfg(windows)]
    if primary_monitor_physical_size()? != (raw.width() as i32, raw.height() as i32) {
        return Ok(HostActionOutcome::Executed(
            "screen_resolution_changed_refreshing_observation".to_string(),
        ));
    }
    // Self-click protection fence when `copilot-pod` is capture-visible (`StreamFriendly` mode):
    // prevent the CUA agent from accidentally clicking inside its own floating HUD, and automatically
    // restore focus to the user's target external window if typing/shortcut starts while `copilot-pod` holds focus!
    if let Some(a) = app {
        if let Some(pod) = a.get_webview_window(COPILOT_WINDOW) {
            #[cfg(windows)]
            if (pod.hwnd().ok().is_some_and(|h| h.0 as isize == hwnd)
                || hwnd_belongs_to_current_process(foreground_window_signature().0))
                && matches!(
                    action,
                    CanonicalAction::PressKeys { .. }
                        | CanonicalAction::TypeText { point: None, .. }
                )
                && restore_last_external_target_focus()
            {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            if let Some(pod_rect) = copilot_physical_rect_on_primary(&pod) {
                #[cfg(target_os = "windows")]
                if let Ok(screen_sz) = primary_monitor_physical_size() {
                    let moves_os_mouse = matches!(
                        action,
                        CanonicalAction::Click { .. }
                            | CanonicalAction::Move { .. }
                            | CanonicalAction::Drag { .. }
                            | CanonicalAction::Scroll { .. }
                            | CanonicalAction::TypeText { point: Some(_), .. }
                    );
                    if moves_os_mouse {
                        // Polite Hover & Hold Yield: if the user's physical mouse cursor is currently inside
                        // `copilot-pod` (e.g. reaching for or holding down `🎙 / 🎤 / ⏸ / ⏹`), yield gracefully
                        // so `SendInput` never snatches the physical mouse out from under the user's finger!
                        let mut yielded_ms = 0u64;
                        loop {
                            if abort_signal
                                .as_ref()
                                .is_some_and(|f| f.load(Ordering::SeqCst))
                            {
                                emit_fx(app, DesktopFxEvent::Clear);
                                return Ok(HostActionOutcome::InterruptedByPause);
                            }
                            let cursor_in_pod = current_desktop_cursor_uv().is_some_and(|uv| {
                                point_hits_physical_rect(uv, screen_sz, pod_rect)
                            });
                            if !cursor_in_pod {
                                break;
                            }
                            let lbutton_down = unsafe {
                                (windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(
                                    i32::from(
                                        windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_LBUTTON,
                                    ),
                                ) as u16
                                    & 0x8000)
                                    != 0
                            };
                            let cap_ms = if lbutton_down { 3200 } else { 520 };
                            if yielded_ms >= cap_ms {
                                break;
                            }
                            tokio::time::sleep(std::time::Duration::from_millis(40)).await;
                            yielded_ms += 40;
                        }
                    }

                    let target_pt = match action {
                        CanonicalAction::Click { point, .. } => Some(*point),
                        CanonicalAction::TypeText {
                            point: Some(pt), ..
                        } => Some(*pt),
                        CanonicalAction::Drag { from, to } => {
                            if point_hits_physical_rect(*from, screen_sz, pod_rect) {
                                Some(*from)
                            } else if point_hits_physical_rect(*to, screen_sz, pod_rect) {
                                Some(*to)
                            } else {
                                None
                            }
                        }
                        _ => None,
                    };
                    if let Some(pt) = target_pt {
                        if point_hits_physical_rect(pt, screen_sz, pod_rect) {
                            return Ok(HostActionOutcome::Executed(
                                "blocked_self_click_on_copilot_hud: target coordinate overlaps the bottom-right Copilot floating window; interact with the target app outside that masked region or use a keyboard shortcut".to_string(),
                            ));
                        }
                    }
                }
            }
        }
        if let Some(fx_win) = a.get_webview_window(DESKTOP_FX_WINDOW) {
            let was_hidden = !fx_win.is_visible().unwrap_or(false);
            set_desktop_fx_visible_no_activate(&fx_win, true);
            if was_hidden {
                // Give WebView2 compositor a single beat to wake before firing the first Glide event
                tokio::time::sleep(std::time::Duration::from_millis(55)).await;
            }
        }
    }

    let act = action.clone();
    match act {
        CanonicalAction::Screenshot => Ok(HostActionOutcome::Executed(
            "captured_desktop_frame".to_string(),
        )),
        CanonicalAction::Wait { ms } => {
            let capped = ms.min(5000);
            let mut waited = 0u64;
            while waited < capped {
                if abort_signal
                    .as_ref()
                    .is_some_and(|f| f.load(Ordering::SeqCst))
                {
                    emit_fx(app, DesktopFxEvent::Clear);
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                let slice = (capped - waited).min(50);
                tokio::time::sleep(std::time::Duration::from_millis(slice)).await;
                waited += slice;
            }
            Ok(HostActionOutcome::Executed(format!("waited_{ms}ms")))
        }
        CanonicalAction::InspectRegion {
            top_left,
            bottom_right,
        } => {
            if let Some(a) = app {
                let center = ViewportPoint::clamped(
                    (top_left.u + bottom_right.u) * 0.5,
                    (top_left.v + bottom_right.v) * 0.5,
                );
                show_desktop_lens_shutter(a, center, 560);
            }
            tokio::task::spawn_blocking(move || crop_desktop_region(&raw, top_left, bottom_right))
                .await
                .map_err(|e| format!("Desktop crop task panicked: {e}"))?
        }
        other => {
            let app_cloned = app.cloned();
            let res = tokio::task::spawn_blocking(move || {
                perform_win32_input(
                    app_cloned.as_ref(),
                    &other,
                    tempo,
                    abort_signal.as_deref(),
                    hwnd,
                )
            })
            .await
            .map_err(|e| format!("Desktop input task panicked: {e}"))??;

            if matches!(res, HostActionOutcome::Executed(_)) {
                let post_wait = tempo.post_click_ripple_ms().max(120);
                tokio::time::sleep(std::time::Duration::from_millis(post_wait)).await;
            }
            Ok(res)
        }
    }
}

fn crop_desktop_region(
    raw: &image::RgbaImage,
    tl: ViewportPoint,
    br: ViewportPoint,
) -> Result<HostActionOutcome, String> {
    let (w, h) = (raw.width(), raw.height());
    let x1 = ((tl.u.min(br.u) * f64::from(w)).floor() as u32).min(w.saturating_sub(1));
    let y1 = ((tl.v.min(br.v) * f64::from(h)).floor() as u32).min(h.saturating_sub(1));
    let x2 = ((tl.u.max(br.u) * f64::from(w)).ceil() as u32)
        .clamp(x1.saturating_add(16), w)
        .min(w);
    let y2 = ((tl.v.max(br.v) * f64::from(h)).ceil() as u32)
        .clamp(y1.saturating_add(16), h)
        .min(h);
    let cw = (x2 - x1).max(1);
    let ch = (y2 - y1).max(1);
    let sub = raw.view(x1, y1, cw, ch).to_image();
    let mut png_buf = Cursor::new(Vec::with_capacity(64 * 1024));
    sub.write_to(&mut png_buf, image::ImageFormat::Png)
        .map_err(|e| format!("Encode region crop PNG failed: {e}"))?;
    let crop_b64 = base64::engine::general_purpose::STANDARD.encode(png_buf.into_inner());
    Ok(HostActionOutcome::RegionCropped {
        note: format!("cropped_native_region({x1},{y1},{cw}x{ch})"),
        crop_b64,
    })
}

/// Unified physical primary monitor dimensions (`DESKTOPHORZRES x DESKTOPVERTRES`) shared
/// by both screen capture and `GetCursorPos()` normalization to prevent high-DPI drift.
#[cfg(target_os = "windows")]
fn primary_monitor_physical_size() -> Result<(i32, i32), String> {
    use windows_sys::Win32::Graphics::Gdi::{
        GetDC, GetDeviceCaps, ReleaseDC, DESKTOPHORZRES, DESKTOPVERTRES,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    unsafe {
        let hdc = GetDC(std::ptr::null_mut());
        let (mut w, mut h) = if !hdc.is_null() {
            let pw = GetDeviceCaps(hdc, DESKTOPHORZRES as i32);
            let ph = GetDeviceCaps(hdc, DESKTOPVERTRES as i32);
            ReleaseDC(std::ptr::null_mut(), hdc);
            (pw, ph)
        } else {
            (0, 0)
        };
        if w <= 0 || h <= 0 {
            w = GetSystemMetrics(SM_CXSCREEN);
            h = GetSystemMetrics(SM_CYSCREEN);
        }
        if w <= 0 || h <= 0 {
            return Err("Invalid desktop screen dimensions".to_string());
        }
        Ok((w, h))
    }
}

#[cfg(target_os = "windows")]
fn capture_primary_monitor_png_with_mask(
    mask_rect_px: Option<(i32, i32, i32, i32)>,
    encode_png: bool,
) -> Result<ObservationFrame, String> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };

    let (hwnd, fg_title) = foreground_window_signature();
    let (phys_w, phys_h) = primary_monitor_physical_size()?;

    unsafe {
        let hdc_screen = GetDC(std::ptr::null_mut());
        if hdc_screen.is_null() {
            return Err("Win32 GetDC(NULL) failed".to_string());
        }

        let hdc_mem = CreateCompatibleDC(hdc_screen);
        let hbitmap = CreateCompatibleBitmap(hdc_screen, phys_w, phys_h);
        if hdc_mem.is_null() || hbitmap.is_null() {
            if !hbitmap.is_null() {
                DeleteObject(hbitmap);
            }
            if !hdc_mem.is_null() {
                DeleteDC(hdc_mem);
            }
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            return Err("CreateCompatibleDC/Bitmap failed".to_string());
        }

        let old_obj = SelectObject(hdc_mem, hbitmap);
        let blt_ok = BitBlt(hdc_mem, 0, 0, phys_w, phys_h, hdc_screen, 0, 0, SRCCOPY);
        if blt_ok == 0 {
            SelectObject(hdc_mem, old_obj);
            DeleteObject(hbitmap);
            DeleteDC(hdc_mem);
            ReleaseDC(std::ptr::null_mut(), hdc_screen);
            return Err("Win32 BitBlt failed".to_string());
        }

        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: phys_w,
                biHeight: -phys_h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                biSizeImage: 0,
                biXPelsPerMeter: 0,
                biYPelsPerMeter: 0,
                biClrUsed: 0,
                biClrImportant: 0,
            },
            bmiColors: [std::mem::zeroed()],
        };

        let mut bgra = vec![0u8; (phys_w as usize) * (phys_h as usize) * 4];
        let lines = GetDIBits(
            hdc_mem,
            hbitmap,
            0,
            phys_h as u32,
            bgra.as_mut_ptr() as *mut _,
            &mut bmi,
            DIB_RGB_COLORS,
        );

        SelectObject(hdc_mem, old_obj);
        DeleteObject(hbitmap);
        DeleteDC(hdc_mem);
        ReleaseDC(std::ptr::null_mut(), hdc_screen);

        if lines == 0 {
            return Err("Win32 GetDIBits returned 0 scanlines".to_string());
        }

        for px in bgra.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }

        let mut raw_img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_raw(phys_w as u32, phys_h as u32, bgra)
                .ok_or_else(|| "Construct RGBA ImageBuffer failed".to_string())?;

        if let Some(rect) = mask_rect_px {
            apply_offscreen_pod_mask(&mut raw_img, rect);
        }
        if let Some([u0, v0, u1, v1]) = active_chalkboard_rect_slot().lock().ok().and_then(|g| *g) {
            let cx = (u0 * f64::from(phys_w)).floor() as i32;
            let cy = (v0 * f64::from(phys_h)).floor() as i32;
            let cw = ((u1 - u0).max(0.05) * f64::from(phys_w)).ceil() as i32;
            let ch = ((v1 - v0).max(0.05) * f64::from(phys_h)).ceil() as i32;
            apply_offscreen_pod_mask(&mut raw_img, (cx, cy, cw, ch));
        }

        let resized = if encode_png && (phys_w as u32) > MAX_UPLOAD_WIDTH {
            let target_h =
                ((phys_h as f64) * (MAX_UPLOAD_WIDTH as f64) / (phys_w as f64)).round() as u32;
            Some(image::imageops::resize(
                &raw_img,
                MAX_UPLOAD_WIDTH,
                target_h.max(1),
                FilterType::Triangle,
            ))
        } else {
            None
        };

        let final_img = resized.as_ref().unwrap_or(&raw_img);
        let (out_w, out_h) = (final_img.width(), final_img.height());
        let b64 = if encode_png {
            let mut png_bytes = Cursor::new(Vec::with_capacity(256 * 1024));
            final_img
                .write_to(&mut png_bytes, image::ImageFormat::Png)
                .map_err(|e| format!("Encode desktop PNG failed: {e}"))?;
            Some(base64::engine::general_purpose::STANDARD.encode(png_bytes.into_inner()))
        } else {
            None
        };

        let focus_hint = try_read_desktop_uia_focus_fast(hwnd);

        Ok(ObservationFrame {
            target: Some(ObservationTarget::Desktop {
                hwnd,
                application: if encode_png {
                    application_name(hwnd)
                } else {
                    None
                },
                raw: Arc::new(raw_img),
            }),
            screenshot_b64: b64,
            image_width: out_w,
            image_height: out_h,
            current_url: Some(format!("desktop://primary-monitor/{phys_w}x{phys_h}")),
            window_title: fg_title.clone(),
            tabs_summary: None,
            scroll_summary: None,
            focused_element: focus_hint,
            foreground_window: fg_title,
            a11y_snapshot: None,
            region_crop_b64: None,
            extracted_content: None,
            gate_detected: None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GlideResult {
    Arrived,
    Aborted,
}

#[cfg(target_os = "windows")]
fn perform_win32_input(
    app: Option<&AppHandle>,
    action: &CanonicalAction,
    tempo: ActionTempo,
    abort: Option<&AtomicBool>,
    _hwnd: isize,
) -> Result<HostActionOutcome, String> {
    let is_aborted = || abort.is_some_and(|f| f.load(Ordering::SeqCst));
    if is_aborted() {
        emit_fx(app, DesktopFxEvent::Clear);
        return Ok(HostActionOutcome::InterruptedByPause);
    }

    let badge = action.human_badge();

    match action {
        CanonicalAction::Click {
            point,
            button,
            double,
            modifiers,
        } => {
            if glide_cursor_minimum_jerk(app, *point, 8, tempo, &badge, true, abort)?
                == GlideResult::Aborted
            {
                emit_fx(app, DesktopFxEvent::Clear);
                return Ok(HostActionOutcome::InterruptedByPause);
            }
            let btn_name = match button {
                MouseButton::Right => "right",
                MouseButton::Middle => "middle",
                _ => "left",
            }
            .to_string();
            emit_fx(
                app,
                DesktopFxEvent::Ripple {
                    point: [point.u, point.v],
                    button: btn_name,
                    double: *double,
                },
            );

            std::thread::sleep(std::time::Duration::from_millis(24));
            if is_aborted() {
                return Ok(HostActionOutcome::InterruptedByPause);
            }
            win32_modifiers_down(modifiers)?;
            let click_res = win32_mouse_click(*button).and_then(|()| {
                if *double {
                    std::thread::sleep(std::time::Duration::from_millis(62));
                    if is_aborted() {
                        return Ok(());
                    }
                    win32_mouse_click(*button)
                } else {
                    Ok(())
                }
            });
            let _ = win32_modifiers_up(modifiers);
            click_res?;
            Ok(HostActionOutcome::Executed(format!(
                "desktop_smooth_click({:.1}%,{:.1}%)",
                point.u * 100.0,
                point.v * 100.0
            )))
        }
        CanonicalAction::Move { point } => {
            if glide_cursor_minimum_jerk(app, *point, 8, tempo, &badge, false, abort)?
                == GlideResult::Aborted
            {
                emit_fx(app, DesktopFxEvent::Clear);
                return Ok(HostActionOutcome::InterruptedByPause);
            }
            Ok(HostActionOutcome::Executed(format!(
                "desktop_smooth_move({:.1}%,{:.1}%)",
                point.u * 100.0,
                point.v * 100.0
            )))
        }
        CanonicalAction::Drag { from, to } => {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
            };
            if glide_cursor_minimum_jerk(app, *from, 8, tempo, "定位拖拽起点...", true, abort)?
                == GlideResult::Aborted
            {
                emit_fx(app, DesktopFxEvent::Clear);
                return Ok(HostActionOutcome::InterruptedByPause);
            }
            std::thread::sleep(std::time::Duration::from_millis(38));
            if is_aborted() {
                return Ok(HostActionOutcome::InterruptedByPause);
            }
            win32_mouse_flag(MOUSEEVENTF_LEFTDOWN, 0)?;
            std::thread::sleep(std::time::Duration::from_millis(38));

            let drag_frames = match tempo {
                ActionTempo::Showcase => 48,
                ActionTempo::Brisk => 26,
                ActionTempo::Turbo => 10,
            };
            let drag_duration_ms = (drag_frames as u64) * 9;
            emit_fx(
                app,
                DesktopFxEvent::Drag {
                    from: [from.u, from.v],
                    to: [to.u, to.v],
                    duration_ms: drag_duration_ms,
                    badge: badge.clone(),
                },
            );

            let drag_pts = sample_minimum_jerk_arc(*from, *to, drag_frames);
            for pt in drag_pts {
                if is_aborted() {
                    let _ = win32_mouse_flag(MOUSEEVENTF_LEFTUP, 0);
                    emit_fx(app, DesktopFxEvent::Clear);
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                win32_move_abs(pt)?;
                std::thread::sleep(std::time::Duration::from_millis(9));
            }
            std::thread::sleep(std::time::Duration::from_millis(55));
            win32_mouse_flag(MOUSEEVENTF_LEFTUP, 0)?;
            emit_fx(
                app,
                DesktopFxEvent::Ripple {
                    point: [to.u, to.v],
                    button: "left".to_string(),
                    double: false,
                },
            );
            Ok(HostActionOutcome::Executed(format!(
                "desktop_smooth_drag_{drag_frames}frames"
            )))
        }
        CanonicalAction::Scroll { point, delta_y, .. } => {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_WHEEL;
            if glide_cursor_minimum_jerk(app, *point, 8, tempo, &badge, false, abort)?
                == GlideResult::Aborted
            {
                emit_fx(app, DesktopFxEvent::Clear);
                return Ok(HostActionOutcome::InterruptedByPause);
            }
            emit_fx(
                app,
                DesktopFxEvent::Scroll {
                    point: [point.u, point.v],
                    delta_y: *delta_y,
                },
            );
            let total_wheel = (-(*delta_y)).clamp(-2400, 2400);
            let ticks = if tempo == ActionTempo::Showcase { 6 } else { 3 };
            let per_tick = total_wheel / ticks;
            for i in 0..ticks {
                if is_aborted() {
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                let amt = if i + 1 == ticks {
                    total_wheel - per_tick * (ticks - 1)
                } else {
                    per_tick
                };
                win32_mouse_flag(MOUSEEVENTF_WHEEL, amt as u32)?;
                std::thread::sleep(std::time::Duration::from_millis(42));
            }
            Ok(HostActionOutcome::Executed(format!(
                "desktop_smooth_scroll(dy={delta_y})"
            )))
        }
        CanonicalAction::TypeText {
            text,
            point,
            clear_first,
            press_enter,
        } => {
            if let Some(pt) = point {
                if glide_cursor_minimum_jerk(app, *pt, 8, tempo, &badge, true, abort)?
                    == GlideResult::Aborted
                {
                    emit_fx(app, DesktopFxEvent::Clear);
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                emit_fx(
                    app,
                    DesktopFxEvent::Ripple {
                        point: [pt.u, pt.v],
                        button: "left".to_string(),
                        double: false,
                    },
                );
                std::thread::sleep(std::time::Duration::from_millis(26));
                if is_aborted() {
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                win32_mouse_click(MouseButton::Left)?;
                std::thread::sleep(std::time::Duration::from_millis(75));
            }
            let preview: String = text.chars().take(26).collect();
            emit_fx(
                app,
                DesktopFxEvent::KeyToast {
                    label: format!(
                        "⌨ 键入 \"{preview}\"{}",
                        if *press_enter { " ↵" } else { "" }
                    ),
                },
            );
            if *clear_first {
                if is_aborted() {
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                win32_key_combo(&["CTRL".to_string(), "A".to_string()])?;
                std::thread::sleep(std::time::Duration::from_millis(25));
                if is_aborted() {
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                win32_key_combo(&["BACKSPACE".to_string()])?;
            }
            if !win32_type_unicode_paced(text, tempo, is_aborted)? {
                return Ok(HostActionOutcome::InterruptedByPause);
            }
            if *press_enter && !is_aborted() {
                std::thread::sleep(std::time::Duration::from_millis(55));
                if is_aborted() {
                    return Ok(HostActionOutcome::InterruptedByPause);
                }
                win32_key_combo(&["ENTER".to_string()])?;
            }
            Ok(HostActionOutcome::Executed(format!(
                "desktop_typed(len={})",
                text.chars().count()
            )))
        }
        CanonicalAction::PressKeys { keys } => {
            emit_fx(
                app,
                DesktopFxEvent::KeyToast {
                    label: format!("⌘ {}", keys.join(" + ")),
                },
            );
            if is_aborted() {
                return Ok(HostActionOutcome::InterruptedByPause);
            }
            win32_key_combo(keys)?;
            Ok(HostActionOutcome::Executed(format!(
                "desktop_keys({:?})",
                keys
            )))
        }
        other => Ok(HostActionOutcome::Executed(format!(
            "desktop_noop({})",
            other.human_badge()
        ))),
    }
}

/// Smoothly glides cursor from current physical screen position to `target` using Minimum-Jerk
/// quintic curve scaled by `ActionTempo`, broadcasting synchronized aurora comet telemetry to `desktop-fx`.
#[cfg(target_os = "windows")]
fn glide_cursor_minimum_jerk(
    app: Option<&AppHandle>,
    target: ViewportPoint,
    frame_ms: u64,
    tempo: ActionTempo,
    badge: &str,
    will_click: bool,
    abort: Option<&AtomicBool>,
) -> Result<GlideResult, String> {
    let start = win32_current_normalized_pos().unwrap_or(ViewportPoint::clamped(0.5, 0.5));
    let dist = ((target.u - start.u).powi(2) + (target.v - start.v).powi(2)).sqrt();
    if dist < 0.004 {
        win32_move_abs(target)?;
        return Ok(GlideResult::Arrived);
    }

    let (min_ms, max_ms) = tempo.desktop_glide_range_ms();
    let duration_ms = (min_ms + (max_ms - min_ms) * (dist / 0.80).min(1.0)).clamp(min_ms, max_ms);
    let steps = ((duration_ms / (frame_ms.max(4) as f64)).round() as usize).clamp(10, 92);
    let actual_duration_ms = (steps as u64) * frame_ms;

    emit_fx(
        app,
        DesktopFxEvent::Glide {
            from: [start.u, start.v],
            to: [target.u, target.v],
            duration_ms: actual_duration_ms,
            badge: badge.to_string(),
            will_click,
        },
    );

    let waypoints = sample_minimum_jerk_arc(start, target, steps);
    for pt in waypoints {
        if abort.is_some_and(|f| f.load(Ordering::SeqCst)) {
            return Ok(GlideResult::Aborted);
        }
        win32_move_abs(pt)?;
        std::thread::sleep(std::time::Duration::from_millis(frame_ms));
    }
    Ok(GlideResult::Arrived)
}

#[cfg(target_os = "windows")]
pub fn win32_raw_cursor_pos() -> Option<(i32, i32)> {
    win32_get_cursor_pos()
}

#[cfg(not(target_os = "windows"))]
pub fn win32_raw_cursor_pos() -> Option<(i32, i32)> {
    None
}

#[cfg(target_os = "windows")]
pub fn current_desktop_cursor_uv() -> Option<ViewportPoint> {
    win32_current_normalized_pos()
}

#[cfg(not(target_os = "windows"))]
pub fn current_desktop_cursor_uv() -> Option<ViewportPoint> {
    None
}

/// Non-intrusively illuminate a target coordinate on the click-through `desktop-fx` overlay
/// ("指给我看，别替我点") without moving the user's physical mouse or clicking anything!
pub fn show_desktop_spotlight(
    app: &AppHandle,
    point: ViewportPoint,
    label: &str,
    duration_ms: u64,
) {
    show_desktop_spotlight_steps(
        app,
        vec![SpotlightStep {
            point: [point.u.clamp(0.01, 0.99), point.v.clamp(0.01, 0.99)],
            end_point: None,
            style: SpotlightStyle::Ring,
            tone: SpotlightTone::Info,
            pre_revealed: false,
            step_num: None,
            label: label.to_string(),
        }],
        duration_ms,
    );
}

/// Non-intrusively display 1..8 numbered aurora spotlight waypoints (`① → … → ⑧`) on `desktop-fx`
/// with zero mouse movement, zero click side-effects, and `SW_SHOWNOACTIVATE` focus preservation.
pub fn show_desktop_spotlight_steps(app: &AppHandle, steps: Vec<SpotlightStep>, duration_ms: u64) {
    show_desktop_spotlight_steps_ext(app, steps, duration_ms, false);
}

pub fn show_desktop_spotlight_steps_ext(
    app: &AppHandle,
    steps: Vec<SpotlightStep>,
    duration_ms: u64,
    pinned_for_gate: bool,
) {
    if steps.is_empty() {
        return;
    }
    let max_cap = if pinned_for_gate { 180_000 } else { 45_000 };
    let clamped_dur = duration_ms.clamp(1_500, max_cap);

    // Record padded normalized rectangles `[u0, v0, u1, v1]` for spotlight-immune background scene hashing
    let padded_rects: Vec<[f64; 4]> = steps
        .iter()
        .map(|s| {
            let (u_min, u_max, v_min, v_max) = match s.end_point {
                Some([eu, ev]) => (
                    s.point[0].min(eu),
                    s.point[0].max(eu),
                    s.point[1].min(ev),
                    s.point[1].max(ev),
                ),
                None => (s.point[0], s.point[0], s.point[1], s.point[1]),
            };
            [
                (u_min - 0.11).max(0.0),
                (v_min - 0.10).max(0.0),
                (u_max + 0.13).min(1.0),
                (v_max + 0.10).min(1.0),
            ]
        })
        .collect();
    if let Ok(mut g) = active_spotlight_rects_slot().lock() {
        *g = padded_rects;
    }
    let seq = DESKTOP_SPOTLIGHT_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    DESKTOP_SPOTLIGHT_PINNED_GATE.store(pinned_for_gate, Ordering::SeqCst);
    DESKTOP_SPOTLIGHT_ACTIVE.store(true, Ordering::SeqCst);

    if let Some(fx_win) = app.get_webview_window(DESKTOP_FX_WINDOW) {
        set_desktop_fx_visible_no_activate(&fx_win, true);
    }
    emit_fx(
        Some(app),
        DesktopFxEvent::SpotlightSteps {
            steps,
            duration_ms: clamped_dur,
            pinned_for_gate,
        },
    );
    schedule_ephemeral_desktop_fx_hide(app, clamped_dur + 460);

    if !pinned_for_gate {
        spawn_desktop_spotlight_interaction_watcher(app.clone(), seq, clamped_dur);
    }
}

/// Extend active desktop spotlight hold while Live Copilot is speaking or delegating (`WP72`).
pub fn extend_desktop_spotlight_hold(app: &AppHandle, hold_ms: u64) {
    if !DESKTOP_SPOTLIGHT_ACTIVE.load(Ordering::SeqCst) {
        return;
    }
    let clamped = hold_ms.clamp(1_500, 45_000);
    emit_fx(
        Some(app),
        DesktopFxEvent::SpotlightHold { hold_ms: clamped },
    );
    schedule_ephemeral_desktop_fx_hide(app, clamped + 460);
}

/// Smoothly fade out any active desktop spotlight (`220ms`) when CUA acts, user clicks/presses Esc,
/// or target desktop window/content changes (`WP72`).
pub fn dismiss_desktop_spotlight_gracefully(app: &AppHandle) {
    if DESKTOP_SPOTLIGHT_ACTIVE.swap(false, Ordering::SeqCst) {
        DESKTOP_SPOTLIGHT_PINNED_GATE.store(false, Ordering::SeqCst);
        DESKTOP_SPOTLIGHT_SEQ.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut g) = active_spotlight_rects_slot().lock() {
            g.clear();
        }
        emit_fx(Some(app), DesktopFxEvent::SpotlightDismiss);
        schedule_ephemeral_desktop_fx_hide(app, 320);
    }
}

pub fn is_desktop_spotlight_active_unpinned() -> bool {
    DESKTOP_SPOTLIGHT_ACTIVE.load(Ordering::SeqCst)
        && !DESKTOP_SPOTLIGHT_PINNED_GATE.load(Ordering::SeqCst)
}

/// Compute a quantized background content hash over pixels STRICTLY OUTSIDE active spotlight
/// rectangles and `copilot-pod` so OBS-visible breathing glow (`WDA_NONE`) never self-dismisses
/// while scrolling a PDF/editor immediately dismisses stale annotations (`WP72`).
pub fn compute_spotlight_excluded_desktop_hash(
    img: &ImageBuffer<Rgba<u8>, Vec<u8>>,
    mask_rect_px: Option<(i32, i32, i32, i32)>,
) -> Option<u64> {
    if !is_desktop_spotlight_active_unpinned() {
        return None;
    }
    let rects = active_spotlight_rects_slot().lock().ok()?.clone();
    let chalk_rect = active_chalkboard_rect_slot().lock().ok().and_then(|g| *g);
    let (w, h) = (img.width(), img.height());
    if w < 64 || h < 64 {
        return None;
    }
    let mut hasher = DefaultHasher::new();
    let mut kept = 0usize;
    for gy in 1..18u32 {
        let v = f64::from(gy) / 18.0;
        let py = ((v * f64::from(h - 1)).round() as u32).min(h - 1);
        for gx in 1..28u32 {
            let u = f64::from(gx) / 28.0;
            let px = ((u * f64::from(w - 1)).round() as u32).min(w - 1);
            if let Some((rx, ry, rw, rh)) = mask_rect_px {
                let ipx = px as i32;
                let ipy = py as i32;
                if ipx >= rx - 8 && ipx <= rx + rw + 8 && ipy >= ry - 8 && ipy <= ry + rh + 8 {
                    continue;
                }
            }
            if rects
                .iter()
                .any(|r| u >= r[0] && v >= r[1] && u <= r[2] && v <= r[3])
                || chalk_rect.is_some_and(|r| u >= r[0] && v >= r[1] && u <= r[2] && v <= r[3])
            {
                continue;
            }
            let p = img.get_pixel(px, py);
            (gx, gy, p[0] >> 4, p[1] >> 4, p[2] >> 4).hash(&mut hasher);
            kept += 1;
        }
    }
    (kept >= 32).then(|| hasher.finish())
}

#[cfg(target_os = "windows")]
fn win32_window_rect(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowRect, IsWindow};
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let raw = hwnd as windows_sys::Win32::Foundation::HWND;
        if IsWindow(raw) == 0 {
            return None;
        }
        let mut r = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(raw, &mut r) != 0 {
            Some((r.left, r.top, r.right - r.left, r.bottom - r.top))
        } else {
            None
        }
    }
}

#[cfg(target_os = "windows")]
fn win32_key_down(vk: i32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    (unsafe { GetAsyncKeyState(vk) } as u16 & 0x8000) != 0
}

fn spawn_desktop_spotlight_interaction_watcher(app: AppHandle, seq: u64, initial_dur_ms: u64) {
    #[cfg(target_os = "windows")]
    tauri::async_runtime::spawn(async move {
        let started = std::time::Instant::now();
        let (base_hwnd, _) = foreground_window_signature();
        let base_rect = win32_window_rect(base_hwnd);
        let max_lifetime = std::time::Duration::from_millis(initial_dur_ms.max(45_000) + 1_000);

        loop {
            tokio::time::sleep(std::time::Duration::from_millis(180)).await;
            if !DESKTOP_SPOTLIGHT_ACTIVE.load(Ordering::SeqCst)
                || DESKTOP_SPOTLIGHT_SEQ.load(Ordering::SeqCst) != seq
                || started.elapsed() > max_lifetime
            {
                if DESKTOP_SPOTLIGHT_SEQ.load(Ordering::SeqCst) == seq
                    && started.elapsed() > max_lifetime
                {
                    DESKTOP_SPOTLIGHT_ACTIVE.store(false, Ordering::SeqCst);
                }
                break;
            }
            if DESKTOP_ACTIVE_ACTIONS.load(Ordering::SeqCst) > 0 || win32_key_down(0x1B) {
                dismiss_desktop_spotlight_gracefully(&app);
                break;
            }
            if started.elapsed() >= std::time::Duration::from_millis(420)
                && (win32_key_down(0x01) || win32_key_down(0x02))
            {
                let click_inside_pod = win32_get_cursor_pos().is_some_and(|(cx, cy)| {
                    app.get_webview_window(COPILOT_WINDOW)
                        .and_then(|pod| copilot_physical_rect_on_primary(&pod))
                        .is_some_and(|(rx, ry, rw, rh)| {
                            cx >= rx && cx <= rx + rw && cy >= ry && cy <= ry + rh
                        })
                });
                if !click_inside_pod {
                    tokio::time::sleep(std::time::Duration::from_millis(140)).await;
                    dismiss_desktop_spotlight_gracefully(&app);
                    break;
                }
            }
            let (now_hwnd, _) = foreground_window_signature();
            if base_hwnd != 0
                && now_hwnd != 0
                && now_hwnd != base_hwnd
                && !is_own_process_hwnd(now_hwnd)
                && !is_own_process_hwnd(base_hwnd)
            {
                dismiss_desktop_spotlight_gracefully(&app);
                break;
            }
            if let (Some((bx, by, bw, bh)), Some((nx, ny, nw, nh))) =
                (base_rect, win32_window_rect(base_hwnd))
            {
                if (nx - bx).abs() > 18
                    || (ny - by).abs() > 18
                    || (nw - bw).abs() > 18
                    || (nh - bh).abs() > 18
                {
                    dismiss_desktop_spotlight_gracefully(&app);
                    break;
                }
            }
        }
    });
    #[cfg(not(target_os = "windows"))]
    let _ = (app, seq, initial_dur_ms);
}

/// Flash a subtle `680ms` converging cyan micro-lens viewfinder bracket around `point` on `desktop-fx`
/// right after capturing a `1:1` cursor closeup so the user visually knows what the AI just inspected!
pub fn show_desktop_lens_shutter(app: &AppHandle, point: ViewportPoint, duration_ms: u64) {
    let clamped_dur = duration_ms.clamp(380, 1500);
    if let Some(fx_win) = app.get_webview_window(DESKTOP_FX_WINDOW) {
        set_desktop_fx_visible_no_activate(&fx_win, true);
    }
    emit_fx(
        Some(app),
        DesktopFxEvent::LensShutter {
            point: [point.u.clamp(0.01, 0.99), point.v.clamp(0.01, 0.99)],
            duration_ms: clamped_dur,
        },
    );
    schedule_ephemeral_desktop_fx_hide(app, clamped_dur + 260);
}

/// Draw a high-contrast, downscale-resilient Cyan-White Double-Ring Cursor Beacon onto a
/// Live Screen Co-Work video frame so `gpt-live-1.2` / `gemini-live-duplex-1` sees where the user points.
pub fn draw_user_cursor_beacon(img: &mut ImageBuffer<Rgba<u8>, Vec<u8>>, pt: ViewportPoint) {
    let (w, h) = (img.width() as i32, img.height() as i32);
    if w <= 8 || h <= 8 {
        return;
    }
    let cx = (pt.u.clamp(0.0, 1.0) * f64::from(w - 1)).round() as i32;
    let cy = (pt.v.clamp(0.0, 1.0) * f64::from(h - 1)).round() as i32;

    for dy in -19i32..=19 {
        for dx in -19i32..=19 {
            let px = cx + dx;
            let py = cy + dy;
            if px < 0 || py < 0 || px >= w || py >= h {
                continue;
            }
            let r2 = dx * dx + dy * dy;
            // Dark outer contrast halo (r ~ 15.5..18.5)
            if (240..=342).contains(&r2) {
                img.put_pixel(px as u32, py as u32, Rgba([6, 10, 18, 255]));
            } else if (132..240).contains(&r2) {
                // Vivid cyan ring (r ~ 11.5..15.5)
                img.put_pixel(px as u32, py as u32, Rgba([56, 189, 248, 255]));
            } else if (95..132).contains(&r2) {
                // Crisp white inner rim (r ~ 9.7..11.5)
                img.put_pixel(px as u32, py as u32, Rgba([240, 249, 255, 255]));
            } else if r2 <= 9 {
                // Center pointer dot (r <= 3)
                img.put_pixel(px as u32, py as u32, Rgba([56, 189, 248, 255]));
            }
        }
    }
}

/// Crop a `1:1` native-pixel lossless PNG (`crop_w x crop_h`) centered around `pt`,
/// drawing an unobstructed gap reticle (`gap 6..18px`) so tiny 10px characters right under
/// the cursor tip remain 100% readable!
pub fn crop_closeup_around_point(
    img: &ImageBuffer<Rgba<u8>, Vec<u8>>,
    pt: ViewportPoint,
    crop_w: u32,
    crop_h: u32,
) -> Result<String, String> {
    crop_closeup_around_point_with_bounds(img, pt, crop_w, crop_h).map(|(b64, _)| b64)
}

/// Crop a `1:1` native-pixel lossless PNG (`crop_w x crop_h`) centered around `pt` AND return
/// its normalized `[u0, v0, uw, vh]` rectangle in full-viewport `[0..1]` space so crop-local
/// vision coordinates map back to exact full-screen spotlight overlays with zero drift (`WP68`).
pub fn crop_closeup_around_point_with_bounds(
    img: &ImageBuffer<Rgba<u8>, Vec<u8>>,
    pt: ViewportPoint,
    crop_w: u32,
    crop_h: u32,
) -> Result<(String, [f64; 4]), String> {
    let (iw, ih) = (img.width(), img.height());
    if iw == 0 || ih == 0 {
        return Err("Empty source image for cursor closeup".to_string());
    }
    let cw = crop_w.min(iw).max(16);
    let ch = crop_h.min(ih).max(16);
    let cx = (pt.u.clamp(0.0, 1.0) * f64::from(iw.saturating_sub(1))).round() as u32;
    let cy = (pt.v.clamp(0.0, 1.0) * f64::from(ih.saturating_sub(1))).round() as u32;

    let x0 = cx.saturating_sub(cw / 2).min(iw.saturating_sub(cw));
    let y0 = cy.saturating_sub(ch / 2).min(ih.saturating_sub(ch));

    let mut sub = image::imageops::crop_imm(img, x0, y0, cw, ch).to_image();
    let lcx = (cx - x0) as i32;
    let lcy = (cy - y0) as i32;

    // Draw open-center reticle ticks (leaving [-5..+5] around cursor tip completely unobstructed!)
    for d in 6i32..=18 {
        for &(ox, oy) in &[(-d, 0), (d, 0), (0, -d), (0, d)] {
            let px = lcx + ox;
            let py = lcy + oy;
            if px >= 0 && py >= 0 && px < cw as i32 && py < ch as i32 {
                sub.put_pixel(px as u32, py as u32, Rgba([56, 189, 248, 255]));
                if oy == 0 && py + 1 < ch as i32 {
                    sub.put_pixel(px as u32, (py + 1) as u32, Rgba([10, 14, 24, 255]));
                } else if ox == 0 && px + 1 < cw as i32 {
                    sub.put_pixel((px + 1) as u32, py as u32, Rgba([10, 14, 24, 255]));
                }
            }
        }
    }

    let bounds = [
        f64::from(x0) / f64::from(iw),
        f64::from(y0) / f64::from(ih),
        f64::from(cw) / f64::from(iw),
        f64::from(ch) / f64::from(ih),
    ];
    let mut out = Cursor::new(Vec::with_capacity(96 * 1024));
    sub.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("Encode 1:1 cursor closeup PNG failed: {e}"))?;
    Ok((
        base64::engine::general_purpose::STANDARD.encode(out.into_inner()),
        bounds,
    ))
}

pub async fn capture_desktop_cursor_closeup(
    mask_rect_px: Option<(i32, i32, i32, i32)>,
) -> Result<(String, ViewportPoint, Option<String>), String> {
    capture_desktop_cursor_or_hd_screen(mask_rect_px, false).await
}

/// Capture either a wide `1080x640` `1:1` native-pixel crop around the user's cursor (`full_screen_hd = false`)
/// OR a crisp `<=1920px` lossless HD full-screen PNG with cursor beacon (`full_screen_hd = true`) so multi-line
/// paragraphs, document checklists, and drag-selected blocks anywhere on the desktop are 100% legible!
pub fn capture_desktop_pixels(
    mask: Option<(i32, i32, i32, i32)>,
) -> Result<(Arc<image::RgbaImage>, Option<String>), String> {
    let obs = capture_primary_monitor_png_with_mask(mask, false)?;
    let Some(ObservationTarget::Desktop { raw, .. }) = obs.target else {
        return Err("桌面图像不可用".into());
    };
    Ok((raw, obs.foreground_window))
}

pub async fn capture_desktop_cursor_or_hd_screen(
    mask_rect_px: Option<(i32, i32, i32, i32)>,
    full_screen_hd: bool,
) -> Result<(String, ViewportPoint, Option<String>), String> {
    capture_desktop_cursor_or_hd_screen_with_bounds(mask_rect_px, full_screen_hd)
        .await
        .map(|(b64, pt, fg, _)| (b64, pt, fg))
}

pub async fn capture_desktop_cursor_or_hd_screen_with_bounds(
    mask_rect_px: Option<(i32, i32, i32, i32)>,
    full_screen_hd: bool,
) -> Result<(String, ViewportPoint, Option<String>, [f64; 4]), String> {
    tokio::task::spawn_blocking(move || {
        let (raw, fg) = capture_desktop_pixels(mask_rect_px)?;
        let pt = current_desktop_cursor_uv().unwrap_or(ViewportPoint::clamped(0.5, 0.5));
        let (png_b64, bounds) = if full_screen_hd {
            (
                encode_hd_full_frame_with_cursor(&raw, Some(pt))?,
                [0.0, 0.0, 1.0, 1.0],
            )
        } else {
            crop_closeup_around_point_with_bounds(&raw, pt, 1080, 640)?
        };
        Ok((png_b64, pt, fg, bounds))
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn encode_hd_full_frame_with_cursor(
    raw_full: &ImageBuffer<Rgba<u8>, Vec<u8>>,
    cursor_pt: Option<ViewportPoint>,
) -> Result<String, String> {
    const MAX_HD_READ_WIDTH: u32 = 1920;
    let (iw, ih) = (raw_full.width().max(1), raw_full.height().max(1));
    let mut canvas = if iw > MAX_HD_READ_WIDTH {
        let th = ((f64::from(ih) * f64::from(MAX_HD_READ_WIDTH)) / f64::from(iw)).round() as u32;
        image::imageops::resize(raw_full, MAX_HD_READ_WIDTH, th.max(1), FilterType::Triangle)
    } else {
        raw_full.clone()
    };
    if let Some(pt) = cursor_pt {
        draw_user_cursor_beacon(&mut canvas, pt);
    }
    let mut out = Cursor::new(Vec::with_capacity(256 * 1024));
    canvas
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("Encode HD full-screen PNG failed: {e}"))?;
    Ok(base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
}

pub fn sanitize_shared_snippet(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let clipped: String = trimmed.chars().take(1600).collect();
    // Redact obvious raw API keys if accidentally copied during coding
    clipped
        .split_whitespace()
        .map(|tok| {
            if (tok.starts_with("sk-") && tok.len() > 20)
                || (tok.starts_with("AIza") && tok.len() > 24)
            {
                "[REDACTED_KEY]"
            } else {
                tok
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(target_os = "windows")]
fn win32_get_cursor_pos() -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT { x: 0, y: 0 };
    let ok = unsafe { GetCursorPos(&mut pt) };
    if ok != 0 {
        Some((pt.x, pt.y))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
fn win32_current_normalized_pos() -> Option<ViewportPoint> {
    let (cx, cy) = win32_get_cursor_pos()?;
    let (pw, ph) = primary_monitor_physical_size().ok()?;
    Some(ViewportPoint::clamped(
        f64::from(cx) / f64::from(pw.max(1)),
        f64::from(cy) / f64::from(ph.max(1)),
    ))
}

#[cfg(target_os = "windows")]
fn win32_move_abs(pt: ViewportPoint) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEINPUT,
    };
    let dx = (pt.u.clamp(0.0, 1.0) * 65535.0).round() as i32;
    let dy = (pt.v.clamp(0.0, 1.0) * 65535.0).round() as i32;
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: 0,
                dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
    if sent == 0 {
        return Err("Win32 SendInput(move) returned 0".to_string());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn win32_mouse_click(btn: MouseButton) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
        MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP,
    };
    let (down, up, data) = match btn {
        MouseButton::Left => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0u32),
        MouseButton::Right => (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0u32),
        MouseButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0u32),
        MouseButton::Back => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 1u32),
        MouseButton::Forward => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, 2u32),
    };
    win32_mouse_flag(down, data)?;
    win32_mouse_flag(up, data)?;
    Ok(())
}

#[cfg(target_os = "windows")]
fn win32_mouse_flag(flags: u32, mouse_data: u32) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEINPUT,
    };
    let input = INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let sent = unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
    if sent == 0 {
        return Err("Win32 SendInput(mouse) returned 0".to_string());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn win32_type_unicode_paced(
    text: &str,
    tempo: ActionTempo,
    is_aborted: impl Fn() -> bool,
) -> Result<bool, String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    };
    let units: Vec<u16> = text.encode_utf16().collect();
    if units.is_empty() {
        return Ok(true);
    }
    let (chunk_sz, step_ms) = match tempo {
        ActionTempo::Showcase => (units.len().div_ceil(26).max(1), 46u64),
        ActionTempo::Brisk => (units.len().div_ceil(22).max(2), 22u64),
        ActionTempo::Turbo => (16usize, 4u64),
    };
    for chunk in units.chunks(chunk_sz) {
        if is_aborted() {
            return Ok(false);
        }
        let mut inputs = Vec::with_capacity(chunk.len() * 2);
        for &unit in chunk {
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            inputs.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        let sent = unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            )
        };
        if sent == 0 {
            return Err("Win32 SendInput(unicode) returned 0".to_string());
        }
        if units.len() > chunk_sz {
            std::thread::sleep(std::time::Duration::from_millis(step_ms));
        }
    }
    Ok(true)
}

#[cfg(target_os = "windows")]
fn win32_modifiers_down(mods: &[String]) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
    };
    let vks: Vec<u16> = mods.iter().filter_map(|m| map_virtual_key(m)).collect();
    for vk in vks {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn win32_modifiers_up(mods: &[String]) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    let vks: Vec<u16> = mods.iter().filter_map(|m| map_virtual_key(m)).collect();
    for vk in vks.into_iter().rev() {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        unsafe { SendInput(1, &input, std::mem::size_of::<INPUT>() as i32) };
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn win32_key_combo(keys: &[String]) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    let vks: Vec<u16> = keys.iter().filter_map(|k| map_virtual_key(k)).collect();
    if vks.is_empty() {
        return Ok(());
    }
    let mut inputs = Vec::with_capacity(vks.len() * 2);
    for &vk in &vks {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: 0,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    for &vk in vks.iter().rev() {
        inputs.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        });
    }
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent == 0 {
        return Err("Win32 SendInput(vk) returned 0".to_string());
    }
    Ok(())
}

#[cfg(target_os = "windows")]
fn map_virtual_key(raw: &str) -> Option<u16> {
    let k = raw.trim().to_ascii_uppercase();
    match k.as_str() {
        "CTRL" | "CONTROL" => Some(0x11),
        "SHIFT" => Some(0x10),
        "ALT" | "OPTION" => Some(0x12),
        "WIN" | "META" | "CMD" | "COMMAND" | "SUPER" => Some(0x5B),
        "ENTER" | "RETURN" => Some(0x0D),
        "TAB" => Some(0x09),
        "ESC" | "ESCAPE" => Some(0x1B),
        "BACKSPACE" => Some(0x08),
        "DELETE" | "DEL" => Some(0x2E),
        "SPACE" | "SPACEBAR" => Some(0x20),
        "UP" | "ARROWUP" => Some(0x26),
        "DOWN" | "ARROWDOWN" => Some(0x28),
        "LEFT" | "ARROWLEFT" => Some(0x25),
        "RIGHT" | "ARROWRIGHT" => Some(0x27),
        "HOME" => Some(0x24),
        "END" => Some(0x23),
        "PAGEUP" | "PGUP" => Some(0x21),
        "PAGEDOWN" | "PGDN" => Some(0x22),
        "F1" => Some(0x70),
        "F2" => Some(0x71),
        "F3" => Some(0x72),
        "F4" => Some(0x73),
        "F5" => Some(0x74),
        "F6" => Some(0x75),
        "F7" => Some(0x76),
        "F8" => Some(0x77),
        "F9" => Some(0x78),
        "F10" => Some(0x79),
        "F11" => Some(0x7A),
        "F12" => Some(0x7B),
        s if s.len() == 1 => {
            let b = s.as_bytes()[0];
            if b.is_ascii_uppercase() || b.is_ascii_digit() {
                Some(u16::from(b))
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(target_os = "windows")]
mod win_uia {
    use super::{
        is_own_process_hwnd, sanitize_shared_snippet, win32_get_cursor_pos,
        DesktopSelectionAndFocus,
    };
    use std::sync::{mpsc, OnceLock};
    use std::time::Duration;
    use tokio::sync::oneshot;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationTextPattern,
        UIA_TextPatternId,
    };

    struct UiaJob {
        fg_hwnd: isize,
        pod_rect: Option<(i32, i32, i32, i32)>,
        reply: oneshot::Sender<DesktopSelectionAndFocus>,
    }

    static UIA_WORKER_TX: OnceLock<mpsc::SyncSender<UiaJob>> = OnceLock::new();

    fn uia_sender() -> &'static mpsc::SyncSender<UiaJob> {
        UIA_WORKER_TX.get_or_init(|| {
            let (tx, rx) = mpsc::sync_channel::<UiaJob>(1);
            let _ = std::thread::Builder::new()
                .name("cua-desktop-uia-reader".into())
                .spawn(move || {
                    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
                    let uia_opt: Option<IUIAutomation> = unsafe {
                        CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()
                    };
                    while let Ok(job) = rx.recv() {
                        let out = match uia_opt.as_ref() {
                            Some(uia) => query_uia_once(uia, job.fg_hwnd, job.pod_rect),
                            None => DesktopSelectionAndFocus::default(),
                        };
                        let _ = job.reply.send(out);
                    }
                });
            tx
        })
    }

    fn describe_element(el: &IUIAutomationElement) -> Option<String> {
        unsafe {
            let role = el
                .CurrentLocalizedControlType()
                .ok()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let name = el
                .CurrentName()
                .ok()
                .map(|b| b.to_string())
                .unwrap_or_default();
            let r = role.trim();
            let n: String = name.trim().chars().take(72).collect();
            match (r.is_empty(), n.is_empty()) {
                (true, true) => None,
                (false, true) => Some(r.to_string()),
                (true, false) => Some(n),
                (false, false) => Some(format!("{r}: {n}")),
            }
        }
    }

    fn extract_element_selection(el: &IUIAutomationElement) -> String {
        unsafe {
            let Ok(pat) = el.GetCurrentPatternAs::<IUIAutomationTextPattern>(UIA_TextPatternId)
            else {
                return String::new();
            };
            let Ok(ranges) = pat.GetSelection() else {
                return String::new();
            };
            let len = ranges.Length().unwrap_or(0).clamp(0, 8);
            if len <= 0 {
                return String::new();
            }
            let mut pieces = Vec::new();
            for i in 0..len {
                if let Ok(r) = ranges.GetElement(i) {
                    if let Ok(bstr) = r.GetText(2400) {
                        let s = bstr.to_string();
                        if !s.trim().is_empty() {
                            pieces.push(s);
                        }
                    }
                }
            }
            sanitize_shared_snippet(&pieces.join("\n"))
        }
    }

    fn query_uia_once(
        uia: &IUIAutomation,
        fg_hwnd: isize,
        pod_rect: Option<(i32, i32, i32, i32)>,
    ) -> DesktopSelectionAndFocus {
        if fg_hwnd == 0 || is_own_process_hwnd(fg_hwnd) {
            return DesktopSelectionAndFocus::default();
        }
        let mut out = DesktopSelectionAndFocus::default();

        if let Ok(focused) = unsafe { uia.GetFocusedElement() } {
            let owner_pid = unsafe { focused.CurrentProcessId().unwrap_or(0) } as u32;
            if owner_pid != std::process::id() {
                out.focused_summary = describe_element(&focused);
                out.selected_text = extract_element_selection(&focused);
            }
        }

        if let Some((cx, cy)) = win32_get_cursor_pos() {
            let in_pod = pod_rect.is_some_and(|(rx, ry, rw, rh)| {
                cx >= rx - 4 && cx <= rx + rw + 4 && cy >= ry - 4 && cy <= ry + rh + 4
            });
            if !in_pod {
                if let Ok(hovered) = unsafe { uia.ElementFromPoint(POINT { x: cx, y: cy }) } {
                    let h_pid = unsafe { hovered.CurrentProcessId().unwrap_or(0) } as u32;
                    if h_pid != std::process::id() {
                        out.hovered_summary = describe_element(&hovered);
                        if out.selected_text.is_empty() {
                            out.selected_text = extract_element_selection(&hovered);
                        }
                    }
                }
            }
        }

        out
    }

    pub async fn read_async(pod_rect: Option<(i32, i32, i32, i32)>) -> DesktopSelectionAndFocus {
        let fg_hwnd = super::foreground_window_signature().0;
        if fg_hwnd == 0 || is_own_process_hwnd(fg_hwnd) {
            return DesktopSelectionAndFocus::default();
        }
        let (tx, rx) = oneshot::channel();
        if uia_sender()
            .try_send(UiaJob {
                fg_hwnd,
                pod_rect,
                reply: tx,
            })
            .is_err()
        {
            return DesktopSelectionAndFocus::default();
        }
        tokio::time::timeout(Duration::from_millis(120), rx)
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    pub fn read_focus_fast_sync(fg_hwnd: isize) -> Option<String> {
        if fg_hwnd == 0 || is_own_process_hwnd(fg_hwnd) {
            return None;
        }
        let (tx, rx) = oneshot::channel();
        if uia_sender()
            .try_send(UiaJob {
                fg_hwnd,
                pod_rect: None,
                reply: tx,
            })
            .is_err()
        {
            return None;
        }
        // Poll briefly (`<= 35ms`) so synchronous GDI capture never stalls on unresponsive apps
        let deadline = std::time::Instant::now() + Duration::from_millis(35);
        let mut rx = rx;
        loop {
            match rx.try_recv() {
                Ok(res) => return res.focused_summary,
                Err(oneshot::error::TryRecvError::Closed) => return None,
                Err(oneshot::error::TryRecvError::Empty) => {
                    if std::time::Instant::now() >= deadline {
                        return None;
                    }
                    std::thread::sleep(Duration::from_millis(4));
                }
            }
        }
    }
}

/// Zero-clipboard, `120ms`-bounded Windows UIAutomation reader for desktop text selection and
/// focused/hovered UI control labels (`WP78`). Never touches `OpenClipboard` or sends `Ctrl+C`.
pub async fn read_desktop_uia_selection_and_focus(
    pod_rect: Option<(i32, i32, i32, i32)>,
) -> DesktopSelectionAndFocus {
    #[cfg(target_os = "windows")]
    {
        win_uia::read_async(pod_rect).await
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pod_rect;
        DesktopSelectionAndFocus::default()
    }
}

fn try_read_desktop_uia_focus_fast(fg_hwnd: isize) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        win_uia::read_focus_fast_sync(fg_hwnd)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = fg_hwnd;
        None
    }
}

#[cfg(not(target_os = "windows"))]
fn capture_primary_monitor_png_with_mask(
    _mask_rect_px: Option<(i32, i32, i32, i32)>,
    _encode_png: bool,
) -> Result<ObservationFrame, String> {
    Err("Desktop Win32 GDI screen capture requires Windows".to_string())
}

#[cfg(not(target_os = "windows"))]
fn perform_win32_input(
    _app: Option<&AppHandle>,
    _action: &CanonicalAction,
    _tempo: ActionTempo,
    _abort: Option<&AtomicBool>,
    _hwnd: isize,
) -> Result<HostActionOutcome, String> {
    Err("Desktop Win32 SendInput requires Windows".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn win32_desktop_capture_and_region_magnifier_succeed() {
        let frame = capture_desktop_observation()
            .await
            .expect("Win32 primary monitor capture should succeed");
        assert!(frame.image_width > 0 && frame.image_width <= MAX_UPLOAD_WIDTH);
        assert!(frame.image_height > 0);
        let b64 = frame.screenshot_b64.expect("non-empty base64 PNG");
        assert!(b64.len() > 256);

        let crop_res = execute_desktop_action(
            None,
            frame.target.as_ref(),
            &CanonicalAction::InspectRegion {
                top_left: ViewportPoint::clamped(0.1, 0.1),
                bottom_right: ViewportPoint::clamped(0.4, 0.4),
            },
            ActionTempo::Showcase,
            None,
        )
        .await
        .expect("region crop from cached raw frame should succeed");
        match crop_res {
            HostActionOutcome::RegionCropped { crop_b64, .. } => assert!(crop_b64.len() > 128),
            other => panic!("Expected RegionCropped, got {other:?}"),
        }
    }

    #[test]
    fn minimum_jerk_arc_starts_smoothly_and_lands_on_exact_target() {
        let start = ViewportPoint::clamped(0.10, 0.20);
        let end = ViewportPoint::clamped(0.82, 0.74);
        let pts = sample_minimum_jerk_arc(start, end, 20);
        assert_eq!(pts.len(), 20);
        let last = pts.last().copied().unwrap();
        assert!((last.u - end.u).abs() < 1e-9);
        assert!((last.v - end.v).abs() < 1e-9);
        let d_start = ((pts[0].u - start.u).powi(2) + (pts[0].v - start.v).powi(2)).sqrt();
        let d_mid = ((pts[10].u - pts[9].u).powi(2) + (pts[10].v - pts[9].v).powi(2)).sqrt();
        assert!(d_mid > d_start * 3.0);
    }

    #[tokio::test]
    async fn pre_set_abort_signal_halts_desktop_action_with_zero_leakage() {
        let abort = Arc::new(AtomicBool::new(true));
        let out = execute_desktop_action(
            None,
            None,
            &CanonicalAction::Click {
                point: ViewportPoint::clamped(0.5, 0.5),
                button: MouseButton::Left,
                double: false,
                modifiers: Vec::new(),
            },
            ActionTempo::Showcase,
            Some(abort),
        )
        .await
        .expect("aborted click should return cleanly without Win32 error");
        assert!(
            matches!(out, HostActionOutcome::InterruptedByPause),
            "Expected InterruptedByPause, got {out:?}"
        );
    }

    #[test]
    fn cursor_beacon_and_unobstructed_1to1_closeup_crop_work() {
        let mut img = ImageBuffer::from_pixel(800, 600, Rgba([245, 247, 250, 255]));
        let pt = ViewportPoint::clamped(0.5, 0.5);
        // Crop 1:1 before beacon so exact center pixel stays untouched
        let crop_b64 =
            crop_closeup_around_point(&img, pt, 560, 360).expect("1:1 closeup crop should work");
        let raw = base64::engine::general_purpose::STANDARD
            .decode(crop_b64)
            .unwrap();
        let cropped = image::load_from_memory(&raw).unwrap().to_rgba8();
        assert_eq!(cropped.dimensions(), (560, 360));
        // Exact center pixel (280, 180) MUST remain unobstructed background!
        assert_eq!(*cropped.get_pixel(280, 180), Rgba([245, 247, 250, 255]));
        // Reticle tick at +10px MUST be painted cyan!
        assert_eq!(*cropped.get_pixel(290, 180), Rgba([56, 189, 248, 255]));

        draw_user_cursor_beacon(&mut img, pt);
        // Outer cyan ring at +13px is painted cyan
        assert_eq!(*img.get_pixel(400 + 13, 300), Rgba([56, 189, 248, 255]));
    }

    #[test]
    fn walkthrough_spotlight_steps_and_lens_shutter_events_serialize_cleanly() {
        let walk = serde_json::to_value(DesktopFxEvent::SpotlightSteps {
            steps: vec![
                SpotlightStep {
                    point: [0.2, 0.3],
                    end_point: None,
                    style: SpotlightStyle::Ring,
                    tone: SpotlightTone::Info,
                    pre_revealed: false,
                    step_num: Some(1),
                    label: "打开设置".into(),
                },
                SpotlightStep {
                    point: [0.3, 0.45],
                    end_point: Some([0.75, 0.45]),
                    style: SpotlightStyle::Underline,
                    tone: SpotlightTone::Error,
                    pre_revealed: false,
                    step_num: Some(2),
                    label: "关键报错行".into(),
                },
            ],
            duration_ms: 11000,
            pinned_for_gate: false,
        })
        .expect("serialize spotlight_steps");
        assert_eq!(walk["kind"], "spotlight_steps");
        assert_eq!(walk["steps"].as_array().unwrap().len(), 2);
        assert_eq!(walk["steps"][0]["step_num"], 1);

        let shutter = serde_json::to_value(DesktopFxEvent::LensShutter {
            point: [0.5, 0.5],
            duration_ms: 680,
        })
        .expect("serialize lens_shutter");
        assert_eq!(shutter["kind"], "lens_shutter");
        assert_eq!(shutter["duration_ms"], 680);
    }

    #[test]
    fn hd_full_frame_encoder_and_selection_redaction_work() {
        let img = ImageBuffer::from_pixel(2560, 1440, Rgba([250, 251, 253, 255]));
        let hd_b64 = encode_hd_full_frame_with_cursor(&img, Some(ViewportPoint::clamped(0.5, 0.5)))
            .expect("encode HD full frame");
        let raw = base64::engine::general_purpose::STANDARD
            .decode(hd_b64)
            .unwrap();
        let decoded = image::load_from_memory(&raw).unwrap().to_rgba8();
        assert_eq!(decoded.width(), 1920);
        assert_eq!(decoded.height(), 1080);

        let sanitized = sanitize_shared_snippet(
            "分类要求：将笔记归档至 ReadingNotes/ 目录，忽略密钥 sk-proj-AbCdEfGhIjKlMnOpQrStUv123456 与 AIzaSyDa1234567890abcdefghijklmnop",
        );
        assert!(sanitized.contains("分类要求：将笔记归档至 ReadingNotes/ 目录"));
        assert!(!sanitized.contains("sk-proj-AbCd"));
        assert!(!sanitized.contains("AIzaSyDa1234"));
        assert!(sanitized.contains("[REDACTED_KEY]"));
    }
}
