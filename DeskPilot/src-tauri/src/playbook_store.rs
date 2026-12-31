use crate::config::AppConfig;
use crate::providers::types::{ExecutionMode, ObservationFrame, TranscriptLedger};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlaybookEntry {
    /// Normalized domain (e.g. `github.com`, `arxiv.org`) or desktop window slug (`app_vscode`, `app_obsidian`)
    pub key: String,
    /// `"site"` or `"app"`
    pub kind: String,
    pub title: String,
    pub revision: u32,
    pub enabled: bool,
    /// When `pinned == true`, automatic post-run distillation will never overwrite user's manual edits.
    pub pinned: bool,
    pub updated_at: u64,
    pub rules_markdown: String,
}

/// White-box, cross-engine Site & App Playbook Memory Store (`<data_root_dir>/playbooks/*.md`).
/// Inspired by OpenAI's `path + revision` editable memory notes, stored transparently as local Markdown
/// with YAML frontmatter so both OpenAI & Gemini engines share 90%+ prefix-cached site shortcuts
/// while the user can view, edit, pin, create, or delete any playbook in the UI!
pub struct PlaybookStore {
    writes: std::sync::Mutex<()>,
    config: AppConfig,
    client: reqwest::Client,
}

impl PlaybookStore {
    pub fn new(config: AppConfig, client: reqwest::Client) -> Self {
        let _ = fs::create_dir_all(config.playbooks_dir());
        Self {
            config,
            client,
            writes: std::sync::Mutex::new(()),
        }
    }

    pub fn dir(&self) -> PathBuf {
        self.config.playbooks_dir()
    }

    pub fn list_all(&self) -> Vec<PlaybookEntry> {
        let dir = self.dir();
        let Ok(rd) = fs::read_dir(&dir) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in rd.flatten() {
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("md") {
                if let Some(pb) = read_playbook_file(&path) {
                    out.push(pb);
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.updated_at));
        out
    }

    pub fn get(&self, key: &str) -> Option<PlaybookEntry> {
        let safe = sanitize_playbook_key(key)?;
        read_playbook_file(&self.dir().join(format!("{safe}.md")))
    }

    pub fn upsert(&self, entry: PlaybookEntry) -> Result<PlaybookEntry, String> {
        let _write = self.writes.lock().map_err(|e| e.to_string())?;
        self.write_entry(entry)
    }

    fn write_entry(&self, mut entry: PlaybookEntry) -> Result<PlaybookEntry, String> {
        let safe = sanitize_playbook_key(&entry.key)
            .ok_or_else(|| "手册标识不能为空（请输入域名如 github.com 或软件名）".to_string())?;
        entry.key = safe.clone();
        if entry.title.trim().is_empty() {
            entry.title = safe.clone();
        }
        if entry.kind != "app" {
            entry.kind = "site".to_string();
        }
        if entry.revision == 0 {
            entry.revision = 1;
        }
        entry.updated_at = now_unix_secs();
        entry.rules_markdown = entry.rules_markdown.trim().to_string();

        let dir = self.dir();
        fs::create_dir_all(&dir).map_err(|e| format!("Create playbooks dir failed: {e}"))?;
        let raw = format_playbook_markdown(&entry);
        fs::write(dir.join(format!("{safe}.md")), raw)
            .map_err(|e| format!("Write playbook failed: {e}"))?;
        Ok(entry)
    }

    pub fn delete(&self, key: &str) -> Result<(), String> {
        let _write = self.writes.lock().map_err(|e| e.to_string())?;
        let Some(safe) = sanitize_playbook_key(key) else {
            return Ok(());
        };
        let p = self.dir().join(format!("{safe}.md"));
        if p.exists() {
            fs::remove_file(p).map_err(|e| format!("Delete playbook failed: {e}"))?;
        }
        Ok(())
    }

    /// Match active browser domain or desktop foreground window to an enabled playbook's concise prompt block.
    pub fn match_active_hint(
        &self,
        mode: ExecutionMode,
        frame: &ObservationFrame,
    ) -> Option<String> {
        let (key, _) = derive_target_key(mode, frame)?;
        let pb = self.get(&key)?;
        if !pb.enabled || pb.rules_markdown.trim().is_empty() {
            return None;
        }
        let clipped: String = pb.rules_markdown.chars().take(1200).collect();
        Some(format!(
            "Target: {} (v{})\n{}",
            pb.title, pb.revision, clipped
        ))
    }

    /// Lightweight `0ms` Playbook lookup for Live Co-Pilot using active browser URL or desktop `HWND`
    /// without requiring a full PNG `ObservationFrame` (`WP77`).
    pub fn match_live_context_playbook(
        &self,
        mode: ExecutionMode,
        browser_url: Option<&str>,
        desktop_app_name: Option<&str>,
    ) -> Option<(PlaybookEntry, String)> {
        let key = derive_live_target_key(mode, browser_url, desktop_app_name)?.0;
        let pb = self.get(&key)?;
        if !pb.enabled || pb.rules_markdown.trim().is_empty() {
            return None;
        }
        let clipped: String = pb.rules_markdown.chars().take(600).collect();
        let brief = format!("[Playbook {} v{}]: {}", pb.title, pb.revision, clipped);
        Some((pb, brief))
    }

    /// Voice/Copilot-driven incremental Playbook rule persistence with privacy sanitization and `pinned` lock safety (`WP77`).
    pub fn remember_live_rule(
        &self,
        mode: ExecutionMode,
        explicit_key: Option<&str>,
        browser_url: Option<&str>,
        desktop_app_name: Option<&str>,
        raw_rule: &str,
        set_pinned: Option<bool>,
    ) -> Result<PlaybookEntry, String> {
        let (key, default_title) = if let Some(k) =
            explicit_key.map(str::trim).filter(|s| !s.is_empty())
        {
            let safe = sanitize_playbook_key(k).ok_or_else(|| "无效的手册目标标识".to_string())?;
            (safe.clone(), k.to_string())
        } else {
            derive_live_target_key(mode, browser_url, desktop_app_name).ok_or_else(|| {
                "无法从当前网页或桌面窗口推断手册标识，请显式指定 target_key".to_string()
            })?
        };

        let _write = self.writes.lock().map_err(|e| e.to_string())?;
        let existing = self.get(&key);
        if let Some(ref ex) = existing {
            if ex.pinned && set_pinned != Some(false) && !raw_rule.trim().is_empty() {
                return Err(format!(
                    "《{}》手册当前已锁定 (Pinned)，为保护你的手动编辑未直接覆盖；可在『记忆手册』抽屉解锁或明确要求取消锁定",
                    ex.title
                ));
            }
        }

        let sanitized_rule = sanitize_voice_playbook_rule(raw_rule);
        if sanitized_rule.is_empty() && set_pinned.is_none() {
            return Err("待记录的操作规律不能为空".to_string());
        }

        let next_rules = match existing {
            Some(ref ex) if sanitized_rule.is_empty() => ex.rules_markdown.clone(),
            Some(ref ex) => merge_playbook_bullet_rule(&ex.rules_markdown, &sanitized_rule),
            None => format!("- {sanitized_rule}"),
        };
        let next_rev = existing.as_ref().map_or(1, |e| e.revision + 1);
        let next_pinned = set_pinned.unwrap_or_else(|| existing.as_ref().is_some_and(|e| e.pinned));
        let entry = PlaybookEntry {
            key: key.clone(),
            kind: existing
                .as_ref()
                .map(|e| e.kind.clone())
                .unwrap_or_else(|| {
                    if mode == ExecutionMode::Desktop && key.starts_with("app_") {
                        "app".to_string()
                    } else {
                        "site".to_string()
                    }
                }),
            title: existing.map(|e| e.title).unwrap_or(default_title),
            revision: next_rev,
            enabled: true,
            pinned: next_pinned,
            updated_at: now_unix_secs(),
            rules_markdown: next_rules,
        };
        self.write_entry(entry)
    }

    /// Non-blocking, privacy-sanitized post-run distillation:
    /// Only triggers when `steps_executed >= 4` or `had_steering_or_retry == true`,
    /// strips user-typed literal values, and uses ultra-cheap `gpt-6-luna` (`< $0.0002`)
    /// (or `gemini-4-hydrogen`) to distill reusable UI navigation & pitfall rules.
    pub async fn maybe_auto_distill(
        &self,
        mode: ExecutionMode,
        target: Option<(String, String)>,
        ledger: &TranscriptLedger,
        steps_executed: usize,
        had_steering_or_retry: bool,
    ) -> Option<PlaybookEntry> {
        if steps_executed < 4 && !had_steering_or_retry {
            return None;
        }
        let (key, default_title) = target?;
        let existing = self.get(&key);
        if let Some(ref ex) = existing {
            if ex.pinned || !ex.enabled {
                return None;
            }
        }

        let mut local = ledger.clone();
        local.entries.retain(|entry| match mode {
            ExecutionMode::Browser => {
                entry
                    .url
                    .as_deref()
                    .and_then(|s| url::Url::parse(s).ok())
                    .and_then(|u| sanitize_playbook_key(u.host_str()?.trim_start_matches("www.")))
                    .as_deref()
                    == Some(&key)
            }
            ExecutionMode::Desktop => entry.url.as_deref() == Some(key.as_str()),
        });
        let sanitized_trace = sanitize_ledger_for_distillation(&local);
        if sanitized_trace.trim().is_empty() {
            return None;
        }

        let existing_rules = existing
            .as_ref()
            .map(|e| e.rules_markdown.as_str())
            .unwrap_or("(none)");
        let prompt = format!(
            "You maintain a concise UI navigation Playbook (<= 6 bullet points, <= 220 words, in Chinese) for `{key}`.\n\
             Existing playbook rules:\n{existing_rules}\n\n\
             Sanitized completed trajectory:\n{sanitized_trace}\n\n\
             Decide if this trajectory reveals genuinely reusable navigation shortcuts, layout landmarks, or UI pitfalls \
             not already covered. NEVER include personal queries, usernames, emails, numbers, or task-specific topics.\n\
             Respond strictly as JSON: {{\"worth_updating\": true/false, \"rules_markdown\": \"- ...\\n- ...\"}}"
        );

        let parsed = if let Some(oai_key) = self.config.openai_api_key() {
            self.distill_via_openai(&oai_key, &prompt).await.ok()?
        } else {
            let gem_key = self.config.gemini_api_key()?;
            self.distill_via_gemini(&gem_key, &prompt).await.ok()?
        };

        if !parsed["worth_updating"].as_bool().unwrap_or(false) {
            return None;
        }
        let next_rules = parsed["rules_markdown"]
            .as_str()
            .map(str::trim)
            .filter(|s| s.len() >= 16)?;

        let _write = self.writes.lock().ok()?;
        if self.get(&key) != existing {
            return None;
        }
        let next_rev = existing.as_ref().map_or(1, |e| e.revision + 1);
        let entry = PlaybookEntry {
            key: key.clone(),
            kind: if mode == ExecutionMode::Desktop {
                "app".to_string()
            } else {
                "site".to_string()
            },
            title: existing.map(|e| e.title).unwrap_or_else(|| default_title),
            revision: next_rev,
            enabled: true,
            pinned: false,
            updated_at: now_unix_secs(),
            rules_markdown: next_rules.to_string(),
        };
        self.write_entry(entry).ok()
    }

    async fn distill_via_openai(&self, api_key: &str, prompt: &str) -> Result<Value, String> {
        let url = format!(
            "{}/responses",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .bearer_auth(api_key)
            .timeout(std::time::Duration::from_secs(18))
            .json(&json!({
                "model": "gpt-6-luna",
                "input": prompt,
                "text": {
                    "format": {
                        "type": "json_schema",
                        "name": "playbook_distill",
                        "strict": true,
                        "schema": {
                            "type": "object",
                            "properties": {
                                "worth_updating": { "type": "boolean" },
                                "rules_markdown": { "type": "string" }
                            },
                            "required": ["worth_updating", "rules_markdown"],
                            "additionalProperties": false
                        }
                    }
                },
                "store": false
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let val: Value = resp.json().await.map_err(|e| e.to_string())?;
        let txt = val["output"]
            .as_array()
            .and_then(|arr| {
                arr.iter()
                    .find(|i| i["type"].as_str() == Some("message"))
                    .and_then(|m| m["content"][0]["text"].as_str())
            })
            .ok_or_else(|| "Empty distill output".to_string())?;
        serde_json::from_str(txt).map_err(|e| e.to_string())
    }

    async fn distill_via_gemini(&self, api_key: &str, prompt: &str) -> Result<Value, String> {
        let url = format!(
            "{}/models/gemini-4-hydrogen:generateContent",
            self.config.gemini_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .header("x-goog-api-key", api_key)
            .timeout(std::time::Duration::from_secs(18))
            .json(&json!({
                "contents": [{"role": "user", "parts": [{"text": prompt}]}],
                "generationConfig": { "responseMimeType": "application/json" }
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let val: Value = resp.json().await.map_err(|e| e.to_string())?;
        let txt = val["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .ok_or_else(|| "Empty Gemini distill".to_string())?;
        serde_json::from_str(txt).map_err(|e| e.to_string())
    }
}

pub fn derive_live_target_key(
    mode: ExecutionMode,
    browser_url: Option<&str>,
    desktop_app_name: Option<&str>,
) -> Option<(String, String)> {
    match mode {
        ExecutionMode::Browser => {
            let raw_url = browser_url?;
            let parsed = url::Url::parse(raw_url).ok()?;
            let host = parsed
                .host_str()?
                .trim_start_matches("www.")
                .to_ascii_lowercase();
            if host.is_empty() || host == "about" {
                return None;
            }
            let safe = sanitize_playbook_key(&host)?;
            Some((safe, host))
        }
        ExecutionMode::Desktop => {
            let app_segment = desktop_app_name?.trim();
            if app_segment.is_empty() {
                return None;
            }
            let slug = sanitize_playbook_key(&format!("app_{app_segment}"))?;
            if slug == "app" {
                return None;
            }
            Some((slug, app_segment.chars().take(36).collect()))
        }
    }
}

pub fn sanitize_voice_playbook_rule(raw: &str) -> String {
    let stripped = crate::desktop_host::sanitize_shared_snippet(raw);
    let words: Vec<String> = stripped
        .trim()
        .trim_start_matches(['-', '*', '•', ' '])
        .split_whitespace()
        .map(|tok| {
            let digit_cnt = tok.chars().filter(|c| c.is_ascii_digit()).count();
            if tok.contains('@') && tok.contains('.') {
                "<EMAIL>".to_string()
            } else if digit_cnt >= 6 {
                "<NUM>".to_string()
            } else if tok.starts_with("http://") || tok.starts_with("https://") {
                url::Url::parse(tok)
                    .ok()
                    .map(|u| format!("{}{}", u.origin().ascii_serialization(), u.path()))
                    .unwrap_or_else(|| tok.to_string())
            } else {
                tok.to_string()
            }
        })
        .collect();
    words.join(" ").chars().take(260).collect()
}

fn merge_playbook_bullet_rule(existing: &str, new_bullet_body: &str) -> String {
    let mut lines: Vec<String> = existing
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    let candidate = format!("- {new_bullet_body}");
    if !lines.iter().any(|l| l.eq_ignore_ascii_case(&candidate)) {
        lines.push(candidate);
    }
    if lines.len() > 8 {
        let drop_n = lines.len() - 8;
        lines.drain(0..drop_n);
    }
    lines.join("\n")
}

pub fn derive_target_key(
    mode: ExecutionMode,
    frame: &ObservationFrame,
) -> Option<(String, String)> {
    match mode {
        ExecutionMode::Browser => {
            let raw_url = frame.current_url.as_deref()?;
            let parsed = url::Url::parse(raw_url).ok()?;
            let host = parsed
                .host_str()?
                .trim_start_matches("www.")
                .to_ascii_lowercase();
            if host.is_empty() || host == "about" {
                return None;
            }
            let safe = sanitize_playbook_key(&host)?;
            Some((safe, host))
        }
        ExecutionMode::Desktop => {
            let Some(crate::providers::types::ObservationTarget::Desktop {
                application: Some(app_segment),
                ..
            }) = &frame.target
            else {
                return None;
            };
            let slug = sanitize_playbook_key(&format!("app_{app_segment}"))?;
            if slug == "app" {
                return None;
            }
            Some((slug, app_segment.chars().take(36).collect()))
        }
    }
}

pub fn sanitize_playbook_key(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else if c.is_whitespace() {
                '_'
            } else {
                '-'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches(['.', '-', '_']);
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.chars().take(64).collect())
    }
}

/// Strip quoted typed text, emails, URLs with query strings, and long digit sequences from `TranscriptLedger`
/// before sending to the background playbook distiller so user secrets/inputs never enter Playbooks.
pub fn sanitize_ledger_for_distillation(ledger: &TranscriptLedger) -> String {
    let mut lines = Vec::new();
    for e in &ledger.entries {
        let clean_intent = redact_quoted_and_sensitive(&e.intent);
        let clean_outcome = redact_quoted_and_sensitive(&e.host_outcome);
        let loc = e
            .url
            .as_deref()
            .and_then(|u| url::Url::parse(u).ok())
            .map(|u| format!("{}{}", u.origin().ascii_serialization(), u.path()))
            .unwrap_or_else(|| "desktop".to_string());
        lines.push(format!(
            "- Step {}: {} -> {} (@ {})",
            e.step, clean_intent, clean_outcome, loc
        ));
    }
    lines.join("\n")
}

fn redact_quoted_and_sensitive(s: &str) -> String {
    // Replace anything inside double quotes `"..."` with `"<REDACTED>"`
    let mut out = String::with_capacity(s.len());
    let mut in_quotes = false;
    for ch in s.chars() {
        if ch == '"' {
            if !in_quotes {
                in_quotes = true;
                out.push_str("\"<REDACTED>\"");
            } else {
                in_quotes = false;
            }
            continue;
        }
        if !in_quotes {
            out.push(ch);
        }
    }
    // Redact email-like tokens or 6+ consecutive digits
    out.split_whitespace()
        .map(|tok| {
            let digit_cnt = tok.chars().filter(|c| c.is_ascii_digit()).count();
            if tok.contains('@') && tok.contains('.') {
                "<EMAIL>".to_string()
            } else if digit_cnt >= 6 {
                "<NUM>".to_string()
            } else {
                tok.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn format_playbook_markdown(e: &PlaybookEntry) -> String {
    format!(
        "---\nkey: {}\nkind: {}\ntitle: {}\nrevision: {}\nenabled: {}\npinned: {}\nupdated_at: {}\n---\n\n{}\n",
        e.key,
        e.kind,
        e.title.replace('\n', " "),
        e.revision,
        e.enabled,
        e.pinned,
        e.updated_at,
        e.rules_markdown
    )
}

fn read_playbook_file(path: &Path) -> Option<PlaybookEntry> {
    let raw = fs::read_to_string(path).ok()?;
    let fallback_key = path.file_stem()?.to_string_lossy().into_owned();
    let trimmed = raw.trim_start();
    if !trimmed.starts_with("---") {
        return Some(PlaybookEntry {
            key: fallback_key.clone(),
            kind: "site".to_string(),
            title: fallback_key,
            revision: 1,
            enabled: true,
            pinned: false,
            updated_at: 0,
            rules_markdown: trimmed.to_string(),
        });
    }
    let after_open = &trimmed[3..];
    let close_idx = after_open.find("\n---")?;
    let fm = &after_open[..close_idx];
    let body = after_open[close_idx + 4..].trim().to_string();

    let mut key = fallback_key.clone();
    let mut kind = "site".to_string();
    let mut title = fallback_key;
    let mut revision = 1u32;
    let mut enabled = true;
    let mut pinned = false;
    let mut updated_at = 0u64;

    for line in fm.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let val = v.trim();
        match k.trim() {
            "key" if !val.is_empty() => key = val.to_string(),
            "kind" if !val.is_empty() => kind = val.to_string(),
            "title" if !val.is_empty() => title = val.to_string(),
            "revision" => revision = val.parse().unwrap_or(1),
            "enabled" => enabled = val.parse().unwrap_or(true),
            "pinned" => pinned = val.parse().unwrap_or(false),
            "updated_at" => updated_at = val.parse().unwrap_or(0),
            _ => {}
        }
    }

    Some(PlaybookEntry {
        key,
        kind,
        title,
        revision,
        enabled,
        pinned,
        updated_at,
        rules_markdown: body,
    })
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::types::{EngineId, LedgerEntry};

    #[test]
    fn distinct_chinese_software_keeps_separate_keys() {
        assert_ne!(
            sanitize_playbook_key("app_记事本"),
            sanitize_playbook_key("app_计算器")
        );
    }

    #[test]
    fn playbook_frontmatter_roundtrip_and_ledger_privacy_redaction_work() {
        let entry = PlaybookEntry {
            key: "github.com".into(),
            kind: "site".into(),
            title: "GitHub 导航诀窍".into(),
            revision: 3,
            enabled: true,
            pinned: true,
            updated_at: 1798000000,
            rules_markdown: "- 仓库搜索框优先按 `/` 聚焦\n- 查看 PR 文件差异切 `/files` 标签"
                .into(),
        };
        let md = format_playbook_markdown(&entry);
        let dir = std::env::temp_dir().join("cua_playbook_unit_test");
        let _ = fs::create_dir_all(&dir);
        let file_path = dir.join("github.com.md");
        fs::write(&file_path, md).unwrap();
        let loaded = read_playbook_file(&file_path).expect("parse playbook");
        let _ = fs::remove_file(&file_path);

        assert_eq!(loaded.key, "github.com");
        assert_eq!(loaded.revision, 3);
        assert!(loaded.pinned);
        assert!(loaded.rules_markdown.contains("`/`"));

        let mut ledger = TranscriptLedger::default();
        ledger.record(LedgerEntry {
            step: 1,
            engine: EngineId::OpenAi,
            model: "gpt-6-luna".into(),
            intent: "填入 [e2] = \"secret_pass_123456\" 并联系 alice@corp.org 订单 99887766".into(),
            host_outcome: "a11y_type(e2,len=18)".into(),
            url: Some("https://portal.example.com/login?token=xyz987".into()),
        });
        let sanitized = sanitize_ledger_for_distillation(&ledger);
        assert!(!sanitized.contains("secret_pass"));
        assert!(!sanitized.contains("alice@corp.org"));
        assert!(!sanitized.contains("99887766"));
        assert!(!sanitized.contains("token=xyz987"));
        assert!(sanitized.contains("<REDACTED>"));
    }
}
