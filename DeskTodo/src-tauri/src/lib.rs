use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WindowEvent,
};
use tauri_plugin_opener::OpenerExt;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    id: String,
    title: String,
    content: String,
    #[serde(default = "default_color")]
    color: String,
    updated_at: u64,
}
fn default_color() -> String {
    "#8fa9f7".into()
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Cluster {
    id: String,
    name: String,
    #[serde(default)]
    icon: String,
    #[serde(default = "default_color")]
    color: String,
    notes: Vec<Note>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Workspace {
    clusters: Vec<Cluster>,
}
impl Workspace {
    fn validate(&self) -> Result<(), String> {
        if self.clusters.is_empty() {
            return Err("数据中至少需要一个 note 夹".into());
        }
        let mut ids = HashSet::new();
        for c in &self.clusters {
            if c.id.is_empty() || !ids.insert(&c.id) {
                return Err("note 夹 ID 无效或重复".into());
            }
            for n in &c.notes {
                if n.id.is_empty() || !ids.insert(&n.id) {
                    return Err("便签 ID 无效或重复".into());
                }
            }
        }
        Ok(())
    }
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppState {
    data_dir: Option<String>,
    suggested_dir: String,
    close_to_tray: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Loaded {
    data_dir: String,
    workspace: Workspace,
}
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq, Debug)]
#[serde(rename_all = "camelCase")]
struct Config {
    #[serde(default)]
    data_dir: String,
    #[serde(default)]
    close_to_tray: bool,
}
struct Session {
    path: PathBuf,
    snapshot: store::Snapshot,
}
struct StorageLock(Mutex<Option<Session>>);
struct TrayHosting(AtomicBool);
const TRAY_ID: &str = "desktodo-tray";
mod store;

fn default_true() -> bool {
    true
}
fn default_shell() -> String {
    "cmd".into()
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchItemInput {
    pub kind: String,
    pub name: String,
    pub path: String,
    #[serde(default)]
    pub args: String,
    #[serde(default = "default_shell")]
    pub shell: String,
    #[serde(default)]
    pub load_profile: bool,
    #[serde(default = "default_true")]
    pub keep_open: bool,
}

fn split_command_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(target_os = "windows")]
fn encode_windows_ansi(text: &str) -> Vec<u8> {
    extern "system" {
        fn WideCharToMultiByte(
            code_page: u32,
            dw_flags: u32,
            lp_wide_char_str: *const u16,
            cch_wide_char: i32,
            lp_multi_byte_str: *mut u8,
            cb_multi_byte: i32,
            lp_default_char: *const i8,
            lp_used_default_char: *mut i32,
        ) -> i32;
    }
    const CP_ACP: u32 = 0;
    let wide: Vec<u16> = text.encode_utf16().collect();
    if wide.is_empty() {
        return Vec::new();
    }
    unsafe {
        let len = WideCharToMultiByte(
            CP_ACP,
            0,
            wide.as_ptr(),
            wide.len() as i32,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
            std::ptr::null_mut(),
        );
        if len <= 0 {
            return text.as_bytes().to_vec();
        }
        let mut buf = vec![0u8; len as usize];
        let written = WideCharToMultiByte(
            CP_ACP,
            0,
            wide.as_ptr(),
            wide.len() as i32,
            buf.as_mut_ptr(),
            len,
            std::ptr::null(),
            std::ptr::null_mut(),
        );
        if written <= 0 {
            return text.as_bytes().to_vec();
        }
        buf.truncate(written as usize);
        buf
    }
}

#[cfg(target_os = "windows")]
fn cleanup_old_scripts(dir: &Path) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let is_old = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| now.saturating_sub(d.as_secs()) > 86_400)
                .unwrap_or(false);
            if is_old {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(target_os = "windows")]
fn launch_terminal(
    app: &AppHandle,
    command: &str,
    shell: &str,
    keep_open: bool,
    load_profile: bool,
) -> Result<(), String> {
    let lines: Vec<&str> = command
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if lines.is_empty() {
        return Err("终端命令内容不能为空".into());
    }
    let dir = std::env::temp_dir().join("desktodo-launch");
    fs::create_dir_all(&dir).map_err(|e| format!("创建临时脚本目录失败: {e}"))?;
    cleanup_old_scripts(&dir);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);

    let mut script = String::new();
    if shell.eq_ignore_ascii_case("powershell") {
        let ps_path = dir.join(format!("launch-{stamp}.ps1"));
        let mut ps = String::from("\u{feff}");
        for line in &lines {
            ps.push_str(line);
            ps.push_str("\r\n");
        }
        fs::write(&ps_path, ps).map_err(|e| format!("写入 PowerShell 脚本失败: {e}"))?;
        let profile_flag = if load_profile { "" } else { " -NoProfile" };
        script.push_str(&format!(
            "powershell{}{} -ExecutionPolicy Bypass -File \"{}\"\r\n",
            if keep_open { " -NoExit" } else { "" },
            profile_flag,
            ps_path.to_string_lossy()
        ));
    } else {
        for line in &lines {
            if line.len() >= 5 && line[..5].eq_ignore_ascii_case("call ") {
                script.push_str(line);
            } else {
                script.push_str("call ");
                script.push_str(line);
            }
            script.push_str("\r\n");
        }
        if keep_open {
            script.push_str("cmd /K\r\n");
        }
    }

    let cmd_path = dir.join(format!("launch-{stamp}.cmd"));
    let encoded = encode_windows_ansi(&script);
    fs::write(&cmd_path, &encoded).map_err(|e| format!("写入启动脚本失败: {e}"))?;
    app.opener()
        .open_path(cmd_path.to_string_lossy(), None::<&str>)
        .map_err(|e| format!("打开终端失败: {e}"))
}

#[cfg(not(target_os = "windows"))]
fn launch_terminal(
    _app: &AppHandle,
    command: &str,
    _shell: &str,
    _keep_open: bool,
    _load_profile: bool,
) -> Result<(), String> {
    let joined = command
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" && ");
    if joined.is_empty() {
        return Err("终端命令内容不能为空".into());
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!(
            "tell application \"Terminal\" to do script \"{}\"",
            joined.replace('\\', "\\\\").replace('"', "\\\"")
        );
        return Command::new("osascript")
            .args(["-e", &script])
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("打开终端失败: {e}"));
    }
    #[cfg(not(target_os = "macos"))]
    {
        for term in ["x-terminal-emulator", "gnome-terminal", "konsole", "xterm"] {
            if Command::new(term)
                .args(["-e", &format!("sh -c '{joined}; exec sh'")])
                .spawn()
                .is_ok()
            {
                return Ok(());
            }
        }
        Err("未找到可用的终端模拟器".into())
    }
}

pub fn infer_path_kind(path: &Path) -> &'static str {
    if path.is_dir() {
        return "folder";
    }
    if path.is_file() {
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            let lower = ext.to_ascii_lowercase();
            if matches!(lower.as_str(), "exe" | "lnk" | "bat" | "cmd" | "appref-ms") {
                return "app";
            }
        }
        return "file";
    }
    "missing"
}

#[tauri::command]
fn path_kind(path: String) -> String {
    infer_path_kind(Path::new(path.trim())).into()
}

#[tauri::command]
fn launch_item(app: AppHandle, item: LaunchItemInput) -> Result<(), String> {
    let target = item.path.trim();
    if target.is_empty() {
        return Err("启动目标不能为空".into());
    }
    match item.kind.as_str() {
        "command" => launch_terminal(&app, target, &item.shell, item.keep_open, item.load_profile),
        "web" => app
            .opener()
            .open_url(target, None::<&str>)
            .map_err(|e| format!("打开网页失败: {e}")),
        "app" => {
            if target.to_ascii_lowercase().ends_with(".lnk") {
                return app
                    .opener()
                    .open_path(target, None::<&str>)
                    .map_err(|e| format!("启动快捷方式失败: {e}"));
            }
            let mut cmd = Command::new(target);
            let args = split_command_args(&item.args);
            if !args.is_empty() {
                cmd.args(args);
            }
            cmd.spawn()
                .map(|_| ())
                .map_err(|e| format!("启动应用失败: {e}"))
        }
        _ => app
            .opener()
            .open_path(target, None::<&str>)
            .map_err(|e| format!("打开路径失败: {e}")),
    }
}

fn config_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?
        .join("desktodo-config.json"))
}
fn parse_config_bytes(bytes: &[u8]) -> Result<Config, String> {
    serde_json::from_slice(bytes).map_err(|e| format!("目录配置无法读取：{e}"))
}
fn read_config(app: &AppHandle) -> Result<Config, String> {
    let path = config_path(app)?;
    match fs::read(&path) {
        Ok(bytes) => parse_config_bytes(&bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
        Err(e) => Err(format!("读取目录配置失败：{e}")),
    }
}
fn write_config(app: &AppHandle, config: &Config) -> Result<(), String> {
    let path = config_path(app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建配置目录失败：{e}"))?;
    }
    store::atomic_write(
        &path,
        &serde_json::to_vec_pretty(config).map_err(|e| e.to_string())?,
    )
}
fn configured_dir(app: &AppHandle) -> Result<Option<PathBuf>, String> {
    let config = read_config(app)?;
    let trimmed = config.data_dir.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if !Path::new(trimmed).is_absolute() {
        return Err("已配置的数据目录不是绝对路径".into());
    }
    Ok(Some(PathBuf::from(trimmed)))
}
fn show_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}
fn sync_tray_icon(app: &AppHandle, enabled: bool) -> Result<(), String> {
    if enabled {
        if let Some(existing) = app.tray_by_id(TRAY_ID) {
            existing.set_visible(true).map_err(|e| e.to_string())?;
            return Ok(());
        }
        let show_item = MenuItem::with_id(app, "show", "显示 DeskTodo", true, None::<&str>)
            .map_err(|e| e.to_string())?;
        let quit_item = MenuItem::with_id(app, "quit", "退出 DeskTodo", true, None::<&str>)
            .map_err(|e| e.to_string())?;
        let menu = Menu::with_items(app, &[&show_item, &quit_item]).map_err(|e| e.to_string())?;

        let mut builder = TrayIconBuilder::with_id(TRAY_ID)
            .tooltip("DeskTodo · 点击唤出工作台")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id.as_ref() {
                "show" => show_main_window(app),
                "quit" => {
                    let _ = app.emit("desktodo://quit-requested", ());
                    let handle = app.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(650));
                        handle.exit(0);
                    });
                }
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } = event
                {
                    show_main_window(tray.app_handle());
                }
            });
        if let Some(icon) = app.default_window_icon().cloned() {
            builder = builder.icon(icon);
        }
        builder
            .build(app)
            .map_err(|e| format!("创建系统托盘失败：{e}"))?;
    } else if let Some(existing) = app.tray_by_id(TRAY_ID) {
        let _ = existing.set_visible(false);
    }
    Ok(())
}
#[tauri::command]
fn get_state(app: AppHandle) -> Result<AppState, String> {
    let suggested = app
        .path()
        .document_dir()
        .or_else(|_| app.path().home_dir())
        .map_err(|e| e.to_string())?
        .join("DeskTodo");
    let config = read_config(&app)?;
    Ok(AppState {
        data_dir: configured_dir(&app)?.map(|p| p.to_string_lossy().into()),
        suggested_dir: suggested.to_string_lossy().into(),
        close_to_tray: config.close_to_tray,
    })
}
#[tauri::command]
fn set_close_to_tray(
    app: AppHandle,
    tray_state: tauri::State<TrayHosting>,
    enabled: bool,
) -> Result<bool, String> {
    let mut config = read_config(&app)?;
    config.close_to_tray = enabled;
    write_config(&app, &config)?;
    tray_state.0.store(enabled, Ordering::Relaxed);
    sync_tray_icon(&app, enabled)?;
    Ok(enabled)
}
#[tauri::command]
fn hide_to_tray(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("main") {
        win.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}
#[tauri::command]
fn exit_app(app: AppHandle) {
    app.exit(0);
}
fn install_session(
    session: &mut Option<Session>,
    path: PathBuf,
    snapshot: store::Snapshot,
) -> Loaded {
    let loaded = Loaded {
        data_dir: path.to_string_lossy().into(),
        workspace: snapshot.workspace.clone(),
    };
    *session = Some(Session { path, snapshot });
    loaded
}
#[tauri::command]
fn load_workspace(app: AppHandle, lock: tauri::State<StorageLock>) -> Result<Loaded, String> {
    let mut session = lock.0.lock().map_err(|e| e.to_string())?;
    let dir = configured_dir(&app)?.ok_or("尚未选择数据目录")?;
    let dir = fs::canonicalize(dir).map_err(|e| format!("数据目录不可用：{e}"))?;
    let snapshot = store::load(&dir)?;
    Ok(install_session(&mut session, dir, snapshot))
}
#[tauri::command]
fn set_data_dir(
    app: AppHandle,
    path: String,
    seed: Workspace,
    lock: tauri::State<StorageLock>,
) -> Result<Loaded, String> {
    let mut session = lock.0.lock().map_err(|e| e.to_string())?;
    let path = PathBuf::from(path.trim());
    let snapshot = store::prepare(&path, &seed)?;
    let dir = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let existing = read_config(&app).unwrap_or_default();
    let config = Config {
        data_dir: dir.to_string_lossy().into(),
        close_to_tray: existing.close_to_tray,
    };
    write_config(&app, &config)?;
    Ok(install_session(&mut session, dir, snapshot))
}
#[tauri::command]
fn save_workspace(
    app: AppHandle,
    path: String,
    workspace: Workspace,
    lock: tauri::State<StorageLock>,
) -> Result<(), String> {
    let mut guard = lock.0.lock().map_err(|e| e.to_string())?;
    let configured = configured_dir(&app)?.ok_or("尚未选择数据目录")?;
    let current = fs::canonicalize(configured).map_err(|e| format!("数据目录不可用：{e}"))?;
    let requested = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let session = guard.as_mut().ok_or("请先载入便签")?;
    if current != requested || current != session.path {
        return Err("数据目录已切换，已拒绝旧目录的延迟写入".into());
    }
    session.snapshot = store::save(&current, &workspace, &session.snapshot)?;
    Ok(())
}
#[tauri::command]
fn preserve_and_reload(
    app: AppHandle,
    path: String,
    workspace: Workspace,
    lock: tauri::State<StorageLock>,
) -> Result<Loaded, String> {
    let mut session = lock.0.lock().map_err(|e| e.to_string())?;
    let current = fs::canonicalize(configured_dir(&app)?.ok_or("尚未选择数据目录")?)
        .map_err(|e| e.to_string())?;
    if fs::canonicalize(path).map_err(|e| e.to_string())? != current {
        return Err("数据目录已变更".into());
    }
    let draft = store::preserve_draft(&current, &workspace)?;
    let snapshot = store::load(&current)
        .map_err(|e| format!("当前内容已保存在 {}；重新载入失败：{e}", draft.display()))?;
    Ok(install_session(&mut session, current, snapshot))
}
#[tauri::command]
fn open_note_file(app: AppHandle, note_id: String) -> Result<(), String> {
    let dir = configured_dir(&app)?.ok_or("尚未选择数据目录")?;
    let path = store::note_path(&dir, &note_id)?;
    app.opener()
        .open_path(path.to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}
#[tauri::command]
fn open_data_dir(app: AppHandle) -> Result<(), String> {
    let dir = configured_dir(&app)?.ok_or("尚未选择数据目录")?;
    app.opener()
        .open_path(dir.to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}

fn validate_external_url(raw: &str) -> Result<&str, String> {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("https://") {
        r
    } else if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("mailto:") {
        r
    } else {
        return Err("仅支持打开 http、https 或 mailto 链接".into());
    };
    if rest.trim().is_empty() || trimmed.chars().any(char::is_control) {
        return Err("链接地址无效".into());
    }
    Ok(trimmed)
}

#[tauri::command]
fn open_external_url(app: AppHandle, url: String) -> Result<(), String> {
    let target = validate_external_url(&url)?;
    app.opener()
        .open_url(target, None::<&str>)
        .map_err(|e| format!("打开外部链接失败：{e}"))
}
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(StorageLock(Mutex::new(None)))
        .manage(TrayHosting(AtomicBool::new(false)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            if let Ok(cfg) = read_config(app.handle()) {
                if cfg.close_to_tray {
                    app.state::<TrayHosting>().0.store(true, Ordering::Relaxed);
                    let _ = sync_tray_icon(app.handle(), true);
                }
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main"
                    && window
                        .app_handle()
                        .state::<TrayHosting>()
                        .0
                        .load(Ordering::Relaxed)
                {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            set_close_to_tray,
            hide_to_tray,
            exit_app,
            load_workspace,
            set_data_dir,
            save_workspace,
            preserve_and_reload,
            open_note_file,
            open_data_dir,
            open_external_url,
            launch_item,
            path_kind
        ])
        .run(tauri::generate_context!())
        .expect("error while running DeskTodo");
}

#[cfg(test)]
mod launch_tests {
    use super::*;

    #[test]
    fn splits_quoted_and_plain_arguments() {
        assert_eq!(
            split_command_args(r#"--reuse-window "D:\My Project\dsp lab" --goto main.rs"#),
            vec![
                "--reuse-window",
                r"D:\My Project\dsp lab",
                "--goto",
                "main.rs"
            ]
        );
    }

    #[test]
    fn infers_folder_app_and_document_paths() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(infer_path_kind(dir.path()), "folder");
        let exe = dir.path().join("tool.exe");
        fs::write(&exe, b"stub").unwrap();
        assert_eq!(infer_path_kind(&exe), "app");
        let doc = dir.path().join("notes.md");
        fs::write(&doc, b"# hello").unwrap();
        assert_eq!(infer_path_kind(&doc), "file");
        assert_eq!(infer_path_kind(&dir.path().join("nope.txt")), "missing");
    }

    #[test]
    fn config_deserializes_legacy_and_tray_hosting_fields() {
        let legacy = parse_config_bytes(br#"{"dataDir":"D:\\DeskTodo"}"#).unwrap();
        assert_eq!(
            legacy,
            Config {
                data_dir: r"D:\DeskTodo".into(),
                close_to_tray: false,
            }
        );
        let tray_only = parse_config_bytes(br#"{"closeToTray":true}"#).unwrap();
        assert_eq!(
            tray_only,
            Config {
                data_dir: String::new(),
                close_to_tray: true,
            }
        );
    }

    #[test]
    fn validates_external_http_https_and_mailto_urls() {
        assert_eq!(
            validate_external_url(" https://tinysoul.example/docs?q=1#top ").unwrap(),
            "https://tinysoul.example/docs?q=1#top"
        );
        assert_eq!(
            validate_external_url("http://127.0.0.1:8080/api").unwrap(),
            "http://127.0.0.1:8080/api"
        );
        assert_eq!(
            validate_external_url("mailto:dev@example.com").unwrap(),
            "mailto:dev@example.com"
        );
        assert!(validate_external_url("javascript:alert(1)").is_err());
        assert!(validate_external_url("file:///C:/Windows/System32/cmd.exe").is_err());
        assert!(validate_external_url("https://").is_err());
    }
}
