use crate::config::CaptureVisibilityMode;
use crate::desktop_host::apply_webview_window_capture_stealth;
use crate::providers::types::ExecutionMode;
use tauri::{AppHandle, LogicalPosition, LogicalSize, Manager, WebviewWindow, Window};

pub const BROWSER_MAIN_WINDOW: &str = "browser-main";
pub const BROWSER_CHROME_WEBVIEW: &str = "browser-chrome";
pub const COPILOT_WINDOW: &str = "copilot-pod";
pub const DESKTOP_FX_WINDOW: &str = "desktop-fx";

pub const DEFAULT_POD_WIDTH: f64 = 428.0;
pub const DEFAULT_POD_HEIGHT: f64 = 560.0;
pub const MIN_POD_HEIGHT: f64 = 420.0;
pub const MAX_POD_HEIGHT: f64 = 860.0;

pub const ORB_IDLE_WIDTH: f64 = 84.0;
pub const ORB_IDLE_HEIGHT: f64 = 84.0;
pub const ORB_ACTIVE_WIDTH: f64 = 304.0;
pub const ORB_ACTIVE_HEIGHT: f64 = 78.0;

/// Bind or unbind `copilot-pod` as a Win32 Owned Window (`GWLP_HWNDPARENT`) of `browser-main`.
/// - When bound in Browser mode: `copilot-pod` always floats above `browser-main`'s native WebView2
///   child HWNDs, minimizes/restores together with `browser-main`, and NEVER blocks unrelated apps
///   when the user `Alt+Tab`s away.
/// - When unbound in Desktop mode: `copilot-pod` acts as a standalone `Topmost` desktop companion.
pub fn bind_copilot_owner(pod: &WebviewWindow, owner: Option<&Window>) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowLongPtrW, SetWindowPos, GWLP_HWNDPARENT, HWND_NOTOPMOST, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        };
        let Ok(pod_hwnd_t) = pod.hwnd() else {
            return;
        };
        let pod_hwnd = pod_hwnd_t.0 as HWND;
        let owner_val: isize = owner
            .and_then(|w| w.hwnd().ok())
            .map(|h| h.0 as isize)
            .unwrap_or(0);
        unsafe {
            SetWindowLongPtrW(pod_hwnd, GWLP_HWNDPARENT, owner_val);
            SetWindowPos(
                pod_hwnd,
                HWND_NOTOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (pod, owner);
    }
}

/// Stamp `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` across `root` and every child WebView2 `HWND`
/// (`Chrome_WidgetWin_0/1`, D3D surface) so mouse clicks ALWAYS pass 100% through `desktop-fx`.
#[cfg(target_os = "windows")]
unsafe fn stamp_click_through_hwnd_tree(root: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindow, GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, GW_CHILD, GW_HWNDNEXT,
        WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };
    let mut stack = vec![root];
    while let Some(h) = stack.pop() {
        if h.is_null() {
            continue;
        }
        let cur = GetWindowLongPtrW(h, GWL_EXSTYLE);
        let flags = if h == root {
            (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as isize
        } else {
            (WS_EX_TRANSPARENT | WS_EX_NOACTIVATE) as isize
        };
        if (cur & flags) != flags {
            SetWindowLongPtrW(h, GWL_EXSTYLE, cur | flags);
        }
        let mut child = GetWindow(h, GW_CHILD);
        while !child.is_null() {
            stack.push(child);
            child = GetWindow(child, GW_HWNDNEXT);
        }
    }
}

/// Configure `desktop-fx` as a 100% mouse click-through, non-activating, taskbar-hidden
/// full-screen aurora trajectory layer (`WDA_NONE` by default so OBS/remote desktop see the comet trail!).
pub fn configure_desktop_fx_overlay(fx_win: &WebviewWindow, vis_mode: CaptureVisibilityMode) {
    let hw_stealth = vis_mode == CaptureVisibilityMode::HardwareStealth;
    let _ = apply_webview_window_capture_stealth(fx_win, hw_stealth);
    let _ = fx_win.set_ignore_cursor_events(true);
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        };
        if let Ok(hwnd_t) = fx_win.hwnd() {
            let hwnd = hwnd_t.0 as HWND;
            unsafe {
                stamp_click_through_hwnd_tree(hwnd);
                SetWindowPos(
                    hwnd,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
                );
            }
        }
    }
    sync_desktop_fx_monitor_bounds(fx_win);
}

pub fn sync_desktop_fx_monitor_bounds(fx_win: &WebviewWindow) {
    let mon = fx_win
        .primary_monitor()
        .ok()
        .flatten()
        .or_else(|| fx_win.current_monitor().ok().flatten());
    if let Some(m) = mon {
        let _ = fx_win.set_position(*m.position());
        let _ = fx_win.set_size(*m.size());
    }
}

/// Show or hide `desktop-fx` using `SW_SHOWNOACTIVATE` so it NEVER steals keyboard focus
/// from the target desktop application being controlled, and ALWAYS keeps `copilot-pod`
/// strictly above `desktop-fx` in Z-order with full child-HWND click-through enforced.
pub fn set_desktop_fx_visible_no_activate(fx_win: &WebviewWindow, visible: bool) {
    if visible {
        let _ = fx_win.set_ignore_cursor_events(true);
        sync_desktop_fx_monitor_bounds(fx_win);
    }
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, ShowWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
            SW_HIDE, SW_SHOWNOACTIVATE,
        };
        if let Ok(hwnd_t) = fx_win.hwnd() {
            let hwnd = hwnd_t.0 as HWND;
            unsafe {
                if visible {
                    stamp_click_through_hwnd_tree(hwnd);
                    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                    SetWindowPos(
                        hwnd,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    // Re-assert `copilot-pod` above `desktop-fx` whenever `copilot-pod` is topmost!
                    if let Some(pod) = fx_win.app_handle().get_webview_window(COPILOT_WINDOW) {
                        if pod.is_always_on_top().unwrap_or(false) {
                            if let Ok(pod_hwnd_t) = pod.hwnd() {
                                SetWindowPos(
                                    pod_hwnd_t.0 as HWND,
                                    HWND_TOPMOST,
                                    0,
                                    0,
                                    0,
                                    0,
                                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                                );
                            }
                        }
                    }
                } else {
                    ShowWindow(hwnd, SW_HIDE);
                }
            }
            return;
        }
    }
    if visible {
        let _ = fx_win.show();
    } else {
        let _ = fx_win.hide();
    }
}

/// Read `copilot-pod`'s current physical outer rectangle `(x, y, width, height)` when visible.
pub fn copilot_physical_rect_on_primary(pod: &WebviewWindow) -> Option<(i32, i32, i32, i32)> {
    if !pod.is_visible().unwrap_or(false) || pod.is_minimized().unwrap_or(false) {
        return None;
    }
    let pos = pod.outer_position().ok()?;
    let size = pod.outer_size().ok()?;
    if size.width == 0 || size.height == 0 || pos.x <= -20000 || pos.y <= -20000 {
        return None;
    }
    Some((pos.x, pos.y, size.width as i32, size.height as i32))
}

/// Apply capture visibility affinity (`WDA_NONE` vs `WDA_EXCLUDEFROMCAPTURE`) consistently:
/// - In `Browser` mode: ALWAYS `WDA_NONE` (browser screenshots use inner WebView2 CDP, so OBS/remote desktop
///   always see the Copilot floating window with zero downside).
/// - In `Desktop` mode: `WDA_EXCLUDEFROMCAPTURE` ONLY when user explicitly chose `HardwareStealth`;
///   `StreamFriendly` (default) uses `WDA_NONE` + off-screen Rust rect masking!
pub fn sync_capture_visibility(
    app: &AppHandle,
    mode: ExecutionMode,
    vis_mode: CaptureVisibilityMode,
) -> bool {
    let use_hw_stealth =
        mode == ExecutionMode::Desktop && vis_mode == CaptureVisibilityMode::HardwareStealth;
    let mut pod_ok = false;
    if let Some(pod) = app.get_webview_window(COPILOT_WINDOW) {
        pod_ok = apply_webview_window_capture_stealth(&pod, use_hw_stealth).unwrap_or(false);
    }
    if let Some(fx) = app.get_webview_window(DESKTOP_FX_WINDOW) {
        let _ = apply_webview_window_capture_stealth(&fx, use_hw_stealth);
    }
    use_hw_stealth && pod_ok
}

/// Gently reveal & expand `copilot-pod` in the bottom-right corner WITHOUT stealing keyboard focus
/// (`SW_SHOWNOACTIVATE`), used when a background local API/MCP bridge run hits a Login/CAPTCHA/Safety gate.
pub async fn gentle_wakeup_pod_no_activate(app: &AppHandle, was_compact: bool, pod_height: f64) {
    let Some(pod) = app.get_webview_window(COPILOT_WINDOW) else {
        return;
    };
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
        if let Ok(hwnd_t) = pod.hwnd() {
            unsafe {
                ShowWindow(hwnd_t.0 as HWND, SW_SHOWNOACTIVATE);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pod.show();
    }
    if was_compact {
        morph_copilot_orb_anchored(&pod, false, true, pod_height, true).await;
    }
}

pub fn current_logical_rect(win: &WebviewWindow) -> Option<(f64, f64, f64, f64)> {
    let scale = win.scale_factor().ok()?.max(0.5);
    let pos = win.outer_position().ok()?;
    let size = win.inner_size().ok()?;
    Some((
        pos.x as f64 / scale,
        pos.y as f64 / scale,
        size.width as f64 / scale,
        size.height as f64 / scale,
    ))
}

fn monitor_logical_bounds(win: &WebviewWindow) -> (f64, f64, f64, f64) {
    if let Some(m) = win
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| win.primary_monitor().ok().flatten())
    {
        let scale = m.scale_factor().max(0.5);
        let p = m.position();
        let s = m.size();
        (
            p.x as f64 / scale,
            p.y as f64 / scale,
            s.width as f64 / scale,
            s.height as f64 / scale,
        )
    } else {
        (0.0, 0.0, 1920.0, 1080.0)
    }
}

pub fn clamp_rect_to_monitor(
    win: &WebviewWindow,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> (f64, f64, f64, f64) {
    let (mx, my, mw, mh) = monitor_logical_bounds(win);
    let cw = w.min((mw - 20.0).max(80.0));
    let ch = h.min((mh - 56.0).max(70.0));
    let cx = x.clamp(mx + 8.0, (mx + mw - cw - 8.0).max(mx + 8.0));
    let cy = y.clamp(my + 8.0, (my + mh - ch - 48.0).max(my + 8.0));
    (cx, cy, cw, ch)
}

/// Compute default bottom-right target position for `copilot-pod` in Browser or Desktop mode.
pub fn compute_default_copilot_rect(
    app: &AppHandle,
    mode: ExecutionMode,
    target_w: f64,
    target_h: f64,
) -> (f64, f64, f64, f64) {
    let Some(pod) = app.get_webview_window(COPILOT_WINDOW) else {
        return (100.0, 100.0, target_w, target_h);
    };

    if mode == ExecutionMode::Browser {
        if let Some(br_win) = app.get_window(BROWSER_MAIN_WINDOW) {
            if let (Ok(scale), Ok(pos), Ok(size)) = (
                br_win.scale_factor(),
                br_win.outer_position(),
                br_win.outer_size(),
            ) {
                let s = scale.max(0.5);
                let bx = pos.x as f64 / s;
                let by = pos.y as f64 / s;
                let bw = size.width as f64 / s;
                let bh = size.height as f64 / s;
                let tx = bx + bw - target_w - 22.0;
                let ty = by + bh - target_h - 22.0;
                return clamp_rect_to_monitor(&pod, tx, ty, target_w, target_h);
            }
        }
    }

    let (mx, my, mw, mh) = monitor_logical_bounds(&pod);
    let tx = mx + mw - target_w - 22.0;
    let ty = my + mh - target_h - 62.0;
    clamp_rect_to_monitor(&pod, tx, ty, target_w, target_h)
}

/// Single-call atomic Win32 `SetWindowPos` moving and resizing `win` simultaneously without
/// intermediate top-left jumps or double cross-thread IPC hops.
pub fn set_window_rect_atomic(win: &WebviewWindow, lx: f64, ly: f64, lw: f64, lh: f64) {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, SWP_NOACTIVATE, SWP_NOOWNERZORDER, SWP_NOZORDER,
        };
        if let (Ok(hwnd_t), Ok(scale)) = (win.hwnd(), win.scale_factor()) {
            let s = scale.max(0.5);
            let px = (lx * s).round() as i32;
            let py = (ly * s).round() as i32;
            let pw = (lw * s).round().max(48.0) as i32;
            let ph = (lh * s).round().max(48.0) as i32;
            unsafe {
                SetWindowPos(
                    hwnd_t.0 as HWND,
                    std::ptr::null_mut(),
                    px,
                    py,
                    pw,
                    ph,
                    SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
                );
            }
            return;
        }
    }
    let _ = win.set_size(LogicalSize::new(lw, lh));
    let _ = win.set_position(LogicalPosition::new(lx, ly));
}

/// Smooth Ease-Out Cubic window position & size transition (`~125..180ms`, atomic per frame).
pub async fn animate_window_rect(
    win: &WebviewWindow,
    target: (f64, f64, f64, f64),
    duration_ms: u64,
) {
    let (tx, ty, tw, th) = clamp_rect_to_monitor(win, target.0, target.1, target.2, target.3);
    let Some((sx, sy, sw, sh)) = current_logical_rect(win) else {
        set_window_rect_atomic(win, tx, ty, tw, th);
        return;
    };

    let dist = ((tx - sx).hypot(ty - sy)) + ((tw - sw).hypot(th - sh));
    if duration_ms == 0 || dist < 4.0 {
        set_window_rect_atomic(win, tx, ty, tw, th);
        return;
    }

    let frames = ((duration_ms / 18).clamp(5, 10)) as usize;
    let step_sleep = (duration_ms / (frames as u64)).max(11);

    for i in 1..=frames {
        let t = (i as f64) / (frames as f64);
        let ease = 1.0 - (1.0 - t).powi(3);
        let cx = sx + (tx - sx) * ease;
        let cy = sy + (ty - sy) * ease;
        let cw = sw + (tw - sw) * ease;
        let ch = sh + (th - sh) * ease;
        set_window_rect_atomic(win, cx.round(), cy.round(), cw.round(), ch.round());
        if i < frames {
            tokio::time::sleep(std::time::Duration::from_millis(step_sleep)).await;
        }
    }
}

/// Smoothly transition the application between Browser Mode and Desktop Mode:
/// - Desktop Mode: hides `browser-main`, detaches `Owner`, sets `copilot-pod` `Topmost` + `WDA_EXCLUDEFROMCAPTURE`,
///   enables non-activating `desktop-fx` overlay, and smoothly glides `copilot-pod` to the bottom-right corner.
/// - Browser Mode: hides `desktop-fx`, shows `browser-main`, re-binds `copilot-pod` as Owned by `browser-main`,
///   and smoothly docks `copilot-pod` over the bottom-right of `browser-main`.
pub async fn transition_workspace_mode(
    app: &AppHandle,
    mode: ExecutionMode,
    vis_mode: CaptureVisibilityMode,
    orb_compact: bool,
    is_busy: bool,
    pod_height: f64,
    animate: bool,
) -> bool {
    let Some(pod) = app.get_webview_window(COPILOT_WINDOW) else {
        return false;
    };
    let stealth_ok = sync_capture_visibility(app, mode, vis_mode);
    let (target_w, target_h) = desired_copilot_size(orb_compact, is_busy, pod_height);

    match mode {
        ExecutionMode::Desktop => {
            bind_copilot_owner(&pod, None);
            let _ = pod.set_skip_taskbar(false);
            let _ = pod.set_always_on_top(true);
            let _ = pod.show();
            let _ = pod.unminimize();

            if let Some(br_win) = app.get_window(BROWSER_MAIN_WINDOW) {
                let _ = br_win.hide();
            }
            if let Some(fx_win) = app.get_webview_window(DESKTOP_FX_WINDOW) {
                // Keep `desktop-fx` hidden at rest in Desktop mode; `execute_desktop_action`,
                // `show_desktop_spotlight_steps`, and `show_desktop_lens_shutter` wake it on demand
                // and auto-hide it when animations complete!
                set_desktop_fx_visible_no_activate(&fx_win, false);
            }

            let target =
                compute_default_copilot_rect(app, ExecutionMode::Desktop, target_w, target_h);
            animate_window_rect(&pod, target, if animate { 165 } else { 0 }).await;
            let _ = pod.set_focus();
        }
        ExecutionMode::Browser => {
            if let Some(fx_win) = app.get_webview_window(DESKTOP_FX_WINDOW) {
                set_desktop_fx_visible_no_activate(&fx_win, false);
            }
            if let Some(br_win) = app.get_window(BROWSER_MAIN_WINDOW) {
                let _ = br_win.show();
                let _ = br_win.unminimize();
                bind_copilot_owner(&pod, Some(&br_win));
            }
            let _ = pod.set_always_on_top(false);
            let _ = pod.set_skip_taskbar(true);
            let _ = pod.show();

            let target =
                compute_default_copilot_rect(app, ExecutionMode::Browser, target_w, target_h);
            animate_window_rect(&pod, target, if animate { 210 } else { 0 }).await;
        }
    }
    stealth_ok
}

pub fn desired_copilot_size(orb_compact: bool, is_busy: bool, pod_height: f64) -> (f64, f64) {
    if orb_compact {
        if is_busy {
            (ORB_ACTIVE_WIDTH, ORB_ACTIVE_HEIGHT)
        } else {
            (ORB_IDLE_WIDTH, ORB_IDLE_HEIGHT)
        }
    } else {
        (
            DEFAULT_POD_WIDTH,
            pod_height.clamp(MIN_POD_HEIGHT, MAX_POD_HEIGHT),
        )
    }
}

/// Morph `copilot-pod` between Floating Pod and Floating Orb anchored to its current **bottom-right corner**.
pub async fn morph_copilot_orb_anchored(
    pod: &WebviewWindow,
    orb_compact: bool,
    is_busy: bool,
    pod_height: f64,
    animate: bool,
) {
    let (tw, th) = desired_copilot_size(orb_compact, is_busy, pod_height);
    if let Some((sx, sy, sw, sh)) = current_logical_rect(pod) {
        let anchor_right = sx + sw;
        let anchor_bottom = sy + sh;
        let tx = anchor_right - tw;
        let ty = anchor_bottom - th;
        animate_window_rect(pod, (tx, ty, tw, th), if animate { 135 } else { 0 }).await;
    } else {
        let _ = pod.set_size(LogicalSize::new(tw, th));
    }
}
