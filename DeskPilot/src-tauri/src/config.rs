use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub const APP_IDENTIFIER: &str = "com.desktoolkit.deskpilot";
pub const DEFAULT_HOMEPAGE_URL: &str = "https://www.bing.com";
pub const DEFAULT_SEARCH_TEMPLATE: &str = "https://www.bing.com/search?q={query}";
pub const DEFAULT_MAX_STEPS_BUDGET: usize = 25;
pub const MIN_MAX_STEPS_BUDGET: usize = 5;
pub const MAX_MAX_STEPS_BUDGET: usize = 80;

/// Controls how `copilot-pod` & `desktop-fx` interact with OS screen capture (OBS / screen share / remote desktop):
/// - `StreamFriendly` (Default): Sets `WDA_NONE` so OBS, screen sharing, and RustDesk/ToDesk/Parsec remote desktop
///   ALWAYS see the floating Copilot pod and aurora trajectory with zero flicker; Desktop CUA screenshots mask
///   out the Copilot pod rectangle off-screen in Rust memory before sending to the LLM.
/// - `HardwareStealth`: Uses Win32 `WDA_EXCLUDEFROMCAPTURE` (in Desktop mode only; never in Browser mode)
///   so Windows DWM hides the overlay from `BitBlt` and lets the model see desktop icons behind the pod.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CaptureVisibilityMode {
    #[default]
    StreamFriendly,
    HardwareStealth,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyGuardLevel {
    #[default]
    Balanced,
    Strict,
    Off,
}

fn default_true() -> bool {
    true
}

fn default_max_steps_budget() -> usize {
    DEFAULT_MAX_STEPS_BUDGET
}

pub fn clamp_max_steps_budget(steps: usize) -> usize {
    if steps == 0 {
        DEFAULT_MAX_STEPS_BUDGET
    } else {
        steps.clamp(MIN_MAX_STEPS_BUDGET, MAX_MAX_STEPS_BUDGET)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BrowserPreferences {
    pub homepage_url: String,
    pub search_engine_template: String,
    #[serde(default)]
    pub capture_visibility: CaptureVisibilityMode,
    #[serde(default)]
    pub safety_level: SafetyGuardLevel,
    #[serde(default = "default_true")]
    pub playbooks_auto_learn: bool,
    #[serde(default = "default_max_steps_budget")]
    pub default_max_steps: usize,
}

impl Default for BrowserPreferences {
    fn default() -> Self {
        Self {
            homepage_url: DEFAULT_HOMEPAGE_URL.to_string(),
            search_engine_template: DEFAULT_SEARCH_TEMPLATE.to_string(),
            capture_visibility: CaptureVisibilityMode::StreamFriendly,
            safety_level: SafetyGuardLevel::Balanced,
            playbooks_auto_learn: true,
            default_max_steps: DEFAULT_MAX_STEPS_BUDGET,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StoredCredentials {
    #[serde(default)]
    pub openai_api_key: Option<String>,
    #[serde(default)]
    pub gemini_api_key: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct DataDirPointer {
    #[serde(default)]
    data_root_dir: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct RuntimeSecrets {
    local_openai_key: Option<String>,
    local_gemini_key: Option<String>,
    env_openai_key: Option<String>,
    env_gemini_key: Option<String>,
    pending_data_root_dir: Option<PathBuf>,
}

/// Explicit local-first runtime configuration for DeskPilot:
/// - API keys resolve from local `<data_root_dir>/credentials.json` (editable in Settings UI)
///   with automatic fallback to terminal environment variables (`OPENAI_API_KEY`, `GEMINI_API_KEY` / `GOOGLE_API_KEY`) or local `.env`.
/// - Network proxy inherits standard terminal environment variables (`HTTPS_PROXY` / `HTTP_PROXY` / `ALL_PROXY`) when present,
///   and connects directly (`None`) otherwise.
#[derive(Debug, Clone)]
pub struct AppConfig {
    secrets: Arc<RwLock<RuntimeSecrets>>,
    pub openai_base_url: String,
    pub gemini_base_url: String,
    pub proxy_url: Option<String>,
    pub bridge_bind_addr: String,
    pub data_root_dir: PathBuf,
    pub bootstrap_dir: PathBuf,
    pub project_root: PathBuf,
}

#[derive(Debug, Clone, Serialize)]
pub struct CredentialStatus {
    pub openai_ready: bool,
    pub gemini_ready: bool,
    pub openai_masked: Option<String>,
    pub gemini_masked: Option<String>,
    pub openai_source: &'static str,
    pub gemini_source: &'static str,
    pub proxy_url: Option<String>,
    pub bridge_bind_addr: String,
    pub data_root_dir: String,
    pub pending_data_root_dir: Option<String>,
    pub browser_profile_dir: String,
}

pub fn mask_secret_key(raw: &str) -> String {
    let trimmed = raw.trim();
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.is_empty() {
        return String::new();
    }
    if chars.len() <= 8 {
        return "••••••••".to_string();
    }
    let head: String = chars.iter().take(4).collect();
    let tail: String = chars.iter().skip(chars.len().saturating_sub(4)).collect();
    format!("{head}…{tail}")
}

impl AppConfig {
    pub fn load_explicit() -> Self {
        let project_root = Self::detect_project_root();
        let local_env = parse_dotenv(&project_root.join(".env"));
        let bootstrap_dir = Self::default_bootstrap_dir();
        let data_root_dir = Self::resolve_data_root_dir(&bootstrap_dir, &local_env);

        let stored = Self::read_stored_credentials(&data_root_dir);

        let env_openai_key = first_non_empty(&[
            env::var("OPENAI_API_KEY").ok(),
            local_env.get("OPENAI_API_KEY").cloned(),
        ]);

        let env_gemini_key = first_non_empty(&[
            env::var("GEMINI_API_KEY").ok(),
            env::var("GOOGLE_API_KEY").ok(),
            local_env.get("GEMINI_API_KEY").cloned(),
            local_env.get("GOOGLE_API_KEY").cloned(),
        ]);

        let proxy_url = Self::resolve_terminal_proxy(&local_env);

        let bridge_bind_addr = first_non_empty(&[
            env::var("DESKPILOT_BRIDGE_ADDR").ok(),
            env::var("CUA_BRIDGE_ADDR").ok(),
            local_env.get("DESKPILOT_BRIDGE_ADDR").cloned(),
            local_env.get("CUA_BRIDGE_ADDR").cloned(),
            Some("127.0.0.1:17635".to_string()),
        ])
        .unwrap_or_else(|| "127.0.0.1:17635".to_string());

        let secrets = RuntimeSecrets {
            local_openai_key: stored.openai_api_key,
            local_gemini_key: stored.gemini_api_key,
            env_openai_key,
            env_gemini_key,
            pending_data_root_dir: None,
        };

        Self {
            secrets: Arc::new(RwLock::new(secrets)),
            openai_base_url: "https://api.openai.com/v1".to_string(),
            gemini_base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
            proxy_url,
            bridge_bind_addr,
            data_root_dir,
            bootstrap_dir,
            project_root,
        }
    }

    pub fn resolve_terminal_proxy(local_env: &HashMap<String, String>) -> Option<String> {
        first_non_empty(&[
            env::var("HTTPS_PROXY").ok(),
            env::var("https_proxy").ok(),
            env::var("HTTP_PROXY").ok(),
            env::var("http_proxy").ok(),
            env::var("ALL_PROXY").ok(),
            env::var("all_proxy").ok(),
            local_env.get("HTTPS_PROXY").cloned(),
            local_env.get("HTTP_PROXY").cloned(),
            local_env.get("ALL_PROXY").cloned(),
        ])
        .filter(|s| !s.eq_ignore_ascii_case("none") && !s.eq_ignore_ascii_case("direct"))
    }

    pub fn openai_api_key(&self) -> Option<String> {
        let guard = self.secrets.read().unwrap_or_else(|e| e.into_inner());
        guard
            .local_openai_key
            .clone()
            .or_else(|| guard.env_openai_key.clone())
    }

    pub fn gemini_api_key(&self) -> Option<String> {
        let guard = self.secrets.read().unwrap_or_else(|e| e.into_inner());
        guard
            .local_gemini_key
            .clone()
            .or_else(|| guard.env_gemini_key.clone())
    }

    pub fn credentials_path(&self) -> PathBuf {
        self.data_root_dir.join("credentials.json")
    }

    fn read_stored_credentials(data_root: &Path) -> StoredCredentials {
        let path = data_root.join("credentials.json");
        let Ok(raw) = fs::read_to_string(&path) else {
            return StoredCredentials::default();
        };
        let Ok(parsed) = serde_json::from_str::<StoredCredentials>(&raw) else {
            return StoredCredentials::default();
        };
        StoredCredentials {
            openai_api_key: parsed
                .openai_api_key
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            gemini_api_key: parsed
                .gemini_api_key
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        }
    }

    /// Save or clear locally persisted OpenAI / Google Gemini API keys and hot-apply immediately.
    /// - `None` leaves that provider's saved local key untouched;
    /// - `Some("")` clears that provider's saved local key (falling back to terminal env if present);
    /// - `Some("sk-...")` saves and activates the new key immediately across all subsystems.
    pub fn save_api_keys(
        &self,
        openai_api_key: Option<String>,
        gemini_api_key: Option<String>,
    ) -> Result<CredentialStatus, String> {
        {
            let mut guard = self.secrets.write().unwrap_or_else(|e| e.into_inner());
            if let Some(raw_oai) = openai_api_key {
                let trimmed = raw_oai.trim();
                guard.local_openai_key = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            if let Some(raw_gem) = gemini_api_key {
                let trimmed = raw_gem.trim();
                guard.local_gemini_key = if trimmed.is_empty() {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }

            let target_dir = guard
                .pending_data_root_dir
                .clone()
                .unwrap_or_else(|| self.data_root_dir.clone());
            fs::create_dir_all(&target_dir).map_err(|e| format!("创建数据目录失败: {e}"))?;
            let payload = StoredCredentials {
                openai_api_key: guard.local_openai_key.clone(),
                gemini_api_key: guard.local_gemini_key.clone(),
            };
            let json_str = serde_json::to_string_pretty(&payload)
                .map_err(|e| format!("序列化密钥配置失败: {e}"))?;
            fs::write(target_dir.join("credentials.json"), &json_str)
                .map_err(|e| format!("写入 credentials.json 失败: {e}"))?;
            if target_dir != self.data_root_dir {
                let _ = fs::create_dir_all(&self.data_root_dir);
                let _ = fs::write(self.credentials_path(), &json_str);
            }
        }
        Ok(self.status())
    }

    /// Switch the local data directory (persisted via `data-dir-pointer.json` in `%LOCALAPPDATA%\com.desktoolkit.deskpilot`),
    /// migrating portable config files (`credentials.json`, `browser-prefs.json`, `playbooks/`, `acp/acp-config.json`)
    /// if the target directory does not already have them. WebView2 profiles cut over cleanly on next launch.
    pub fn set_next_data_root_dir(&self, new_dir: &Path) -> Result<CredentialStatus, String> {
        let trimmed = new_dir.as_os_str();
        if trimmed.is_empty() {
            return Err("数据目录路径不能为空".to_string());
        }
        fs::create_dir_all(new_dir)
            .map_err(|e| format!("无法创建或访问所选数据目录 '{}': {e}", new_dir.display()))?;
        let canonical = fs::canonicalize(new_dir).unwrap_or_else(|_| new_dir.to_path_buf());
        let cleaned = strip_verbatim_prefix(&canonical);

        // Migrate lightweight JSON / Markdown configs if missing in target directory
        for rel_file in ["credentials.json", "browser-prefs.json"] {
            let src = self.data_root_dir.join(rel_file);
            let dst = cleaned.join(rel_file);
            if src.is_file() && !dst.exists() {
                let _ = fs::copy(&src, &dst);
            }
        }
        let src_acp_cfg = self.acp_dir().join("acp-config.json");
        let dst_acp_dir = cleaned.join("acp");
        let dst_acp_cfg = dst_acp_dir.join("acp-config.json");
        if src_acp_cfg.is_file() && !dst_acp_cfg.exists() {
            let _ = fs::create_dir_all(&dst_acp_dir);
            let _ = fs::copy(&src_acp_cfg, &dst_acp_cfg);
        }
        let src_pb_dir = self.playbooks_dir();
        let dst_pb_dir = cleaned.join("playbooks");
        if src_pb_dir.is_dir() {
            let _ = fs::create_dir_all(&dst_pb_dir);
            if let Ok(entries) = fs::read_dir(&src_pb_dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_file() {
                        if let Some(fname) = p.file_name() {
                            let target = dst_pb_dir.join(fname);
                            if !target.exists() {
                                let _ = fs::copy(&p, &target);
                            }
                        }
                    }
                }
            }
        }

        // If target directory already contained existing credentials, adopt them immediately!
        let target_creds = Self::read_stored_credentials(&cleaned);

        fs::create_dir_all(&self.bootstrap_dir)
            .map_err(|e| format!("无法写入启动引导目录: {e}"))?;
        let default_clean = strip_verbatim_prefix(
            &fs::canonicalize(&self.bootstrap_dir).unwrap_or_else(|_| self.bootstrap_dir.clone()),
        );
        let pointer_path = self.bootstrap_dir.join("data-dir-pointer.json");
        if cleaned == default_clean {
            let _ = fs::remove_file(&pointer_path);
        } else {
            let ptr = DataDirPointer {
                data_root_dir: Some(cleaned.to_string_lossy().into_owned()),
            };
            let json_str = serde_json::to_string_pretty(&ptr)
                .map_err(|e| format!("序列化目录指针失败: {e}"))?;
            fs::write(&pointer_path, json_str).map_err(|e| format!("保存数据目录配置失败: {e}"))?;
        }

        {
            let mut guard = self.secrets.write().unwrap_or_else(|e| e.into_inner());
            if target_creds.openai_api_key.is_some() {
                guard.local_openai_key = target_creds.openai_api_key;
            }
            if target_creds.gemini_api_key.is_some() {
                guard.local_gemini_key = target_creds.gemini_api_key;
            }
            let cur_clean = strip_verbatim_prefix(
                &fs::canonicalize(&self.data_root_dir)
                    .unwrap_or_else(|_| self.data_root_dir.clone()),
            );
            guard.pending_data_root_dir = if cleaned == cur_clean {
                None
            } else {
                Some(cleaned)
            };
        }

        Ok(self.status())
    }

    pub fn ui_webview_dir(&self) -> PathBuf {
        self.data_root_dir.join("ui-webview")
    }

    pub fn browser_profile_dir(&self) -> PathBuf {
        self.data_root_dir.join("browser-profile")
    }

    pub fn browser_prefs_path(&self) -> PathBuf {
        self.data_root_dir.join("browser-prefs.json")
    }

    pub fn playbooks_dir(&self) -> PathBuf {
        self.data_root_dir.join("playbooks")
    }

    pub fn acp_dir(&self) -> PathBuf {
        self.data_root_dir.join("acp")
    }

    pub fn load_browser_prefs(&self) -> BrowserPreferences {
        let path = self.browser_prefs_path();
        let Ok(raw) = fs::read_to_string(&path) else {
            return BrowserPreferences::default();
        };
        let Ok(mut parsed) = serde_json::from_str::<BrowserPreferences>(&raw) else {
            return BrowserPreferences::default();
        };
        if parsed.homepage_url.trim().is_empty() {
            parsed.homepage_url = DEFAULT_HOMEPAGE_URL.to_string();
        } else {
            parsed.homepage_url = normalize_homepage_url(&parsed.homepage_url);
        }
        if parsed.search_engine_template.trim().is_empty() {
            parsed.search_engine_template = DEFAULT_SEARCH_TEMPLATE.to_string();
        }
        parsed.default_max_steps = clamp_max_steps_budget(parsed.default_max_steps);
        parsed
    }

    pub fn save_browser_prefs(
        &self,
        prefs: &BrowserPreferences,
    ) -> Result<BrowserPreferences, String> {
        let clean = BrowserPreferences {
            homepage_url: if prefs.homepage_url.trim().is_empty() {
                DEFAULT_HOMEPAGE_URL.to_string()
            } else {
                normalize_homepage_url(&prefs.homepage_url)
            },
            search_engine_template: if prefs.search_engine_template.trim().is_empty() {
                DEFAULT_SEARCH_TEMPLATE.to_string()
            } else {
                prefs.search_engine_template.trim().to_string()
            },
            capture_visibility: prefs.capture_visibility,
            safety_level: prefs.safety_level,
            playbooks_auto_learn: prefs.playbooks_auto_learn,
            default_max_steps: clamp_max_steps_budget(prefs.default_max_steps),
        };
        fs::create_dir_all(&self.data_root_dir)
            .map_err(|e| format!("Create data_root_dir failed: {e}"))?;
        let json_str = serde_json::to_string_pretty(&clean)
            .map_err(|e| format!("Serialize browser prefs failed: {e}"))?;
        fs::write(self.browser_prefs_path(), json_str)
            .map_err(|e| format!("Write browser-prefs.json failed: {e}"))?;
        Ok(clean)
    }

    pub fn status(&self) -> CredentialStatus {
        let guard = self.secrets.read().unwrap_or_else(|e| e.into_inner());
        let (oai_val, oai_src) = if let Some(ref k) = guard.local_openai_key {
            (Some(k.as_str()), "local")
        } else if let Some(ref k) = guard.env_openai_key {
            (Some(k.as_str()), "env")
        } else {
            (None, "missing")
        };

        let (gem_val, gem_src) = if let Some(ref k) = guard.local_gemini_key {
            (Some(k.as_str()), "local")
        } else if let Some(ref k) = guard.env_gemini_key {
            (Some(k.as_str()), "env")
        } else {
            (None, "missing")
        };

        CredentialStatus {
            openai_ready: oai_val.is_some(),
            gemini_ready: gem_val.is_some(),
            openai_masked: oai_val.map(mask_secret_key),
            gemini_masked: gem_val.map(mask_secret_key),
            openai_source: oai_src,
            gemini_source: gem_src,
            proxy_url: self.proxy_url.clone(),
            bridge_bind_addr: self.bridge_bind_addr.clone(),
            data_root_dir: self.data_root_dir.to_string_lossy().into_owned(),
            pending_data_root_dir: guard
                .pending_data_root_dir
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            browser_profile_dir: self.browser_profile_dir().to_string_lossy().into_owned(),
        }
    }

    fn default_bootstrap_dir() -> PathBuf {
        if let Ok(local_app_data) = env::var("LOCALAPPDATA") {
            if !local_app_data.trim().is_empty() {
                return PathBuf::from(local_app_data).join(APP_IDENTIFIER);
            }
        }
        if let Ok(app_data) = env::var("APPDATA") {
            if !app_data.trim().is_empty() {
                return PathBuf::from(app_data).join(APP_IDENTIFIER);
            }
        }
        env::temp_dir().join(APP_IDENTIFIER)
    }

    fn resolve_data_root_dir(bootstrap_dir: &Path, local_env: &HashMap<String, String>) -> PathBuf {
        if let Some(custom) = first_non_empty(&[
            env::var("DESKPILOT_DATA_DIR").ok(),
            env::var("CUA_DATA_DIR").ok(),
            local_env.get("DESKPILOT_DATA_DIR").cloned(),
            local_env.get("CUA_DATA_DIR").cloned(),
        ]) {
            return PathBuf::from(custom);
        }

        let pointer_path = bootstrap_dir.join("data-dir-pointer.json");
        if let Ok(raw) = fs::read_to_string(&pointer_path) {
            if let Ok(ptr) = serde_json::from_str::<DataDirPointer>(&raw) {
                if let Some(dir_str) = ptr.data_root_dir {
                    let trimmed = dir_str.trim();
                    if !trimmed.is_empty() {
                        let candidate = PathBuf::from(trimmed);
                        if fs::create_dir_all(&candidate).is_ok() {
                            return candidate;
                        }
                    }
                }
            }
        }

        bootstrap_dir.to_path_buf()
    }

    pub fn build_http_client(&self) -> Result<reqwest::Client, String> {
        let mut builder = reqwest::Client::builder().timeout(std::time::Duration::from_secs(95));
        if let Some(ref proxy_str) = self.proxy_url {
            let proxy = reqwest::Proxy::all(proxy_str)
                .map_err(|e| format!("Invalid proxy URL '{proxy_str}': {e}"))?;
            builder = builder.proxy(proxy);
        }
        builder
            .build()
            .map_err(|e| format!("Failed to construct HTTP client: {e}"))
    }

    fn detect_project_root() -> PathBuf {
        if let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR") {
            let p = PathBuf::from(manifest_dir);
            if let Some(parent) = p.parent() {
                return parent.to_path_buf();
            }
        }
        let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        if cwd.ends_with("src-tauri") {
            cwd.parent().map(Path::to_path_buf).unwrap_or(cwd)
        } else {
            cwd
        }
    }
}

fn strip_verbatim_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(rest) = raw.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}

pub fn normalize_homepage_url(raw: &str) -> String {
    let s = raw.trim();
    if s.starts_with("http://") || s.starts_with("https://") || s.starts_with("about:") {
        s.to_string()
    } else if s.starts_with("localhost") || s.starts_with("127.0.0.1") {
        format!("http://{s}")
    } else {
        format!("https://{s}")
    }
}

/// Smart Omnibox resolver:
/// - Explicit schemes (`https://`, `http://`, `about:`, `edge:`) -> direct URL
/// - Localhost / loopback (`localhost:3000`, `127.0.0.1:8080/api`) -> `http://` URL
/// - Bare domains without spaces (`bing.com`, `github.com/tauri-apps/tauri`) -> `https://` URL
/// - Search terms or natural language queries -> formatted with `search_template` (`{query}`)
pub fn resolve_omnibox_input(raw: &str, search_template: &str) -> String {
    let s = raw.trim();
    if s.is_empty() {
        return DEFAULT_HOMEPAGE_URL.to_string();
    }
    let lower = s.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("about:")
        || lower.starts_with("edge:")
    {
        return s.to_string();
    }

    if !s.chars().any(char::is_whitespace) {
        if lower == "localhost"
            || lower.starts_with("localhost:")
            || lower.starts_with("localhost/")
            || lower.starts_with("127.0.0.1")
        {
            return format!("http://{s}");
        }

        let host_part = s.split(['/', '?', '#']).next().unwrap_or("");
        let host_no_port = host_part.split(':').next().unwrap_or("");
        let looks_like_domain = host_no_port.contains('.')
            && !host_no_port.starts_with('.')
            && !host_no_port.ends_with('.')
            && host_no_port
                .rsplit('.')
                .next()
                .is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
        if looks_like_domain {
            let candidate = format!("https://{s}");
            if url::Url::parse(&candidate).is_ok() {
                return candidate;
            }
        }
    }

    let encoded: String = url::form_urlencoded::byte_serialize(s.as_bytes()).collect();
    let tpl = if search_template.trim().is_empty() {
        DEFAULT_SEARCH_TEMPLATE
    } else {
        search_template.trim()
    };
    if tpl.contains("{query}") {
        tpl.replace("{query}", &encoded)
    } else if tpl.contains("%s") {
        tpl.replace("%s", &encoded)
    } else {
        format!("{tpl}{encoded}")
    }
}

fn parse_dotenv(path: &Path) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let Ok(raw) = fs::read_to_string(path) else {
        return map;
    };
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let stripped = trimmed.strip_prefix("export ").unwrap_or(trimmed);
        if let Some((k, v)) = stripped.split_once('=') {
            let key = k.trim().to_string();
            let val = v
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim()
                .to_string();
            if !key.is_empty() && !val.is_empty() {
                map.insert(key, val);
            }
        }
    }
    map
}

fn first_non_empty(candidates: &[Option<String>]) -> Option<String> {
    candidates
        .iter()
        .flatten()
        .map(|s| s.trim())
        .find(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_credentials_save_mask_clear_and_data_dir_migration() {
        let unique = format!(
            "deskpilot-cfg-test-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let root_a = env::temp_dir().join(&unique).join("dir_a");
        let root_b = env::temp_dir().join(&unique).join("dir_b");
        let bootstrap = env::temp_dir().join(&unique).join("bootstrap");
        fs::create_dir_all(&root_a).unwrap();
        fs::create_dir_all(&bootstrap).unwrap();

        let cfg = AppConfig {
            secrets: Arc::new(RwLock::new(RuntimeSecrets {
                local_openai_key: None,
                local_gemini_key: None,
                env_openai_key: Some("sk-env-12345678".to_string()),
                env_gemini_key: None,
                pending_data_root_dir: None,
            })),
            openai_base_url: "https://api.openai.com/v1".to_string(),
            gemini_base_url: "https://generativelanguage.googleapis.com/v1beta".to_string(),
            proxy_url: None,
            bridge_bind_addr: "127.0.0.1:17635".to_string(),
            data_root_dir: root_a.clone(),
            bootstrap_dir: bootstrap.clone(),
            project_root: root_a.clone(),
        };

        // Fallback to terminal env key initially
        let st0 = cfg.status();
        assert!(st0.openai_ready);
        assert_eq!(st0.openai_source, "env");
        assert!(!st0.gemini_ready);
        assert_eq!(st0.gemini_source, "missing");

        // Save local keys -> overrides env and persists credentials.json
        let st1 = cfg
            .save_api_keys(
                Some("sk-local-abcdef1234".to_string()),
                Some("AIzaSyLocalKey9876".to_string()),
            )
            .unwrap();
        assert_eq!(st1.openai_source, "local");
        assert_eq!(st1.openai_masked.as_deref(), Some("sk-l…1234"));
        assert_eq!(st1.gemini_source, "local");
        assert_eq!(st1.gemini_masked.as_deref(), Some("AIza…9876"));
        assert_eq!(cfg.openai_api_key().as_deref(), Some("sk-local-abcdef1234"));

        // Migrate to new data directory -> copies credentials.json and writes pointer
        let st2 = cfg.set_next_data_root_dir(&root_b).unwrap();
        assert!(st2.pending_data_root_dir.is_some());
        assert!(root_b.join("credentials.json").is_file());
        assert!(bootstrap.join("data-dir-pointer.json").is_file());

        // Clear local OpenAI key -> falls back cleanly to terminal env key
        let st3 = cfg.save_api_keys(Some(String::new()), None).unwrap();
        assert_eq!(st3.openai_source, "env");
        assert_eq!(cfg.openai_api_key().as_deref(), Some("sk-env-12345678"));
        assert_eq!(st3.gemini_source, "local");

        let _ = fs::remove_dir_all(env::temp_dir().join(&unique));
    }

    #[test]
    fn smart_omnibox_distinguishes_urls_domains_and_search_queries() {
        assert_eq!(
            resolve_omnibox_input("github.com/tauri-apps/tauri", DEFAULT_SEARCH_TEMPLATE),
            "https://github.com/tauri-apps/tauri"
        );
        assert_eq!(
            resolve_omnibox_input("localhost:1426/test", DEFAULT_SEARCH_TEMPLATE),
            "http://localhost:1426/test"
        );
        assert_eq!(
            resolve_omnibox_input("Tauri 2 多窗口架构", DEFAULT_SEARCH_TEMPLATE),
            "https://www.bing.com/search?q=Tauri+2+%E5%A4%9A%E7%AA%97%E5%8F%A3%E6%9E%B6%E6%9E%84"
        );
    }
}
