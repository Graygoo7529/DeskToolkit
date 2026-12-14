use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use tauri::{AppHandle, Manager};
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
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Loaded {
    data_dir: String,
    workspace: Workspace,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Config {
    data_dir: String,
}
struct Session {
    path: PathBuf,
    snapshot: store::Snapshot,
}
struct StorageLock(Mutex<Option<Session>>);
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
fn configured_dir(app: &AppHandle) -> Result<Option<PathBuf>, String> {
    let path = config_path(app)?;
    match fs::read(&path) {
        Ok(bytes) => {
            let config: Config =
                serde_json::from_slice(&bytes).map_err(|e| format!("目录配置无法读取：{e}"))?;
            if !Path::new(&config.data_dir).is_absolute() {
                return Err("已配置的数据目录不是绝对路径".into());
            }
            Ok(Some(PathBuf::from(config.data_dir)))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("读取目录配置失败：{e}")),
    }
}
#[tauri::command]
fn get_state(app: AppHandle) -> Result<AppState, String> {
    let suggested = app
        .path()
        .document_dir()
        .or_else(|_| app.path().home_dir())
        .map_err(|e| e.to_string())?
        .join("DeskTodo");
    Ok(AppState {
        data_dir: configured_dir(&app)?.map(|p| p.to_string_lossy().into()),
        suggested_dir: suggested.to_string_lossy().into(),
    })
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
    let config = Config {
        data_dir: dir.to_string_lossy().into(),
    };
    store::atomic_write(
        &config_path(&app)?,
        &serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?,
    )?;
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
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .manage(StorageLock(Mutex::new(None)))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            get_state,
            load_workspace,
            set_data_dir,
            save_workspace,
            preserve_and_reload,
            open_note_file,
            open_data_dir,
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
}
