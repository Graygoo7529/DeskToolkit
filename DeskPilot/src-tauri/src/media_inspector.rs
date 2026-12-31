use crate::browser_host::{cdp_active_tab, eval_active_tab_js, BrowserTabManager};
use crate::config::AppConfig;
use crate::providers::types::{ObservationFrame, ViewportPoint};
use base64::Engine;
use image::{imageops::FilterType, GenericImageView, Rgba};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::io::Cursor;
use std::path::Path;
use std::sync::Mutex;
use tauri::AppHandle;

const MAX_FLIGHT_FRAMES: usize = 24;

#[derive(Debug, Clone)]
pub struct FlightFrame {
    pub step: usize,
    pub intent: String,
    pub outcome: String,
    pub telemetry: String,
    pub screenshot_png_b64: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayDiagnosisReport {
    pub frames_inspected: usize,
    pub model: String,
    pub diagnosis_markdown: String,
    pub suggested_followup: String,
}

/// 24-step in-memory ring buffer ("CUA Flight Recorder") + GPT-6.3 Astra progressive
/// `input_audio` & zero-upload `video_read` (`execution: "client"`) media/replay inspector!
pub struct AstraMediaAndReplayInspector {
    config: AppConfig,
    client: reqwest::Client,
    flight_ring: Mutex<VecDeque<FlightFrame>>,
}

impl AstraMediaAndReplayInspector {
    pub fn new(config: AppConfig, client: reqwest::Client) -> Self {
        Self {
            config,
            client,
            flight_ring: Mutex::new(VecDeque::with_capacity(MAX_FLIGHT_FRAMES)),
        }
    }

    pub fn clear_flight_recorder(&self) {
        if let Ok(mut ring) = self.flight_ring.lock() {
            ring.clear();
        }
    }

    pub fn flight_frame_count(&self) -> usize {
        self.flight_ring.lock().map(|r| r.len()).unwrap_or(0)
    }

    pub fn record_flight_step(
        &self,
        step: usize,
        intent: &str,
        outcome: &str,
        target_pt: Option<ViewportPoint>,
        frame: &ObservationFrame,
    ) {
        let Some(ref raw_b64) = frame.screenshot_b64 else {
            return;
        };
        let annotated_b64 = if let Some(pt) = target_pt {
            stamp_crosshair_on_png(raw_b64, pt).unwrap_or_else(|| raw_b64.clone())
        } else {
            raw_b64.clone()
        };

        if let Ok(mut ring) = self.flight_ring.lock() {
            if ring.len() >= MAX_FLIGHT_FRAMES {
                ring.pop_front();
            }
            ring.push_back(FlightFrame {
                step,
                intent: intent.to_string(),
                outcome: outcome.to_string(),
                telemetry: frame.telemetry_line(),
                screenshot_png_b64: annotated_b64,
                width: frame.image_width.max(320),
                height: frame.image_height.max(200),
            });
        }
    }

    /// Inspect a webpage `<video>` / `<audio>` element (e.g. `"video#0"`, `"audio#0"`), direct URL,
    /// or local audio/video file using `gpt-6.3-astra` `input_audio` or `video_read (execution: "client")`.
    pub async fn inspect_media_clip(
        &self,
        app: &AppHandle,
        tabs: &BrowserTabManager,
        source: &str,
        question: &str,
    ) -> Result<String, String> {
        let api_key = self.config.openai_api_key().ok_or_else(|| {
            "音视频原生渐进理解需要配置 OPENAI_API_KEY (gpt-6.3-astra)".to_string()
        })?;

        let src_trim = source.trim();
        let lower = src_trim.to_ascii_lowercase();

        // Branch A: Local audio file or webpage `audio#N` / `.mp3/.wav/.m4a/.ogg/.flac` URL -> native `input_audio`!
        let is_audio_selector = lower.starts_with("audio");
        let is_audio_ext = [".wav", ".mp3", ".m4a", ".ogg", ".flac"]
            .iter()
            .any(|ext| lower.ends_with(ext));
        if is_audio_selector || is_audio_ext {
            let data_url = self
                .resolve_audio_data_url(app, tabs, src_trim, is_audio_selector)
                .await?;
            return self
                .call_astra_native_input_audio(&api_key, &data_url, question)
                .await;
        }

        // Branch B: Webpage `<video>` element (`video#0` or default) -> WebView2 hardware-decoded
        // client-side `video_read (execution: "client")` with CORS-proof CDP clip fallback!
        let vid_idx = lower
            .strip_prefix("video#")
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(0);
        self.inspect_webpage_video_via_astra(&api_key, app, tabs, vid_idx, question)
            .await
    }

    /// Replay the recent recorded CUA steps (`1..N` steps mapped to `0..N` seconds of a virtual video!)
    /// through `gpt-6.3-astra` `video_read (execution: "client")`, allowing Astra to scan low-res thumbnails
    /// and zoom-crop (`frames.crop`) onto exact misclicked UI controls to produce a post-mortem & recovery plan!
    pub async fn diagnose_flight_replay(
        &self,
        user_focus: Option<&str>,
    ) -> Result<ReplayDiagnosisReport, String> {
        let frames: Vec<FlightFrame> = {
            let ring = self
                .flight_ring
                .lock()
                .map_err(|_| "Flight recorder lock poisoned".to_string())?;
            ring.iter().cloned().collect()
        };
        if frames.is_empty() {
            return Err("当前会话尚无带画面的执行步骤可供轨迹复盘".to_string());
        }

        let step_log = frames
            .iter()
            .enumerate()
            .map(|(idx, f)| {
                format!(
                    "t={idx}.0s (Step #{}): intent={:?} | outcome={} | {}",
                    f.step, f.intent, f.outcome, f.telemetry
                )
            })
            .collect::<Vec<_>>()
            .join("\n");

        // Primary path: GPT-6.3 Astra progressive `video_read (execution: "client")`
        if let Some(api_key) = self.config.openai_api_key() {
            let extra = user_focus
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| format!("\nUser specific question: {s}"))
                .unwrap_or_default();
            let prompt = format!(
                "You are auditing a {}-second CUA Flight Recorder replay (1 second = 1 executed GUI step; red crosshairs mark click targets).\n\
                 Step log:\n{step_log}{extra}\n\n\
                 Use `video_read` to scan the steps and `frames.crop` to zoom into any failed, misclicked, or unexpected UI state.\n\
                 Respond in concise Chinese Markdown with:\n\
                 1. **关键画面复盘**：指出哪一步（对应秒数）出现了什么界面变化或偏差；\n\
                 2. **根因定位**：为什么没有达成预期（如弹窗遮挡、未失焦提交、点偏等）；\n\
                 3. **下一步纠偏指令**：最后单独用一行 `SUGGESTED_PROMPT: <一句可直接发送给领航员的执行指令>` 给出最佳恢复操作。",
                frames.len()
            );

            let tools = json!([{ "type": "video_read", "execution": "client" }]);
            let url = format!(
                "{}/responses",
                self.config.openai_base_url.trim_end_matches('/')
            );
            let r1 = self
                .client
                .post(&url)
                .bearer_auth(&api_key)
                .json(&json!({
                    "model": "gpt-6.3-astra",
                    "reasoning": { "effort": "low" },
                    "tools": tools,
                    "input": [{
                        "role": "user",
                        "content": [
                            { "type": "input_video_reference", "execution": "client", "video_id": "cua_flight_replay" },
                            { "type": "input_text", "text": prompt }
                        ]
                    }],
                    "store": true
                }))
                .send()
                .await
                .map_err(|e| format!("Astra replay request failed: {e}"))?;

            let st = r1.status();
            let txt = r1.text().await.unwrap_or_default();
            if !st.is_success() {
                return Err(format!(
                    "Astra video_read HTTP {st}: {}",
                    txt.chars().take(280).collect::<String>()
                ));
            }
            let mut body: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
            let duration_sec = frames.len() as f64;
            let base_w = frames.last().map_or(1280, |f| f.width);
            let base_h = frames.last().map_or(800, |f| f.height);

            for _ in 0..5 {
                let calls: Vec<Value> = body["output"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter(|it| {
                                matches!(
                                    it["type"].as_str(),
                                    Some("video_metadata_call") | Some("video_read_call")
                                )
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();

                if calls.is_empty() {
                    let raw_md = extract_response_text(&body);
                    let (clean_md, suggested) = split_suggested_prompt(&raw_md);
                    return Ok(ReplayDiagnosisReport {
                        frames_inspected: frames.len(),
                        model: "gpt-6.3-astra (video_read)".to_string(),
                        diagnosis_markdown: clean_md,
                        suggested_followup: suggested,
                    });
                }

                let mut tool_outputs = Vec::with_capacity(calls.len());
                for c in calls {
                    let cid = c["call_id"].as_str().unwrap_or("").to_string();
                    if c["type"].as_str() == Some("video_metadata_call") {
                        tool_outputs.push(json!({
                            "type": "video_metadata_call_output",
                            "execution": "client",
                            "call_id": cid,
                            "output": {
                                "duration_seconds": duration_sec,
                                "width": base_w,
                                "height": base_h,
                                "source_fps": 1,
                                "has_audio": false
                            }
                        }));
                    } else if c["type"].as_str() == Some("video_read_call") {
                        let s_sec = c["start_seconds"].as_f64().unwrap_or(0.0).max(0.0);
                        let e_sec = c["end_seconds"]
                            .as_f64()
                            .unwrap_or(duration_sec)
                            .min(duration_sec);
                        let crop = c.get("frames").and_then(|f| f.get("crop"));
                        let size = c.get("frames").and_then(|f| f.get("size"));
                        let mut out_frames = Vec::new();
                        let start_i = (s_sec.floor() as usize).min(frames.len().saturating_sub(1));
                        let end_i = (e_sec.ceil() as usize).clamp(start_i + 1, frames.len());
                        for (idx, ff) in frames.iter().enumerate().take(end_i).skip(start_i) {
                            if let Some(jpeg_url) =
                                slice_png_for_video_read(&ff.screenshot_png_b64, crop, size)
                            {
                                out_frames.push(json!({
                                    "timestamp_seconds": idx as f64,
                                    "image_url": jpeg_url
                                }));
                            }
                        }
                        tool_outputs.push(json!({
                            "type": "video_read_call_output",
                            "execution": "client",
                            "call_id": cid,
                            "status": "completed",
                            "output": { "frames": out_frames }
                        }));
                    }
                }

                let rn = self
                    .client
                    .post(&url)
                    .bearer_auth(&api_key)
                    .json(&json!({
                        "model": "gpt-6.3-astra",
                        "reasoning": { "effort": "low" },
                        "tools": tools,
                        "previous_response_id": body["id"],
                        "input": tool_outputs,
                        "store": true
                    }))
                    .send()
                    .await
                    .map_err(|e| format!("Astra replay continuation failed: {e}"))?;
                let st_n = rn.status();
                let txt_n = rn.text().await.unwrap_or_default();
                if !st_n.is_success() {
                    return Err(format!("Astra continuation HTTP {st_n}: {txt_n}"));
                }
                body = serde_json::from_str(&txt_n).map_err(|e| e.to_string())?;
            }
        }

        // Fallback if only Gemini key is configured: send last 3 key frames to Gemini 4 Neon
        if let Some(gem_key) = self.config.gemini_api_key() {
            let mut parts = vec![json!({
                "text": format!(
                    "复盘以下最近执行步骤与关键帧（红色准星为点击处），用中文 Markdown 给出画面复盘、根因定位，并在最后一行写 `SUGGESTED_PROMPT: <下一步纠偏指令>`：\n{step_log}"
                )
            })];
            for ff in frames.iter().rev().take(3).rev() {
                parts.push(json!({
                    "inlineData": {
                        "mimeType": "image/png",
                        "data": ff.screenshot_png_b64
                    }
                }));
            }
            let url = format!(
                "{}/models/gemini-4-neon:generateContent",
                self.config.gemini_base_url.trim_end_matches('/')
            );
            let resp = self
                .client
                .post(&url)
                .header("x-goog-api-key", &gem_key)
                .json(&json!({ "contents": [{ "role": "user", "parts": parts }] }))
                .send()
                .await
                .map_err(|e| e.to_string())?;
            let val: Value = resp.json().await.map_err(|e| e.to_string())?;
            let raw_md = val["candidates"][0]["content"]["parts"][0]["text"]
                .as_str()
                .unwrap_or("未能生成复盘结论")
                .to_string();
            let (clean_md, suggested) = split_suggested_prompt(&raw_md);
            return Ok(ReplayDiagnosisReport {
                frames_inspected: frames.len().min(3),
                model: "gemini-4-neon".to_string(),
                diagnosis_markdown: clean_md,
                suggested_followup: suggested,
            });
        }

        Err("未配置可用的 OpenAI 或 Gemini 密钥，无法执行轨迹复盘".to_string())
    }

    async fn resolve_audio_data_url(
        &self,
        app: &AppHandle,
        tabs: &BrowserTabManager,
        src: &str,
        is_selector: bool,
    ) -> Result<String, String> {
        let target = if is_selector {
            let idx = src
                .to_ascii_lowercase()
                .strip_prefix("audio#")
                .and_then(|n| n.parse::<usize>().ok())
                .unwrap_or(0);
            let js = format!(
                r#"(() => {{
                    const a = document.querySelectorAll("audio")[{idx}];
                    return a ? (a.currentSrc || a.src || "") : "";
                }})()"#
            );
            eval_active_tab_js(app, tabs, &js)
                .await?
                .as_str()
                .unwrap_or("")
                .to_string()
        } else {
            src.to_string()
        };

        if target.starts_with("data:audio/") {
            return Ok(target);
        }
        if target.starts_with("http://") || target.starts_with("https://") {
            let resp = self
                .client
                .get(&target)
                .send()
                .await
                .map_err(|e| format!("Fetch audio URL failed: {e}"))?;
            let ct = resp
                .headers()
                .get("content-type")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("audio/mpeg")
                .split(';')
                .next()
                .unwrap_or("audio/mpeg")
                .to_string();
            let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
            if bytes.len() > 25 * 1024 * 1024 {
                return Err("内联音频超过 25MB 上限".to_string());
            }
            return Ok(format!(
                "data:{ct};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&bytes)
            ));
        }
        let path = Path::new(&target);
        if path.exists() {
            let bytes = std::fs::read(path).map_err(|e| format!("Read local audio failed: {e}"))?;
            let mime = match path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("wav")
                .to_ascii_lowercase()
                .as_str()
            {
                "mp3" => "audio/mpeg",
                "m4a" => "audio/mp4",
                "ogg" => "audio/ogg",
                "flac" => "audio/flac",
                _ => "audio/wav",
            };
            return Ok(format!(
                "data:{mime};base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&bytes)
            ));
        }
        Err(format!("未能解析音频来源 '{src}'"))
    }

    async fn call_astra_native_input_audio(
        &self,
        api_key: &str,
        audio_data_url: &str,
        question: &str,
    ) -> Result<String, String> {
        let url = format!(
            "{}/responses",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .bearer_auth(api_key)
            .json(&json!({
                "model": "gpt-6.3-astra",
                "reasoning": { "effort": "low" },
                "input": [{
                    "role": "user",
                    "content": [
                        { "type": "input_audio", "audio_url": audio_data_url },
                        { "type": "input_text", "text": question }
                    ]
                }],
                "store": false
            }))
            .send()
            .await
            .map_err(|e| format!("Astra input_audio failed: {e}"))?;
        let st = resp.status();
        let txt = resp.text().await.unwrap_or_default();
        if !st.is_success() {
            return Err(format!("Astra input_audio HTTP {st}: {txt}"));
        }
        let body: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
        Ok(extract_response_text(&body))
    }

    /// Analyze an inline `data:audio/...;base64,...` clip (such as the user's recent 12s raw speech
    /// or a pasted/attached audio file) via `gpt-6.3-astra` `input_audio` or Gemini 4 native audio (`WP79`/`WP81`).
    pub async fn analyze_audio_data_url(
        &self,
        audio_data_url: &str,
        question: &str,
    ) -> Result<String, String> {
        if let Some(oai_key) = self.config.openai_api_key() {
            return self
                .call_astra_native_input_audio(&oai_key, audio_data_url, question)
                .await;
        }
        if let Some(gem_key) = self.config.gemini_api_key() {
            let (mime, raw_b64) = audio_data_url
                .strip_prefix("data:")
                .and_then(|s| s.split_once(";base64,"))
                .unwrap_or(("audio/wav", audio_data_url));
            let url = format!(
                "{}/interactions",
                self.config.gemini_base_url.trim_end_matches('/')
            );
            let resp = self
                .client
                .post(&url)
                .header("x-goog-api-key", &gem_key)
                .header("Api-Revision", "2026-05-20")
                .json(&json!({
                    "model": "gemini-4-hydrogen",
                    "store": false,
                    "input": [
                        { "type": "audio", "mime_type": mime, "data": raw_b64 },
                        { "type": "text", "text": question }
                    ]
                }))
                .send()
                .await
                .map_err(|e| format!("Gemini audio analysis failed: {e}"))?;
            let st = resp.status();
            let txt = resp.text().await.unwrap_or_default();
            if !st.is_success() {
                return Err(format!("Gemini audio HTTP {st}: {txt}"));
            }
            let body: Value = serde_json::from_str(&txt).map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for step in body["steps"].as_array().into_iter().flatten() {
                for c in step["content"].as_array().into_iter().flatten() {
                    if let Some(t) = c["text"].as_str().map(str::trim).filter(|s| !s.is_empty()) {
                        out.push(t.to_string());
                    }
                }
            }
            return Ok(out.join("\n"));
        }
        Err("未检测到 OPENAI_API_KEY 或 GEMINI_API_KEY".to_string())
    }

    /// Analyze an explicitly attached/pasted image, audio, or video payload from the Copilot composer (`WP81`).
    pub async fn analyze_composer_media(
        &self,
        kind: &str,
        mime_type: &str,
        data_b64: &str,
        question: &str,
    ) -> Result<String, String> {
        let clean_b64 = data_b64
            .trim()
            .split_once(";base64,")
            .map(|(_, b)| b)
            .unwrap_or(data_b64.trim());
        match kind {
            "audio" => {
                let data_url = format!("data:{mime_type};base64,{clean_b64}");
                self.analyze_audio_data_url(&data_url, question).await
            }
            "image" => {
                if let Some(oai_key) = self.config.openai_api_key() {
                    let url = format!(
                        "{}/responses",
                        self.config.openai_base_url.trim_end_matches('/')
                    );
                    let resp = self
                        .client
                        .post(&url)
                        .bearer_auth(&oai_key)
                        .json(&json!({
                            "model": "gpt-6.1-terra",
                            "store": false,
                            "input": [{
                                "role": "user",
                                "content": [
                                    { "type": "input_text", "text": question },
                                    {
                                        "type": "input_image",
                                        "image_url": format!("data:{mime_type};base64,{clean_b64}"),
                                        "detail": "original"
                                    }
                                ]
                            }]
                        }))
                        .send()
                        .await
                        .map_err(|e| e.to_string())?;
                    if !resp.status().is_success() {
                        return Err(format!("HTTP {}", resp.status()));
                    }
                    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
                    return Ok(extract_response_text(&body));
                }
                if let Some(gem_key) = self.config.gemini_api_key() {
                    let url = format!(
                        "{}/interactions",
                        self.config.gemini_base_url.trim_end_matches('/')
                    );
                    let resp = self
                        .client
                        .post(&url)
                        .header("x-goog-api-key", &gem_key)
                        .header("Api-Revision", "2026-05-20")
                        .json(&json!({
                            "model": "gemini-4-hydrogen",
                            "store": false,
                            "input": [
                                { "type": "text", "text": question },
                                { "type": "image", "mime_type": mime_type, "data": clean_b64 }
                            ]
                        }))
                        .send()
                        .await
                        .map_err(|e| e.to_string())?;
                    if !resp.status().is_success() {
                        return Err(format!("HTTP {}", resp.status()));
                    }
                    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
                    let mut out = Vec::new();
                    for step in body["steps"].as_array().into_iter().flatten() {
                        for c in step["content"].as_array().into_iter().flatten() {
                            if let Some(t) =
                                c["text"].as_str().map(str::trim).filter(|s| !s.is_empty())
                            {
                                out.push(t.to_string());
                            }
                        }
                    }
                    return Ok(out.join("\n"));
                }
                Err("未配置视觉模型 API Key".to_string())
            }
            "video" => {
                if let Some(gem_key) = self.config.gemini_api_key() {
                    let url = format!(
                        "{}/interactions",
                        self.config.gemini_base_url.trim_end_matches('/')
                    );
                    let resp = self
                        .client
                        .post(&url)
                        .header("x-goog-api-key", &gem_key)
                        .header("Api-Revision", "2026-05-20")
                        .json(&json!({
                            "model": "gemini-4-hydrogen",
                            "store": false,
                            "input": [
                                { "type": "video", "mime_type": mime_type, "data": clean_b64 },
                                { "type": "text", "text": question }
                            ]
                        }))
                        .send()
                        .await
                        .map_err(|e| e.to_string())?;
                    if resp.status().is_success() {
                        let body: Value = resp.json().await.map_err(|e| e.to_string())?;
                        let mut out = Vec::new();
                        for step in body["steps"].as_array().into_iter().flatten() {
                            for c in step["content"].as_array().into_iter().flatten() {
                                if let Some(t) =
                                    c["text"].as_str().map(str::trim).filter(|s| !s.is_empty())
                                {
                                    out.push(t.to_string());
                                }
                            }
                        }
                        if !out.is_empty() {
                            return Ok(out.join("\n"));
                        }
                    }
                }
                if let Some(oai_key) = self.config.openai_api_key() {
                    let url = format!(
                        "{}/responses",
                        self.config.openai_base_url.trim_end_matches('/')
                    );
                    let resp = self
                        .client
                        .post(&url)
                        .bearer_auth(&oai_key)
                        .json(&json!({
                            "model": "gpt-6.3-astra",
                            "reasoning": { "effort": "low" },
                            "store": false,
                            "input": [{
                                "role": "user",
                                "content": [
                                    {
                                        "type": "input_video",
                                        "video_url": format!("data:{mime_type};base64,{clean_b64}")
                                    },
                                    { "type": "input_text", "text": question }
                                ]
                            }]
                        }))
                        .send()
                        .await
                        .map_err(|e| e.to_string())?;
                    if !resp.status().is_success() {
                        let err_t = resp.text().await.unwrap_or_default();
                        return Err(format!(
                            "视频分析失败: {}",
                            err_t.chars().take(200).collect::<String>()
                        ));
                    }
                    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
                    return Ok(extract_response_text(&body));
                }
                Err("未配置视频理解模型 API Key".to_string())
            }
            other => Err(format!("不支持的附件类型: {other}")),
        }
    }

    async fn inspect_webpage_video_via_astra(
        &self,
        api_key: &str,
        app: &AppHandle,
        tabs: &BrowserTabManager,
        vid_idx: usize,
        question: &str,
    ) -> Result<String, String> {
        let meta_js = format!(
            r#"(() => {{
                const v = document.querySelectorAll("video")[{vid_idx}];
                if (!v) return null;
                const r = v.getBoundingClientRect();
                return {{
                    duration: Number.isFinite(v.duration) && v.duration > 0 ? v.duration : 10,
                    width: v.videoWidth || Math.max(Math.round(r.width), 640),
                    height: v.videoHeight || Math.max(Math.round(r.height), 360),
                    rect: {{ x: Math.max(0, r.left), y: Math.max(0, r.top), width: Math.max(16, r.width), height: Math.max(16, r.height) }}
                }};
            }})()"#
        );
        let meta = eval_active_tab_js(app, tabs, &meta_js).await?;
        if meta.is_null() {
            return Err(format!("当前页面未找到 <video> 元素 (video#{vid_idx})"));
        }
        let duration = meta["duration"].as_f64().unwrap_or(10.0).clamp(1.0, 3600.0);
        let vw = meta["width"].as_u64().unwrap_or(640) as u32;
        let vh = meta["height"].as_u64().unwrap_or(360) as u32;

        let tools = json!([{ "type": "video_read", "execution": "client" }]);
        let url = format!(
            "{}/responses",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let r1 = self
            .client
            .post(&url)
            .bearer_auth(api_key)
            .json(&json!({
                "model": "gpt-6.3-astra",
                "reasoning": { "effort": "low" },
                "tools": tools,
                "input": [{
                    "role": "user",
                    "content": [
                        { "type": "input_video_reference", "execution": "client", "video_id": format!("page_video_{vid_idx}") },
                        { "type": "input_text", "text": question }
                    ]
                }],
                "store": true
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !r1.status().is_success() {
            let err = r1.text().await.unwrap_or_default();
            return Err(format!("Astra video_read HTTP error: {err}"));
        }
        let mut body: Value = r1.json().await.map_err(|e| e.to_string())?;

        for _ in 0..5 {
            let calls: Vec<Value> = body["output"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter(|it| {
                            matches!(
                                it["type"].as_str(),
                                Some("video_metadata_call") | Some("video_read_call")
                            )
                        })
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if calls.is_empty() {
                return Ok(extract_response_text(&body));
            }

            let mut outputs = Vec::with_capacity(calls.len());
            for c in calls {
                let cid = c["call_id"].as_str().unwrap_or("").to_string();
                if c["type"].as_str() == Some("video_metadata_call") {
                    outputs.push(json!({
                        "type": "video_metadata_call_output",
                        "execution": "client",
                        "call_id": cid,
                        "output": {
                            "duration_seconds": duration,
                            "width": vw,
                            "height": vh,
                            "source_fps": 10,
                            "has_audio": false
                        }
                    }));
                } else if c["type"].as_str() == Some("video_read_call") {
                    let s_sec = c["start_seconds"].as_f64().unwrap_or(0.0).max(0.0);
                    let e_sec = c["end_seconds"].as_f64().unwrap_or(duration).min(duration);
                    let fps = c["frames"]["fps"].as_f64().unwrap_or(1.0).clamp(0.25, 4.0);
                    let crop = c.get("frames").and_then(|f| f.get("crop"));
                    let size = c.get("frames").and_then(|f| f.get("size"));
                    let step = 1.0 / fps;
                    let mut cur = s_sec;
                    let mut sampled = Vec::new();
                    while cur < e_sec - 1e-4 && sampled.len() < 12 {
                        if let Ok(data_url) =
                            grab_webpage_video_frame(app, tabs, vid_idx, cur, vw, vh, crop, size)
                                .await
                        {
                            sampled.push(json!({
                                "timestamp_seconds": (cur * 100.0).round() / 100.0,
                                "image_url": data_url
                            }));
                        }
                        cur += step;
                    }
                    outputs.push(json!({
                        "type": "video_read_call_output",
                        "execution": "client",
                        "call_id": cid,
                        "status": "completed",
                        "output": { "frames": sampled }
                    }));
                }
            }

            let rn = self
                .client
                .post(&url)
                .bearer_auth(api_key)
                .json(&json!({
                    "model": "gpt-6.3-astra",
                    "reasoning": { "effort": "low" },
                    "tools": tools,
                    "previous_response_id": body["id"],
                    "input": outputs,
                    "store": true
                }))
                .send()
                .await
                .map_err(|e| e.to_string())?;
            if !rn.status().is_success() {
                let err = rn.text().await.unwrap_or_default();
                return Err(format!("Astra video_read continuation error: {err}"));
            }
            body = rn.json().await.map_err(|e| e.to_string())?;
        }
        Ok(extract_response_text(&body))
    }
}

#[allow(clippy::too_many_arguments)]
async fn grab_webpage_video_frame(
    app: &AppHandle,
    tabs: &BrowserTabManager,
    vid_idx: usize,
    ts: f64,
    vw: u32,
    vh: u32,
    crop: Option<&Value>,
    size: Option<&Value>,
) -> Result<String, String> {
    let sx = crop
        .and_then(|c| c["x"].as_u64())
        .unwrap_or(0)
        .min(u64::from(vw.saturating_sub(1)));
    let sy = crop
        .and_then(|c| c["y"].as_u64())
        .unwrap_or(0)
        .min(u64::from(vh.saturating_sub(1)));
    let sw = crop
        .and_then(|c| c["width"].as_u64())
        .unwrap_or(u64::from(vw))
        .min(u64::from(vw) - sx)
        .max(8);
    let sh = crop
        .and_then(|c| c["height"].as_u64())
        .unwrap_or(u64::from(vh))
        .min(u64::from(vh) - sy)
        .max(8);
    let dw = size
        .and_then(|s| s["width"].as_u64())
        .unwrap_or(sw)
        .clamp(32, 1280);
    let dh = size
        .and_then(|s| s["height"].as_u64())
        .unwrap_or(sh)
        .clamp(32, 960);

    // First try direct off-screen `<canvas>` drawImage; if cross-origin CORS blocks `toDataURL`,
    // return `{ corsBlocked: true, rect }` and fall back seamlessly to privileged CDP `Page.captureScreenshot({ clip })`!
    let js = format!(
        r#"new Promise((resolve) => {{
            const v = document.querySelectorAll("video")[{vid_idx}];
            if (!v) {{ resolve({{ error: "no_video" }}); return; }}
            const capture = () => {{
                const r = v.getBoundingClientRect();
                try {{
                    const c = document.createElement("canvas");
                    c.width = {dw};
                    c.height = {dh};
                    const ctx = c.getContext("2d");
                    ctx.drawImage(v, {sx}, {sy}, {sw}, {sh}, 0, 0, {dw}, {dh});
                    resolve({{ dataUrl: c.toDataURL("image/jpeg", 0.84) }});
                }} catch (_e) {{
                    resolve({{
                        corsBlocked: true,
                        clip: {{
                            x: Math.max(0, r.left),
                            y: Math.max(0, r.top),
                            width: Math.max(16, r.width),
                            height: Math.max(16, r.height)
                        }}
                    }});
                }}
            }};
            if (Math.abs((v.currentTime || 0) - {ts:.3}) < 0.08) {{
                capture();
            }} else {{
                const onSeeked = () => {{ v.removeEventListener("seeked", onSeeked); capture(); }};
                v.addEventListener("seeked", onSeeked, {{ once: true }});
                setTimeout(() => {{ v.removeEventListener("seeked", onSeeked); capture(); }}, 650);
                try {{ v.currentTime = {ts:.3}; }} catch (_e) {{ capture(); }}
            }}
        }})"#
    );
    let res = eval_active_tab_js(app, tabs, &js).await?;
    if let Some(url_str) = res["dataUrl"].as_str() {
        return Ok(url_str.to_string());
    }
    if res["corsBlocked"].as_bool() == Some(true) {
        let clip = &res["clip"];
        let shot = cdp_active_tab(
            app,
            tabs,
            "Page.captureScreenshot",
            json!({
                "format": "png",
                "clip": {
                    "x": clip["x"].as_f64().unwrap_or(0.0),
                    "y": clip["y"].as_f64().unwrap_or(0.0),
                    "width": clip["width"].as_f64().unwrap_or(320.0),
                    "height": clip["height"].as_f64().unwrap_or(180.0),
                    "scale": 1.0
                }
            }),
        )
        .await?;
        if let Some(png_b64) = shot["data"].as_str() {
            return slice_png_for_video_read(png_b64, crop, size)
                .ok_or_else(|| "Encode CDP fallback video frame failed".to_string());
        }
    }
    Err("Failed to capture webpage video frame".to_string())
}

pub fn slice_png_for_video_read(
    png_b64: &str,
    crop: Option<&Value>,
    size: Option<&Value>,
) -> Option<String> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(png_b64)
        .ok()?;
    let mut img = image::load_from_memory(&raw).ok()?;
    let (w, h) = img.dimensions();
    if let Some(c) = crop {
        if let (Some(cx), Some(cy), Some(cw), Some(ch)) = (
            c["x"].as_u64(),
            c["y"].as_u64(),
            c["width"].as_u64(),
            c["height"].as_u64(),
        ) {
            let x0 = (cx as u32).min(w.saturating_sub(1));
            let y0 = (cy as u32).min(h.saturating_sub(1));
            let ww = (cw as u32).min(w - x0).max(1);
            let hh = (ch as u32).min(h - y0).max(1);
            img = img.crop_imm(x0, y0, ww, hh);
        }
    }
    if let Some(s) = size {
        if let (Some(tw), Some(th)) = (s["width"].as_u64(), s["height"].as_u64()) {
            let dw = (tw as u32).clamp(16, 1600);
            let dh = (th as u32).clamp(16, 1200);
            img = img.resize_exact(dw, dh, FilterType::Triangle);
        }
    }
    let mut out = Cursor::new(Vec::with_capacity(32 * 1024));
    img.write_to(&mut out, image::ImageFormat::Jpeg).ok()?;
    Some(format!(
        "data:image/jpeg;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    ))
}

fn stamp_crosshair_on_png(png_b64: &str, pt: ViewportPoint) -> Option<String> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(png_b64)
        .ok()?;
    let mut rgba = image::load_from_memory(&raw).ok()?.to_rgba8();
    let (w, h) = (rgba.width() as i32, rgba.height() as i32);
    let cx = ((pt.u * f64::from(w)).round() as i32).clamp(0, w - 1);
    let cy = ((pt.v * f64::from(h)).round() as i32).clamp(0, h - 1);
    let red = Rgba([244, 63, 94, 255]);
    for d in -12..=12 {
        if cx + d >= 0 && cx + d < w {
            rgba.put_pixel((cx + d) as u32, cy as u32, red);
        }
        if cy + d >= 0 && cy + d < h {
            rgba.put_pixel(cx as u32, (cy + d) as u32, red);
        }
    }
    let mut out = Cursor::new(Vec::with_capacity(raw.len()));
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, image::ImageFormat::Png)
        .ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
}

fn extract_response_text(body: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(arr) = body["output"].as_array() {
        for it in arr {
            if it["type"].as_str() == Some("message") {
                if let Some(cs) = it["content"].as_array() {
                    for c in cs {
                        if let Some(t) = c["text"].as_str() {
                            if !t.trim().is_empty() {
                                parts.push(t.trim().to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    parts.join("\n")
}

fn split_suggested_prompt(raw: &str) -> (String, String) {
    let mut main_lines = Vec::new();
    let mut suggested = String::new();
    for line in raw.lines() {
        if let Some(rest) = line.trim().strip_prefix("SUGGESTED_PROMPT:") {
            suggested = rest.trim().trim_matches('`').trim().to_string();
        } else {
            main_lines.push(line);
        }
    }
    (main_lines.join("\n").trim().to_string(), suggested)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageBuffer;

    #[test]
    fn video_read_slicer_applies_crop_before_resize_and_splits_suggested_prompt() {
        let img: ImageBuffer<Rgba<u8>, Vec<u8>> =
            ImageBuffer::from_pixel(640, 360, Rgba([30, 60, 90, 255]));
        let mut buf = Cursor::new(Vec::new());
        img.write_to(&mut buf, image::ImageFormat::Png).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());

        let sliced = slice_png_for_video_read(
            &b64,
            Some(&json!({"x": 100, "y": 110, "width": 200, "height": 80})),
            Some(&json!({"width": 400, "height": 160})),
        )
        .expect("jpeg data url");
        assert!(sliced.starts_with("data:image/jpeg;base64,"));

        let (md, sug) = split_suggested_prompt(
            "### 关键画面复盘\n第 2 步弹窗遮挡了提交按钮。\nSUGGESTED_PROMPT: 先关闭右上角弹窗再点击提交",
        );
        assert!(md.contains("关键画面复盘"));
        assert!(!md.contains("SUGGESTED_PROMPT"));
        assert_eq!(sug, "先关闭右上角弹窗再点击提交");
    }
}
