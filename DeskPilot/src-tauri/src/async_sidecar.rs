use crate::config::AppConfig;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;
use tokio::sync::{Mutex, Notify};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidecarTaskStatus {
    Running,
    Completed,
    Delivered,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BackgroundTaskInfo {
    pub handle: String,
    pub call_id: String,
    pub kind: String,
    pub intent: String,
    pub query: String,
    pub status: SidecarTaskStatus,
    pub elapsed_ms: u64,
    pub sources: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_preview: Option<String>,
}

struct TaskRecord {
    _cancel: tokio::sync::oneshot::Sender<()>,
    instance: Arc<()>,
    info: BackgroundTaskInfo,
    full_output_json: Option<String>,
    is_openai_async_call: bool,
}

pub type SidecarChangeCallback = Arc<dyn Fn() + Send + Sync>;

/// Manages `async: true` non-blocking background web research tasks ("边看边查")
/// alongside foreground CUA navigation, surfacing live intent & status to the Floating Pod UI.
pub struct AsyncSidecarManager {
    config: AppConfig,
    client: reqwest::Client,
    tasks: Mutex<HashMap<String, TaskRecord>>,
    order: Mutex<Vec<String>>,
    notify: Notify,
}

impl AsyncSidecarManager {
    pub fn new(config: AppConfig, client: reqwest::Client) -> Arc<Self> {
        Arc::new(Self {
            config,
            client,
            tasks: Mutex::new(HashMap::new()),
            order: Mutex::new(Vec::new()),
            notify: Notify::new(),
        })
    }

    pub async fn clear(&self) {
        self.tasks.lock().await.clear();
        self.order.lock().await.clear();
    }

    pub async fn cancel_pending(&self) {
        self.tasks
            .lock()
            .await
            .retain(|_, r| r.info.status != SidecarTaskStatus::Running);
        self.notify.notify_waiters();
    }

    pub async fn snapshot_list(&self) -> Vec<BackgroundTaskInfo> {
        let ord = self.order.lock().await.clone();
        let map = self.tasks.lock().await;
        ord.into_iter()
            .filter_map(|h| map.get(&h).map(|r| r.info.clone()))
            .collect()
    }

    /// Spawn a background web research lookup immediately without blocking the foreground CUA step.
    #[allow(clippy::too_many_arguments)]
    pub async fn spawn_web_research(
        self: &Arc<Self>,
        handle: String,
        call_id: String,
        is_openai_async_call: bool,
        query: String,
        allowed_domains: Vec<String>,
        intent: String,
        on_change: Option<SidecarChangeCallback>,
    ) {
        let clean_handle = if handle.trim().is_empty() {
            format!("bg_{}", call_id.chars().take(8).collect::<String>())
        } else {
            handle.trim().to_string()
        };
        let clean_domains: Vec<String> = allowed_domains
            .into_iter()
            .filter_map(|d| sanitize_bare_domain(&d))
            .take(20)
            .collect();

        // Dropping the record also drops its sender, cancelling the request.
        let (cancel, cancelled) = tokio::sync::oneshot::channel();
        let instance = Arc::new(());
        {
            let mut map = self.tasks.lock().await;
            let mut ord = self.order.lock().await;
            if !ord.contains(&clean_handle) {
                ord.push(clean_handle.clone());
            }
            map.insert(
                clean_handle.clone(),
                TaskRecord {
                    _cancel: cancel,
                    instance: instance.clone(),
                    info: BackgroundTaskInfo {
                        handle: clean_handle.clone(),
                        call_id: call_id.clone(),
                        kind: "web_search".to_string(),
                        intent: intent.clone(),
                        query: query.clone(),
                        status: SidecarTaskStatus::Running,
                        elapsed_ms: 0,
                        sources: Vec::new(),
                        result_preview: None,
                    },
                    full_output_json: None,
                    is_openai_async_call,
                },
            );
        }
        if let Some(ref cb) = on_change {
            cb();
        }

        let mgr = Arc::clone(self);
        tokio::spawn(async move {
            let t0 = Instant::now();
            let outcome = tokio::select! {
                biased;
                _=cancelled=>return,
                result=mgr.execute_hosted_web_query(&query, &clean_domains)=>result,
            };
            let elapsed = t0.elapsed().as_millis() as u64;

            {
                let mut map = mgr.tasks.lock().await;
                if let Some(rec) = map.get_mut(&clean_handle) {
                    if !Arc::ptr_eq(&rec.instance, &instance) {
                        return;
                    }
                    rec.info.elapsed_ms = elapsed;
                    match outcome {
                        Ok((summary, sources)) => {
                            let preview: String = summary.chars().take(280).collect();
                            rec.info.status = SidecarTaskStatus::Completed;
                            rec.info.sources = sources.clone();
                            rec.info.result_preview = Some(preview);
                            rec.full_output_json = Some(
                                json!({
                                    "task_handle": clean_handle,
                                    "status": "completed",
                                    "query": query,
                                    "findings_markdown": summary,
                                    "sources": sources,
                                })
                                .to_string(),
                            );
                        }
                        Err(err) => {
                            rec.info.status = SidecarTaskStatus::Failed;
                            rec.info.result_preview = Some(format!("查证异常: {err}"));
                            rec.full_output_json = Some(
                                json!({
                                    "task_handle": clean_handle,
                                    "status": "failed",
                                    "error": err,
                                })
                                .to_string(),
                            );
                        }
                    }
                }
            }
            mgr.notify.notify_waiters();
            if let Some(cb) = on_change {
                cb();
            }
        });
    }

    /// Wait for requested `task_handles` (up to `timeout_secs`) and return:
    /// - `openai_async_outputs`: `(original_call_id, output_json)` items that MUST be delivered BEFORE
    ///   `wait_for_background_tasks`'s own `function_call_output` per OpenAI's `async: true` contract;
    /// - `combined_json_for_gemini_or_summary`: consolidated JSON summary for Gemini / status receipt.
    pub async fn await_handles(
        &self,
        handles: &[String],
        timeout_secs: u64,
        on_change: Option<&SidecarChangeCallback>,
    ) -> (Vec<(String, String)>, Value) {
        let deadline = Instant::now() + std::time::Duration::from_secs(timeout_secs.max(3));
        loop {
            let all_ready = {
                let map = self.tasks.lock().await;
                handles.iter().all(|h| {
                    map.get(h)
                        .is_none_or(|r| r.info.status != SidecarTaskStatus::Running)
                })
            };
            if all_ready || Instant::now() >= deadline {
                break;
            }
            let rem = deadline.saturating_duration_since(Instant::now());
            let _ = tokio::time::timeout(
                rem.min(std::time::Duration::from_millis(250)),
                self.notify.notified(),
            )
            .await;
        }

        let mut openai_outputs = Vec::new();
        let mut results_summary = Vec::new();
        let mut completed_handles = Vec::new();
        {
            let mut map = self.tasks.lock().await;
            for h in handles {
                if let Some(rec) = map.get_mut(h) {
                    if let Some(ref payload) = rec.full_output_json {
                        if rec.is_openai_async_call
                            && rec.info.status != SidecarTaskStatus::Delivered
                        {
                            openai_outputs.push((rec.info.call_id.clone(), payload.clone()));
                        }
                        if let Ok(v) = serde_json::from_str::<Value>(payload) {
                            results_summary.push(v);
                        }
                        rec.info.status = SidecarTaskStatus::Delivered;
                        completed_handles.push(h.clone());
                    } else {
                        results_summary.push(json!({
                            "task_handle": h,
                            "status": "still_running_timeout"
                        }));
                    }
                } else {
                    results_summary.push(json!({
                        "task_handle": h,
                        "status": "unknown_handle"
                    }));
                }
            }
        }
        if let Some(cb) = on_change {
            cb();
        }
        (
            openai_outputs,
            json!({
                "status": "completed",
                "completed_task_handles": completed_handles,
                "results": results_summary,
            }),
        )
    }

    /// Opportunistically drain any already-finished OpenAI `async: true` tool outputs so the model
    /// receives completed background research on the very next turn even before calling `wait_for_background_tasks`!
    pub async fn drain_opportunistic_openai_outputs(
        &self,
        on_change: Option<&SidecarChangeCallback>,
    ) -> Vec<(String, String)> {
        let mut ready = Vec::new();
        {
            let mut map = self.tasks.lock().await;
            for rec in map.values_mut() {
                if rec.is_openai_async_call
                    && matches!(
                        rec.info.status,
                        SidecarTaskStatus::Completed | SidecarTaskStatus::Failed
                    )
                {
                    if let Some(ref payload) = rec.full_output_json {
                        ready.push((rec.info.call_id.clone(), payload.clone()));
                        rec.info.status = SidecarTaskStatus::Delivered;
                    }
                }
            }
        }
        if !ready.is_empty() {
            if let Some(cb) = on_change {
                cb();
            }
        }
        ready
    }

    /// Opportunistically drain completed results for Gemini (injected into observation JSON).
    pub async fn drain_opportunistic_gemini_results(
        &self,
        on_change: Option<&SidecarChangeCallback>,
    ) -> Vec<Value> {
        let mut ready = Vec::new();
        {
            let mut map = self.tasks.lock().await;
            for rec in map.values_mut() {
                if !rec.is_openai_async_call
                    && matches!(
                        rec.info.status,
                        SidecarTaskStatus::Completed | SidecarTaskStatus::Failed
                    )
                {
                    if let Some(ref payload) = rec.full_output_json {
                        if let Ok(v) = serde_json::from_str::<Value>(payload) {
                            ready.push(v);
                        }
                        rec.info.status = SidecarTaskStatus::Delivered;
                    }
                }
            }
        }
        if !ready.is_empty() {
            if let Some(cb) = on_change {
                cb();
            }
        }
        ready
    }

    async fn execute_hosted_web_query(
        &self,
        query: &str,
        allowed_domains: &[String],
    ) -> Result<(String, Vec<String>), String> {
        if let Some(oai_key) = self.config.openai_api_key() {
            let mut web_tool = json!({
                "type": "web_search",
                "search_context_size": "low"
            });
            if !allowed_domains.is_empty() {
                web_tool["filters"] = json!({ "allowed_domains": allowed_domains });
            }
            let url = format!(
                "{}/responses",
                self.config.openai_base_url.trim_end_matches('/')
            );
            let resp = self
                .client
                .post(&url)
                .bearer_auth(&oai_key)
                .json(&json!({
                    "model": "gpt-6-luna",
                    "instructions": "Perform a fast, factual web lookup for the query. Reply with concise Markdown bullet points and exact facts/dates/URLs.",
                    "tools": [web_tool],
                    "include": ["web_search_call.action.sources"],
                    "input": query,
                    "store": false
                }))
                .send()
                .await
                .map_err(|e| format!("Sidecar OpenAI web_search failed: {e}"))?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(format!(
                    "HTTP {status}: {}",
                    text.chars().take(200).collect::<String>()
                ));
            }
            let val: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let mut md_parts = Vec::new();
            let mut urls = Vec::new();
            if let Some(items) = val["output"].as_array() {
                for it in items {
                    if it["type"].as_str() == Some("web_search_call") {
                        if let Some(srcs) = it["action"]["sources"].as_array() {
                            for s in srcs {
                                if let Some(u) = s["url"].as_str() {
                                    let cleaned = strip_utm_openai(u);
                                    if !urls.contains(&cleaned) {
                                        urls.push(cleaned);
                                    }
                                }
                            }
                        }
                    } else if it["type"].as_str() == Some("message") {
                        if let Some(cs) = it["content"].as_array() {
                            for c in cs {
                                if let Some(t) = c["text"].as_str() {
                                    md_parts.push(t.trim().to_string());
                                }
                                if let Some(anns) = c["annotations"].as_array() {
                                    for a in anns {
                                        if let Some(u) = a["url"].as_str() {
                                            let cleaned = strip_utm_openai(u);
                                            if !urls.contains(&cleaned) {
                                                urls.push(cleaned);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            urls.truncate(8);
            return Ok((md_parts.join("\n"), urls));
        }

        if let Some(gem_key) = self.config.gemini_api_key() {
            let url = format!(
                "{}/models/gemini-4-hydrogen:generateContent",
                self.config.gemini_base_url.trim_end_matches('/')
            );
            let resp = self
                .client
                .post(&url)
                .header("x-goog-api-key", &gem_key)
                .json(&json!({
                    "contents": [{"role": "user", "parts": [{"text": query}]}],
                    "tools": [{"google_search": {}}],
                    "systemInstruction": {
                        "parts": [{"text": "Search the web and reply with concise factual Markdown bullet points."}]
                    }
                }))
                .send()
                .await
                .map_err(|e| format!("Sidecar Gemini google_search failed: {e}"))?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(format!(
                    "Gemini HTTP {status}: {}",
                    text.chars().take(200).collect::<String>()
                ));
            }
            let val: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
            let cand = &val["candidates"][0];
            let mut md = Vec::new();
            if let Some(parts) = cand["content"]["parts"].as_array() {
                for p in parts {
                    if let Some(t) = p["text"].as_str() {
                        md.push(t.trim().to_string());
                    }
                }
            }
            let mut urls = Vec::new();
            if let Some(chunks) = cand["groundingMetadata"]["groundingChunks"].as_array() {
                for ch in chunks {
                    if let Some(u) = ch["web"]["uri"].as_str() {
                        urls.push(u.to_string());
                    }
                }
            }
            urls.truncate(8);
            return Ok((md.join("\n"), urls));
        }

        Err("未配置 OPENAI_API_KEY 或 GEMINI_API_KEY，无法发起后台联网查证".to_string())
    }
}

/// Strip `http(s)://` and URL paths so OpenAI `web_search` `allowed_domains` never fails with `400 Invalid domain`.
pub fn sanitize_bare_domain(raw: &str) -> Option<String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let without_scheme = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(&s);
    let host = without_scheme
        .split(['/', '?', '#', ':'])
        .next()
        .unwrap_or("")
        .trim_matches('.');
    if host.contains('.') && !host.contains(char::is_whitespace) {
        Some(host.to_string())
    } else {
        None
    }
}

pub fn strip_utm_openai(raw_url: &str) -> String {
    let Ok(mut parsed) = url::Url::parse(raw_url) else {
        return raw_url.to_string();
    };
    let pairs: Vec<(String, String)> = parsed
        .query_pairs()
        .filter(|(k, v)| !(k == "utm_source" && v == "openai"))
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    if pairs.is_empty() {
        parsed.set_query(None);
    } else {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in pairs {
            ser.append_pair(&k, &v);
        }
        parsed.set_query(Some(&ser.finish()));
    }
    parsed.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_sanitizer_and_utm_cleaner_enforce_openai_web_search_rules() {
        assert_eq!(
            sanitize_bare_domain("https://docs.python.org/en/3/library/"),
            Some("docs.python.org".to_string())
        );
        assert_eq!(sanitize_bare_domain("invalid host"), None);

        assert_eq!(
            strip_utm_openai("https://openai.com/index/gpt-6/?utm_source=openai"),
            "https://openai.com/index/gpt-6/"
        );
        assert_eq!(
            strip_utm_openai("https://arxiv.org/abs/2612.01234?utm_source=openai&v=2"),
            "https://arxiv.org/abs/2612.01234?v=2"
        );
    }
}
