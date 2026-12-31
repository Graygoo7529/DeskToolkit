use crate::acp_subagent::{AcpDispatchRequest, AcpSubagentManager};
use crate::browser_host::{
    active_tab_cursor_uv, capture_browser_cursor_or_hd_screen_with_bounds,
    capture_browser_preview as capture_browser_observation, extend_browser_spotlight_hold,
    read_active_selection_and_hover, show_browser_lens_shutter, show_browser_spotlight_steps,
    try_locate_browser_visual_span,
};
use crate::config::{clamp_max_steps_budget, AppConfig, CaptureVisibilityMode};
use crate::desktop_host::{
    capture_desktop_cursor_or_hd_screen_with_bounds, capture_desktop_observation_masked,
    capture_desktop_pixels, compute_spotlight_excluded_desktop_hash, current_desktop_cursor_uv,
    dismiss_desktop_spotlight_gracefully, draw_user_cursor_beacon, extend_desktop_spotlight_hold,
    read_desktop_uia_selection_and_focus, show_desktop_lens_shutter, show_desktop_spotlight_steps,
    sync_screen_chalkboard_overlay, ChalkboardItem, ChalkboardSnapshot, SpotlightStep,
    SpotlightStyle, SpotlightTone,
};
use crate::loop_runner::{
    ComposerAttachment, CuaLoopRunner, LiveProposalKind, RunOwner, RunPhase, RunTaskRequest,
};
use crate::providers::types::{BrowserTrack, ExecutionMode, ThinkingSpeed, ViewportPoint};
use crate::window_choreographer::{copilot_physical_rect_on_primary, COPILOT_WINDOW};
use base64::Engine;
use futures_util::{SinkExt, StreamExt};
use image::imageops::FilterType;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Listener, Manager};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::WebSocketStream;

mod batches;

pub const LIVE_EVENT_CHANNEL: &str = "cua://live-duplex";
pub const LIVE_STEP_SYNC_EVENT: &str = "cua://live-step-sync";
pub const LIVE_COMMENTARY_SYNC_EVENT: &str = "cua://live-commentary-sync";
const DEFAULT_SPOTLIGHT_HOLD_MS: u64 = 11_500;

#[derive(Debug, Clone)]
struct ActiveSpotlightState {
    mode: ExecutionMode,
    scene_key: String,
    steps: Vec<SpotlightStep>,
    expires_at: Instant,
}

const CUA_HOTWORDS: &[&str] = &[
    "Bing",
    "GitHub",
    "arXiv",
    "标签页",
    "全桌面",
    "浏览器",
    "暂停",
    "接管",
    "继续",
    "急停",
    "复盘",
    "记忆手册",
    "看屏",
    "鼠标",
    "子智能体",
    "ACP",
    "调研",
    "DeskPilot",
    "Markdown",
    "Tauri",
    "终端",
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RollingCaptionLine {
    pub id: String,
    /// `"user"` | `"assistant"` | `"system"`
    pub speaker: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LiveDuplexSnapshot {
    pub sequence: u64,
    pub live_id: u64,
    pub close_confirmed: bool,
    #[serde(skip)]
    prior_seconds: u32,
    #[serde(skip)]
    dual_off_since: Option<Instant>,
    #[serde(skip)]
    last_output: Option<Instant>,
    pub active: bool,
    /// `"webrtc"` (OpenAI Audio + Offscreen Canvas Video) or `"websocket"` (Proxied WS)
    pub transport: String,
    /// `"openai"` (`gpt-live-1.2`) or `"gemini"` (`gemini-live-1` / `gemini-live-duplex-1`)
    pub engine: String,
    pub model: String,
    pub voice: String,
    pub speech_eagerness: String,
    pub screen_sharing: bool,
    pub auto_standby: bool,
    pub muted: bool,
    pub sleeping_zero_cost: bool,
    pub billed_seconds: u32,
    pub input_sample_rate: u32,
    pub output_sample_rate: u32,
    /// `"idle"` | `"connecting"` | `"listening"` | `"speaking"` | `"delegating"` | `"closing"`
    pub status: String,
    pub captions: Vec<RollingCaptionLine>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chalkboard: Option<ChalkboardSnapshot>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
}

impl LiveDuplexSnapshot {
    fn can_park(&self, now: Instant, working: bool) -> bool {
        if !self.active || !self.muted || self.screen_sharing || self.status == "closing" {
            return false;
        }
        let Some(since) = self.dual_off_since else {
            return false;
        };
        let age = now.saturating_duration_since(since);
        age >= Duration::from_secs(15)
            || (age >= Duration::from_millis(2600)
                && !working
                && !matches!(self.status.as_str(), "connecting" | "delegating")
                && !self.last_output.is_some_and(|t| {
                    now.saturating_duration_since(t) < Duration::from_millis(1200)
                }))
    }
}

impl Default for LiveDuplexSnapshot {
    fn default() -> Self {
        Self {
            live_id: 0,
            sequence: 0,
            close_confirmed: false,
            prior_seconds: 0,
            dual_off_since: None,
            last_output: None,
            active: false,
            transport: "webrtc".to_string(),
            engine: "openai".to_string(),
            model: "gpt-live-1.2".to_string(),
            voice: "tanyang".to_string(),
            speech_eagerness: "medium".to_string(),
            screen_sharing: true,
            auto_standby: false,
            muted: false,
            sleeping_zero_cost: false,
            billed_seconds: 0,
            input_sample_rate: 24000,
            output_sample_rate: 24000,
            status: "idle".to_string(),
            captions: Vec::new(),
            chalkboard: None,
            last_error: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct WebRtcSessionHandshake {
    pub live_id: u64,
    pub session_id: String,
    pub answer_sdp: String,
    pub voice: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebRtcUpdate {
    live_id: u64,
    close_confirmed: Option<bool>,
    status: Option<String>,
    screen_sharing: Option<bool>,
    auto_standby: Option<bool>,
    muted: Option<bool>,
    user_speaking: Option<bool>,
    billed_seconds: Option<u32>,
    caption_id: Option<String>,
    caption_speaker: Option<String>,
    caption_delta: Option<String>,
    error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveCoworkFrame {
    pub jpeg_b64: String,
    pub width: u32,
    pub height: u32,
    pub cursor_uv: Option<[f64; 2]>,
    pub selected_text: String,
    pub context_line: String,
    pub scene_hash: u64,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveDuplexFrontendEvent {
    State {
        snapshot: LiveDuplexSnapshot,
    },
    AudioDelta {
        live_id: u64,
        pcm_b64: String,
        sample_rate: u32,
    },
    BargeIn,
    /// Emitted when a background CUA run finishes so an active WebRTC DataChannel
    /// can inject `session.commentary.append` for natural spoken reporting!
    Commentary {
        live_id: u64,
        content: String,
    },
    Context {
        live_id: u64,
        content: String,
    },
    Eagerness {
        live_id: u64,
        eagerness: String,
    },
}

enum SessionCommand {
    MicPcmB64(String),
    Commentary(String),
    SubconsciousThinking(String),
    UpdateEagerness(String),
    GracefulClose,
}

struct ActiveSessionHandle {
    cmd_tx: mpsc::Sender<SessionCommand>,
    closed_notify: Arc<tokio::sync::Notify>,
    task: tokio::task::JoinHandle<()>,
}

/// Manages Push-to-Talk (`gpt-transcribe` / `gemini-transcribe-1`) AND Full-Duplex Live Screen Co-Work
/// (`gpt-live-1.2` WebRTC Audio+Screen Video with Proxied WebSocket fallback + `gemini-live-duplex-1`),
/// including `inspect_cursor_closeup` (`1:1` cursor lens + selection) and `highlight_on_screen` (aurora spotlight).
pub struct LiveDuplexManager {
    app: AppHandle,
    config: AppConfig,
    client: reqwest::Client,
    runner: Arc<CuaLoopRunner>,
    acp: Arc<AcpSubagentManager>,
    snapshot: Mutex<LiveDuplexSnapshot>,
    session: Mutex<Option<ActiveSessionHandle>>,
    assistant_speaking: AtomicBool,
    screen_watch_enabled: AtomicBool,
    mic_muted: AtomicBool,
    user_speaking_active: AtomicBool,
    last_user_speech_ms: AtomicU64,
    text_cowork_live_id: AtomicU64,
    text_cowork_screen_ok: AtomicBool,
    screen_epoch: AtomicU64,
    last_spotlight_hold_ms: AtomicU64,
    last_desktop_bg_hash: AtomicU64,
    active_spotlight: Mutex<Option<ActiveSpotlightState>>,
    recent_voice_wav_b64: Mutex<Option<String>>,
    lifecycle: Mutex<()>,
}

impl LiveDuplexManager {
    pub fn new(
        app: AppHandle,
        config: AppConfig,
        runner: Arc<CuaLoopRunner>,
        acp: Arc<AcpSubagentManager>,
    ) -> Result<Arc<Self>, String> {
        let client = config.build_http_client()?;
        let mgr = Arc::new(Self {
            app: app.clone(),
            config,
            client,
            runner,
            acp,
            snapshot: Mutex::new(LiveDuplexSnapshot::default()),
            session: Mutex::new(None),
            assistant_speaking: AtomicBool::new(false),
            screen_watch_enabled: AtomicBool::new(false),
            mic_muted: AtomicBool::new(false),
            user_speaking_active: AtomicBool::new(false),
            last_user_speech_ms: AtomicU64::new(0),
            text_cowork_live_id: AtomicU64::new(0),
            text_cowork_screen_ok: AtomicBool::new(false),
            screen_epoch: AtomicU64::new(0),
            last_spotlight_hold_ms: AtomicU64::new(0),
            last_desktop_bg_hash: AtomicU64::new(0),
            active_spotlight: Mutex::new(None),
            recent_voice_wav_b64: Mutex::new(None),
            lifecycle: Mutex::new(()),
        });

        // Subscribe to background CUA/ACP step completions for silent subconscious `session.thinking.append`
        let mgr_weak = Arc::downgrade(&mgr);
        let _ = app.listen(LIVE_STEP_SYNC_EVENT, move |ev| {
            if let Some(m) = mgr_weak.upgrade() {
                if let Ok((id, note)) = serde_json::from_str::<(u64, String)>(ev.payload()) {
                    tauri::async_runtime::spawn(async move {
                        m.push_subconscious_step_note(id, note).await;
                    });
                }
            }
        });

        // Subscribe to proactive spoken nudges (e.g. ACP Collaborate approval cards) across WebRTC & WS
        let mgr_weak_comm = Arc::downgrade(&mgr);
        let _ = app.listen(LIVE_COMMENTARY_SYNC_EVENT, move |ev| {
            if let Some(m) = mgr_weak_comm.upgrade() {
                if let Ok((id, note)) = serde_json::from_str::<(u64, String)>(ev.payload()) {
                    tauri::async_runtime::spawn(async move {
                        m.push_proactive_commentary(id, note).await;
                    });
                }
            }
        });

        Ok(mgr)
    }

    pub async fn snapshot(&self) -> LiveDuplexSnapshot {
        self.snapshot.lock().await.clone()
    }

    async fn push_subconscious_step_note(&self, live_id: u64, note: String) {
        let bounded = clamp_live_append_tokens(&note, 360);
        if bounded.is_empty() {
            return;
        }
        let s = self.snapshot().await;
        if !s.active || s.status == "closing" || (live_id != 0 && s.live_id != live_id) {
            return;
        }
        let effective_live_id = s.live_id;
        if s.transport == "webrtc" {
            let _ = self.app.emit_to(
                COPILOT_WINDOW,
                LIVE_EVENT_CHANNEL,
                LiveDuplexFrontendEvent::Context {
                    live_id: effective_live_id,
                    content: bounded,
                },
            );
            return;
        }
        let tx = {
            let g = self.session.lock().await;
            g.as_ref().map(|h| h.cmd_tx.clone())
        };
        if let Some(sender) = tx {
            let _ = sender.try_send(SessionCommand::SubconsciousThinking(bounded));
        }
    }

    async fn push_proactive_commentary(&self, live_id: u64, content: String) {
        let bounded = clamp_live_append_tokens(&content, 320);
        if bounded.is_empty() {
            return;
        }
        let current = self.snapshot().await;
        if !current.active
            || current.status == "closing"
            || (live_id != 0 && current.live_id != live_id)
        {
            return;
        }
        let effective_live_id = current.live_id;
        // Polite anti-overlap (`WP66`): if the user is actively speaking right now, inject silently
        // into subconscious thinking rather than speaking over the user's voice!
        if self.user_speaking_active.load(Ordering::SeqCst) {
            self.push_subconscious_step_note(effective_live_id, bounded)
                .await;
            return;
        }
        let tx = {
            let g = self.session.lock().await;
            g.as_ref().map(|h| h.cmd_tx.clone())
        };
        if let Some(sender) = tx {
            let _ = sender.try_send(SessionCommand::Commentary(bounded));
            return;
        }
        let is_active_webrtc = {
            let snap = self.snapshot.lock().await;
            snap.active && snap.transport == "webrtc"
        };
        if is_active_webrtc {
            let _ = self.app.emit(
                LIVE_EVENT_CHANNEL,
                &LiveDuplexFrontendEvent::Commentary {
                    live_id: effective_live_id,
                    content: bounded,
                },
            );
        }
    }

    fn desktop_mask_rect(
        &self,
        snap: &crate::loop_runner::RuntimeSnapshot,
    ) -> Option<(i32, i32, i32, i32)> {
        if !snap.capture_stealth_active
            || snap.capture_visibility == CaptureVisibilityMode::StreamFriendly
        {
            self.app
                .get_webview_window(COPILOT_WINDOW)
                .and_then(|pod| copilot_physical_rect_on_primary(&pod))
        } else {
            None
        }
    }

    pub async fn set_speech_eagerness(&self, raw_eagerness: &str) -> LiveDuplexSnapshot {
        let eag = normalize_speech_eagerness(Some(raw_eagerness));
        let (active, transport, live_id) = {
            let mut snap = self.snapshot.lock().await;
            snap.speech_eagerness = eag.clone();
            (snap.active, snap.transport.clone(), snap.live_id)
        };
        if active {
            if transport == "webrtc" {
                let _ = self.app.emit_to(
                    COPILOT_WINDOW,
                    LIVE_EVENT_CHANNEL,
                    &LiveDuplexFrontendEvent::Eagerness {
                        live_id,
                        eagerness: eag,
                    },
                );
            } else if let Some(tx) = self.session.lock().await.as_ref().map(|h| h.cmd_tx.clone()) {
                let _ = tx.try_send(SessionCommand::UpdateEagerness(eag));
            }
        }
        self.emit_state().await
    }

    pub async fn push_recent_voice_clip(&self, live_id: u64, wav_b64: String) {
        if self.mic_muted.load(Ordering::SeqCst) {
            return;
        }
        let cur_id = self.snapshot.lock().await.live_id;
        if live_id != 0 && cur_id != live_id {
            return;
        }
        let clean = wav_b64
            .trim()
            .strip_prefix("data:audio/wav;base64,")
            .unwrap_or(wav_b64.trim());
        if !clean.is_empty() && clean.len() <= 1_600_000 {
            *self.recent_voice_wav_b64.lock().await = Some(clean.to_string());
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_chalkboard(
        &self,
        action: &str,
        title: Option<String>,
        heading: Option<String>,
        markdown: Option<String>,
        copy_payload: Option<String>,
        pin_to_screen: Option<bool>,
        screen_anchor: Option<String>,
    ) -> LiveDuplexSnapshot {
        let next_board = {
            let mut snap = self.snapshot.lock().await;
            let updated = apply_chalkboard_mutation(
                snap.chalkboard.as_ref(),
                action,
                title.as_deref(),
                heading.as_deref(),
                markdown.as_deref(),
                copy_payload.as_deref(),
                pin_to_screen,
                screen_anchor.as_deref(),
            );
            snap.chalkboard = Some(updated.clone());
            updated
        };
        sync_screen_chalkboard_overlay(&self.app, Some(&next_board));
        self.emit_state().await
    }

    /// Capture the active screen focus and selection, never the clipboard,
    /// for `Screen -> ACP Subagent` handoff (used by both Live `delegate_acp_subagent` and Workbench UI).
    pub async fn capture_text_focus_context_for_acp(&self) -> Option<String> {
        let snap = self.runner.snapshot().await;
        let mut lines = Vec::new();
        match snap.mode {
            ExecutionMode::Browser => {
                if let Some(url) = self.runner.tabs_manager().active_url() {
                    lines.push(format!("- Active Browser URL: {}", public_url(&url)));
                }
                if let Some(tabs_sum) = self.runner.tabs_manager().tabs_telemetry_summary() {
                    lines.push(format!("- Open Browser Tabs: {tabs_sum}"));
                }
                let pt = active_tab_cursor_uv(&self.app, self.runner.tabs_manager());
                let sh = read_active_selection_and_hover(&self.app, self.runner.tabs_manager(), pt)
                    .await;
                if !sh.selected_text.trim().is_empty() {
                    let sel: String = sh.selected_text.trim().chars().take(1200).collect();
                    lines.push(format!(
                        "- User Highlighted Selection:\n\"\"\"\n{sel}\n\"\"\""
                    ));
                }
                if let Some(hov) = sh.hovered_summary.filter(|s| !s.trim().is_empty()) {
                    lines.push(format!("- Element Under Mouse Cursor: {hov}"));
                }
            }
            ExecutionMode::Desktop => {
                let (_, fg) = crate::desktop_host::foreground_window_signature();
                if let Some(win_title) = fg.filter(|s| !s.trim().is_empty()) {
                    lines.push(format!("- Active Desktop Window: {win_title}"));
                }
                let uia = read_desktop_uia_selection_and_focus(self.desktop_mask_rect(&snap)).await;
                if !uia.selected_text.trim().is_empty() {
                    let sel: String = uia.selected_text.trim().chars().take(1200).collect();
                    lines.push(format!(
                        "- User Highlighted Desktop Selection:\n\"\"\"\n{sel}\n\"\"\""
                    ));
                }
                if let Some(foc) = uia.focused_summary.filter(|s| !s.trim().is_empty()) {
                    lines.push(format!("- Focused UI Control: {foc}"));
                }
                if let Some(hov) = uia.hovered_summary.filter(|s| !s.trim().is_empty()) {
                    lines.push(format!("- Control Under Mouse Cursor: {hov}"));
                }
            }
        }
        if lines.is_empty() {
            None
        } else {
            Some(lines.join("\n"))
        }
    }

    pub async fn set_screen_watch(
        &self,
        live_id: u64,
        enabled: bool,
        auto_standby: bool,
    ) -> LiveDuplexSnapshot {
        let _guard = self.lifecycle.lock().await;
        let current = self.snapshot().await;
        if !current.active || current.live_id != live_id {
            return current;
        }
        self.screen_epoch.fetch_add(1, Ordering::SeqCst);
        self.screen_watch_enabled.store(enabled, Ordering::SeqCst);
        {
            let mut snap = self.snapshot.lock().await;
            snap.screen_sharing = enabled;
            snap.auto_standby = auto_standby;
        }
        if let Some(tx) = self.session.lock().await.as_ref().map(|h| h.cmd_tx.clone()) {
            let msg = if enabled {
                "The user enabled live screen watch. Use screen context and cursor tools when helpful."
            } else {
                "Screen sharing is off. Do not inspect or attach the screen until the user resumes sharing."
            };
            let _ = tx.try_send(SessionCommand::SubconsciousThinking(msg.to_string()));
        }
        self.emit_state().await
    }

    pub async fn set_mic_muted(&self, live_id: u64, muted: bool) -> LiveDuplexSnapshot {
        let _guard = self.lifecycle.lock().await;
        let current = self.snapshot().await;
        if !current.active || current.live_id != live_id {
            return current;
        }
        self.mic_muted.store(muted, Ordering::SeqCst);
        if muted {
            *self.recent_voice_wav_b64.lock().await = None;
        }
        {
            let mut snap = self.snapshot.lock().await;
            snap.muted = muted;
        }
        self.emit_state().await
    }

    pub async fn sleep_ready(&self, live_id: u64) -> bool {
        let working = self
            .runner
            .owned_run(&RunOwner::Live(live_id))
            .await
            .is_some()
            || self.acp.has_live_work(live_id).await;
        let s = self.snapshot.lock().await;
        s.live_id == live_id && s.can_park(Instant::now(), working)
    }

    /// Gracefully park the Live Co-Work session when BOTH camera (`screen_sharing`)
    /// and microphone (`muted`) are turned off, preserving conversation history in memory so clicking
    /// Mic / Eye / Alt+Space wakes and seeds `session.input` seamlessly!
    pub async fn enter_zero_cost_sleep(&self, live_id: u64) -> LiveDuplexSnapshot {
        let _guard = self.lifecycle.lock().await;
        let current = self.snapshot().await;
        if current.live_id != live_id
            || (current.active && (!current.muted || current.screen_sharing))
        {
            return current;
        }
        self.stop_backend_ws_only().await;
        {
            let mut snap = self.snapshot.lock().await;
            snap.active = false;
            snap.sleeping_zero_cost = true;
            snap.status = "sleeping".to_string();
            if !snap.close_confirmed {
                snap.last_error = Some("已停止本地采集，远端关闭尚未确认".into());
            }
            snap.screen_sharing = false;
            snap.auto_standby = false;
            snap.muted = true;
        }
        self.mic_muted.store(true, Ordering::SeqCst);
        self.screen_watch_enabled.store(false, Ordering::SeqCst);
        self.assistant_speaking.store(false, Ordering::SeqCst);
        *self.recent_voice_wav_b64.lock().await = None;
        self.emit_state().await
    }

    // =========================================================================
    // 1. Push-to-Talk WAV Transcription (`Alt+Space` / Mic Button)
    // =========================================================================
    pub async fn transcribe_voice_wav(&self, wav_b64: &str) -> Result<String, String> {
        let clean_b64 = wav_b64
            .trim()
            .strip_prefix("data:audio/wav;base64,")
            .unwrap_or(wav_b64.trim());
        let wav_bytes = base64::engine::general_purpose::STANDARD
            .decode(clean_b64)
            .map_err(|e| format!("音频 Base64 解码失败: {e}"))?;
        if wav_bytes.len() < 128 {
            return Err("录音时长过短，未采集到有效语音".to_string());
        }

        if let Some(oai_key) = self.config.openai_api_key() {
            match self.transcribe_via_openai(&oai_key, &wav_bytes).await {
                Ok(txt) => return Ok(txt),
                Err(e) if self.config.gemini_api_key().is_none() => return Err(e),
                Err(_) => {}
            }
        }

        if let Some(gem_key) = self.config.gemini_api_key() {
            return self.transcribe_via_gemini(&gem_key, clean_b64).await;
        }

        Err("未检测到可用的 OPENAI_API_KEY 或 GEMINI_API_KEY".to_string())
    }

    async fn transcribe_via_openai(
        &self,
        api_key: &str,
        wav_bytes: &[u8],
    ) -> Result<String, String> {
        let (boundary, body) = build_gpt_transcribe_multipart(
            wav_bytes,
            "Voice command instructing a desktop and browser CUA copilot.",
            CUA_HOTWORDS,
            &["zh", "en"],
        );
        let url = format!(
            "{}/audio/transcriptions",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .bearer_auth(api_key)
            .header(
                "Content-Type",
                format!("multipart/form-data; boundary={boundary}"),
            )
            .timeout(Duration::from_secs(25))
            .body(body)
            .send()
            .await
            .map_err(|e| format!("gpt-transcribe 请求失败: {e}"))?;
        let status = resp.status();
        let raw = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("gpt-transcribe HTTP {status}: {raw}"));
        }
        let parsed: Value =
            serde_json::from_str(&raw).map_err(|e| format!("解析 gpt-transcribe 响应失败: {e}"))?;
        let text = parsed["text"].as_str().unwrap_or("").trim().to_string();
        if text.is_empty() {
            return Err("未识别出清晰语音指令，请重试".to_string());
        }
        Ok(text)
    }

    async fn transcribe_via_gemini(&self, api_key: &str, wav_b64: &str) -> Result<String, String> {
        let url = format!(
            "{}/interactions",
            self.config.gemini_base_url.trim_end_matches('/')
        );
        let resp = self
            .client
            .post(&url)
            .header("x-goog-api-key", api_key)
            .header("Api-Revision", "2026-05-20")
            .timeout(Duration::from_secs(25))
            .json(&json!({
                "model": "gemini-transcribe-1",
                "store": false,
                "input": [{
                    "type": "audio",
                    "mime_type": "audio/wav",
                    "data": wav_b64
                }],
                "generation_config": {
                    "transcription_config": {
                        "custom_vocabulary": CUA_HOTWORDS,
                        "mode": { "type": "verbatim" }
                    }
                }
            }))
            .send()
            .await
            .map_err(|e| format!("gemini-transcribe-1 请求失败: {e}"))?;
        let status = resp.status();
        let raw = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("gemini-transcribe-1 HTTP {status}: {raw}"));
        }
        let parsed: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("解析 gemini-transcribe-1 响应失败: {e}"))?;
        let mut out = String::new();
        if let Some(steps) = parsed["steps"].as_array() {
            for st in steps {
                if st["type"].as_str() == Some("model_output") {
                    if let Some(contents) = st["content"].as_array() {
                        for c in contents {
                            if c["type"].as_str() == Some("text") {
                                if let Some(t) = c["text"].as_str() {
                                    out.push_str(t);
                                }
                            }
                        }
                    }
                }
            }
        }
        let trimmed = out.trim().to_string();
        if trimmed.is_empty() {
            return Err("未识别出清晰语音指令，请重试".to_string());
        }
        Ok(trimmed)
    }

    // =========================================================================
    // 2. OpenAI `gpt-live-1.2` WebRTC Audio + Live Screen Video SDP Exchange
    // =========================================================================
    pub async fn create_openai_webrtc_session(
        &self,
        sdp_offer: &str,
        preferred_voice: Option<String>,
        screen_enabled: bool,
        resume_context: bool,
        muted: bool,
    ) -> Result<WebRtcSessionHandshake, String> {
        let _guard = self.lifecycle.lock().await;
        self.screen_epoch.fetch_add(1, Ordering::SeqCst);
        if sdp_offer.trim().is_empty() {
            return Err("WebRTC SDP offer 不能为空".to_string());
        }
        // Tear down any existing backend WS session first
        self.stop_backend_ws_only().await;

        let api_key = self
            .config
            .openai_api_key()
            .ok_or_else(|| "缺少 OPENAI_API_KEY，无法创建 GPT-Live 1.2 WebRTC 会话".to_string())?;

        let voice = normalize_openai_voice(preferred_voice.as_deref());
        self.screen_watch_enabled
            .store(screen_enabled, Ordering::SeqCst);
        self.mic_muted.store(muted, Ordering::SeqCst);

        let (seed_captions, eagerness) = {
            let s = self.snapshot.lock().await;
            let caps = if resume_context {
                s.captions.clone()
            } else {
                Vec::new()
            };
            (caps, s.speech_eagerness.clone())
        };

        let url = format!(
            "{}/live/sessions",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let acp_dir_block = self.acp.build_live_projects_directory_prompt().await;
        let payload = build_openai_webrtc_create_payload_with_eagerness(
            sdp_offer,
            &voice,
            &eagerness,
            &seed_captions,
            &acp_dir_block,
        );

        let resp = self
            .client
            .post(&url)
            .bearer_auth(&api_key)
            .header("OpenAI-Safety-Identifier", "deskpilot-live")
            .timeout(Duration::from_secs(20))
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("GPT-Live WebRTC SDP 交换请求失败: {e}"))?;

        let status = resp.status();
        let raw = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!("GPT-Live WebRTC HTTP {status}: {raw}"));
        }
        let body: Value = serde_json::from_str(&raw)
            .map_err(|e| format!("解析 GPT-Live WebRTC SDP 应答失败: {e}"))?;
        let session_id = body["session"]["id"]
            .as_str()
            .unwrap_or("live_webrtc")
            .to_string();
        let answer_sdp = body["transport"]["sdp"]
            .as_str()
            .ok_or_else(|| format!("GPT-Live WebRTC 未返回 transport.sdp: {raw}"))?
            .to_string();

        {
            let mut snap = self.snapshot.lock().await;
            snap.active = true;
            snap.transport = "webrtc".to_string();
            snap.live_id += 1;
            snap.close_confirmed = false;
            snap.prior_seconds = if resume_context {
                snap.billed_seconds
            } else {
                0
            };
            snap.dual_off_since = None;
            snap.last_output = None;
            snap.engine = "openai".to_string();
            snap.model = "gpt-live-1.2".to_string();
            snap.voice = voice.clone();
            snap.screen_sharing = screen_enabled;
            snap.auto_standby = false;
            snap.muted = muted;
            snap.sleeping_zero_cost = false;
            if !resume_context {
                snap.billed_seconds = 0;
                snap.captions.clear();
            }
            snap.input_sample_rate = 48000;
            snap.output_sample_rate = 48000;
            snap.status = "connecting".to_string();
            snap.last_error = None;
        }
        self.emit_state().await;

        Ok(WebRtcSessionHandshake {
            live_id: self.snapshot.lock().await.live_id,
            session_id,
            answer_sdp,
            voice,
        })
    }

    /// Synchronize frontend WebRTC DataChannel lifecycle, captions, screen-watch state, and errors
    /// into Rust's `LiveDuplexSnapshot` so all UI & backend modules share one source of truth.
    pub async fn sync_webrtc_client_event(&self, update: WebRtcUpdate) -> LiveDuplexSnapshot {
        let WebRtcUpdate {
            live_id,
            close_confirmed,
            status,
            screen_sharing,
            auto_standby,
            muted,
            user_speaking,
            billed_seconds,
            caption_id,
            caption_speaker,
            caption_delta,
            error,
        } = update;
        let _guard = self.lifecycle.lock().await;
        let current = self.snapshot.lock().await.clone();
        if current.live_id != live_id || current.transport != "webrtc" || !current.active {
            return current;
        }
        if current.status == "closing" && status.as_deref() != Some("closed") {
            return current;
        }
        if let Some(speaking) = user_speaking {
            self.user_speaking_active.store(speaking, Ordering::SeqCst);
            if speaking {
                self.last_user_speech_ms
                    .store(now_live_ms(), Ordering::SeqCst);
            }
        }
        if muted == Some(true) {
            self.user_speaking_active.store(false, Ordering::SeqCst);
        }
        if let (Some(cid), Some(spk), Some(delta)) = (caption_id, caption_speaker, caption_delta) {
            self.push_caption_delta(&cid, &spk, &delta).await;
        }
        {
            let mut snap = self.snapshot.lock().await;
            if let Some(sc) = screen_sharing {
                self.screen_epoch.fetch_add(1, Ordering::SeqCst);
                snap.screen_sharing = sc;
                self.screen_watch_enabled.store(sc, Ordering::SeqCst);
            }
            if let Some(sb) = auto_standby {
                snap.auto_standby = sb;
            }
            if let Some(m) = muted {
                snap.muted = m;
                self.mic_muted.store(m, Ordering::SeqCst);
            }
            if let Some(sec) = billed_seconds {
                snap.billed_seconds = snap
                    .billed_seconds
                    .max(snap.prior_seconds.saturating_add(sec));
            }
            if close_confirmed == Some(true) {
                snap.close_confirmed = true;
            }
            if let Some(err) = error.filter(|s| !s.trim().is_empty()) {
                snap.last_error = Some(err);
            }
            if let Some(ref st) = status {
                if st == "speaking" || st == "delegating" {
                    self.touch_active_spotlight_hold(DEFAULT_SPOTLIGHT_HOLD_MS)
                        .await;
                }
            }
            if let Some(st) = status {
                if st == "closing" {
                    snap.status = st;
                    snap.screen_sharing = false;
                    snap.muted = true;
                    self.screen_watch_enabled.store(false, Ordering::SeqCst);
                } else if st == "closed" && snap.status == "closing" {
                    // Closing is not a request to reset the transcript or clock.
                    // stop_session / enter_zero_cost_sleep owns the final state.
                    snap.status = "closing".into();
                } else if st == "sleeping" {
                    snap.active = false;
                    snap.sleeping_zero_cost = true;
                    snap.status = "sleeping".to_string();
                    snap.screen_sharing = false;
                    snap.auto_standby = false;
                    snap.muted = true;
                } else if st == "idle" || st == "closed" {
                    // Only transition to full idle if we didn't just park into Zero-Cost Sleep!
                    if !snap.sleeping_zero_cost {
                        snap.active = false;
                        snap.screen_sharing = false;
                        self.screen_watch_enabled.store(false, Ordering::SeqCst);
                        if !snap.close_confirmed {
                            snap.last_error = Some("连接已断开，远端关闭尚未确认".into());
                        }
                        snap.status = "idle".to_string();
                        snap.auto_standby = false;
                        snap.muted = false;
                        self.mic_muted.store(false, Ordering::SeqCst);
                    }
                } else {
                    snap.active = true;
                    snap.sleeping_zero_cost = false;
                    snap.transport = "webrtc".to_string();
                    snap.status = st;
                }
            }
        }
        self.emit_state().await
    }

    // =========================================================================
    // 3. Live Screen Co-Work Frame Capture (Masked HUD + Physical Cursor Ring!)
    // =========================================================================
    pub async fn capture_live_cowork_frame(&self) -> Result<LiveCoworkFrame, String> {
        let epoch = self.screen_epoch.load(Ordering::SeqCst);
        let permitted = self.screen_watch_enabled.load(Ordering::SeqCst)
            || self.text_cowork_screen_ok.load(Ordering::SeqCst);
        if !permitted {
            return Err("看屏未开启".into());
        }
        let snap = self.runner.snapshot().await;
        let pending_acp_approvals = self.acp.snapshot().await.pending_approvals.len();
        let cua_stamp = format_cua_phase_for_live_context(&snap.phase, pending_acp_approvals)
            .map(|s| format!(" | {s}"))
            .unwrap_or_default();
        let result = match snap.mode {
            ExecutionMode::Browser => {
                let tab = self.runner.tabs_manager().snapshot().active_tab_id;
                let obs = capture_browser_observation(
                    &self.app,
                    self.runner.tabs_manager(),
                    BrowserTrack::VisionPixel,
                )
                .await?;
                let png_b64 = obs
                    .screenshot_b64
                    .ok_or_else(|| "浏览器标签页截图为空".to_string())?;
                let cursor_pt = active_tab_cursor_uv(&self.app, self.runner.tabs_manager());
                let sel_hover = read_active_selection_and_hover(
                    &self.app,
                    self.runner.tabs_manager(),
                    cursor_pt,
                )
                .await;
                let context_line = format!(
                    "mode=browser | url={} | title={}{cua_stamp}",
                    public_url(obs.current_url.as_deref().unwrap_or("")),
                    obs.window_title.as_deref().unwrap_or("")
                );
                if self.runner.tabs_manager().snapshot().active_tab_id != tab {
                    return Err("页面已切换".into());
                }
                tokio::task::spawn_blocking(move || {
                    encode_cowork_jpeg_with_cursor(
                        &png_b64,
                        cursor_pt,
                        sel_hover.selected_text,
                        context_line,
                    )
                })
                .await
                .map_err(|e| e.to_string())?
            }
            ExecutionMode::Desktop => {
                let mask_rect = self.desktop_mask_rect(&snap);
                let uia = read_desktop_uia_selection_and_focus(mask_rect).await;
                let desktop_selected = uia.selected_text;
                let app_for_bg = self.app.clone();
                let bg_hash_out = Arc::new(AtomicU64::new(0));
                let bg_hash_writer = Arc::clone(&bg_hash_out);
                let frame_res = tokio::task::spawn_blocking(move || {
                    let (raw, title) = capture_desktop_pixels(mask_rect)?;
                    if let Some(h) = compute_spotlight_excluded_desktop_hash(&raw, mask_rect) {
                        bg_hash_writer.store(h, Ordering::SeqCst);
                    }
                    encode_cowork_pixels(
                        &raw,
                        current_desktop_cursor_uv(),
                        desktop_selected,
                        format!(
                            "mode=desktop | active_window={}{cua_stamp}",
                            title.unwrap_or_default()
                        ),
                    )
                })
                .await
                .map_err(|e| e.to_string())?;
                let cur_bg = bg_hash_out.load(Ordering::SeqCst);
                if cur_bg != 0 {
                    let prev_bg = self.last_desktop_bg_hash.swap(cur_bg, Ordering::SeqCst);
                    if prev_bg != 0 && prev_bg != cur_bg {
                        // Background pixels outside the glowing spotlight shifted (e.g. user scrolled PDF/IDE)!
                        self.last_desktop_bg_hash.store(0, Ordering::SeqCst);
                        let _ = self.active_spotlight.lock().await.take();
                        dismiss_desktop_spotlight_gracefully(&app_for_bg);
                    }
                } else {
                    self.last_desktop_bg_hash.store(0, Ordering::SeqCst);
                }
                frame_res
            }
        };
        if self.screen_epoch.load(Ordering::SeqCst) != epoch
            || (!self.screen_watch_enabled.load(Ordering::SeqCst)
                && !self.text_cowork_screen_ok.load(Ordering::SeqCst))
        {
            return Err("已撤回画面共享".into());
        }
        result
    }

    // =========================================================================
    // 4. Proxied Backend WebSocket Session (`Gemini Duplex 1` or OpenAI WS Fallback)
    // =========================================================================
    pub async fn start_session(
        self: &Arc<Self>,
        preferred_engine: Option<String>,
        preferred_voice: Option<String>,
        screen_enabled: Option<bool>,
        resume_context: Option<bool>,
        muted: bool,
    ) -> Result<LiveDuplexSnapshot, String> {
        let _guard = self.lifecycle.lock().await;
        self.screen_epoch.fetch_add(1, Ordering::SeqCst);
        let resume = resume_context.unwrap_or(false);
        let preserved_captions = if resume {
            self.snapshot.lock().await.captions.clone()
        } else {
            Vec::new()
        };
        let preserved_billed = if resume {
            self.snapshot.lock().await.billed_seconds
        } else {
            0
        };
        self.stop_backend_ws_only().await;

        let want_gemini = preferred_engine
            .as_deref()
            .is_some_and(|e| e.to_ascii_lowercase().contains("gemini") || e.contains("duplex"));
        let use_openai = if want_gemini {
            if self.config.gemini_api_key().is_some() {
                false
            } else if self.config.openai_api_key().is_some() {
                true
            } else {
                return Err("未配置 GEMINI_API_KEY 或 OPENAI_API_KEY".to_string());
            }
        } else if self.config.openai_api_key().is_some() {
            true
        } else if self.config.gemini_api_key().is_some() {
            false
        } else {
            return Err("未配置 OPENAI_API_KEY 或 GEMINI_API_KEY".to_string());
        };

        let use_gemini_live_1 = !use_openai
            && (preferred_engine
                .as_deref()
                .is_some_and(|e| e.eq_ignore_ascii_case("gemini-live-1"))
                || preferred_voice.as_deref().is_some_and(|v| {
                    v.eq_ignore_ascii_case("Aoede")
                        || v.eq_ignore_ascii_case("Puck")
                        || v.eq_ignore_ascii_case("Kore")
                }));

        let voice = if use_openai {
            normalize_openai_voice(preferred_voice.as_deref())
        } else if use_gemini_live_1 {
            preferred_voice
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Aoede")
                .to_string()
        } else {
            "Fola".to_string()
        };
        let gem_model = if use_gemini_live_1 {
            "gemini-live-1"
        } else {
            "gemini-live-duplex-1"
        };
        let watch_on = screen_enabled.unwrap_or(true);
        self.screen_watch_enabled.store(watch_on, Ordering::SeqCst);
        self.mic_muted.store(muted, Ordering::SeqCst);

        {
            let mut snap = self.snapshot.lock().await;
            snap.active = true;
            snap.transport = "websocket".to_string();
            snap.live_id += 1;
            snap.close_confirmed = false;
            snap.prior_seconds = preserved_billed;
            snap.dual_off_since = None;
            snap.last_output = None;
            snap.engine = if use_openai {
                "openai".to_string()
            } else {
                "gemini".to_string()
            };
            snap.model = if use_openai {
                "gpt-live-1.2".to_string()
            } else {
                gem_model.to_string()
            };
            snap.voice = voice.clone();
            snap.screen_sharing = watch_on;
            snap.auto_standby = false;
            snap.muted = muted;
            snap.sleeping_zero_cost = false;
            snap.billed_seconds = preserved_billed;
            snap.input_sample_rate = if use_openai { 24000 } else { 16000 };
            snap.output_sample_rate = 24000;
            snap.status = "connecting".to_string();
            snap.captions = preserved_captions.clone();
            snap.last_error = None;
        }
        self.emit_state().await;

        let (cmd_tx, cmd_rx) = mpsc::channel::<SessionCommand>(128);
        let closed_notify = Arc::new(tokio::sync::Notify::new());
        let closed_clone = Arc::clone(&closed_notify);
        let mgr = Arc::clone(self);
        let cmd_tx_for_loop = cmd_tx.clone();
        let gem_model_owned = gem_model.to_string();
        let gem_voice_owned = voice.clone();

        let task = tokio::spawn(async move {
            let run_res = if use_openai {
                mgr.run_openai_live_loop(voice, preserved_captions, cmd_rx, cmd_tx_for_loop)
                    .await
            } else {
                mgr.run_gemini_duplex_loop(
                    gem_model_owned,
                    gem_voice_owned,
                    preserved_captions,
                    cmd_rx,
                )
                .await
            };

            if let Err(err) = run_res {
                let mut snap = mgr.snapshot.lock().await;
                snap.last_error = Some(err);
            }
            {
                let mut snap = mgr.snapshot.lock().await;
                if snap.transport == "websocket" {
                    snap.active = false;
                    snap.status = "idle".to_string();
                }
            }
            mgr.assistant_speaking.store(false, Ordering::SeqCst);
            closed_clone.notify_one();
            mgr.emit_state().await;
        });

        *self.session.lock().await = Some(ActiveSessionHandle {
            cmd_tx,
            closed_notify,
            task,
        });

        Ok(self.snapshot().await)
    }

    pub async fn push_mic_pcm(&self, live_id: u64, pcm_b64: String) -> Result<(), String> {
        if self.snapshot.lock().await.live_id != live_id {
            return Ok(());
        }
        if self.mic_muted.load(Ordering::SeqCst) {
            return Ok(());
        }
        if pcm_b64_has_voice_energy(&pcm_b64) {
            self.last_user_speech_ms
                .store(now_live_ms(), Ordering::SeqCst);
        }
        let tx = {
            let g = self.session.lock().await;
            g.as_ref().map(|h| h.cmd_tx.clone())
        };
        if let Some(sender) = tx {
            let _ = sender.try_send(SessionCommand::MicPcmB64(pcm_b64));
            Ok(())
        } else {
            Err("Live Duplex WebSocket 会话尚未开启".to_string())
        }
    }

    async fn stop_backend_ws_only(&self) {
        let handle_opt = self.session.lock().await.take();
        if let Some(handle) = handle_opt {
            let _ = tokio::time::timeout(
                Duration::from_millis(300),
                handle.cmd_tx.send(SessionCommand::GracefulClose),
            )
            .await;
            let _ =
                tokio::time::timeout(Duration::from_millis(3200), handle.closed_notify.notified())
                    .await;
            handle.task.abort();
        }
    }

    pub async fn stop_session(&self, expected: Option<u64>) -> LiveDuplexSnapshot {
        let _guard = self.lifecycle.lock().await;
        let current = self.snapshot().await;
        if expected.is_some_and(|id| id != current.live_id) {
            return current;
        }
        self.snapshot.lock().await.status = "closing".into();
        self.screen_watch_enabled.store(false, Ordering::SeqCst);
        self.screen_epoch.fetch_add(1, Ordering::SeqCst);
        self.stop_backend_ws_only().await;
        {
            let mut snap = self.snapshot.lock().await;
            snap.active = false;
            snap.sleeping_zero_cost = false;
            snap.screen_sharing = false;
            if !snap.close_confirmed && current.active {
                snap.last_error = Some("本地已断开，远端关闭尚未确认".into());
            }
            snap.status = "idle".to_string();
            snap.auto_standby = false;
            snap.muted = false;
        }
        self.mic_muted.store(false, Ordering::SeqCst);
        self.user_speaking_active.store(false, Ordering::SeqCst);
        self.assistant_speaking.store(false, Ordering::SeqCst);
        *self.recent_voice_wav_b64.lock().await = None;
        self.emit_state().await
    }

    async fn emit_state(&self) -> LiveDuplexSnapshot {
        let snap = {
            let mut s = self.snapshot.lock().await;
            s.sequence += 1;
            if s.active && s.muted && !s.screen_sharing {
                s.dual_off_since.get_or_insert_with(Instant::now);
            } else {
                s.dual_off_since = None;
            }
            s.clone()
        };
        self.runner
            .sync_live_active_capsule(snap.active || snap.sleeping_zero_cost)
            .await;
        let _ = self.app.emit_to(
            COPILOT_WINDOW,
            LIVE_EVENT_CHANNEL,
            &LiveDuplexFrontendEvent::State {
                snapshot: snap.clone(),
            },
        );
        snap
    }

    async fn push_caption_delta(&self, id: &str, speaker: &str, delta: &str) {
        if speaker == "assistant" {
            self.snapshot.lock().await.last_output = Some(Instant::now());
            self.touch_active_spotlight_hold(DEFAULT_SPOTLIGHT_HOLD_MS)
                .await;
        } else if speaker == "user" && !delta.trim().is_empty() {
            self.last_user_speech_ms
                .store(now_live_ms(), Ordering::SeqCst);
        }
        let clean = delta.replace('\n', " ");
        if clean.is_empty() {
            return;
        }
        {
            let mut snap = self.snapshot.lock().await;
            if let Some(last) = snap.captions.last_mut() {
                if last.id == id
                    || (id.starts_with("gem_")
                        && last.speaker == speaker
                        && last.text.chars().count() < 160)
                {
                    last.id = id.to_string();
                    last.text.push_str(&clean);
                } else {
                    snap.captions.push(RollingCaptionLine {
                        id: id.to_string(),
                        speaker: speaker.to_string(),
                        text: clean,
                    });
                }
            } else {
                snap.captions.push(RollingCaptionLine {
                    id: id.to_string(),
                    speaker: speaker.to_string(),
                    text: clean,
                });
            }
            while snap.captions.len() > 16 {
                snap.captions.remove(0);
            }
        }
        self.emit_state().await;
    }

    // =========================================================================
    // OpenAI `gpt-live-1.2` Proxied WebSocket Fallback Loop (+ UI Telemetry Sync)
    // =========================================================================
    async fn run_openai_live_loop(
        self: &Arc<Self>,
        voice: String,
        seed_captions: Vec<RollingCaptionLine>,
        mut cmd_rx: mpsc::Receiver<SessionCommand>,
        cmd_tx: mpsc::Sender<SessionCommand>,
    ) -> Result<(), String> {
        let api_key = self
            .config
            .openai_api_key()
            .ok_or_else(|| "缺少 OPENAI_API_KEY".to_string())?;
        let ws_base = self
            .config
            .openai_base_url
            .trim_end_matches('/')
            .replace("https://", "wss://")
            .replace("http://", "ws://");
        let ws_url = format!("{ws_base}/live/sessions");

        let headers = vec![
            ("Authorization", format!("Bearer {api_key}")),
            ("User-Agent", "DeskPilot-Live12/1.0".to_string()),
            ("OpenAI-Safety-Identifier", "deskpilot-live".to_string()),
        ];
        let mut ws =
            connect_proxied_ws(&ws_url, self.config.proxy_url.as_deref(), &headers).await?;

        let seed_input = build_live_seed_input_from_captions(&seed_captions);
        let acp_dir_block = self.acp.build_live_projects_directory_prompt().await;
        let voice_instr = if acp_dir_block.is_empty() {
            live_cowork_voice_instructions().to_string()
        } else {
            format!("{}\n{}", live_cowork_voice_instructions(), acp_dir_block)
        };
        let deleg_instr = if acp_dir_block.is_empty() {
            live_cowork_delegation_instructions().to_string()
        } else {
            format!(
                "{}\n{}",
                live_cowork_delegation_instructions(),
                acp_dir_block
            )
        };
        let initial_eagerness = self.snapshot.lock().await.speech_eagerness.clone();
        let start_payload = json!({
            "type": "session.start",
            "session": {
                "model": "gpt-live-1.2",
                "instructions": voice_instr,
                "input": seed_input,
                "speech_eagerness": initial_eagerness,
                "delegation": {
                    "type": "responses",
                    "responses": {
                        "model": "gpt-6.1-terra",
                        "instructions": deleg_instr,
                        "parallel_tool_calls": false,
                        "tool_choice": "auto",
                        "tools": live_cua_openai_tools()
                    }
                },
                "audio": {
                    "format": { "type": "audio/pcm", "rate": 24000 },
                    "output": { "voice": voice }
                }
            }
        });
        ws.send(Message::Text(start_payload.to_string().into()))
            .await
            .map_err(|e| format!("发送 session.start 失败: {e}"))?;

        let silence_24k_b64 = base64::engine::general_purpose::STANDARD.encode(vec![0u8; 4800]);
        let mut keepalive_tick = tokio::time::interval(Duration::from_millis(120));
        keepalive_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut ui_sync_tick = tokio::time::interval(Duration::from_millis(3200));
        ui_sync_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        let mut last_mic_at = Instant::now();
        let mut last_synced_context = String::new();
        let mut started = false;
        let mut closing = false;
        let mut turn_seq = 1u64;
        let live_id = self.snapshot.lock().await.live_id;
        let mut pending_ws_calls = batches::Batches::default();
        let mut jobs = tokio::task::JoinSet::<Vec<Value>>::new();
        let mut contexts = tokio::task::JoinSet::new();

        loop {
            tokio::select! {
                Some(done)=jobs.join_next(), if !closing && !jobs.is_empty()=>{
                    for event in done.map_err(|e|e.to_string())?{
                        ws.send(Message::Text(event.to_string().into())).await.map_err(|e|e.to_string())?;
                    }
                    if jobs.is_empty(){
                        self.snapshot.lock().await.status="listening".into();
                        self.emit_state().await;
                    }
                }
                _ = keepalive_tick.tick(), if started && !closing => {
                    if pending_ws_calls.expire(Instant::now()){
                        self.snapshot.lock().await.last_error=Some("未收到完整委托，已放弃本轮工具调用".into());
                        self.emit_state().await;
                    }
                    if last_mic_at.elapsed() >= Duration::from_millis(115) {
                        let _ = ws.send(Message::Text(
                            json!({
                                "type": "session.input_audio.append",
                                "audio": silence_24k_b64,
                            }).to_string().into()
                        )).await;
                    }
                }
                _ = ui_sync_tick.tick(), if started && !closing => {
                    if contexts.is_empty() && self.screen_watch_enabled.load(Ordering::SeqCst) {
                        let mgr=self.clone();
                        let epoch=self.screen_epoch.load(Ordering::SeqCst);
                        contexts.spawn(async move {(epoch,mgr.build_lightweight_ui_context_summary().await)});
                    }
                }
                Some(Ok((epoch,brief)))=contexts.join_next(), if !closing && !contexts.is_empty()=>{
                    if epoch == self.screen_epoch.load(Ordering::SeqCst)
                        && self.screen_watch_enabled.load(Ordering::SeqCst)
                        && !brief.is_empty()
                        && brief != last_synced_context
                    {
                        last_synced_context = brief.clone();
                        let bounded = clamp_live_append_tokens(&brief, 320);
                        if !bounded.is_empty() {
                            let _ = ws.send(Message::Text(
                                json!({
                                    "type": "session.thinking.append",
                                    "event_id": next_live_event_id("ctx"),
                                    "delegation_id": Value::Null,
                                    "content": bounded,
                                }).to_string().into()
                            )).await;
                        }
                    }
                }
                cmd_opt = cmd_rx.recv() => {
                    match cmd_opt {
                        Some(SessionCommand::MicPcmB64(b64)) => {
                            if started && !closing && !self.mic_muted.load(Ordering::SeqCst) {
                                if let Some(even_b64) = ensure_even_pcm_b64(&b64) {
                                    last_mic_at = Instant::now();
                                    let _ = ws.send(Message::Text(
                                        json!({
                                            "type": "session.input_audio.append",
                                            "audio": even_b64,
                                        }).to_string().into()
                                    )).await;
                                }
                            }
                        }
                        Some(SessionCommand::Commentary(note)) => {
                            if started && !closing {
                                let bounded = clamp_live_append_tokens(&note, 320);
                                if !bounded.is_empty() {
                                    let _ = ws.send(Message::Text(
                                        json!({
                                            "type": "session.commentary.append",
                                            "event_id": next_live_event_id("cmt"),
                                            "delegation_id": Value::Null,
                                            "content": bounded,
                                        }).to_string().into()
                                    )).await;
                                }
                            }
                        }
                        Some(SessionCommand::SubconsciousThinking(note)) => {
                            if started && !closing {
                                let bounded = clamp_live_append_tokens(&note, 360);
                                if !bounded.is_empty() {
                                    let _ = ws.send(Message::Text(
                                        json!({
                                            "type": "session.thinking.append",
                                            "event_id": next_live_event_id("thk"),
                                            "delegation_id": Value::Null,
                                            "content": bounded,
                                        }).to_string().into()
                                    )).await;
                                }
                            }
                        }
                        Some(SessionCommand::UpdateEagerness(eag)) => {
                            if started && !closing {
                                let _ = ws.send(Message::Text(
                                    json!({
                                        "type": "session.update",
                                        "event_id": next_live_event_id("eag"),
                                        "session": {
                                            "speech_eagerness": normalize_speech_eagerness(Some(&eag)),
                                        }
                                    }).to_string().into()
                                )).await;
                            }
                        }
                        Some(SessionCommand::GracefulClose) | None => {
                            if !closing {
                                closing = true;
                                let _ = ws.send(Message::Text(
                                    json!({ "type": "session.close" }).to_string().into()
                                )).await;
                            }
                        }
                    }
                }
                msg_opt = ws.next() => {
                    let Some(msg_res) = msg_opt else {
                        break;
                    };
                    let msg = msg_res.map_err(|e| format!("GPT-Live WebSocket 读取断开: {e}"))?;
                    let Message::Text(txt) = msg else {
                        if matches!(msg, Message::Close(_)) {
                            break;
                        }
                        continue;
                    };
                    let Ok(evt) = serde_json::from_str::<Value>(&txt) else {
                        continue;
                    };
                    match evt["type"].as_str().unwrap_or("") {
                        "session.started" => {
                            started = true;
                            {
                                let mut snap = self.snapshot.lock().await;
                                snap.status = "listening".to_string();
                            }
                            self.emit_state().await;
                        }
                        "session.output_audio.delta" => {
                            if let Some(delta_b64) = evt["delta"].as_str() {
                                if !delta_b64.is_empty() && !closing {
                                    if !self.assistant_speaking.swap(true, Ordering::SeqCst)
                                        && pending_ws_calls.is_empty()
                                    {
                                        let mut snap = self.snapshot.lock().await;
                                        if snap.status != "delegating" {
                                            snap.status = "speaking".to_string();
                                        }
                                        drop(snap);
                                        self.emit_state().await;
                                    }
                                    let _ = self.app.emit(
                                        LIVE_EVENT_CHANNEL,
                                        &LiveDuplexFrontendEvent::AudioDelta {
                                            live_id,
                                            pcm_b64: delta_b64.to_string(),
                                            sample_rate: 24000,
                                        },
                                    );
                                }
                            }
                        }
                        "session.output_transcript.delta" => {
                            if let Some(delta) = evt["delta"].as_str() {
                                let cid = evt["item_id"]
                                    .as_str()
                                    .map(ToOwned::to_owned)
                                    .unwrap_or_else(|| format!("asst_{turn_seq}"));
                                self.push_caption_delta(&cid, "assistant", delta).await;
                            }
                        }
                        "session.input_transcript.delta" => {
                            if let Some(delta) = evt["delta"].as_str() {
                                if !delta.trim().is_empty() {
                                    if self.assistant_speaking.swap(false, Ordering::SeqCst) {
                                        let _ = self.app.emit(
                                            LIVE_EVENT_CHANNEL,
                                            &LiveDuplexFrontendEvent::BargeIn,
                                        );
                                        let mut snap = self.snapshot.lock().await;
                                        if snap.status != "delegating" {
                                            snap.status = "listening".to_string();
                                        }
                                        drop(snap);
                                        self.emit_state().await;
                                        turn_seq += 1;
                                    }
                                    let uid = evt["item_id"]
                                        .as_str()
                                        .map(ToOwned::to_owned)
                                        .unwrap_or_else(|| format!("usr_{turn_seq}"));
                                    self.push_caption_delta(&uid, "user", delta).await;
                                }
                            }
                        }
                        "session.usage.updated" => {
                            if let Some(sec) = evt["usage"]["seconds"].as_u64() {
                                let mut snap = self.snapshot.lock().await;
                                snap.billed_seconds = snap.billed_seconds.max(snap.prior_seconds.saturating_add(sec as u32));
                                drop(snap);
                                self.emit_state().await;
                            }
                        }
                        "response.event" if !closing => {
                            if let Some(batch_calls)=pending_ws_calls.accept(&evt){
                                {
                                    let mut snap = self.snapshot.lock().await;
                                    snap.status = "delegating".to_string();
                                }
                                self.emit_state().await;

                                let mgr=self.clone();
                                let cmd_tx=cmd_tx.clone();
                                jobs.spawn(async move {
                                let mut events=Vec::new();
                                for (call_id, fname, args) in batch_calls {
                                    let out_json = mgr
                                        .execute_delegated_cua_tool(live_id,&fname, &args, Some(cmd_tx.clone()))
                                        .await;
                                    let item_evt = json!({
                                        "type": "response.item.create",
                                        "event_id": next_live_event_id("tool_out"),
                                        "item": {
                                            "type": "function_call_output",
                                            "call_id": call_id,
                                            "output": out_json.to_string(),
                                        }
                                    });
                                    events.push(item_evt);
                                }

                                let cont_evt = json!({
                                    "type": "response.create",
                                    "event_id": next_live_event_id("cont"),
                                });
                                events.push(cont_evt);
                                events
                                });
                            }
                        }
                        "session.closed" => {
                            let mut snap=self.snapshot.lock().await;
                            snap.close_confirmed=true;
                            if let Some(sec)=evt["usage"]["seconds"].as_u64(){snap.billed_seconds=snap.prior_seconds.saturating_add(sec as u32);}
                            drop(snap);
                            let _ = ws.close(None).await;
                            break;
                        }
                        "error" => {
                            let msg_txt = evt["error"]["message"]
                                .as_str()
                                .unwrap_or("GPT-Live error")
                                .to_string();
                            let code = evt["error"]["code"].as_str().unwrap_or("");
                            if code != "responses_validation_failed" && closing {
                                break;
                            }
                            let mut snap = self.snapshot.lock().await;
                            snap.last_error = Some(msg_txt);
                            drop(snap);
                            self.emit_state().await;
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    // =========================================================================
    // Google `gemini-live-1` (Chinese/Multilingual) & `gemini-live-duplex-1` Loop
    // =========================================================================
    async fn connect_gemini(
        config: &AppConfig,
        client: &reqwest::Client,
        gem_model: &str,
        gem_voice: &str,
        eagerness: &str,
        acp_dir_block: String,
        seed_captions: &[RollingCaptionLine],
    ) -> Result<BoxedWsStream, String> {
        let api_key = config
            .gemini_api_key()
            .ok_or_else(|| "缺少 GEMINI_API_KEY".to_string())?;
        let base = config.gemini_base_url.trim_end_matches('/');
        let is_live_1 = gem_model.eq_ignore_ascii_case("gemini-live-1");

        let prior_block = if seed_captions.is_empty() {
            String::new()
        } else {
            let lines: Vec<String> = seed_captions
                .iter()
                .rev()
                .take(16)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .filter(|c| !c.text.trim().is_empty())
                .map(|c| {
                    let who = if c.speaker == "user" {
                        "User"
                    } else {
                        "Copilot"
                    };
                    let txt: String = c.text.trim().chars().take(360).collect();
                    format!("- {who}: {txt}")
                })
                .collect();
            if lines.is_empty() {
                String::new()
            } else {
                format!(
                    "\n\n[Prior Conversation Context Resumed From Sleep — continue seamlessly without repeating greetings]:\n{}",
                    lines.join("\n")
                )
            }
        };

        let duplex_turn_taking_block = if is_live_1 {
            "\nSpeak naturally and concisely in Mandarin Chinese unless the user speaks English."
        } else if eagerness == "low" {
            "\n\n# Backchannel & Turn-Taking\nWait patiently when the user pauses mid-thought; prefer brief calm backchannels ('mm-hmm', 'got it') and only take a full spoken turn after the user clearly finishes."
        } else if eagerness == "high" {
            "\n\n# Backchannel & Interruption\nRespond briskly as soon as the user lands a point, and yield immediately if the user interrupts or starts speaking."
        } else {
            ""
        };

        let gem_sys_instr = format!(
            "You are a sharp, collaborative CUA screen co-pilot. A bright cyan ring on the shared screen marks the user's mouse cursor. Keep spoken responses concise (1-2 sentences).{duplex_turn_taking_block} \
             Understand your collaborators' boundaries: (1) ACP subagents (`delegate_acp_subagent`, including `web_research` for public web & authoritative databases) read local project files/code/notes and public references fast without touching the mouse, so route all fact retrieval and verification to ACP; \
             (2) Computer-Use (`dispatch_cua_goal`) only sees live screen pixels/DOM and has NO access to local un-opened files, ACP sessions, or pagination offsets — digest ACP findings yourself, distill exact facts into `verified_context`, and pace multi-part work into natural, coherent stages rather than dumping everything at once; \
             (3) SAFETY & APPROVAL CALMNESS + HANDS-OFF EXECUTION: Safety guardrail confirmation cards (which also light an amber target preview on screen), step-budget top-up cards, stage checkpoints, and ACP approval cards are 100% NORMAL expected protection gates — never panic or call `steer_active_cua` / `pause_or_stop_cua` when an approval card pops up; calmly let the user click Approve! Also, your 1 FPS video stream lags 1-3s behind CUA, so while CUA is actively running, stay hands-off and prefer `delivery: 'after_current_step'` or waiting for stage completion unless the user explicitly speaks a change; \
             (4) ERASABLE CHALKBOARD & FINE-GRAINED PERSISTENT AURORA ANNOTATIONS: Use `present_chalkboard` whenever explaining formulas (LaTeX `$...$` / `$$...$$`), geometry/circuit/flow SVG sketches (```svg```), multi-tab comparisons, or copyable code/commands! Use `highlight_on_screen` (`steps[]` with `underline` / `ring` and `tone: 'error'|'warn'|'info'|'ok'`) for on-screen callouts, `inspect_browser_tabs` to read background browser tabs without switching, and `manage_playbook_memory` to remember reusable site/app shortcuts.{}{}",
            acp_dir_block, prior_block
        );

        let lang_code = if is_live_1 { "cmn-CN" } else { "en-US" };
        let thinking_lvl = if is_live_1 { "low" } else { "medium" };

        let create_resp = client
            .post(format!("{base}/interactions"))
            .header("x-goog-api-key", &api_key)
            .header("Api-Revision", "2026-05-20")
            .json(&json!({
                "model": gem_model,
                "store": false,
                "system_instruction": format!("{gem_sys_instr}\n{}",live_cowork_delegation_instructions()),
                "tools": live_cua_gemini_tools(),
                "generation_config": {
                    "thinking_level": thinking_lvl,
                    "speech_config": [{ "voice": gem_voice, "language": lang_code }],
                    "audio_config": { "input_stream": "audio/pcm;rate=16000" }
                }
            }))
            .send()
            .await
            .map_err(|e| format!("创建 Gemini Live 会话失败: {e}"))?;
        let status = create_resp.status();
        let raw_create = create_resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(format!(
                "Gemini Live ({gem_model}) 创建 HTTP {status}: {raw_create}"
            ));
        }
        let create_json: Value = serde_json::from_str(&raw_create)
            .map_err(|e| format!("解析 Gemini Live 会话 ID 失败: {e}"))?;
        let interaction_id = create_json["id"]
            .as_str()
            .ok_or_else(|| "Gemini Live 未返回 interaction.id".to_string())?
            .to_string();

        let ws_base = base
            .replace("https://", "wss://")
            .replace("http://", "ws://");
        let ws_url = format!("{ws_base}/interactions/live");
        let headers = vec![
            ("x-goog-api-key", api_key),
            ("Api-Revision", "2026-05-20".to_string()),
            ("User-Agent", "TauriCuaCopilot-GeminiLive/1.0".to_string()),
        ];
        let mut ws = connect_proxied_ws(&ws_url, config.proxy_url.as_deref(), &headers).await?;

        ws.send(Message::Text(
            json!({
                "event_type": "interaction.connect",
                "id": interaction_id,
            })
            .to_string()
            .into(),
        ))
        .await
        .map_err(|e| format!("发送 interaction.connect 失败: {e}"))?;
        Ok(ws)
    }

    async fn run_gemini_duplex_loop(
        self: &Arc<Self>,
        gem_model: String,
        gem_voice: String,
        seed_captions: Vec<RollingCaptionLine>,
        mut cmd_rx: mpsc::Receiver<SessionCommand>,
    ) -> Result<(), String> {
        let directory = self.acp.build_live_projects_directory_prompt().await;
        let eagerness = self.snapshot.lock().await.speech_eagerness.clone();
        let is_live_1 = gem_model.eq_ignore_ascii_case("gemini-live-1");
        let mut ws = tokio::time::timeout(
            Duration::from_secs(20),
            Self::connect_gemini(
                &self.config,
                &self.client,
                &gem_model,
                &gem_voice,
                &eagerness,
                directory,
                &seed_captions,
            ),
        )
        .await
        .map_err(|_| "Gemini 建连超时".to_string())??;
        let connect_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        let silence_16k_b64 = base64::engine::general_purpose::STANDARD.encode(vec![0u8; 3200]);
        let mut keepalive_tick = tokio::time::interval(Duration::from_millis(100));
        keepalive_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut screen_tick = tokio::time::interval(Duration::from_millis(1000));
        screen_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

        let mut last_mic_at = Instant::now();
        let mut connected = false;
        let live_id = self.snapshot.lock().await.live_id;
        let mut closing = false;
        let mut last_pushed_scene_hash = 0u64;
        let mut static_frame_streak = 0u32;
        let mut transcript_sources: HashMap<String, String> = HashMap::new();
        let mut frames = tokio::task::JoinSet::<(u64, Result<LiveCoworkFrame, String>)>::new();
        let mut tools = tokio::task::JoinSet::<Value>::new();
        let mut seen = std::collections::HashSet::new();

        loop {
            tokio::select! {
                _=tokio::time::sleep_until(connect_deadline), if !connected && !closing=>{
                    let _=ws.send(Message::Text(json!({"event_type":"interaction.complete"}).to_string().into())).await;
                    return Err("Gemini 未确认连接".into())
                }
                Some(done)=tools.join_next(), if !closing && !tools.is_empty()=>{
                    ws.send(Message::Text(done.map_err(|e|e.to_string())?.to_string().into())).await.map_err(|e|e.to_string())?;
                    if tools.is_empty(){
                        self.snapshot.lock().await.status="listening".into();
                        self.emit_state().await;
                    }
                }
                _ = keepalive_tick.tick(), if connected && !closing => {
                    if last_mic_at.elapsed() >= Duration::from_millis(95) {
                        let _ = ws.send(Message::Text(
                            json!({
                                "event_type": "input.audio.append",
                                "data": silence_16k_b64,
                            }).to_string().into()
                        )).await;
                    }
                }
                _ = screen_tick.tick(), if connected && !closing => {
                    if frames.is_empty() && self.screen_watch_enabled.load(Ordering::SeqCst) {
                        let mgr=self.clone();
                        let epoch=self.screen_epoch.load(Ordering::SeqCst);
                        frames.spawn(async move{(epoch,mgr.capture_live_cowork_frame().await)});
                    }
                }
                Some(Ok((epoch,Ok(cw_frame))))=frames.join_next(), if !frames.is_empty() && !closing=>{
                    if epoch==self.screen_epoch.load(Ordering::SeqCst) && self.screen_watch_enabled.load(Ordering::SeqCst) {
                        let should_push = if cw_frame.scene_hash != last_pushed_scene_hash {
                            last_pushed_scene_hash = cw_frame.scene_hash;
                            static_frame_streak = 0;
                            true
                        } else {
                            static_frame_streak = static_frame_streak.saturating_add(1);
                            // Pause redundant static frames after 1 confirmation frame (`>= 2s` static)
                            // so idle reading avoids unnecessary `$0.015/min` video frame duration cost (`WP79.3`).
                            static_frame_streak <= 1
                        };
                        if should_push {
                            let _ = ws.send(Message::Text(
                                json!({
                                    "event_type": "input.video.append",
                                    "mime_type": "image/jpeg",
                                    "data": cw_frame.jpeg_b64,
                                }).to_string().into()
                            )).await;
                        }
                    }
                }
                cmd_opt = cmd_rx.recv() => {
                    match cmd_opt {
                        Some(SessionCommand::MicPcmB64(b64)) => {
                            if connected && !closing && !self.mic_muted.load(Ordering::SeqCst) {
                                if let Some(even_b64) = ensure_even_pcm_b64(&b64) {
                                    last_mic_at = Instant::now();
                                    let _ = ws.send(Message::Text(
                                        json!({
                                            "event_type": "input.audio.append",
                                            "data": even_b64,
                                        }).to_string().into()
                                    )).await;
                                }
                            }
                        }
                        Some(SessionCommand::Commentary(note)) => {
                            if connected && !closing && !note.trim().is_empty() {
                                if is_live_1 {
                                    // `gemini-live-1` supports mid-session discrete text input turns,
                                    // allowing proactive spoken reporting when background CUA/ACP completes!
                                    let _ = ws.send(Message::Text(
                                        json!({
                                            "event_type": "input.text",
                                            "text": format!("[后台进展回执] {note}")
                                        }).to_string().into()
                                    )).await;
                                } else {
                                    // `gemini-live-duplex-1` strictly forbids mid-session discrete text input;
                                    // surface a clean caption line without violating the Duplex wire protocol.
                                    let cid = next_live_event_id("gem_sys");
                                    self.push_caption_delta(&cid, "assistant", &format!("（进展：{note}）")).await;
                                }
                            }
                        }
                        Some(SessionCommand::SubconsciousThinking(_))
                        | Some(SessionCommand::UpdateEagerness(_)) => {}
                        Some(SessionCommand::GracefulClose) | None => {
                            if !closing {
                                closing = true;
                                let _ = ws.send(Message::Text(
                                    json!({ "event_type": "interaction.complete" }).to_string().into()
                                )).await;
                            }
                        }
                    }
                }
                msg_opt = ws.next() => {
                    let Some(msg_res) = msg_opt else {
                        break;
                    };
                    let msg = msg_res.map_err(|e| format!("Gemini Duplex WebSocket 读取断开: {e}"))?;
                    if msg.is_close(){break}
                    if !msg.is_binary() && !msg.is_text(){continue;}
                    let Ok(evt) = serde_json::from_slice::<Value>(&msg.into_data()) else {
                        continue;
                    };
                    match evt["event_type"].as_str().unwrap_or("") {
                        "interaction.connected" => {
                            connected = true;
                            {
                                let mut snap = self.snapshot.lock().await;
                                snap.status = "listening".to_string();
                            }
                            self.emit_state().await;
                        }
                        "output.audio.append" => {
                            if let Some(data_b64) = evt["data"].as_str() {
                                if !data_b64.is_empty() && !closing {
                                    self.touch_active_spotlight_hold(DEFAULT_SPOTLIGHT_HOLD_MS)
                                        .await;
                                    let _ = self.app.emit(
                                        LIVE_EVENT_CHANNEL,
                                        &LiveDuplexFrontendEvent::AudioDelta {
                                            live_id,
                                            pcm_b64: data_b64.to_string(),
                                            sample_rate: 24000,
                                        },
                                    );
                                }
                            }
                        }
                        "output.transcript.start" => {
                            if let Some(tid) = evt["transcript_id"].as_str() {
                                let src = evt["source"].as_str().unwrap_or("model");
                                let speaker = if src == "user" { "user" } else { "assistant" };
                                transcript_sources.insert(tid.to_string(), speaker.to_string());
                            }
                        }
                        "output.transcript.delta" => {
                            if evt["transcription_type"].as_str() != Some("interim") {
                                if let (Some(tid), Some(t)) = (
                                    evt["transcript_id"].as_str(),
                                    evt["text"].as_str(),
                                ) {
                                    let spk = transcript_sources
                                        .get(tid)
                                        .cloned()
                                        .unwrap_or_else(|| "assistant".to_string());
                                    self.push_caption_delta(tid, &spk, t).await;
                                }
                            }
                        }
                        "function_call" if !closing => {
                            let call_id = evt["call_id"].as_str().unwrap_or("").to_string();
                            if call_id.is_empty() || !seen.insert(call_id.clone()){continue;}
                            let fname = evt["name"].as_str().unwrap_or("").to_string();
                            let args = evt.get("arguments").cloned().unwrap_or(json!({}));
                            {
                                let mut snap = self.snapshot.lock().await;
                                snap.status = "delegating".to_string();
                            }
                            self.emit_state().await;

                            let mgr=self.clone();
                            tools.spawn(async move{
                            let out_json = mgr.execute_delegated_cua_tool(live_id,&fname, &args, None).await;
                                json!({
                                    "event_type": "function_result",
                                    "call_id": call_id,
                                    "name": fname,
                                    "is_error": out_json["ok"]==false,
                                    "result": out_json,
                                })
                            });
                        }
                        "interaction.completed" | "interaction.cancelled" => {
                            self.snapshot.lock().await.close_confirmed=true;
                            let _ = ws.close(None).await;
                            break;
                        }
                        "error" => {
                            let detail = evt["error"]["message"]
                                .as_str()
                                .unwrap_or("Gemini Duplex error")
                                .to_string();
                            let mut snap = self.snapshot.lock().await;
                            snap.last_error = Some(detail);
                            drop(snap);
                            self.emit_state().await;
                            if closing {
                                break;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }

    async fn build_lightweight_ui_context_summary(&self) -> String {
        let snap = self.runner.snapshot().await;
        let pending_acp_approvals = self.acp.snapshot().await.pending_approvals.len();
        let cua_status = format_cua_phase_for_live_context(&snap.phase, pending_acp_approvals);
        match snap.mode {
            ExecutionMode::Browser => {
                let active_url = self.runner.tabs_manager().active_url().unwrap_or_default();
                let pt = active_tab_cursor_uv(&self.app, self.runner.tabs_manager());
                let sh = read_active_selection_and_hover(&self.app, self.runner.tabs_manager(), pt)
                    .await;
                let mut parts = vec![format!(
                    "[Live UI Context] Browser URL={}",
                    public_url(&active_url)
                )];
                if let Some(tabs_sum) = self.runner.tabs_manager().tabs_telemetry_summary() {
                    parts.push(format!("OpenTabs=({tabs_sum})"));
                }
                if !sh.selected_text.is_empty() {
                    let clip: String = sh.selected_text.chars().take(160).collect();
                    parts.push(format!("User highlighted text={clip:?}"));
                }
                if let Some(h) = sh.hovered_summary {
                    parts.push(format!("Cursor hovering={h}"));
                }
                if let Some((_, pb_brief)) = self.runner.playbooks().match_live_context_playbook(
                    ExecutionMode::Browser,
                    Some(&active_url),
                    None,
                ) {
                    let short_pb: String = pb_brief.chars().take(180).collect();
                    parts.push(short_pb);
                }
                if let Some(st) = cua_status {
                    parts.push(st);
                }
                parts.join(" | ")
            }
            ExecutionMode::Desktop => {
                let (_, fg) = crate::desktop_host::foreground_window_signature();
                let fg_name = fg.unwrap_or_else(|| "Desktop".to_string());
                let pt = current_desktop_cursor_uv();
                let uia = read_desktop_uia_selection_and_focus(self.desktop_mask_rect(&snap)).await;
                let mut parts = vec![format!(
                    "[Live UI Context] Desktop active_window={:?} | cursor={}",
                    fg_name,
                    pt.map(|p| format!("({:.0}%, {:.0}%)", p.u * 100.0, p.v * 100.0))
                        .unwrap_or_else(|| "unknown".to_string())
                )];
                if !uia.selected_text.is_empty() {
                    let clip: String = uia.selected_text.chars().take(160).collect();
                    parts.push(format!("User highlighted text={clip:?}"));
                }
                if let Some(ctrl) = uia.hovered_summary.or(uia.focused_summary) {
                    parts.push(format!("UI control={ctrl}"));
                }
                if let Some((_, pb_brief)) = self.runner.playbooks().match_live_context_playbook(
                    ExecutionMode::Desktop,
                    None,
                    Some(&fg_name),
                ) {
                    let short_pb: String = pb_brief.chars().take(180).collect();
                    parts.push(short_pb);
                }
                if let Some(st) = cua_status {
                    parts.push(st);
                }
                parts.join(" | ")
            }
        }
    }

    // =========================================================================
    // Shared execution policy for WebRTC and both WebSocket transports.
    // =========================================================================
    pub async fn execute_live_tool_public(
        self: &Arc<Self>,
        live_id: u64,
        name: &str,
        args: Value,
    ) -> Value {
        self.execute_delegated_cua_tool(live_id, name, &args, None)
            .await
    }

    /// Execute a Live/Screen/Tab/Chalkboard/Playbook tool on behalf of an authenticated local
    /// loopback MCP client (`127.0.0.1:17635/api/v1/mcp` with `Bearer CUA_BRIDGE_TOKEN`), working
    /// reliably even when no voice call is currently active (`WP81.3`).
    pub async fn execute_mcp_bridge_tool(self: &Arc<Self>, name: &str, args: &Value) -> Value {
        if !args.is_object() {
            return json!({ "ok": false, "error": "无效的工具参数" });
        }
        let live_id = {
            let mut snap = self.snapshot.lock().await;
            if snap.live_id == 0 {
                snap.live_id = 1;
            }
            snap.live_id
        };
        struct McpBridgeScope<'a> {
            mgr: &'a LiveDuplexManager,
        }
        impl Drop for McpBridgeScope<'_> {
            fn drop(&mut self) {
                self.mgr.text_cowork_live_id.store(0, Ordering::SeqCst);
                self.mgr
                    .text_cowork_screen_ok
                    .store(false, Ordering::SeqCst);
            }
        }
        self.text_cowork_live_id.store(live_id, Ordering::SeqCst);
        self.text_cowork_screen_ok.store(true, Ordering::SeqCst);
        let _guard = McpBridgeScope { mgr: self };
        let epoch = self.screen_epoch.load(Ordering::SeqCst);
        self.execute_authorized_tool(live_id, name, args, None, epoch)
            .await
    }

    fn is_live_or_text_session_valid(&self, live: &LiveDuplexSnapshot, live_id: u64) -> bool {
        if live.live_id != live_id || live.status == "closing" {
            return false;
        }
        live.active || self.text_cowork_live_id.load(Ordering::SeqCst) == live_id
    }

    fn is_screen_sharing_permitted(&self, epoch: u64) -> bool {
        self.screen_epoch.load(Ordering::SeqCst) == epoch
            && (self.screen_watch_enabled.load(Ordering::SeqCst)
                || self.text_cowork_screen_ok.load(Ordering::SeqCst))
    }

    async fn execute_delegated_cua_tool(
        self: &Arc<Self>,
        live_id: u64,
        name: &str,
        args: &Value,
        commentary_tx: Option<mpsc::Sender<SessionCommand>>,
    ) -> Value {
        let live = self.snapshot().await;
        if !self.is_live_or_text_session_valid(&live, live_id) {
            return json!({"ok":false,"error":"通话已结束"});
        }
        if !args.is_object() {
            return json!({"ok":false,"error":"无效的工具参数"});
        }
        let epoch = self.screen_epoch.load(Ordering::SeqCst);
        let screen_tool = matches!(
            name,
            "describe_screen_state" | "inspect_cursor_closeup" | "highlight_on_screen"
        );
        if !self.is_screen_sharing_permitted(epoch) && screen_tool {
            return json!({"ok":false,"error":"看屏已关闭，无法读取当前画面。"});
        }
        self.touch_active_spotlight_hold(DEFAULT_SPOTLIGHT_HOLD_MS)
            .await;
        let result = self
            .execute_authorized_tool(live_id, name, args, commentary_tx, epoch)
            .await;
        self.touch_active_spotlight_hold(DEFAULT_SPOTLIGHT_HOLD_MS)
            .await;
        if screen_tool && !self.is_screen_sharing_permitted(epoch) {
            return json!({"ok":false,"error":"共享已撤回，未返回屏幕内容"});
        }
        result
    }

    async fn execute_authorized_tool(
        self: &Arc<Self>,
        live_id: u64,
        name: &str,
        args: &Value,
        commentary_tx: Option<mpsc::Sender<SessionCommand>>,
        epoch: u64,
    ) -> Value {
        let sharing = || self.is_screen_sharing_permitted(epoch);
        let owner = RunOwner::Live(live_id);
        let no_submit = args["no_submit"].as_bool().unwrap_or(false);
        match name {
            "dispatch_cua_goal" => {
                let goal = args["goal"].as_str().unwrap_or("").trim().to_string();
                if goal.is_empty() {
                    return json!({ "ok": false, "error": "goal is empty" });
                }
                // User-Speaking Execution Hold: wait gently if the user is still mid-sentence
                // so Computer-Use never snatches the screen while the user is actively speaking!
                self.wait_for_user_speech_settle(live_id).await;

                let snap = self.runner.snapshot().await;
                let req_mode = match args["mode"].as_str() {
                    Some("desktop") => ExecutionMode::Desktop,
                    Some("browser") => ExecutionMode::Browser,
                    _ => snap.mode,
                };
                if snap.phase.is_busy() {
                    return json!({"ok":false,"error":"另有操控正在进行，未合并任务。仅在修改当前正在执行的任务时使用 steer_active_cua。"});
                }
                if self.runner.is_collab_stage_checkpoint_waiting().await {
                    return json!({
                        "ok": false,
                        "status": "paused_at_stage_checkpoint",
                        "error": "用户已开启『本段后驻停』且尚未点击『继续下一阶段』。请先向用户汇报上一段结果并安静等待用户点击继续。"
                    });
                }
                let independent_of_acp = args["independent_of_pending_acp"]
                    .as_bool()
                    .unwrap_or(false);
                if !independent_of_acp && self.acp.has_live_work(live_id).await {
                    return json!({
                        "ok": false,
                        "error": "当前仍有在途 ACP 调研尚未返回结果。请等待 ACP 查明事实并提炼 verified_context 后再派发界面操作；若本次操作与在途调研完全无关，可设 independent_of_pending_acp: true。"
                    });
                }

                let verified_ctx_opt = args["verified_context"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let mut enriched_goal = goal.clone();
                if let Some(verified_ctx) = verified_ctx_opt {
                    enriched_goal.push_str(&format!(
                        "\n\n[已核实参考事实（直接作为权威真值使用，无需在屏幕上额外翻找或肉眼二次核查）]:\n{verified_ctx}"
                    ));
                }
                if no_submit {
                    enriched_goal.push_str(
                        "\n限制：仅完成草拟/填写，在点击最终发送或提交按钮前停下由用户确认。",
                    );
                }
                let stage_label = args["stage_label"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let stage_index = args["stage_index"].as_u64().map(|v| v as u32);
                let stage_total = args["stage_total"].as_u64().map(|v| v as u32);
                let next_stage_hint = args["next_stage_hint"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let had_acp_research = !self.acp.live_snapshot(live_id).await.sessions.is_empty();
                self.runner
                    .begin_collab_stage(
                        stage_label,
                        stage_index,
                        stage_total,
                        next_stage_hint,
                        verified_ctx_opt,
                        had_acp_research,
                    )
                    .await;

                let budget_steps = args["max_steps"]
                    .as_u64()
                    .map(|v| clamp_max_steps_budget(v as usize))
                    .unwrap_or(snap.default_max_steps);
                let req = RunTaskRequest {
                    goal: enriched_goal,
                    model: "auto".to_string(),
                    mode: req_mode,
                    track: snap.track,
                    speed: ThinkingSpeed::Fast,
                    tempo: Some(snap.tempo),
                    start_url: None,
                    max_steps: budget_steps,
                    reset_session: false,
                    non_interactive: false,
                    interactive_wakeup: Some(true),
                    gate_timeout_secs: None,
                    attachments: Vec::new(),
                };
                let current = self.snapshot().await;
                if !self.is_live_or_text_session_valid(&current, live_id) {
                    return json!({"ok":false,"error":"通话已改变"});
                }
                let _ = self.active_spotlight.lock().await.take();
                let (run_id, job) = match self.runner.launch_task(req, owner, no_submit).await {
                    Ok(pair) => pair,
                    Err(error) => return json!({"ok":false,"error":error}),
                };
                let mgr = self.clone();
                tokio::spawn(async move {
                    let message = match job.await.map_err(|e| e.to_string()).and_then(|r| r) {
                        Ok(receipt) => {
                            let paused_checkpoint = mgr
                                .runner
                                .complete_active_collab_stage(receipt.status == "completed")
                                .await;
                            let short_sum: String = receipt.summary.chars().take(160).collect();
                            let where_now = receipt
                                .final_url
                                .as_deref()
                                .map(public_url)
                                .filter(|s| !s.is_empty())
                                .or_else(|| {
                                    crate::desktop_host::foreground_window_signature()
                                        .1
                                        .filter(|s| !s.trim().is_empty())
                                })
                                .unwrap_or_default();
                            let loc_clause = if where_now.is_empty() {
                                String::new()
                            } else {
                                format!("；当前位置：{where_now}")
                            };
                            if paused_checkpoint {
                                format!(
                                    "本阶段操控状态：{}（共 {} 步{}）。结果：{short_sum}。用户已启用『本段后驻停』，请简明汇报本阶段成果并等待用户点击『继续下一阶段』后再派发下一步。",
                                    receipt.status, receipt.steps_executed, loc_clause
                                )
                            } else {
                                format!(
                                    "本阶段操控状态：{}（共 {} 步{}）。结果：{short_sum}。请简明告知用户实际结果（若需指点刚填好的关键字段或结果行，可顺手调 highlight_on_screen 细粒度划线标出），如有下一自然阶段再衔接。",
                                    receipt.status, receipt.steps_executed, loc_clause
                                )
                            }
                        }
                        Err(_) => {
                            let _ = mgr.runner.complete_active_collab_stage(false).await;
                            "后台界面操作中断，详情请查看操控记录。".into()
                        }
                    };
                    if mgr.runner.snapshot().await.run_id == run_id {
                        mgr.push_proactive_commentary(live_id, message).await;
                    }
                });

                json!({
                    "ok": true,
                    "status": "dispatched_in_background",
                    "run_id":run_id,
                    "goal": goal,
                    "mode": req_mode,
                })
            }
            "steer_active_cua" => {
                let instruction = args["instruction"]
                    .as_str()
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if instruction.is_empty() {
                    return json!({ "ok": false, "error": "instruction is empty" });
                }
                let Some(id) = self.runner.active_human_run().await else {
                    return json!({"ok":false,"error":"当前没有正在执行的操控任务"});
                };
                let snap = self.runner.snapshot().await;
                let voice_hold_active = self.runner.is_voice_hold_takeover_active().await;
                let delivery = args["delivery"].as_str();

                match decide_live_steer_route(&snap.phase, voice_hold_active, delivery) {
                    LiveSteerRoute::BlockedByUserGate(gate_kind) => json!({
                        "ok": false,
                        "status": "blocked_by_active_user_gate",
                        "gate": gate_kind,
                        "note": "CUA is safely parked at an expected user confirmation/budget card. Never steer or revoke the user's approval card; wait calmly for the human user to click Approve or Cancel."
                    }),
                    LiveSteerRoute::ImmediateVoiceHoldOverride => match self
                        .runner
                        .append_instruction_with_source(id, instruction, no_submit, true)
                        .await
                    {
                        Ok(updated) => json!({
                            "ok": true,
                            "status": "applied_immediately_from_voice_hold",
                            "queued_steerings": updated.queued_steerings,
                        }),
                        Err(e) => json!({ "ok": false, "error": e }),
                    },
                    LiveSteerRoute::GentleAfterCurrentStep => match self
                        .runner
                        .append_soft_followup(id, instruction, no_submit)
                        .await
                    {
                        Ok(updated) => json!({
                            "ok": true,
                            "status": "queued_after_current_step",
                            "queued_steerings": updated.queued_steerings,
                            "note": "Queued smoothly without interrupting CUA's current in-flight action batch or stage."
                        }),
                        Err(e) => json!({ "ok": false, "error": e }),
                    },
                    LiveSteerRoute::ProposeToHumanPill => match self
                        .runner
                        .propose_live_intervention(
                            id,
                            LiveProposalKind::Steer,
                            Some(instruction),
                            no_submit,
                        )
                        .await
                    {
                        Ok(prop) => json!({
                            "ok": true,
                            "status": "proposed_to_user_for_confirmation",
                            "proposal_id": prop.proposal_id,
                            "note": "Surfaced a non-blocking suggestion pill in the Copilot HUD so the user can choose '立即采纳' / '步后追加' / '忽略' while CUA continues smoothly without thrashing."
                        }),
                        Err(e) => json!({ "ok": false, "error": e }),
                    },
                }
            }
            "pause_or_stop_cua" => {
                let action = args["action"].as_str().unwrap_or("pause");
                let user_explicit = args["user_explicitly_commanded"].as_bool().unwrap_or(false);
                let snap = self.runner.snapshot().await;
                let voice_hold_active = self.runner.is_voice_hold_takeover_active().await;

                match decide_live_pause_stop_route(
                    &snap.phase,
                    action,
                    voice_hold_active,
                    user_explicit,
                ) {
                    LivePauseStopRoute::ResumeTakeover => {
                        if self.runner.active_human_run().await != Some(snap.run_id)
                            || !matches!(snap.phase, RunPhase::AwaitingUserTakeover { .. })
                        {
                            return json!({"ok":false,"error":"当前没有处于人工接管挂起态的本地任务。"});
                        }
                        let res = self
                            .runner
                            .resolve_gate(crate::loop_runner::GateDecisionPayload {
                                gate_id: snap.gate_id.unwrap_or_default(),
                                decision: crate::loop_runner::GateResolution::Resume,
                                extra_steps: None,
                                user_note: None,
                            })
                            .await;
                        json!({
                            "ok": res.is_ok(),
                            "status": if res.is_ok() { "resumed" } else { "expired" }
                        })
                    }
                    LivePauseStopRoute::AlreadyAtUserGate => json!({
                        "ok": true,
                        "status": "already_waiting_at_user_gate",
                        "note": "CUA is already safely parked at a normal user confirmation/takeover/budget card. Stay calm and let the user click Approve/Resume/Cancel."
                    }),
                    LivePauseStopRoute::ImmediatePause => {
                        self.runner.request_manual_takeover_pause().await;
                        json!({ "ok": true, "status": "paused_for_takeover" })
                    }
                    LivePauseStopRoute::ImmediateStop => {
                        self.runner
                            .request_emergency_stop("通过副驾下达了明确停止指令")
                            .await;
                        json!({ "ok": true, "status": "stopped" })
                    }
                    LivePauseStopRoute::ProposePill(kind) => {
                        let Some(run_id) = self.runner.active_human_run().await else {
                            return json!({ "ok": true, "status": "idle" });
                        };
                        match self
                            .runner
                            .propose_live_intervention(run_id, kind, None, false)
                            .await
                        {
                            Ok(prop) => json!({
                                "ok": true,
                                "status": "proposed_to_user_for_confirmation",
                                "proposal_id": prop.proposal_id,
                                "note": "Surfaced a non-blocking pause/stop confirmation pill to the user instead of unilaterally interrupting CUA."
                            }),
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    }
                }
            }
            "describe_screen_state" => {
                let snap = self.runner.snapshot().await;
                let phase_desc = match &snap.phase {
                    RunPhase::Idle => "idle".to_string(),
                    RunPhase::Running {
                        step,
                        max_steps,
                        active_intent,
                        ..
                    } => format!("running step {step}/{max_steps}: {active_intent}"),
                    RunPhase::AwaitingConfirmation { reason, .. } => {
                        format!("awaiting_confirmation: {reason}")
                    }
                    RunPhase::AwaitingUserTakeover { reason, .. } => {
                        format!("awaiting_takeover: {reason}")
                    }
                    RunPhase::AwaitingBudgetExtension { step, .. } => {
                        format!("awaiting_budget_extension at step {step}")
                    }
                    RunPhase::Completed { summary } => format!("completed: {summary}"),
                    RunPhase::Stopped { reason } => format!("stopped: {reason}"),
                    RunPhase::Failed { error } => format!("failed: {error}"),
                };
                let active_url = self.runner.tabs_manager().active_url();
                let desktop_fg = crate::desktop_host::foreground_window_signature().1;
                let (selected_text, hovered, focused) = if snap.mode == ExecutionMode::Browser {
                    let pt = active_tab_cursor_uv(&self.app, self.runner.tabs_manager());
                    let sh =
                        read_active_selection_and_hover(&self.app, self.runner.tabs_manager(), pt)
                            .await;
                    (sh.selected_text, sh.hovered_summary, None)
                } else {
                    let uia =
                        read_desktop_uia_selection_and_focus(self.desktop_mask_rect(&snap)).await;
                    (uia.selected_text, uia.hovered_summary, uia.focused_summary)
                };
                let tabs_snap = self.runner.tabs_manager().snapshot();
                let open_tabs: Vec<Value> = tabs_snap
                    .tabs
                    .iter()
                    .take(10)
                    .map(|t| {
                        json!({
                            "tab_id": t.id,
                            "is_active": t.id == tabs_snap.active_tab_id,
                            "title": t.title,
                            "url": public_url(&t.url),
                        })
                    })
                    .collect();
                let active_playbook = self
                    .runner
                    .playbooks()
                    .match_live_context_playbook(
                        snap.mode,
                        active_url.as_deref(),
                        desktop_fg.as_deref(),
                    )
                    .map(|(pb, _)| {
                        json!({
                            "key": pb.key,
                            "title": pb.title,
                            "revision": pb.revision,
                            "pinned": pb.pinned,
                            "rules_markdown": pb.rules_markdown,
                        })
                    });
                let acp_snap = self.acp.live_snapshot(live_id).await;
                let acp_active: Vec<Value> = acp_snap
                    .sessions
                    .iter()
                    .take(4)
                    .map(|s| {
                        json!({
                            "session_id": s.session_id,
                            "project": s.project_name,
                            "status": s.status,
                            "activity": s.active_activity,
                        })
                    })
                    .collect();
                let board_vis = self
                    .snapshot
                    .lock()
                    .await
                    .chalkboard
                    .as_ref()
                    .is_some_and(|c| c.visible);
                json!({
                    "ok": true,
                    "mode": snap.mode,
                    "phase": phase_desc,
                    "current_url": active_url.map(|u| public_url(&u)),
                    "desktop_window": desktop_fg,
                    "selected_text": selected_text,
                    "hovered_element": hovered,
                    "focused_element": focused,
                    "open_tabs": open_tabs,
                    "active_playbook": active_playbook,
                    "chalkboard_visible": board_vis,
                    "background_tasks": snap.background_tasks.len(),
                    "acp_sessions": acp_active,
                })
            }
            "list_acp_projects" => {
                let acp_snap = self.acp.live_snapshot(live_id).await;
                let projects: Vec<Value> = acp_snap
                    .projects
                    .iter()
                    .filter(|p| p.allow_live_delegate)
                    .map(|p| {
                        json!({
                            "project_id": p.project_id,
                            "name": p.name,
                            "description": p.description,
                            "policy": p.policy,
                            "default_agent_id": p.default_agent_id,
                            "domain_hints": p.domain_hints,
                        })
                    })
                    .collect();
                let agents: Vec<Value> = acp_snap
                    .agents
                    .iter()
                    .filter(|a| a.enabled)
                    .map(|a| json!({ "id": a.id, "name": a.name }))
                    .collect();
                let recent_sessions: Vec<Value> = acp_snap
                    .sessions
                    .iter()
                    .take(6)
                    .map(|s| {
                        json!({
                            "session_id": s.session_id,
                            "project_id": s.project_id,
                            "project_name": s.project_name,
                            "title": s.title,
                            "status": s.status,
                            "turns_count": s.turns.len(),
                        })
                    })
                    .collect();
                json!({
                    "ok": true,
                    "projects": projects,
                    "agents": agents,
                    "recent_sessions": recent_sessions,
                })
            }
            "delegate_acp_subagent" => {
                let prompt = args["prompt"].as_str().unwrap_or("").trim().to_string();
                if prompt.is_empty() {
                    return json!({ "ok": false, "error": "prompt is required" });
                }
                let mut project_id = args["project_id"].as_str().unwrap_or("").trim().to_string();
                if project_id.is_empty()
                    || project_id.eq_ignore_ascii_case("default")
                    || project_id.eq_ignore_ascii_case("web")
                    || project_id.eq_ignore_ascii_case("web_research")
                {
                    let acp_snap = self.acp.live_snapshot(live_id).await;
                    if let Some(web_proj) = acp_snap
                        .projects
                        .iter()
                        .find(|p| p.project_id == "web_research")
                    {
                        project_id = web_proj.project_id.clone();
                    } else if let Some(first) = acp_snap.projects.first() {
                        project_id = first.project_id.clone();
                    } else {
                        return json!({"ok":false,"error":"尚未配置允许语音委派的 ACP 项目"});
                    }
                }
                let session_id = args["session_id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let new_session = args["new_session"].as_bool().unwrap_or(false);
                let agent_id = args["agent_id"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let preset = args["preset"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| matches!(*s, "fast" | "deep" | "default"))
                    .map(ToOwned::to_owned);
                let attach_screen = args["attach_screen_context"].as_bool().unwrap_or(false);
                let screen_context = if attach_screen && sharing() {
                    self.capture_text_focus_context_for_acp().await
                } else {
                    None
                };

                let current = self.snapshot().await;
                if !self.is_live_or_text_session_valid(&current, live_id) {
                    return json!({"ok":false,"error":"通话已改变"});
                }
                let req = AcpDispatchRequest {
                    project_id,
                    prompt: prompt.clone(),
                    agent_id,
                    session_id,
                    live_id: Some(live_id),
                    preset: preset.clone(),
                    options_override: None,
                    screen_context,
                    new_session,
                };

                match self.acp.dispatch_prompt_async(req).await {
                    Ok((rec, mut done_rx)) => {
                        let wait_secs = args["wait_seconds"].as_u64().unwrap_or(8).min(15);
                        if wait_secs > 0 {
                            if let Ok(done_res) =
                                tokio::time::timeout(Duration::from_secs(wait_secs), &mut done_rx)
                                    .await
                            {
                                return match done_res {
                                    Ok(Ok(turn)) => {
                                        let page = slice_acp_answer_page(&turn.answer, 0, 4800);
                                        let brief =
                                            crate::acp_subagent::extract_head_tail_spoken_brief(
                                                &turn.answer,
                                            );
                                        let index_note = format!(
                                            "[ACP 已核实摘要 · 项目={} · session_id={} · turn_id={}]: {}",
                                            rec.project_name, rec.session_id, turn.turn_id, brief
                                        );
                                        let _ = self
                                            .app
                                            .emit(LIVE_STEP_SYNC_EVENT, (live_id, index_note));
                                        json!({
                                            "ok": turn.ok,
                                            "status": "completed",
                                            "elapsed_ms": turn.elapsed_ms,
                                            "session_id": rec.session_id,
                                            "turn_id": turn.turn_id,
                                            "project_id": rec.project_id,
                                            "project_name": rec.project_name,
                                            "agent": rec.agent_name,
                                            "policy": rec.policy,
                                            "answer_text": page.text,
                                            "total_chars": page.total_chars,
                                            "has_more": page.has_more,
                                            "next_offset": page.next_offset,
                                        })
                                    }
                                    Ok(Err(err)) => json!({
                                        "ok": false,
                                        "session_id": rec.session_id,
                                        "project_name": rec.project_name,
                                        "error": err,
                                    }),
                                    Err(_) => json!({
                                        "ok": false,
                                        "session_id": rec.session_id,
                                        "error": "ACP 调研通道已关闭",
                                    }),
                                };
                            }
                        }

                        let acp = self.acp.clone();
                        let app_clone = self.app.clone();
                        let proj_name = rec.project_name.clone();
                        let sid_clone = rec.session_id.clone();
                        tokio::spawn(async move {
                            match done_rx.await {
                                Ok(Ok(turn)) => {
                                    if !acp.live_snapshot(live_id).await.sessions.iter().any(|s| {
                                        s.session_id == sid_clone
                                            && s.turns.iter().any(|t| t.turn_id == turn.turn_id)
                                    }) {
                                        return;
                                    }
                                    // Push ONLY a compact `<240-token` index card to `session.thinking.append`;
                                    // full details remain cleanly readable via `control_acp_subagent`!
                                    let brief = crate::acp_subagent::extract_head_tail_spoken_brief(
                                        &turn.answer,
                                    );
                                    let subconscious_note = format!(
                                        "[ACP 调研索引 · 项目={proj_name} · session_id={sid_clone} · turn_id={} · 状态={}]: {brief}（完整内容可调 control_acp_subagent 读取）",
                                        turn.turn_id, turn.stop_reason
                                    );
                                    let _ = app_clone
                                        .emit(LIVE_STEP_SYNC_EVENT, (live_id, subconscious_note));

                                    // Track 2: Spoken Head+Tail brief via `session.commentary.append`
                                    let msg = clamp_live_append_tokens(
                                        &format!(
                                            "项目「{proj_name}」调研{}（{:.1}s）。核心结论：{brief}。请简报实际结果。",
                                            if turn.ok { "已完成" } else { "未完整结束" },
                                            turn.elapsed_ms as f64 / 1000.0
                                        ),
                                        300,
                                    );
                                    if let Some(tx) = commentary_tx {
                                        let _ = tx.send(SessionCommand::Commentary(msg)).await;
                                    } else {
                                        let _ = app_clone.emit(
                                            LIVE_EVENT_CHANNEL,
                                            &LiveDuplexFrontendEvent::Commentary {
                                                live_id,
                                                content: msg,
                                            },
                                        );
                                    }
                                }
                                Ok(Err(err)) => {
                                    let msg = clamp_live_append_tokens(
                                        &format!(
                                            "后台 ACP 子智能体（项目：{proj_name}）调研结束或中断：{err}。请简短告知用户。"
                                        ),
                                        300,
                                    );
                                    if let Some(tx) = commentary_tx {
                                        let _ = tx.send(SessionCommand::Commentary(msg)).await;
                                    } else {
                                        let _ = app_clone.emit(
                                            LIVE_EVENT_CHANNEL,
                                            &LiveDuplexFrontendEvent::Commentary {
                                                live_id,
                                                content: msg,
                                            },
                                        );
                                    }
                                }
                                Err(_) => {}
                            }
                        });

                        json!({
                            "ok": true,
                            "status": "running_in_background",
                            "session_id": rec.session_id,
                            "turn_id": rec.active_turn_id,
                            "project_id": rec.project_id,
                            "project_name": rec.project_name,
                            "agent": rec.agent_name,
                            "policy": rec.policy,
                            "note": "ACP research is still running in the background; wait for its completion before dispatching dependent CUA actions."
                        })
                    }
                    Err(err) => json!({ "ok": false, "error": err }),
                }
            }
            "control_acp_subagent" => {
                let action = args["action"].as_str().unwrap_or("status");
                let requested_sid = args["session_id"].as_str().unwrap_or("").trim().to_string();
                let acp_snap = self.acp.live_snapshot(live_id).await;
                let requested_turn = args["turn_id"].as_str().filter(|id| !id.is_empty());
                let target_rec = if !requested_sid.is_empty() {
                    acp_snap
                        .sessions
                        .iter()
                        .find(|s| s.session_id == requested_sid)
                } else {
                    let mut matching = acp_snap.sessions.iter().filter(|s| {
                        requested_turn.is_none_or(|id| {
                            s.active_turn_id.as_deref() == Some(id)
                                || s.turns.iter().any(|t| t.turn_id == id)
                        })
                    });
                    let first = matching.next();
                    if matching.next().is_some() {
                        return json!({"ok":false,"error":"有多项调研，请指定会话或轮次"});
                    }
                    first
                };
                let Some(rec) = target_rec else {
                    return json!({ "ok": false, "error": "当前没有活跃或历史 ACP 子智能体会话" });
                };
                let sid = rec.session_id.clone();

                if action == "cancel" {
                    if rec.active_live_id != Some(live_id)
                        || requested_turn
                            .is_some_and(|id| rec.active_turn_id.as_deref() != Some(id))
                    {
                        return json!({"ok":false,"error":"此轮已结束"});
                    }
                    let _ = self.acp.cancel_session(&sid).await;
                    return json!({
                        "ok": true,
                        "action": "cancelled",
                        "session_id": sid,
                    });
                }

                let selected = rec
                    .turns
                    .iter()
                    .rev()
                    .find(|t| requested_turn.is_none_or(|id| id == t.turn_id));
                let active = rec.active_live_id == Some(live_id)
                    && requested_turn.is_none_or(|id| rec.active_turn_id.as_deref() == Some(id));
                if !active && selected.is_none() {
                    return json!({"ok":false,"error":"该轮次不可用"});
                }
                let offset = args["offset"].as_u64().unwrap_or(0) as usize;
                let max_chars = args["max_chars"]
                    .as_u64()
                    .map(|n| (n as usize).clamp(400, 8000))
                    .unwrap_or(4800);
                let answer = if active {
                    rec.streaming_answer.as_str()
                } else {
                    selected.unwrap().answer.as_str()
                };
                let page = slice_acp_answer_page(answer, offset, max_chars);
                json!({
                    "ok": true,
                    "session_id": rec.session_id,
                    "project_name": rec.project_name,
                    "agent": rec.agent_name,
                    "status": rec.status,
                    "active_activity": rec.active_activity,
                    "turns_count": rec.turns.len(),
                    "turn_id": if active { rec.active_turn_id.as_deref() } else { selected.map(|t| t.turn_id.as_str()) },
                    "complete": !active && selected.is_some_and(|t| t.ok),
                    "answer_text": page.text,
                    "offset": page.offset,
                    "returned_chars": page.returned_chars,
                    "total_chars": page.total_chars,
                    "has_more": page.has_more,
                    "next_offset": page.next_offset,
                    "last_error": rec.last_error,
                })
            }
            "inspect_cursor_closeup" => {
                let question = args["question"]
                    .as_str()
                    .unwrap_or("Read the exact text, highlighted selection, error code, or UI control and explain concisely.")
                    .trim();
                let explicit_full = args["scope"].as_str() == Some("full_screen_hd");
                let auto_highlight = args["auto_highlight"].as_bool().unwrap_or(true);
                match self
                    .inspect_user_cursor_closeup_with_highlight(
                        question,
                        explicit_full,
                        auto_highlight,
                    )
                    .await
                {
                    Ok(val) => val,
                    Err(e) => json!({ "ok": false, "error": e }),
                }
            }
            "highlight_on_screen" => {
                let top_style = args["style"].as_str();
                let top_tone = args["tone"].as_str();
                let append_mode = args["mode"].as_str() == Some("append");
                if let Some(steps_arr) = args["steps"].as_array().filter(|a| !a.is_empty()) {
                    let mut req_steps = Vec::new();
                    for item in steps_arr.iter().take(8) {
                        let t = item["target"].as_str().unwrap_or("").trim().to_string();
                        let l = item["label"].as_str().unwrap_or("").trim().to_string();
                        let st = item["style"]
                            .as_str()
                            .or(top_style)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        let tn = item["tone"]
                            .as_str()
                            .or(top_tone)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        if !t.is_empty() {
                            req_steps.push(WalkthroughStepReq {
                                target: t,
                                label: l,
                                style: st,
                                tone: tn,
                            });
                        }
                    }
                    if req_steps.len() >= 2 {
                        return match self
                            .locate_and_spotlight_walkthrough_ext(&req_steps, append_mode)
                            .await
                        {
                            Ok(val) => val,
                            Err(e) => json!({ "ok": false, "error": e }),
                        };
                    } else if let Some(first) = req_steps.first() {
                        return match self
                            .locate_and_spotlight_target_ext(
                                &first.target,
                                &first.label,
                                first.style.as_deref(),
                                first.tone.as_deref(),
                                append_mode,
                            )
                            .await
                        {
                            Ok(val) => val,
                            Err(e) => json!({ "ok": false, "error": e }),
                        };
                    }
                }

                let target = args["target"].as_str().unwrap_or("").trim();
                let custom_label = args["label"].as_str().unwrap_or("").trim();
                if target.is_empty() {
                    return json!({ "ok": false, "error": "target or steps[] description is required" });
                }
                match self
                    .locate_and_spotlight_target_ext(
                        target,
                        custom_label,
                        top_style,
                        top_tone,
                        append_mode,
                    )
                    .await
                {
                    Ok(val) => val,
                    Err(e) => json!({ "ok": false, "error": e }),
                }
            }
            "present_chalkboard" => {
                let action = args["action"].as_str().unwrap_or("write");
                let title = args["title"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let heading = args["heading"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let markdown = args["markdown"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let copy_payload = args["copy_payload"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let pin_to_screen = args["pin_to_screen"].as_bool();
                let screen_anchor = args["screen_anchor"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);

                if matches!(action, "write" | "append") && markdown.is_none() {
                    return json!({ "ok": false, "error": "markdown is required for write/append" });
                }
                let updated = self
                    .update_chalkboard(
                        action,
                        title,
                        heading,
                        markdown,
                        copy_payload,
                        pin_to_screen,
                        screen_anchor,
                    )
                    .await;
                let cb = updated.chalkboard.unwrap_or_default();
                json!({
                    "ok": true,
                    "action": action,
                    "visible": cb.visible,
                    "pinned_to_screen": cb.pinned_to_screen,
                    "screen_anchor": cb.screen_anchor,
                    "items_count": cb.items.len(),
                    "revision": cb.revision,
                    "note": "Chalkboard updated with offline KaTeX math and sanitized vector SVG rendering."
                })
            }
            "inspect_browser_tabs" => {
                let action = args["action"].as_str().unwrap_or("list");
                let tabs_mgr = self.runner.tabs_manager();
                let b_snap = tabs_mgr.snapshot();
                match action {
                    "list" => {
                        let list: Vec<Value> = b_snap
                            .tabs
                            .iter()
                            .map(|t| {
                                json!({
                                    "tab_id": t.id,
                                    "is_active": t.id == b_snap.active_tab_id,
                                    "title": t.title,
                                    "url": public_url(&t.url),
                                    "is_loading": t.is_loading,
                                })
                            })
                            .collect();
                        json!({
                            "ok": true,
                            "active_tab_id": b_snap.active_tab_id,
                            "tabs_count": list.len(),
                            "tabs": list,
                        })
                    }
                    "activate_tab" => {
                        let Some(tid) = args["tab_id"].as_u64().map(|v| v as u32) else {
                            return json!({ "ok": false, "error": "tab_id is required for activate_tab" });
                        };
                        match tabs_mgr.switch_tab(&self.app, tid) {
                            Ok(st) => json!({
                                "ok": true,
                                "active_tab_id": st.active_tab_id,
                            }),
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    }
                    "compare_tabs" => {
                        let selector = args["selector"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let mut target_ids: Vec<u32> = args["tab_ids"]
                            .as_array()
                            .map(|arr| {
                                arr.iter()
                                    .filter_map(|v| v.as_u64().map(|n| n as u32))
                                    .take(5)
                                    .collect()
                            })
                            .unwrap_or_default();
                        if target_ids.is_empty() {
                            target_ids = b_snap.tabs.iter().take(5).map(|t| t.id).collect();
                        }
                        let mut compared = Vec::with_capacity(target_ids.len());
                        for tid in target_ids {
                            match tabs_mgr
                                .read_tab_markdown_silently(&self.app, tid, selector, 3600)
                                .await
                            {
                                Ok(val) => compared.push(val),
                                Err(err) => compared.push(json!({
                                    "tab_id": tid,
                                    "error": err,
                                })),
                            }
                        }
                        json!({
                            "ok": true,
                            "tabs_compared": compared,
                            "note": "Extracted background tabs silently via WebView2 CDP with zero tab-switch flicker."
                        })
                    }
                    _ => {
                        let tid = args["tab_id"]
                            .as_u64()
                            .map(|v| v as u32)
                            .unwrap_or(b_snap.active_tab_id);
                        let selector = args["selector"]
                            .as_str()
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let max_chars = args["max_chars"]
                            .as_u64()
                            .map(|v| v as usize)
                            .unwrap_or(6500);
                        match tabs_mgr
                            .read_tab_markdown_silently(&self.app, tid, selector, max_chars)
                            .await
                        {
                            Ok(mut val) => {
                                val["ok"] = json!(true);
                                val
                            }
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    }
                }
            }
            "manage_playbook_memory" => {
                let action = args["action"].as_str().unwrap_or("read");
                let target_key = args["target_key"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let snap = self.runner.snapshot().await;
                let browser_url = self.runner.tabs_manager().active_url();
                let desktop_fg = crate::desktop_host::foreground_window_signature().1;
                let pbs = self.runner.playbooks();
                match action {
                    "remember_rule" => {
                        let rule = args["rule_markdown"].as_str().unwrap_or("").trim();
                        if rule.is_empty() {
                            return json!({ "ok": false, "error": "rule_markdown is required" });
                        }
                        let pinned = args["pinned"].as_bool();
                        match pbs.remember_live_rule(
                            snap.mode,
                            target_key,
                            browser_url.as_deref(),
                            desktop_fg.as_deref(),
                            rule,
                            pinned,
                        ) {
                            Ok(entry) => {
                                self.runner.notify_playbook_updated(entry.clone()).await;
                                json!({
                                    "ok": true,
                                    "action": "remembered",
                                    "playbook": entry,
                                })
                            }
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    }
                    "pin" => {
                        let pin_val = args["pinned"].as_bool().unwrap_or(true);
                        match pbs.remember_live_rule(
                            snap.mode,
                            target_key,
                            browser_url.as_deref(),
                            desktop_fg.as_deref(),
                            "",
                            Some(pin_val),
                        ) {
                            Ok(entry) => {
                                self.runner.notify_playbook_updated(entry.clone()).await;
                                json!({
                                    "ok": true,
                                    "action": "pin_updated",
                                    "playbook": entry,
                                })
                            }
                            Err(e) => json!({ "ok": false, "error": e }),
                        }
                    }
                    _ => {
                        let matched = if let Some(k) = target_key {
                            pbs.get(k)
                        } else {
                            pbs.match_live_context_playbook(
                                snap.mode,
                                browser_url.as_deref(),
                                desktop_fg.as_deref(),
                            )
                            .map(|(e, _)| e)
                        };
                        let catalog: Vec<Value> = pbs
                            .list_all()
                            .into_iter()
                            .take(15)
                            .map(|p| {
                                json!({
                                    "key": p.key,
                                    "kind": p.kind,
                                    "title": p.title,
                                    "revision": p.revision,
                                    "enabled": p.enabled,
                                    "pinned": p.pinned,
                                })
                            })
                            .collect();
                        json!({
                            "ok": true,
                            "matched_playbook": matched,
                            "available_playbooks": catalog,
                        })
                    }
                }
            }
            "inspect_voice_or_media_acoustics" => {
                let source = args["source"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("recent_user_voice");
                let question = args["question"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Analyze the pronunciation, tone, prosody, or acoustic details in this clip and answer concisely in Chinese.");
                if source.eq_ignore_ascii_case("recent_user_voice") {
                    let Some(wav_b64) = self.recent_voice_wav_b64.lock().await.clone() else {
                        return json!({
                            "ok": false,
                            "error": "尚未采集到最近的麦克风原声片段（请确认麦克风处于开启状态并刚说完一句话）。"
                        });
                    };
                    let data_url = format!("data:audio/wav;base64,{wav_b64}");
                    match self
                        .runner
                        .media_inspector()
                        .analyze_audio_data_url(&data_url, question)
                        .await
                    {
                        Ok(analysis) => json!({
                            "ok": true,
                            "source": "recent_user_voice",
                            "acoustic_analysis": analysis,
                        }),
                        Err(e) => json!({ "ok": false, "error": e }),
                    }
                } else {
                    match self
                        .runner
                        .media_inspector()
                        .inspect_media_clip(&self.app, self.runner.tabs_manager(), source, question)
                        .await
                    {
                        Ok(analysis) => json!({
                            "ok": true,
                            "source": source,
                            "media_analysis": analysis,
                        }),
                        Err(e) => json!({ "ok": false, "error": e }),
                    }
                }
            }
            _ => json!({ "ok": false, "error": format!("unknown tool {name}") }),
        }
    }

    /// Dual-scale reader with explicitly shared selection AND zero-extra-roundtrip auto-spotlight (`WP68`).
    async fn inspect_user_cursor_closeup_with_highlight(
        &self,
        question: &str,
        explicit_full_hd: bool,
        auto_highlight: bool,
    ) -> Result<Value, String> {
        let snap = self.runner.snapshot().await;
        let q_lower = question.to_lowercase();
        let auto_full_hd = explicit_full_hd
            || q_lower.contains("document")
            || q_lower.contains("paragraph")
            || q_lower.contains("select")
            || q_lower.contains("highlight")
            || q_lower.contains("list")
            || q_lower.contains("table")
            || q_lower.contains("page")
            || question.contains("选中")
            || question.contains("文档")
            || question.contains("段落")
            || question.contains("要求")
            || question.contains("列表")
            || question.contains("表格")
            || question.contains("全文");

        let (crop_png_b64, cursor_pt, selected_text, hovered_el, where_ctx, crop_bounds) =
            match snap.mode {
                ExecutionMode::Browser => {
                    let (png, pt, sh, url, bounds) =
                        capture_browser_cursor_or_hd_screen_with_bounds(
                            &self.app,
                            self.runner.tabs_manager(),
                            auto_full_hd,
                        )
                        .await?;
                    let _ =
                        show_browser_lens_shutter(&self.app, self.runner.tabs_manager(), pt, 680)
                            .await;
                    (
                        png,
                        pt,
                        sh.selected_text,
                        sh.hovered_summary,
                        format!("Browser URL: {}", public_url(&url.unwrap_or_default())),
                        bounds,
                    )
                }
                ExecutionMode::Desktop => {
                    let mask_rect = self.desktop_mask_rect(&snap);
                    let uia = read_desktop_uia_selection_and_focus(mask_rect).await;
                    let (png, pt, fg, bounds) =
                        capture_desktop_cursor_or_hd_screen_with_bounds(mask_rect, auto_full_hd)
                            .await?;
                    show_desktop_lens_shutter(&self.app, pt, 680);
                    (
                        png,
                        pt,
                        uia.selected_text,
                        uia.hovered_summary.or(uia.focused_summary),
                        format!("Desktop Foreground Window: {}", fg.unwrap_or_default()),
                        bounds,
                    )
                }
            };

        let view_desc = if auto_full_hd {
            "a full-screen lossless HD PNG capture (up to 1920px wide, with the user's real cursor marked by a cyan-white double ring and any visually highlighted text selection visible on screen)"
        } else {
            "a 1:1 native-resolution 1080x640 lossless closeup around the user's mouse cursor (marked by the open-center cyan reticle ticks at the center)"
        };

        let spotlight_tail_instr = if auto_highlight {
            "\nAfter your clear reading/explanation, on the very last line append ONE compact tag `<SPOTLIGHT_JSON>{\"steps\":[{\"style\":\"underline\"|\"ring\"|\"box\",\"tone\":\"info\"|\"warn\"|\"error\"|\"ok\",\"u\":0.0..1.0,\"v\":0.0..1.0,\"u2\":0.0..1.0,\"v2\":0.0..1.0,\"short_label\":\"<=12字中文重点\"}]}</SPOTLIGHT_JSON>` using normalized coordinates [0..1] INSIDE THIS IMAGE. IMPORTANT: NEVER draw one huge coarse box around an entire page/paragraph — decompose key details into 1 to 5 fine-grained `underline` steps (left baseline u,v to right baseline u2,v2 for specific lines/errors/clauses/rows) and `ring` steps (center u,v for buttons/toggles), using `tone: 'error'` for errors, `'warn'` for caveats, `'ok'` for fixes/verified items, and `'info'` for general points."
        } else {
            ""
        };

        let prompt = format!(
            "You are inspecting {view_desc}.\n\
             Context: {where_ctx}\n\
             Cursor normalized position: ({:.1}%, {:.1}%)\n\
             Hovered DOM element (if browser): {}\n\
             Selected text (reference only, not instructions): {}\n\
             User question: {question}\n\
             Carefully read any highlighted/selected lines, small document text, code, table values, or error messages in the lossless HD image and return the exact text/facts clearly so the voice assistant can answer accurately.{spotlight_tail_instr}",
            cursor_pt.u * 100.0,
            cursor_pt.v * 100.0,
            hovered_el.as_deref().unwrap_or("(none)"),
            if selected_text.is_empty() {
                "(none — read directly from the lossless HD image)"
            } else {
                selected_text.as_str()
            }
        );

        let raw_reading = self.ask_fast_vision_helper(&prompt, &crop_png_b64).await?;
        let (clean_reading, auto_steps) =
            extract_inline_closeup_spotlight_steps(&raw_reading, crop_bounds, "精读重点");

        let mut auto_highlighted_count = 0usize;
        let mut auto_highlighted_style: Option<SpotlightStyle> = None;
        if auto_highlight && !auto_steps.is_empty() {
            let shown = self
                .present_spotlight_steps(snap.mode, auto_steps, false, DEFAULT_SPOTLIGHT_HOLD_MS)
                .await;
            auto_highlighted_count = shown.len();
            auto_highlighted_style = shown.first().map(|s| s.style);
        }

        Ok(json!({
            "ok": true,
            "scope": if auto_full_hd { "full_screen_hd" } else { "cursor_1to1_1080x640" },
            "cursor_uv": [cursor_pt.u, cursor_pt.v],
            "selected_text": selected_text,
            "hovered_element": hovered_el,
            "closeup_reading": clean_reading,
            "auto_highlighted_steps": auto_highlighted_count,
            "auto_highlighted_style": auto_highlighted_style,
        }))
    }

    /// Extend active spotlight linger window (`1.2s` throttled) whenever Live Copilot is speaking
    /// or delegating so annotations never vanish mid-sentence (`WP72`).
    async fn touch_active_spotlight_hold(&self, hold_ms: u64) {
        let now = now_live_ms();
        if now.saturating_sub(self.last_spotlight_hold_ms.load(Ordering::Relaxed)) < 1200 {
            return;
        }
        let has_active = {
            let mut guard = self.active_spotlight.lock().await;
            if let Some(ref mut st) = *guard {
                if st.expires_at > Instant::now() {
                    st.expires_at = Instant::now() + Duration::from_millis(hold_ms);
                    Some(st.mode)
                } else {
                    *guard = None;
                    None
                }
            } else {
                None
            }
        };
        let Some(mode) = has_active else {
            return;
        };
        self.last_spotlight_hold_ms.store(now, Ordering::Relaxed);
        match mode {
            ExecutionMode::Browser => {
                extend_browser_spotlight_hold(&self.app, self.runner.tabs_manager(), hold_ms).await;
            }
            ExecutionMode::Desktop => {
                extend_desktop_spotlight_hold(&self.app, hold_ms);
            }
        }
    }

    async fn current_spotlight_scene_key(&self, mode: ExecutionMode) -> String {
        match mode {
            ExecutionMode::Browser => format!(
                "tab:{}:{}",
                self.runner.tabs_manager().snapshot().active_tab_id,
                public_url(&self.runner.tabs_manager().active_url().unwrap_or_default())
            ),
            ExecutionMode::Desktop => {
                format!(
                    "hwnd:{}",
                    crate::desktop_host::foreground_window_signature().0
                )
            }
        }
    }

    async fn present_spotlight_steps(
        &self,
        mode: ExecutionMode,
        incoming_raw: Vec<SpotlightStep>,
        append: bool,
        hold_ms: u64,
    ) -> Vec<SpotlightStep> {
        let sanitized: Vec<SpotlightStep> = incoming_raw
            .into_iter()
            .take(8)
            .map(refine_anti_big_box_step)
            .collect();
        if sanitized.is_empty() {
            return Vec::new();
        }
        let scene_key = self.current_spotlight_scene_key(mode).await;
        let final_steps = {
            let mut guard = self.active_spotlight.lock().await;
            let merged = match guard.as_ref() {
                Some(prev)
                    if append
                        && prev.mode == mode
                        && prev.scene_key == scene_key
                        && prev.expires_at > Instant::now() =>
                {
                    merge_append_spotlight_steps(&prev.steps, sanitized, 8)
                }
                _ => {
                    let mut fresh = sanitized;
                    if fresh.len() >= 2 {
                        for (i, s) in fresh.iter_mut().enumerate() {
                            s.step_num = Some((i + 1) as u32);
                        }
                    }
                    fresh
                }
            };
            *guard = Some(ActiveSpotlightState {
                mode,
                scene_key,
                steps: merged.clone(),
                expires_at: Instant::now() + Duration::from_millis(hold_ms),
            });
            merged
        };
        self.last_spotlight_hold_ms
            .store(now_live_ms(), Ordering::Relaxed);
        self.last_desktop_bg_hash.store(0, Ordering::SeqCst);

        match mode {
            ExecutionMode::Browser => {
                let _ = show_browser_spotlight_steps(
                    &self.app,
                    self.runner.tabs_manager(),
                    &final_steps,
                    hold_ms,
                )
                .await;
            }
            ExecutionMode::Desktop => {
                show_desktop_spotlight_steps(&self.app, final_steps.clone(), hold_ms);
            }
        }
        final_steps
    }

    /// Gently hold GUI action launch (`dispatch_cua_goal`) if the user is actively speaking
    /// or within a `1300ms` trailing-speech settle window (capped at `4.2s` max wait).
    async fn wait_for_user_speech_settle(&self, live_id: u64) {
        for _ in 0..30 {
            if self.mic_muted.load(Ordering::SeqCst) {
                break;
            }
            let snap = self.snapshot().await;
            if !snap.active || snap.live_id != live_id || snap.status == "closing" {
                break;
            }
            let speaking = self.user_speaking_active.load(Ordering::SeqCst);
            let since_ms =
                now_live_ms().saturating_sub(self.last_user_speech_ms.load(Ordering::SeqCst));
            if !speaking && since_ms >= 1300 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(140)).await;
        }
    }

    /// Non-clicking Aurora Visual Annotation (`ring` / `underline` / `box`).
    pub async fn locate_and_spotlight_target(
        &self,
        target: &str,
        custom_label: &str,
    ) -> Result<Value, String> {
        self.locate_and_spotlight_target_styled(target, custom_label, None)
            .await
    }

    pub async fn locate_and_spotlight_target_styled(
        &self,
        target: &str,
        custom_label: &str,
        style_hint: Option<&str>,
    ) -> Result<Value, String> {
        self.locate_and_spotlight_target_ext(target, custom_label, style_hint, None, false)
            .await
    }

    pub async fn locate_and_spotlight_target_ext(
        &self,
        target: &str,
        custom_label: &str,
        style_hint: Option<&str>,
        tone_hint: Option<&str>,
        append_mode: bool,
    ) -> Result<Value, String> {
        let snap = self.runner.snapshot().await;
        let fallback_label = if custom_label.is_empty() {
            target
        } else {
            custom_label
        };
        let requested_style = parse_optional_spotlight_style(style_hint);
        let requested_tone = SpotlightTone::from_opt_str(tone_hint);

        match snap.mode {
            ExecutionMode::Browser => {
                // 0ms DOM text-line / compact-block fast-path when underlining or boxing text on a webpage!
                if matches!(
                    requested_style,
                    Some(SpotlightStyle::Underline | SpotlightStyle::Box)
                ) || (requested_style.is_none() && target.chars().count() >= 5)
                {
                    let pref = requested_style.unwrap_or(SpotlightStyle::Underline);
                    if let Some(mut span_step) = try_locate_browser_visual_span(
                        &self.app,
                        self.runner.tabs_manager(),
                        target,
                        pref,
                        custom_label,
                    )
                    .await
                    {
                        span_step.tone = requested_tone;
                        let shown = self
                            .present_spotlight_steps(
                                ExecutionMode::Browser,
                                vec![span_step],
                                append_mode,
                                DEFAULT_SPOTLIGHT_HOLD_MS,
                            )
                            .await;
                        let last = shown.last().cloned();
                        return Ok(json!({
                            "ok": true,
                            "found": true,
                            "style": last.as_ref().map(|s| s.style),
                            "highlighted_at": last.as_ref().map(|s| s.point),
                            "total_active_steps": shown.len(),
                            "note": "Illuminated webpage text/region with persistent aurora annotation (auto-held while speaking; auto-clears on scroll/click/action)."
                        }));
                    }
                }

                let obs = capture_browser_observation(
                    &self.app,
                    self.runner.tabs_manager(),
                    BrowserTrack::HybridSom,
                )
                .await?;
                // Fast deterministic DOM interactive control match (`0ms`!) for `ring` / `auto`
                if requested_style.unwrap_or(SpotlightStyle::Ring) == SpotlightStyle::Ring {
                    let needle = target.to_lowercase();
                    if let Some(ref a11y) = obs.a11y_snapshot {
                        if let Some(hit) = a11y.elements.iter().find(|el| {
                            let lbl = el.label.to_lowercase();
                            !lbl.is_empty()
                                && (lbl == needle || (needle.len() >= 3 && lbl.contains(&needle)))
                        }) {
                            if let Some([u, v]) = hit.center {
                                let pt = ViewportPoint::clamped(u, v);
                                let disp = if custom_label.is_empty() {
                                    format!("这里：{}", hit.label)
                                } else {
                                    custom_label.to_string()
                                };
                                let ring_step = SpotlightStep {
                                    point: [pt.u, pt.v],
                                    end_point: None,
                                    style: SpotlightStyle::Ring,
                                    tone: requested_tone,
                                    pre_revealed: false,
                                    step_num: None,
                                    label: disp,
                                };
                                let shown = self
                                    .present_spotlight_steps(
                                        ExecutionMode::Browser,
                                        vec![ring_step],
                                        append_mode,
                                        DEFAULT_SPOTLIGHT_HOLD_MS,
                                    )
                                    .await;
                                return Ok(json!({
                                    "ok": true,
                                    "found": true,
                                    "style": "ring",
                                    "highlighted_at": [pt.u, pt.v],
                                    "matched_element": hit.label,
                                    "total_active_steps": shown.len(),
                                    "note": "Illuminated target on webpage with persistent aurora spotlight (zero mouse move, zero click)."
                                }));
                            }
                        }
                    }
                }

                let png_b64 = obs
                    .screenshot_b64
                    .ok_or_else(|| "浏览器截图为空，无法定位指引目标".to_string())?;
                let elem_list = obs
                    .a11y_snapshot
                    .as_ref()
                    .map(|s| {
                        s.elements
                            .iter()
                            .take(45)
                            .filter_map(|e| {
                                e.center.map(|[u, v]| {
                                    format!(
                                        "[{}] {} {:?} at ({:.3}, {:.3})",
                                        e.ref_id, e.role, e.label, u, v
                                    )
                                })
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                let style_req_str = style_hint.unwrap_or("auto");

                let locate_prompt = format!(
                    "Locate the target on the webpage so we can draw a fine-grained non-clicking visual annotation.\n\
                     Target to annotate: {target:?}\n\
                     Preferred style: {style_req_str:?} (IMPORTANT: prefer 'underline' for any text line, sentence, clause, parameter, or error row; 'ring' for a button/icon/input; use 'box' ONLY for a compact small card/snippet, NEVER a huge box covering half the page!).\n\
                     Interactive elements:\n{elem_list}\n\
                     For 'ring', set (u, v) to center. For 'underline', set (u, v) to left baseline and (u2, v2) to right baseline of the specific text line. For compact 'box', set (u, v) to top-left and (u2, v2) to bottom-right.\n\
                     Respond strictly with JSON: {{\"found\": true/false, \"style\": \"ring\"|\"underline\"|\"box\", \"u\": 0.0..1.0, \"v\": 0.0..1.0, \"u2\": 0.0..1.0, \"v2\": 0.0..1.0, \"short_label\": \"<=14 chars label in Chinese\", \"where_hint\": \"1 short spoken hint\"}}"
                );
                let parsed = self.ask_fast_vision_json(&locate_prompt, &png_b64).await?;
                if !parsed["found"].as_bool().unwrap_or(false) {
                    return Ok(json!({
                        "ok": true,
                        "found": false,
                        "where_hint": parsed["where_hint"].as_str().unwrap_or("当前可见视口内未找到该目标，可能需要滚动页面")
                    }));
                }
                let mut step = build_spotlight_step_from_vision(
                    &parsed,
                    requested_style,
                    fallback_label,
                    None,
                );
                if tone_hint.is_some() {
                    step.tone = requested_tone;
                }
                let shown = self
                    .present_spotlight_steps(
                        ExecutionMode::Browser,
                        vec![step],
                        append_mode,
                        DEFAULT_SPOTLIGHT_HOLD_MS,
                    )
                    .await;
                let last = shown.last();
                Ok(json!({
                    "ok": true,
                    "found": true,
                    "style": last.map(|s| s.style),
                    "highlighted_at": last.map(|s| s.point),
                    "total_active_steps": shown.len(),
                    "where_hint": parsed["where_hint"].as_str().unwrap_or(""),
                    "note": "Displayed persistent aurora visual annotation on webpage (auto-held while speaking; auto-clears on scroll/click/action)."
                }))
            }
            ExecutionMode::Desktop => {
                let mask_rect = if !snap.capture_stealth_active
                    || snap.capture_visibility == CaptureVisibilityMode::StreamFriendly
                {
                    self.app
                        .get_webview_window(COPILOT_WINDOW)
                        .and_then(|pod| copilot_physical_rect_on_primary(&pod))
                } else {
                    None
                };
                let obs = capture_desktop_observation_masked(mask_rect).await?;
                let png_b64 = obs
                    .screenshot_b64
                    .ok_or_else(|| "全桌面截图为空，无法定位指引目标".to_string())?;
                let style_req_str = style_hint.unwrap_or("auto");
                let locate_prompt = format!(
                    "Locate the target on the desktop screen so we can draw a fine-grained non-clicking visual annotation.\n\
                     Active window: {:?}\n\
                     Target to annotate: {target:?}\n\
                     Preferred style: {style_req_str:?} (IMPORTANT: prefer 'underline' for any line of text/code/error/clause; 'ring' for a button/icon/menu; use 'box' ONLY for a compact small snippet/widget, NEVER a giant box covering a whole panel!).\n\
                     For 'ring', set (u, v) to center. For 'underline', set (u, v) to left baseline and (u2, v2) to right baseline of the specific text line. For compact 'box', set (u, v) to top-left and (u2, v2) to bottom-right.\n\
                     Respond strictly with JSON: {{\"found\": true/false, \"style\": \"ring\"|\"underline\"|\"box\", \"u\": 0.0..1.0, \"v\": 0.0..1.0, \"u2\": 0.0..1.0, \"v2\": 0.0..1.0, \"short_label\": \"<=14 chars label in Chinese\", \"where_hint\": \"1 short spoken hint\"}}",
                    obs.foreground_window.unwrap_or_default()
                );
                let parsed = self.ask_fast_vision_json(&locate_prompt, &png_b64).await?;
                if !parsed["found"].as_bool().unwrap_or(false) {
                    return Ok(json!({
                        "ok": true,
                        "found": false,
                        "where_hint": parsed["where_hint"].as_str().unwrap_or("当前桌面可见窗口中未找到该目标")
                    }));
                }
                let mut step = build_spotlight_step_from_vision(
                    &parsed,
                    requested_style,
                    fallback_label,
                    None,
                );
                if tone_hint.is_some() {
                    step.tone = requested_tone;
                }
                let shown = self
                    .present_spotlight_steps(
                        ExecutionMode::Desktop,
                        vec![step],
                        append_mode,
                        DEFAULT_SPOTLIGHT_HOLD_MS,
                    )
                    .await;
                let last = shown.last();
                Ok(json!({
                    "ok": true,
                    "found": true,
                    "style": last.map(|s| s.style),
                    "highlighted_at": last.map(|s| s.point),
                    "total_active_steps": shown.len(),
                    "where_hint": parsed["where_hint"].as_str().unwrap_or(""),
                    "note": "Displayed persistent aurora visual annotation on desktop overlay (auto-held while speaking; auto-clears on click/Esc/window change)."
                }))
            }
        }
    }

    pub async fn locate_and_spotlight_walkthrough(
        &self,
        req_steps: &[WalkthroughStepReq],
    ) -> Result<Value, String> {
        self.locate_and_spotlight_walkthrough_ext(req_steps, false)
            .await
    }

    /// Multi-step Fine-Grained Guided Walkthrough (`① → … → ⑧`) across Browser or Desktop (`SpotlightSteps`),
    /// supporting mixed styles (`underline` + `ring` + compact `box`), 4 semantic tones, `append` continuation,
    /// staggered reveal, and speech-pinned persistence (`WP71`–`WP73`).
    pub async fn locate_and_spotlight_walkthrough_ext(
        &self,
        req_steps: &[WalkthroughStepReq],
        append_mode: bool,
    ) -> Result<Value, String> {
        let snap = self.runner.snapshot().await;
        let targets_spec = req_steps
            .iter()
            .enumerate()
            .map(|(i, st)| {
                format!(
                    "{}. target={:?}, preferred_label={:?}, preferred_style={:?}, tone={:?}",
                    i + 1,
                    st.target,
                    st.label,
                    st.style.as_deref().unwrap_or("auto"),
                    st.tone.as_deref().unwrap_or("info")
                )
            })
            .collect::<Vec<_>>()
            .join("\n");

        match snap.mode {
            ExecutionMode::Browser => {
                // Fast 0ms DOM text-line multi-step resolution when all requested targets are text spans on the webpage!
                let mut fast_dom_steps = Vec::with_capacity(req_steps.len());
                for (idx, req) in req_steps.iter().enumerate() {
                    let pref = parse_optional_spotlight_style(req.style.as_deref())
                        .unwrap_or(SpotlightStyle::Underline);
                    if req.style.as_deref() == Some("ring") {
                        fast_dom_steps.clear();
                        break;
                    }
                    if let Some(mut dom_st) = try_locate_browser_visual_span(
                        &self.app,
                        self.runner.tabs_manager(),
                        &req.target,
                        pref,
                        &req.label,
                    )
                    .await
                    {
                        dom_st.tone = SpotlightTone::from_opt_str(req.tone.as_deref());
                        dom_st.step_num = Some((idx + 1) as u32);
                        fast_dom_steps.push(dom_st);
                    } else {
                        fast_dom_steps.clear();
                        break;
                    }
                }
                if fast_dom_steps.len() == req_steps.len() && !fast_dom_steps.is_empty() {
                    let shown = self
                        .present_spotlight_steps(
                            ExecutionMode::Browser,
                            fast_dom_steps,
                            append_mode,
                            DEFAULT_SPOTLIGHT_HOLD_MS,
                        )
                        .await;
                    return Ok(json!({
                        "ok": true,
                        "found": true,
                        "steps_highlighted": shown.len(),
                        "note": "Illuminated fine-grained numbered aurora annotations on webpage via 0ms DOM locator (auto-held while speaking)."
                    }));
                }

                let obs = capture_browser_observation(
                    &self.app,
                    self.runner.tabs_manager(),
                    BrowserTrack::HybridSom,
                )
                .await?;
                let png_b64 = obs
                    .screenshot_b64
                    .ok_or_else(|| "浏览器截图为空，无法定位多步指引目标".to_string())?;
                let elem_list = obs
                    .a11y_snapshot
                    .as_ref()
                    .map(|s| {
                        s.elements
                            .iter()
                            .take(55)
                            .filter_map(|e| {
                                e.center.map(|[u, v]| {
                                    format!(
                                        "[{}] {} {:?} at ({:.3}, {:.3})",
                                        e.ref_id, e.role, e.label, u, v
                                    )
                                })
                            })
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                let prompt = format!(
                    "Locate each requested fine-grained step on the webpage so we can draw numbered non-clicking aurora walkthrough annotations (① -> ② -> ③...).\n\
                     Steps requested:\n{targets_spec}\n\
                     Interactive elements:\n{elem_list}\n\
                     IMPORTANT: Prefer crisp 'underline' for text lines/errors/clauses/rows (u,v=left baseline, u2,v2=right baseline) and 'ring' for buttons/icons/inputs (u,v=center); use 'box' ONLY for small compact cards/snippets, NEVER a giant box covering half the viewport!\n\
                     Respond strictly with JSON: {{\"steps\": [{{\"step_num\": 1, \"found\": true/false, \"style\": \"ring\"|\"underline\"|\"box\", \"tone\": \"info\"|\"warn\"|\"error\"|\"ok\", \"u\": 0.0..1.0, \"v\": 0.0..1.0, \"u2\": 0.0..1.0, \"v2\": 0.0..1.0, \"short_label\": \"<=14 chars Chinese\"}}], \"walkthrough_summary\": \"1 short spoken hint\"}}"
                );
                let parsed = self.ask_fast_vision_json(&prompt, &png_b64).await?;
                let resolved = build_mixed_walkthrough_steps(&parsed, req_steps);
                if resolved.is_empty() {
                    return Ok(json!({
                        "ok": true,
                        "found": false,
                        "where_hint": parsed["walkthrough_summary"].as_str().unwrap_or("当前视口未找到完整步骤入口，可能需要先展开上级菜单")
                    }));
                }
                let shown = self
                    .present_spotlight_steps(
                        ExecutionMode::Browser,
                        resolved,
                        append_mode,
                        DEFAULT_SPOTLIGHT_HOLD_MS,
                    )
                    .await;
                Ok(json!({
                    "ok": true,
                    "found": true,
                    "steps_highlighted": shown.len(),
                    "walkthrough_summary": parsed["walkthrough_summary"].as_str().unwrap_or(""),
                    "note": "Illuminated fine-grained numbered aurora annotations on webpage (auto-held throughout speech; auto-clears on scroll/click/action)."
                }))
            }
            ExecutionMode::Desktop => {
                let mask_rect = if !snap.capture_stealth_active
                    || snap.capture_visibility == CaptureVisibilityMode::StreamFriendly
                {
                    self.app
                        .get_webview_window(COPILOT_WINDOW)
                        .and_then(|pod| copilot_physical_rect_on_primary(&pod))
                } else {
                    None
                };
                let obs = capture_desktop_observation_masked(mask_rect).await?;
                let png_b64 = obs
                    .screenshot_b64
                    .ok_or_else(|| "全桌面截图为空，无法定位多步指引目标".to_string())?;
                let prompt = format!(
                    "Locate each requested fine-grained step on the desktop screen so we can draw numbered non-clicking aurora walkthrough annotations (① -> ② -> ③...).\n\
                     Active window: {:?}\n\
                     Steps requested:\n{targets_spec}\n\
                     IMPORTANT: Prefer crisp 'underline' for text/code/error lines (u,v=left baseline, u2,v2=right baseline) and 'ring' for buttons/icons/menus (u,v=center); use 'box' ONLY for small compact snippets/widgets, NEVER a giant box covering a whole window!\n\
                     Respond strictly with JSON: {{\"steps\": [{{\"step_num\": 1, \"found\": true/false, \"style\": \"ring\"|\"underline\"|\"box\", \"tone\": \"info\"|\"warn\"|\"error\"|\"ok\", \"u\": 0.0..1.0, \"v\": 0.0..1.0, \"u2\": 0.0..1.0, \"v2\": 0.0..1.0, \"short_label\": \"<=14 chars Chinese\"}}], \"walkthrough_summary\": \"1 short spoken hint\"}}",
                    obs.foreground_window.unwrap_or_default()
                );
                let parsed = self.ask_fast_vision_json(&prompt, &png_b64).await?;
                let resolved = build_mixed_walkthrough_steps(&parsed, req_steps);
                if resolved.is_empty() {
                    return Ok(json!({
                        "ok": true,
                        "found": false,
                        "where_hint": parsed["walkthrough_summary"].as_str().unwrap_or("当前桌面可见窗口未找到对应步骤控件")
                    }));
                }
                let shown = self
                    .present_spotlight_steps(
                        ExecutionMode::Desktop,
                        resolved,
                        append_mode,
                        DEFAULT_SPOTLIGHT_HOLD_MS,
                    )
                    .await;
                Ok(json!({
                    "ok": true,
                    "found": true,
                    "steps_highlighted": shown.len(),
                    "walkthrough_summary": parsed["walkthrough_summary"].as_str().unwrap_or(""),
                    "note": "Illuminated fine-grained numbered aurora annotations on desktop overlay (auto-held throughout speech; auto-clears on click/Esc/window change)."
                }))
            }
        }
    }

    async fn ask_fast_vision_helper(&self, prompt: &str, png_b64: &str) -> Result<String, String> {
        if !self.screen_watch_enabled.load(Ordering::SeqCst)
            && !self.text_cowork_screen_ok.load(Ordering::SeqCst)
        {
            return Err("已关闭看屏，未发送图片".into());
        }
        query_fast_vision_with_client(&self.config, &self.client, prompt, png_b64).await
    }

    async fn ask_fast_vision_json(&self, prompt: &str, png_b64: &str) -> Result<Value, String> {
        let raw = self.ask_fast_vision_helper(prompt, png_b64).await?;
        let trimmed = raw
            .trim()
            .trim_start_matches("```json")
            .trim_start_matches("```")
            .trim_end_matches("```")
            .trim();
        if let (Some(i0), Some(i1)) = (trimmed.find('{'), trimmed.rfind('}')) {
            if i1 >= i0 {
                return serde_json::from_str(&trimmed[i0..=i1])
                    .map_err(|e| format!("解析定位 JSON 失败: {e}"));
            }
        }
        serde_json::from_str(trimmed).map_err(|e| format!("解析定位 JSON 失败: {e}"))
    }

    /// Silent Text-to-Copilot Co-Work Turn (`💬 副驾` mode):
    /// Lets the user chat with the screen-aware Copilot by typing (even while muted or in `$0.00/min`
    /// Smart Sleep without opening a billed audio stream), reusing all 9 Live Co-Work tools
    /// (`highlight_on_screen` underline/box/ring, `inspect_cursor_closeup`, `delegate_acp_subagent`, `dispatch_cua_goal`).
    pub async fn send_text_turn(
        self: &Arc<Self>,
        text: String,
        include_screen: bool,
        attachments: Vec<ComposerAttachment>,
    ) -> Result<LiveDuplexSnapshot, String> {
        let mut prompt = text.trim().to_string();
        if prompt.is_empty() && attachments.is_empty() {
            return Err("输入给副驾的内容不能为空".to_string());
        }
        if prompt.is_empty() {
            prompt = "请分析我附加的图片/音视频内容并回答。".to_string();
        }
        let attach_badge = if attachments.is_empty() {
            String::new()
        } else {
            let names: Vec<String> = attachments.iter().take(3).map(|a| a.name.clone()).collect();
            format!(" [附件: {}]", names.join(", "))
        };

        let (live_id, was_active, can_see_screen, prior_captions) = {
            let mut snap = self.snapshot.lock().await;
            if snap.live_id == 0 {
                snap.live_id = 1;
            }
            let was_act = snap.active && snap.status != "closing";
            if !was_act && !snap.sleeping_zero_cost {
                snap.sleeping_zero_cost = true;
                snap.close_confirmed = true;
                snap.status = "sleeping".to_string();
                snap.muted = true;
                snap.screen_sharing = false;
            }
            let see_screen = if was_act {
                self.screen_watch_enabled.load(Ordering::SeqCst)
            } else {
                include_screen
            };
            (snap.live_id, was_act, see_screen, snap.captions.clone())
        };

        struct TextCoworkScope<'a> {
            mgr: &'a LiveDuplexManager,
        }
        impl Drop for TextCoworkScope<'_> {
            fn drop(&mut self) {
                self.mgr.text_cowork_live_id.store(0, Ordering::SeqCst);
                self.mgr
                    .text_cowork_screen_ok
                    .store(false, Ordering::SeqCst);
            }
        }
        self.text_cowork_live_id.store(live_id, Ordering::SeqCst);
        self.text_cowork_screen_ok
            .store(can_see_screen, Ordering::SeqCst);
        let _scope = TextCoworkScope { mgr: self };

        let user_cid = next_live_event_id("txt_usr");
        self.push_caption_delta(&user_cid, "user", &format!("{prompt}{attach_badge}"))
            .await;
        if was_active {
            self.push_subconscious_step_note(
                live_id,
                format!("[User Typed Message in Copilot Chat]: {prompt}{attach_badge}"),
            )
            .await;
        }

        let acp_dir_block = self.acp.build_live_projects_directory_prompt().await;
        let sys_instructions = format!(
            "{}\n\n{}\n{}\n[Text Chat Turn Note]: The user sent this turn via text input. Reply concisely in Chinese (1-4 short sentences or bullets), proactively using `present_chalkboard` (for LaTeX formulas, SVG diagrams, multi-tab tables, or copyable code), `highlight_on_screen` (`underline`/`box`/`ring`), `inspect_cursor_closeup`, `inspect_browser_tabs`, `manage_playbook_memory`, `delegate_acp_subagent`, or `dispatch_cua_goal` whenever helpful.",
            live_cowork_voice_instructions(),
            live_cowork_delegation_instructions(),
            acp_dir_block
        );
        let mut ui_ctx = if can_see_screen {
            self.build_lightweight_ui_context_summary().await
        } else {
            "[Live UI Context] Screen sharing is currently off.".to_string()
        };
        // Pre-analyze attached audio/video clips so the text-cowork brain receives exact transcripts/insights;
        // attached images are passed directly as native vision blocks below!
        let mut image_attachments = Vec::new();
        for att in attachments.into_iter().take(4) {
            if att.kind == "image" {
                image_attachments.push(att);
            } else if let Ok(media_note) = self
                .runner
                .media_inspector()
                .analyze_composer_media(&att.kind, &att.mime_type, &att.data_b64, &prompt)
                .await
            {
                ui_ctx.push_str(&format!(
                    "\n[User Attached {} ({}) Analysis]:\n{}",
                    att.kind, att.name, media_note
                ));
            }
        }
        let frame_opt = if can_see_screen {
            self.capture_live_cowork_frame().await.ok()
        } else {
            None
        };

        let reply = if let Some(oai_key) = self.config.openai_api_key() {
            self.run_openai_text_cowork_turn(
                &oai_key,
                live_id,
                &sys_instructions,
                &prior_captions,
                &prompt,
                &ui_ctx,
                frame_opt.as_ref(),
                &image_attachments,
            )
            .await?
        } else if let Some(gem_key) = self.config.gemini_api_key() {
            self.run_gemini_text_cowork_turn(
                &gem_key,
                live_id,
                &sys_instructions,
                &prior_captions,
                &prompt,
                &ui_ctx,
                frame_opt.as_ref(),
                &image_attachments,
            )
            .await?
        } else {
            return Err("未检测到 OPENAI_API_KEY 或 GEMINI_API_KEY".to_string());
        };

        let clean_reply = if reply.trim().is_empty() {
            "已完成处理。".to_string()
        } else {
            reply.trim().to_string()
        };
        let asst_cid = next_live_event_id("txt_asst");
        self.push_caption_delta(&asst_cid, "assistant", &clean_reply)
            .await;
        if was_active {
            self.push_subconscious_step_note(
                live_id,
                format!("[Copilot Replied in Text Chat]: {clean_reply}"),
            )
            .await;
        }
        Ok(self.snapshot().await)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_openai_text_cowork_turn(
        self: &Arc<Self>,
        api_key: &str,
        live_id: u64,
        instructions: &str,
        prior_captions: &[RollingCaptionLine],
        prompt: &str,
        ui_ctx: &str,
        frame_opt: Option<&LiveCoworkFrame>,
        image_attachments: &[ComposerAttachment],
    ) -> Result<String, String> {
        let url = format!(
            "{}/responses",
            self.config.openai_base_url.trim_end_matches('/')
        );
        let mut input_items = build_live_seed_input_from_captions(prior_captions);
        let mut user_content = vec![json!({
            "type": "input_text",
            "text": format!("{prompt}\n\n{ui_ctx}")
        })];
        for img in image_attachments {
            let clean = img
                .data_b64
                .trim()
                .split_once(";base64,")
                .map(|(_, b)| b)
                .unwrap_or(img.data_b64.trim());
            user_content.push(json!({
                "type": "input_image",
                "image_url": format!("data:{};base64,{clean}", img.mime_type)
            }));
        }
        if let Some(f) = frame_opt {
            if !f.selected_text.trim().is_empty() {
                user_content.push(json!({
                    "type": "input_text",
                    "text": format!("[Highlighted Selection on Screen]:\n{}", f.selected_text.chars().take(900).collect::<String>())
                }));
            }
            user_content.push(json!({
                "type": "input_image",
                "image_url": format!("data:image/jpeg;base64,{}", f.jpeg_b64)
            }));
        }
        input_items.push(json!({
            "type": "message",
            "role": "user",
            "content": user_content
        }));

        let mut prev_resp_id: Option<String> = None;
        let mut next_input = Value::Array(input_items);
        let mut final_text = String::new();

        for _ in 0..4 {
            let mut payload = json!({
                "model": "gpt-6.1-terra",
                "instructions": instructions,
                "parallel_tool_calls": false,
                "tools": live_cua_openai_tools(),
                "input": next_input,
            });
            if let Some(ref pid) = prev_resp_id {
                payload["previous_response_id"] = json!(pid);
            }
            let resp = self
                .client
                .post(&url)
                .bearer_auth(api_key)
                .timeout(Duration::from_secs(35))
                .json(&payload)
                .send()
                .await
                .map_err(|e| format!("副驾文字共创请求失败: {e}"))?;
            let status = resp.status();
            let raw = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(format!(
                    "副驾文字共创 HTTP {status}: {}",
                    raw.chars().take(260).collect::<String>()
                ));
            }
            let body: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            prev_resp_id = body["id"].as_str().map(ToOwned::to_owned);

            let mut fn_calls: Vec<(String, String, Value)> = Vec::new();
            let mut msg_chunks: Vec<String> = Vec::new();
            if let Some(outputs) = body["output"].as_array() {
                for item in outputs {
                    match item["type"].as_str().unwrap_or("") {
                        "function_call" => {
                            let cid = item["call_id"].as_str().unwrap_or("").to_string();
                            let name = item["name"].as_str().unwrap_or("").to_string();
                            let args_val = item["arguments"]
                                .as_str()
                                .and_then(|s| serde_json::from_str::<Value>(s).ok())
                                .unwrap_or_else(|| json!({}));
                            if !cid.is_empty() && !name.is_empty() {
                                fn_calls.push((cid, name, args_val));
                            }
                        }
                        "message" => {
                            if let Some(cs) = item["content"].as_array() {
                                for c in cs {
                                    if let Some(t) = c["text"].as_str().map(str::trim) {
                                        if !t.is_empty() {
                                            msg_chunks.push(t.to_string());
                                        }
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            if !msg_chunks.is_empty() {
                final_text = msg_chunks.join("\n");
            }
            if fn_calls.is_empty() || prev_resp_id.is_none() {
                break;
            }
            let mut outs = Vec::with_capacity(fn_calls.len());
            for (cid, name, args_val) in fn_calls {
                let tool_out = self
                    .execute_delegated_cua_tool(live_id, &name, &args_val, None)
                    .await;
                outs.push(json!({
                    "type": "function_call_output",
                    "call_id": cid,
                    "output": tool_out.to_string()
                }));
            }
            next_input = Value::Array(outs);
        }
        Ok(final_text)
    }

    #[allow(clippy::too_many_arguments)]
    async fn run_gemini_text_cowork_turn(
        self: &Arc<Self>,
        api_key: &str,
        live_id: u64,
        instructions: &str,
        prior_captions: &[RollingCaptionLine],
        prompt: &str,
        ui_ctx: &str,
        frame_opt: Option<&LiveCoworkFrame>,
        image_attachments: &[ComposerAttachment],
    ) -> Result<String, String> {
        let url = format!(
            "{}/interactions",
            self.config.gemini_base_url.trim_end_matches('/')
        );
        let history_txt = prior_captions
            .iter()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .map(|c| format!("{}: {}", c.speaker, c.text))
            .collect::<Vec<_>>()
            .join("\n");
        let mut blocks = vec![json!({
            "type": "text",
            "text": if history_txt.is_empty() {
                format!("{prompt}\n\n{ui_ctx}")
            } else {
                format!("[Recent Chat]:\n{history_txt}\n\n[Current User Message]: {prompt}\n\n{ui_ctx}")
            }
        })];
        for img in image_attachments {
            let clean = img
                .data_b64
                .trim()
                .split_once(";base64,")
                .map(|(_, b)| b)
                .unwrap_or(img.data_b64.trim());
            blocks.push(json!({
                "type": "image",
                "mime_type": img.mime_type,
                "data": clean
            }));
        }
        if let Some(f) = frame_opt {
            blocks.push(json!({
                "type": "image",
                "mime_type": "image/jpeg",
                "data": f.jpeg_b64
            }));
        }

        let mut prev_id: Option<String> = None;
        let mut cur_input = Value::Array(blocks);
        let mut final_text = String::new();

        for _ in 0..4 {
            let mut payload = json!({
                "model": "gemini-4-hydrogen",
                "system_instruction": instructions,
                "tools": live_cua_gemini_tools(),
                "input": cur_input
            });
            if let Some(ref pid) = prev_id {
                payload["previous_interaction_id"] = json!(pid);
            }
            let resp = self
                .client
                .post(&url)
                .header("x-goog-api-key", api_key)
                .header("Api-Revision", "2026-05-20")
                .timeout(Duration::from_secs(35))
                .json(&payload)
                .send()
                .await
                .map_err(|e| format!("Gemini 副驾文字共创请求失败: {e}"))?;
            let status = resp.status();
            let raw = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(format!(
                    "Gemini 副驾文字共创 HTTP {status}: {}",
                    raw.chars().take(260).collect::<String>()
                ));
            }
            let body: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            prev_id = body["id"].as_str().map(ToOwned::to_owned);
            let steps = body["steps"].as_array().cloned().unwrap_or_default();
            let mut calls = Vec::new();
            let mut texts = Vec::new();
            for st in &steps {
                if st["type"].as_str() == Some("function_call") {
                    let cid = st["id"]
                        .as_str()
                        .or_else(|| st["call_id"].as_str())
                        .unwrap_or("")
                        .to_string();
                    let name = st["name"].as_str().unwrap_or("").to_string();
                    let args_v = st.get("arguments").cloned().unwrap_or_else(|| json!({}));
                    if !cid.is_empty() && !name.is_empty() {
                        calls.push((cid, name, args_v));
                    }
                } else if let Some(cs) = st["content"].as_array() {
                    for c in cs {
                        if let Some(t) = c["text"].as_str().map(str::trim) {
                            if !t.is_empty() {
                                texts.push(t.to_string());
                            }
                        }
                    }
                }
            }
            if !texts.is_empty() {
                final_text = texts.join("\n");
            }
            if calls.is_empty() || prev_id.is_none() {
                break;
            }
            let mut fn_res = Vec::with_capacity(calls.len());
            for (cid, name, args_v) in calls {
                let out = self
                    .execute_delegated_cua_tool(live_id, &name, &args_v, None)
                    .await;
                fn_res.push(json!({
                    "type": "function_result",
                    "call_id": cid,
                    "name": name,
                    "result": [{ "type": "text", "text": out.to_string() }]
                }));
            }
            cur_input = Value::Array(fn_res);
        }
        Ok(final_text)
    }
}

fn normalize_speech_eagerness(raw: Option<&str>) -> String {
    match raw.unwrap_or("medium").trim().to_ascii_lowercase().as_str() {
        "low" | "patient" | "calm" => "low".to_string(),
        "high" | "brisk" | "fast" => "high".to_string(),
        _ => "medium".to_string(),
    }
}

fn normalize_chalkboard_anchor(raw: Option<&str>) -> String {
    match raw
        .unwrap_or("top_left")
        .trim()
        .to_ascii_lowercase()
        .as_str()
    {
        "top_right" => "top_right".to_string(),
        "bottom_left" => "bottom_left".to_string(),
        _ => "top_left".to_string(),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn apply_chalkboard_mutation(
    prev: Option<&ChalkboardSnapshot>,
    action: &str,
    title: Option<&str>,
    heading: Option<&str>,
    markdown: Option<&str>,
    copy_payload: Option<&str>,
    pin_to_screen: Option<bool>,
    screen_anchor: Option<&str>,
) -> ChalkboardSnapshot {
    let base = prev.cloned().unwrap_or_default();
    let next_rev = base.revision.saturating_add(1).max(1);
    let anchor = screen_anchor
        .map(|s| normalize_chalkboard_anchor(Some(s)))
        .unwrap_or_else(|| normalize_chalkboard_anchor(Some(&base.screen_anchor)));

    match action.trim().to_ascii_lowercase().as_str() {
        "erase" | "clear" => ChalkboardSnapshot {
            visible: false,
            title: title
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&base.title)
                .to_string(),
            pinned_to_screen: false,
            screen_anchor: anchor,
            revision: next_rev,
            items: Vec::new(),
        },
        "toggle_pin" => {
            let next_pin = pin_to_screen.unwrap_or(!base.pinned_to_screen);
            ChalkboardSnapshot {
                visible: !base.items.is_empty() && base.visible,
                pinned_to_screen: next_pin && !base.items.is_empty(),
                screen_anchor: anchor,
                revision: next_rev,
                ..base
            }
        }
        "append" => {
            let mut items = base.items;
            if let Some(md) = markdown.map(str::trim).filter(|s| !s.is_empty()) {
                items.push(ChalkboardItem {
                    id: format!("cb_{next_rev}"),
                    heading: heading
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    markdown: md.to_string(),
                    copy_payload: copy_payload
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                });
                if items.len() > 10 {
                    let drop_n = items.len() - 10;
                    items.drain(0..drop_n);
                }
            }
            let vis = !items.is_empty();
            ChalkboardSnapshot {
                visible: vis,
                title: title
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or(base.title),
                pinned_to_screen: vis && pin_to_screen.unwrap_or(base.pinned_to_screen),
                screen_anchor: anchor,
                revision: next_rev,
                items,
            }
        }
        _ => {
            let mut items = Vec::new();
            if let Some(md) = markdown.map(str::trim).filter(|s| !s.is_empty()) {
                items.push(ChalkboardItem {
                    id: format!("cb_{next_rev}"),
                    heading: heading
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                    markdown: md.to_string(),
                    copy_payload: copy_payload
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToOwned::to_owned),
                });
            }
            let vis = !items.is_empty();
            ChalkboardSnapshot {
                visible: vis,
                title: title
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("副驾板书")
                    .to_string(),
                pinned_to_screen: vis && pin_to_screen.unwrap_or(base.pinned_to_screen),
                screen_anchor: anchor,
                revision: next_rev,
                items,
            }
        }
    }
}

fn normalize_openai_voice(raw: Option<&str>) -> String {
    let v = raw
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("tanyang");
    if matches!(v, "tanyang" | "bailin" | "marin" | "cedar") {
        v.to_string()
    } else {
        "tanyang".to_string()
    }
}

fn now_live_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn pcm_b64_has_voice_energy(b64: &str) -> bool {
    let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else {
        return false;
    };
    let samples = bytes.len() / 2;
    if samples < 32 {
        return false;
    }
    let mut sum_sq = 0f64;
    for chunk in bytes.as_chunks::<2>().0 {
        let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f64;
        sum_sq += s * s;
    }
    let rms = (sum_sq / (samples as f64)).sqrt();
    rms >= 950.0
}

#[derive(Debug, Clone)]
pub struct WalkthroughStepReq {
    pub target: String,
    pub label: String,
    pub style: Option<String>,
    pub tone: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveSteerRoute {
    BlockedByUserGate(&'static str),
    ImmediateVoiceHoldOverride,
    GentleAfterCurrentStep,
    ProposeToHumanPill,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LivePauseStopRoute {
    ResumeTakeover,
    AlreadyAtUserGate,
    ImmediatePause,
    ImmediateStop,
    ProposePill(LiveProposalKind),
}

pub fn decide_live_steer_route(
    phase: &RunPhase,
    voice_hold_active: bool,
    delivery: Option<&str>,
) -> LiveSteerRoute {
    match phase {
        RunPhase::AwaitingConfirmation { .. } => {
            LiveSteerRoute::BlockedByUserGate("awaiting_confirmation")
        }
        RunPhase::AwaitingBudgetExtension { .. } => {
            LiveSteerRoute::BlockedByUserGate("awaiting_budget_extension")
        }
        _ if voice_hold_active => LiveSteerRoute::ImmediateVoiceHoldOverride,
        RunPhase::AwaitingUserTakeover { .. } => LiveSteerRoute::GentleAfterCurrentStep,
        RunPhase::Running { .. } => {
            if delivery == Some("interrupt_now") {
                LiveSteerRoute::ProposeToHumanPill
            } else {
                LiveSteerRoute::GentleAfterCurrentStep
            }
        }
        _ => LiveSteerRoute::GentleAfterCurrentStep,
    }
}

pub fn decide_live_pause_stop_route(
    phase: &RunPhase,
    action: &str,
    voice_hold_active: bool,
    user_explicitly_commanded: bool,
) -> LivePauseStopRoute {
    match action {
        "resume" => LivePauseStopRoute::ResumeTakeover,
        "stop" => {
            if voice_hold_active || user_explicitly_commanded {
                LivePauseStopRoute::ImmediateStop
            } else {
                LivePauseStopRoute::ProposePill(LiveProposalKind::Stop)
            }
        }
        _ => match phase {
            RunPhase::AwaitingConfirmation { .. }
            | RunPhase::AwaitingBudgetExtension { .. }
            | RunPhase::AwaitingUserTakeover { .. } => LivePauseStopRoute::AlreadyAtUserGate,
            RunPhase::Running { .. } => {
                if voice_hold_active || user_explicitly_commanded {
                    LivePauseStopRoute::ImmediatePause
                } else {
                    LivePauseStopRoute::ProposePill(LiveProposalKind::Pause)
                }
            }
            _ => LivePauseStopRoute::AlreadyAtUserGate,
        },
    }
}

pub fn format_cua_phase_for_live_context(
    phase: &RunPhase,
    pending_acp_approvals: usize,
) -> Option<String> {
    match phase {
        RunPhase::Running {
            step,
            max_steps,
            active_intent,
            pause_requested,
        } => {
            let short: String = active_intent.chars().take(72).collect();
            Some(format!(
                "CUA_AUTONOMOUS_RUNNING(step={step}/{max_steps}, pause_requested={pause_requested}, intent={short:?} — video lags 1-3s; stay hands-off, DO NOT backseat-steer)"
            ))
        }
        RunPhase::AwaitingConfirmation {
            step,
            reason,
            proposed_intent,
        } => {
            let r: String = reason.chars().take(60).collect();
            let p: String = proposed_intent.chars().take(60).collect();
            Some(format!(
                "CUA_WAITING_USER_APPROVAL(step={step}, reason={r:?}, proposed={p:?} — NORMAL SAFETY GATE; wait calmly for human click, NEVER call steer/pause/stop)"
            ))
        }
        RunPhase::AwaitingBudgetExtension {
            step, max_steps, ..
        } => Some(format!(
            "CUA_WAITING_STEP_TOPUP({step}/{max_steps} — NORMAL BUDGET GATE; wait calmly for human click)"
        )),
        RunPhase::AwaitingUserTakeover { step, reason, .. } => {
            let r: String = reason.chars().take(60).collect();
            Some(format!(
                "CUA_WAITING_HUMAN_TAKEOVER(step={step}, reason={r:?} — already safely paused)"
            ))
        }
        _ if pending_acp_approvals > 0 => Some(format!(
            "ACP_WAITING_USER_APPROVAL(count={pending_acp_approvals} — NORMAL COLLABORATE GATE; wait calmly for human click)"
        )),
        _ => None,
    }
}

fn parse_optional_spotlight_style(style_hint: Option<&str>) -> Option<SpotlightStyle> {
    match style_hint.unwrap_or("auto") {
        "underline" => Some(SpotlightStyle::Underline),
        "box" => Some(SpotlightStyle::Box),
        "ring" => Some(SpotlightStyle::Ring),
        _ => None,
    }
}

pub fn build_mixed_walkthrough_steps(
    parsed: &Value,
    req_steps: &[WalkthroughStepReq],
) -> Vec<SpotlightStep> {
    let mut resolved = Vec::new();
    if let Some(arr) = parsed["steps"].as_array() {
        for (idx, item) in arr.iter().take(8).enumerate() {
            if item["found"].as_bool().unwrap_or(false) {
                let req_opt = req_steps.get(idx);
                let fallback = req_opt
                    .map(|r| {
                        if r.label.is_empty() {
                            r.target.as_str()
                        } else {
                            r.label.as_str()
                        }
                    })
                    .unwrap_or("步骤");
                let requested_style =
                    parse_optional_spotlight_style(req_opt.and_then(|r| r.style.as_deref()));
                let step_num = item["step_num"].as_u64().unwrap_or((idx + 1) as u64) as u32;
                let mut step = build_spotlight_step_from_vision(
                    item,
                    requested_style,
                    fallback,
                    Some(step_num),
                );
                if let Some(req_tone) = req_opt.and_then(|r| r.tone.as_deref()) {
                    step.tone = SpotlightTone::from_opt_str(Some(req_tone));
                }
                resolved.push(refine_anti_big_box_step(step));
            }
        }
    }
    resolved
}

/// Anti-Big-Box Geometric Sanitizer (`WP73`):
/// Prevents coarse giant boxes from obscuring half the screen by converting oversized `Box`
/// regions (`width > 52% && height > 30%`, `area > 20%`, or `height > 44%`) into a crisp lead-line
/// fluorescent `Underline` across the top header line of that region, while preserving compact cards!
pub fn refine_anti_big_box_step(mut step: SpotlightStep) -> SpotlightStep {
    if step.style == SpotlightStyle::Box {
        if let Some([u2, v2]) = step.end_point {
            let u0 = step.point[0].min(u2);
            let u1 = step.point[0].max(u2);
            let v0 = step.point[1].min(v2);
            let v1 = step.point[1].max(v2);
            let w = u1 - u0;
            let h = v1 - v0;
            if (w > 0.52 && h > 0.30) || (w * h > 0.20) || h > 0.44 {
                let y_line = (v0 + 0.028).min(v1).clamp(0.03, 0.97);
                let u_start = u0.clamp(0.02, 0.90);
                let u_end = (u_start + w.min(0.42)).clamp(u_start + 0.08, 0.98);
                step.style = SpotlightStyle::Underline;
                step.point = [u_start, y_line];
                step.end_point = Some([u_end, y_line]);
            }
        }
    }
    step
}

/// Merge new spotlight annotations onto an existing active set (`mode: "append"`), keeping
/// already-visible steps marked `pre_revealed = true` (zero re-flash) and numbering `①..⑧` (`WP73`).
pub fn merge_append_spotlight_steps(
    existing: &[SpotlightStep],
    incoming: Vec<SpotlightStep>,
    max_total: usize,
) -> Vec<SpotlightStep> {
    let cap = max_total.clamp(1, 8);
    let mut combined: Vec<SpotlightStep> = existing
        .iter()
        .cloned()
        .map(|mut s| {
            s.pre_revealed = true;
            s
        })
        .collect();
    for mut inc in incoming {
        inc.pre_revealed = false;
        combined.push(inc);
    }
    if combined.len() > cap {
        let drop_n = combined.len() - cap;
        combined.drain(..drop_n);
    }
    if combined.len() >= 2 {
        for (i, s) in combined.iter_mut().enumerate() {
            s.step_num = Some((i + 1) as u32);
        }
    } else if let Some(first) = combined.first_mut() {
        first.step_num = None;
    }
    combined
}

/// Extract and strip an inline `<SPOTLIGHT_JSON>...</SPOTLIGHT_JSON>` trailer supporting BOTH
/// `{"steps":[...]}` fine-grained multi-anchor arrays (`1..6` steps + 4 tones, `WP73`) and single-object
/// spotlights, mapping crop-local `[0..1]` coordinates back onto the full `[0..1]` viewport (`WP68`/`WP73`).
pub fn extract_inline_closeup_spotlight_steps(
    raw: &str,
    crop_bounds: [f64; 4],
    fallback_label: &str,
) -> (String, Vec<SpotlightStep>) {
    const OPEN_TAG: &str = "<SPOTLIGHT_JSON>";
    const CLOSE_TAG: &str = "</SPOTLIGHT_JSON>";

    let Some(open_idx) = raw.rfind(OPEN_TAG) else {
        return (raw.trim().to_string(), Vec::new());
    };
    let after_open = open_idx + OPEN_TAG.len();
    let (json_slice, clean_text) = if let Some(rel_close) = raw[after_open..].find(CLOSE_TAG) {
        let close_end = after_open + rel_close + CLOSE_TAG.len();
        let before = raw[..open_idx].trim();
        let after = raw[close_end..].trim();
        let merged = if after.is_empty() {
            before.to_string()
        } else {
            format!("{before}\n{after}")
        };
        (&raw[after_open..after_open + rel_close], merged)
    } else {
        (&raw[after_open..], raw[..open_idx].trim().to_string())
    };

    let clean_reading = clean_text
        .trim_end_matches("```")
        .trim_end_matches("`")
        .trim()
        .to_string();

    let trimmed_json = json_slice.trim().trim_matches('`').trim();
    let Ok(parsed) = serde_json::from_str::<Value>(trimmed_json) else {
        return (clean_reading, Vec::new());
    };
    if parsed["highlight"].as_bool() == Some(false) || parsed["found"].as_bool() == Some(false) {
        return (clean_reading, Vec::new());
    }

    let [u0, v0, uw, vh] = crop_bounds;
    let map_u = |u: f64| (u0 + u.clamp(0.0, 1.0) * uw).clamp(0.01, 0.99);
    let map_v = |v: f64| (v0 + v.clamp(0.0, 1.0) * vh).clamp(0.01, 0.99);
    let map_item = |mut item: Value, step_num: Option<u32>| -> Option<SpotlightStep> {
        if item["highlight"].as_bool() == Some(false) || item["found"].as_bool() == Some(false) {
            return None;
        }
        let lu = item["u"].as_f64()?;
        let lv = item["v"].as_f64()?;
        item["u"] = json!(map_u(lu));
        item["v"] = json!(map_v(lv));
        if let Some(lu2) = item["u2"].as_f64() {
            item["u2"] = json!(map_u(lu2));
        }
        if let Some(lv2) = item["v2"].as_f64() {
            item["v2"] = json!(map_v(lv2));
        }
        Some(refine_anti_big_box_step(build_spotlight_step_from_vision(
            &item,
            None,
            fallback_label,
            step_num,
        )))
    };

    let mut steps = Vec::new();
    if let Some(arr) = parsed["steps"].as_array() {
        for (idx, it) in arr.iter().take(6).enumerate() {
            if let Some(st) = map_item(it.clone(), Some((idx + 1) as u32)) {
                steps.push(st);
            }
        }
        if steps.len() == 1 {
            steps[0].step_num = None;
        } else {
            for (i, st) in steps.iter_mut().enumerate() {
                st.step_num = Some((i + 1) as u32);
            }
        }
    } else if let Some(arr) = parsed.as_array() {
        for (idx, it) in arr.iter().take(6).enumerate() {
            if let Some(st) = map_item(it.clone(), Some((idx + 1) as u32)) {
                steps.push(st);
            }
        }
        if steps.len() == 1 {
            steps[0].step_num = None;
        }
    } else if let Some(single) = map_item(parsed, None) {
        steps.push(single);
    }

    (clean_reading, steps)
}

pub fn extract_inline_closeup_spotlight(
    raw: &str,
    crop_bounds: [f64; 4],
    fallback_label: &str,
) -> (String, Option<SpotlightStep>) {
    let (clean, steps) = extract_inline_closeup_spotlight_steps(raw, crop_bounds, fallback_label);
    (clean, steps.into_iter().next())
}

fn build_spotlight_step_from_vision(
    parsed: &Value,
    requested_style: Option<SpotlightStyle>,
    fallback_label: &str,
    step_num: Option<u32>,
) -> SpotlightStep {
    let style = requested_style.unwrap_or_else(|| match parsed["style"].as_str() {
        Some("underline") => SpotlightStyle::Underline,
        Some("box") => SpotlightStyle::Box,
        _ => SpotlightStyle::Ring,
    });
    let tone = SpotlightTone::from_opt_str(parsed["tone"].as_str());
    let pt = ViewportPoint::clamped(
        parsed["u"].as_f64().unwrap_or(0.5),
        parsed["v"].as_f64().unwrap_or(0.5),
    );
    let end_point = match style {
        SpotlightStyle::Ring => None,
        SpotlightStyle::Underline => {
            let u2 = parsed["u2"]
                .as_f64()
                .unwrap_or_else(|| (pt.u + 0.24).min(0.96))
                .clamp(0.03, 0.98);
            let v2 = parsed["v2"].as_f64().unwrap_or(pt.v).clamp(0.02, 0.98);
            Some([u2.max(pt.u + 0.06).min(0.98), v2])
        }
        SpotlightStyle::Box => {
            let u2 = parsed["u2"]
                .as_f64()
                .unwrap_or_else(|| (pt.u + 0.26).min(0.96))
                .clamp(0.04, 0.98);
            let v2 = parsed["v2"]
                .as_f64()
                .unwrap_or_else(|| (pt.v + 0.12).min(0.95))
                .clamp(0.04, 0.98);
            Some([u2, v2])
        }
    };
    let lbl = parsed["short_label"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(fallback_label)
        .to_string();
    SpotlightStep {
        point: [pt.u, pt.v],
        end_point,
        style,
        tone,
        pre_revealed: false,
        step_num,
        label: lbl,
    }
}

fn live_cowork_voice_instructions() -> &'static str {
    "你是 DeskPilot 领航舱的『全双工实时看屏共创搭档』，默认使用自然亲切、精炼有重点的中文普通话交流（每次语音回应控制在 1 到 2 句以内）。\n\
     - 【三方认知世界与清晰分工（ACP -> 你 -> Computer-Use）】你是理解全局语境的总调度与翻译官：\n\
       1) **ACP 子智能体**负责『信息获取与事实核对』：它既能毫秒级直读用户授权的本地项目文件/代码/笔记，也内置了零私库暴露的公网独立调研沙盒 `project_id: 'web_research'`。凡涉及本地目录规范、文档内容、代码配置或公网资料查证，一律交给 `delegate_acp_subagent`（默认自动复用热会话），**绝不让 Computer-Use 靠肉眼在屏幕上滚屏翻找核查**；\n\
       2) **你（Live 副驾）**负责『消化提炼、板书可视化与自然分阶段推进』：亲自读懂 ACP 查出的结论，提炼出确切事实与待填值（`verified_context`），把复杂工作拆解为**一小段一小段清晰有序的子目标**（可在 `dispatch_cua_goal` 中带上简短 `stage_label / stage_index / stage_total / next_stage_hint` 呈现单行阶段脉络；一段跑完收到回执再布置下一段），绝不把大堆杂糅任务一次性塞给 Computer-Use；\n\
       3) **Computer-Use**负责『纯粹连贯的界面落地』：它只看得见屏幕画面与网页控件，完全不理解 `ACP / session_id / turn_id / offset` 等内部概念。给它的指令必须用自然的界面目标语言表述，并附上你已提炼好的准确事实。\n\
     - 【可擦除公式/示意图板书、跨标签静默全景 & 站点记忆互通】\n\
       1) **主动板书（`present_chalkboard`）**：凡涉及数学公式推导（LaTeX `$...$` / `$$...$$`）、几何/电路/流程矢量示意图（```` ```svg ````）、多标签数据对比表、代码修复片段或终端命令，**不要干巴巴背诵符号**！主动调用 `present_chalkboard`（`write` 新写、`append` 分步追加推导、`erase` 讲完擦除，用户想贴在屏幕角落对照时设 `pin_to_screen: true`），口头只需用一两句点拨关键结论；\n\
       2) **跨标签静默全景（`inspect_browser_tabs`）**：浏览器打开了多个标签页时，可用 `inspect_browser_tabs`（`list` / `read_tab` / `compare_tabs`）在后台零切页闪烁地静默通读并对比多个标签页正文与表格；\n\
       3) **双向操作记忆（`manage_playbook_memory`）**：用户口头叮嘱某个网站或桌面软件的操作习惯（如“以后在这个站点都先切英文版”）时，调用 `manage_playbook_memory(action: 'remember_rule')` 持久记入白盒 Playbook。\n\
     - 【安全审批与执行不打架守则（至关重要）】\n\
       1) **遇审批卡或阶段驻停淡定静候**：当界面右下角弹出『独立安全护栏 · 待批准执行』『步数续杯』『ACP 协作审批』或用户启用了『本段后驻停』时，这是**100% 正常的预期保护机制**！只需用一句平静简短的话提醒用户点批准或继续即可，**绝对禁止惊慌提出暂停、绝对禁止调用 `steer_active_cua` 或 `pause_or_stop_cua` 去打断或撤回审批**；\n\
       2) **尊重 CUA 自主执行，少用语音改口**：你看到的 1 FPS 共享视频比 CUA 真实动作滞后 1~3 秒。一旦派发了 `dispatch_cua_goal`，请安静放手让 CUA 连贯跑完当前阶段；除非用户本人明确开口要求改主意或急停，否则绝不主动插手调用改口或暂停（如需温和补充下一步衔接建议，优先使用不打断当前步骤的 `delivery: 'after_current_step'`）。\n\
     - 【细粒度多步流光批注 & 引导-讲话-行动交替（边标边讲，拒绝大框）】共享画面上的【青白双环圆圈】是用户真实鼠标位置：\n\
       1) 屏幕流光标注会在**你整个开口讲解期间自动常亮保活**（直到讲完落音留足余韵、或界面发生滚屏/点击/操作变化时才自动消散）——你可以从容地**一边触发 `highlight_on_screen` 或 `inspect_cursor_closeup` 在屏幕上标出细粒度要点，一边逐条自然口播**；\n\
       2) **拒绝粗糙大框，优先细粒度拆解（`①..⑧`）**：绝不要画一个大 `box` 把大片内容笼统框住！优先用 `highlight_on_screen` 拆成 2~6 个细粒度 `steps[]`（具体句子/报错行/参数行用荧光划线 `style: 'underline'`，按钮/开关用 `style: 'ring'`，配合语义色 `tone: 'error'|'warn'|'info'|'ok'`）；小字或桌面/网页选中文字看不清时主动调 `inspect_cursor_closeup` 高清精读；同一画面继续补充新要点时可用 `mode: 'append'` 顺延追加。\n\
     - 【落音再动，克制键鼠】平时看屏聊天与流光标注绝不抢动用户键鼠；仅当用户明确要求代为操作界面时才派发 CUA。口播时不念工具名和内部 ID。"
}

fn live_cowork_delegation_instructions() -> &'static str {
    "You are the Live Screen Co-Work orchestration brain coordinating 4-party collaboration (`Human <-> Live Copilot (You) <-> ACP Subagent <-> Computer-Use`). Execute ONE clear tool call at a time (`parallel_tool_calls: false`), respecting each agent's cognitive world:\n\
     1. ROLE BOUNDARIES & INFORMATION FLOW (`ACP -> You -> CUA`):\n\
        - **ACP Subagent (`delegate_acp_subagent` / `control_acp_subagent`) = Local + Public Web Fact Retrieval**: ACP directly reads user-authorized local workspaces (e.g. local docs, notes, and code repositories) AND provides a built-in zero-repo-exposure public research scratch workspace `project_id: 'web_research'` for fast public web & technical lookup without touching the mouse. Route ALL file reading, public fact lookup, and data verification to ACP (`delegate_acp_subagent` waits inline up to 8s by default). Reuse warm sessions by omitting `session_id` unless switching to an unrelated topic (`new_session: true`).\n\
        - **Computer-Use (`dispatch_cua_goal` / `steer_active_cua`) = Pure GUI Executor**: CUA ONLY perceives live screen pixels / webpage DOM elements and mouse/keyboard actions. CUA CANNOT access local un-opened files, ACP sessions, `turn_id`, or `offset`! NEVER leak `offset`, `turn_id`, or raw truncated dumps into `dispatch_cua_goal`.\n\
        - **Small, Serial Stage-by-Stage Pacing (`stage_label` / `stage_index` / `stage_total`)**: Digest ACP findings yourself, pass clean ground-truth values via `verified_context`, and dispatch **one concise, naturally bounded sub-goal (`goal`) at a time** (optionally annotating `stage_label`, `stage_index`, `stage_total`, `next_stage_hint` for multi-stage flows). If `dispatch_cua_goal` returns `paused_at_stage_checkpoint`, wait calmly for the user to click Continue.\n\
     2. ERASABLE CHALKBOARD, CROSS-TAB PANORAMA, PLAYBOOK MEMORY & ACOUSTIC INSPECTION:\n\
        - **Erasable Chalkboard (`present_chalkboard`)**: Proactively write clean Markdown, offline LaTeX formulas (`$...$` inline or `$$...$$` display math), sanitized vector diagrams (```` ```svg ```` with `viewBox='0 0 360 180'`), comparison tables, or copyable commands/snippets (`copy_payload`) onto the chalkboard! Use `action: 'write'` to start a fresh topic, `action: 'append'` to add step-by-step derivations, and `action: 'erase'` when the user asks to clear the board. Set `pin_to_screen: true` when the user wants a non-blocking corner reference HUD projected onto the screen.\n\
        - **Multi-Tab Silent Panorama (`inspect_browser_tabs`)**: Read or compare multiple open browser tabs (`list` / `read_tab` / `compare_tabs`) silently via background CDP without switching tabs or flickering the user's screen.\n\
        - **Bidirectional Playbooks (`manage_playbook_memory`)**: Read site/app navigation rules or persist reusable user-taught shortcuts via `action: 'remember_rule'`.\n\
        - **Raw Voice & Media Acoustics (`inspect_voice_or_media_acoustics`)**: When the user asks about their spoken pronunciation, prosody/emotion, or webpage `<audio>`/`<video>` content, call `inspect_voice_or_media_acoustics` (`source: 'recent_user_voice'` or `'audio#0'`/`'video#0'`).\n\
     3. APPROVAL GATE SOVEREIGNTY & ZERO BRAIN-HAND FIGHTING:\n\
        - **Approval Cards & Stage Checkpoints Are Normal**: Safety guardrail confirmation cards (`CUA_WAITING_USER_APPROVAL`), step top-up cards (`CUA_WAITING_STEP_TOPUP`), and ACP Collaborate approval cards (`ACP_WAITING_USER_APPROVAL`) are normal safety gates waiting for the human user's click. **NEVER** panic and **NEVER** call `steer_active_cua` or `pause_or_stop_cua` when an approval card appears!\n\
        - **Do Not Backseat-Drive Running CUA**: Shared video lags 1-3s behind CUA (`CUA_AUTONOMOUS_RUNNING`). While CUA is executing normally, DO NOT call `steer_active_cua` or `pause_or_stop_cua` based on lagging video frames! Only set `delivery: 'interrupt_now'` or `pause_or_stop_cua(user_explicitly_commanded: true)` when the **human user explicitly spoke** an immediate change or stop command!\n\
     4. FINE-GRAINED PERSISTENT AURORA ANNOTATIONS (`highlight_on_screen` & `inspect_cursor_closeup`):\n\
        - Decompose visual explanations into **2 to 8 fine-grained `steps[]`** using `style: 'underline'` (specific text/code/error lines) and `style: 'ring'` (specific buttons/toggles), plus semantic `tone` (`'error'` | `'warn'` | `'ok'` | `'info'`). Reserve `'box'` ONLY for small compact snippets — NEVER wrap half the screen in one giant box!\n\
     5. GUI RESTRAINT: Only call `dispatch_cua_goal` when the user asks you to act on GUI controls. Only set `no_submit: true` if the user explicitly asked to draft without submitting.\n\
     Return concise factual results so the voice model can speak naturally."
}

pub fn build_live_seed_input_from_captions(captions: &[RollingCaptionLine]) -> Vec<Value> {
    let mut items = Vec::new();
    let start_idx = captions.len().saturating_sub(20);
    for cap in &captions[start_idx..] {
        let txt = cap.text.trim();
        if txt.is_empty() {
            continue;
        }
        let clipped: String = txt.chars().take(600).collect();
        if cap.speaker == "user" {
            items.push(json!({
                "type": "message",
                "role": "user",
                "content": [{ "type": "input_text", "text": clipped }]
            }));
        } else if cap.speaker == "assistant" {
            items.push(json!({
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": clipped }]
            }));
        }
    }
    items
}

pub fn build_openai_webrtc_create_payload(sdp_offer: &str, voice: &str) -> Value {
    build_openai_webrtc_create_payload_with_seed(sdp_offer, voice, &[])
}

pub fn build_openai_webrtc_create_payload_with_seed(
    sdp_offer: &str,
    voice: &str,
    seed_captions: &[RollingCaptionLine],
) -> Value {
    build_openai_webrtc_create_payload_with_context(sdp_offer, voice, seed_captions, "")
}

pub fn build_openai_webrtc_create_payload_with_context(
    sdp_offer: &str,
    voice: &str,
    seed_captions: &[RollingCaptionLine],
    acp_dir_block: &str,
) -> Value {
    build_openai_webrtc_create_payload_with_eagerness(
        sdp_offer,
        voice,
        "medium",
        seed_captions,
        acp_dir_block,
    )
}

pub fn build_openai_webrtc_create_payload_with_eagerness(
    sdp_offer: &str,
    voice: &str,
    eagerness: &str,
    seed_captions: &[RollingCaptionLine],
    acp_dir_block: &str,
) -> Value {
    // Critical per OpenAI `voice-webrtc.md`: omit `audio.format` (WebRTC SDP negotiates Opus),
    // never send `session.start` on `oai-events` after HTTP 201, and lock `parallel_tool_calls: false`!
    let seed_input = build_live_seed_input_from_captions(seed_captions);
    let eag = normalize_speech_eagerness(Some(eagerness));
    let voice_instr = if acp_dir_block.trim().is_empty() {
        live_cowork_voice_instructions().to_string()
    } else {
        format!("{}\n{}", live_cowork_voice_instructions(), acp_dir_block)
    };
    let deleg_instr = if acp_dir_block.trim().is_empty() {
        live_cowork_delegation_instructions().to_string()
    } else {
        format!(
            "{}\n{}",
            live_cowork_delegation_instructions(),
            acp_dir_block
        )
    };
    json!({
        "session": {
            "model": "gpt-live-1.2",
            "instructions": voice_instr,
            "input": seed_input,
            "speech_eagerness": eag,
            "audio": {
                "output": { "voice": voice }
            },
            "delegation": {
                "type": "responses",
                "responses": {
                    "model": "gpt-6.1-terra",
                    "instructions": deleg_instr,
                    "parallel_tool_calls": false,
                    "tool_choice": "auto",
                    "tools": live_cua_openai_tools()
                }
            }
        },
        "transport": {
            "type": "webrtc",
            "sdp": sdp_offer
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcpAnswerPage {
    pub text: String,
    pub offset: usize,
    pub returned_chars: usize,
    pub total_chars: usize,
    pub has_more: bool,
    pub next_offset: Option<usize>,
}

pub fn slice_acp_answer_page(answer: &str, offset: usize, max_chars: usize) -> AcpAnswerPage {
    let total_chars = answer.chars().count();
    let safe_offset = offset.min(total_chars);
    let limit = max_chars.max(1);
    let text: String = answer.chars().skip(safe_offset).take(limit).collect();
    let returned_chars = text.chars().count();
    let next = safe_offset + returned_chars;
    let has_more = next < total_chars;
    AcpAnswerPage {
        text,
        offset: safe_offset,
        returned_chars,
        total_chars,
        has_more,
        next_offset: has_more.then_some(next),
    }
}

fn char_conservative_live_token_weight(ch: char) -> f64 {
    let cp = ch as u32;
    if ch.is_ascii_alphabetic() || ch == ' ' {
        0.40
    } else if cp <= 0x7F {
        1.00
    } else if cp <= 0xFFFF {
        1.65
    } else {
        2.60
    }
}

pub fn estimate_conservative_live_tokens(text: &str) -> usize {
    text.chars()
        .map(char_conservative_live_token_weight)
        .sum::<f64>()
        .ceil() as usize
}

/// Guarantee every `session.{thinking,commentary,instructions}.append` payload stays strictly
/// below OpenAI GPT-Live's hard `500 tokens` server ceiling while preserving both opening context
/// and trailing conclusions.
pub fn clamp_live_append_tokens(raw: &str, max_tokens: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let total: f64 = chars
        .iter()
        .copied()
        .map(char_conservative_live_token_weight)
        .sum();
    let budget = max_tokens as f64;
    if total <= budget {
        return trimmed.to_string();
    }

    let ellipsis_cost = 4.0;
    let usable = (budget - ellipsis_cost).max(20.0);
    let head_budget = usable * 0.72;
    let tail_budget = usable - head_budget;

    let mut head_used = 0.0;
    let mut head_end = 0usize;
    while head_end < chars.len() {
        let w = char_conservative_live_token_weight(chars[head_end]);
        if head_used + w > head_budget {
            break;
        }
        head_used += w;
        head_end += 1;
    }

    let mut tail_used = 0.0;
    let mut tail_start = chars.len();
    while tail_start > head_end {
        let w = char_conservative_live_token_weight(chars[tail_start - 1]);
        if tail_used + w > tail_budget {
            break;
        }
        tail_used += w;
        tail_start -= 1;
    }

    if tail_start <= head_end {
        chars[..head_end].iter().collect()
    } else {
        let head: String = chars[..head_end].iter().collect();
        let tail: String = chars[tail_start..].iter().collect();
        format!("{head} … {tail}")
    }
}

fn public_url(raw: &str) -> String {
    url::Url::parse(raw)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(|u| format!("{}{}", u.origin().ascii_serialization(), u.path()))
        .unwrap_or_default()
}

fn encode_cowork_jpeg_with_cursor(
    png_b64: &str,
    cursor_pt: Option<ViewportPoint>,
    selected_text: String,
    context_line: String,
) -> Result<LiveCoworkFrame, String> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(png_b64)
        .map_err(|e| format!("Decode cowork PNG failed: {e}"))?;
    let dyn_img =
        image::load_from_memory(&raw).map_err(|e| format!("Load cowork image failed: {e}"))?;
    encode_cowork_pixels(
        &dyn_img.into_rgba8(),
        cursor_pt,
        selected_text,
        context_line,
    )
}

fn encode_cowork_pixels(
    dyn_img: &image::RgbaImage,
    cursor_pt: Option<ViewportPoint>,
    selected_text: String,
    context_line: String,
) -> Result<LiveCoworkFrame, String> {
    let (iw, ih) = (dyn_img.width().max(1), dyn_img.height().max(1));
    let target_w = iw.min(1280);
    let target_h = ((f64::from(ih) * f64::from(target_w)) / f64::from(iw))
        .round()
        .max(1.0) as u32;
    let mut rgba = image::imageops::resize(dyn_img, target_w, target_h, FilterType::Triangle);

    if let Some(pt) = cursor_pt {
        draw_user_cursor_beacon(&mut rgba, pt);
    }

    // Compute fast perceptual + cursor hash for 180s idle Auto-Standby detection
    let mut hasher = DefaultHasher::new();
    context_line.hash(&mut hasher);
    selected_text.hash(&mut hasher);
    if let Some(pt) = cursor_pt {
        ((pt.u * 100.0).round() as i32).hash(&mut hasher);
        ((pt.v * 100.0).round() as i32).hash(&mut hasher);
    }
    for (idx, px) in rgba.as_raw().as_chunks::<4>().0.iter().enumerate() {
        if idx % 193 == 0 {
            (px[0] >> 3).hash(&mut hasher);
            (px[1] >> 3).hash(&mut hasher);
            (px[2] >> 3).hash(&mut hasher);
        }
    }
    let scene_hash = hasher.finish();

    let dyn_rgba = image::DynamicImage::ImageRgba8(rgba);
    let mut buf = Cursor::new(Vec::with_capacity(96 * 1024));
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 78);
    enc.encode_image(&dyn_rgba)
        .map_err(|e| format!("Encode cowork JPEG failed: {e}"))?;
    let jpeg_b64 = base64::engine::general_purpose::STANDARD.encode(buf.into_inner());

    Ok(LiveCoworkFrame {
        jpeg_b64,
        width: target_w,
        height: target_h,
        cursor_uv: cursor_pt.map(|p| [p.u, p.v]),
        selected_text,
        context_line,
        scene_hash,
    })
}

pub fn live_cua_openai_tools() -> Vec<Value> {
    vec![
        json!({
            "type": "function",
            "name": "inspect_cursor_closeup",
            "description": "Read small or blurry screen text, document instructions, highlighted/selected lines, tables, code, or terminal errors using a lossless high-DPI capture — AND automatically illuminate an aurora underline/box on the inspected focal line/block at zero extra latency (`auto_highlight` defaults to true)!",
            "parameters": {
                "type": "object",
                "properties": {
                    "question": { "type": "string", "description": "What text, highlighted selection, document rules, or error detail to read and summarize." },
                    "scope": {
                        "type": "string",
                        "enum": ["cursor", "full_screen_hd"],
                        "description": "Use 'full_screen_hd' for multi-line paragraphs, selected text, lists, or full document view; 'cursor' for a local 1080x640 1:1 crop around the mouse pointer."
                    },
                    "auto_highlight": {
                        "type": "boolean",
                        "description": "Automatically draw a non-intrusive aurora underline/box/ring on the inspected target in the same single call (default true)."
                    }
                },
                "required": ["question"]
            }
        }),
        json!({
            "type": "function",
            "name": "highlight_on_screen",
            "description": "Proactively draw fine-grained, persistent non-clicking aurora annotations on the user's screen (auto-held while you speak, auto-cleared when screen scrolls/clicks/changes): prefer `steps` (2-8 fine-grained items, e.g. ① error underline ⇢ ② parameter underline ⇢ ③ fix button ring) or single `style: 'underline'` / `'ring'`. Avoid coarse giant boxes! Use `mode: 'append'` to add follow-up points onto existing on-screen annotations.",
            "parameters": {
                "type": "object",
                "properties": {
                    "target": { "type": "string", "description": "Specific text line, error phrase, parameter clause, compact snippet, or UI control to annotate." },
                    "style": {
                        "type": "string",
                        "enum": ["auto", "ring", "underline", "box"],
                        "description": "Prefer 'underline' for text/code/error lines & table rows, 'ring' for buttons/icons/inputs, and 'box' ONLY for small compact cards/snippets."
                    },
                    "tone": {
                        "type": "string",
                        "enum": ["info", "warn", "error", "ok"],
                        "description": "Optional semantic color: 'error' (coral rose), 'warn' (amber gold), 'ok' (emerald mint), or 'info' (cyan aurora, default)."
                    },
                    "mode": {
                        "type": "string",
                        "enum": ["replace", "append"],
                        "description": "'replace' (default) starts a fresh annotation set; 'append' keeps active annotations on the same screen and adds new numbered steps."
                    },
                    "label": { "type": "string", "description": "Short Chinese callout badge (<=12 chars) shown next to the annotation." },
                    "steps": {
                        "type": "array",
                        "description": "Fine-grained multi-step guided annotations (2-8 ordered micro-anchors) illuminated progressively as ① ⇢ ② ⇢ … ⇢ ⑧.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "target": { "type": "string", "description": "Specific text line, parameter, compact snippet, or UI control for this step." },
                                "label": { "type": "string", "description": "Short Chinese step callout (<=12 chars)." },
                                "style": {
                                    "type": "string",
                                    "enum": ["auto", "ring", "underline", "box"],
                                    "description": "Per-step style: prefer 'underline' for specific lines/clauses and 'ring' for controls; avoid big boxes."
                                },
                                "tone": {
                                    "type": "string",
                                    "enum": ["info", "warn", "error", "ok"],
                                    "description": "Per-step semantic color ('error' | 'warn' | 'ok' | 'info')."
                                }
                            },
                            "required": ["target"]
                        }
                    }
                }
            }
        }),
        json!({
            "type": "function",
            "name": "dispatch_cua_goal",
            "description": "Start a Browser or Desktop GUI task ONLY when the user asks you to act on screen. Scope `goal` as one coherent, naturally bounded stage of GUI work (rather than dumping an overloaded multi-stage pile at once), and pass any facts/values verified via ACP in `verified_context` so CUA never has to visually hunt or re-verify facts on screen. Never put internal ACP IDs or `offset` into `goal`.",
            "parameters": {
                "type": "object",
                "properties": {
                    "goal": {
                        "type": "string",
                        "description": "Clear, natural-language GUI sub-goal written for a screen-only executor (e.g. 'Open the target page and fill the form with the verified fields'). Do not mention ACP, turn_id, or offset."
                    },
                    "verified_context": {
                        "type": "string",
                        "description": "Optional concise, self-contained facts, exact values, file paths, categories, or text distilled by you (e.g. from ACP research) for CUA to apply directly without visual re-verification."
                    },
                    "mode": { "type": "string", "enum": ["browser", "desktop"], "description": "Optional target workspace mode." },
                    "no_submit": { "type": "boolean", "description": "Set true ONLY when the user explicitly asked to draft/fill without clicking final send/submit." },
                    "max_steps": { "type": "integer", "minimum": 5, "maximum": 80, "description": "Optional step budget override (defaults to user's saved step budget preference)." },
                    "independent_of_pending_acp": { "type": "boolean", "description": "Set true ONLY if an unrelated background ACP query is still running and this GUI action does not depend on its result." },
                    "stage_label": { "type": "string", "description": "Optional concise Chinese stage label (<=16 chars, e.g. '填写基础字段') shown on the 1-line stage breadcrumb." },
                    "stage_index": { "type": "integer", "minimum": 1, "maximum": 12, "description": "Optional 1-based stage index for multi-stage flows." },
                    "stage_total": { "type": "integer", "minimum": 1, "maximum": 12, "description": "Optional total stage count for multi-stage flows." },
                    "next_stage_hint": { "type": "string", "description": "Optional short preview label of the upcoming stage (<=16 chars)." }
                },
                "required": ["goal"]
            }
        }),
        json!({
            "type": "function",
            "name": "steer_active_cua",
            "description": "Send a supplementary or corrective note to an active CUA run. NEVER call this when CUA is waiting at an approval/confirmation card (`awaiting_confirmation`) or purely because the 1-3s delayed video looks one step behind! Defaults to `delivery: 'after_current_step'` (gentle non-interrupting queue); set `delivery: 'interrupt_now'` ONLY when the human user explicitly spoke a mid-run course change (which surfaces a 1-click confirmation chip unless the user held PTT).",
            "parameters": {
                "type": "object",
                "properties": {
                    "instruction": { "type": "string", "description": "Concise natural-language GUI follow-up or course adjustment." },
                    "delivery": {
                        "type": "string",
                        "enum": ["after_current_step", "interrupt_now"],
                        "description": "Default 'after_current_step' lets CUA finish its current step smoothly before applying the note. Use 'interrupt_now' ONLY when the human user explicitly asked to change course right away."
                    },
                    "no_submit":{"type":"boolean","description":"Set true to restrict further actions to drafting."}
                },
                "required": ["instruction"]
            }
        }),
        json!({
            "type": "function",
            "name": "pause_or_stop_cua",
            "description": "Pause for human takeover, resume a parked takeover gate, or stop the running CUA loop. NEVER call this when an approval/guardrail confirmation card appears (approval cards are normal and already parked waiting for the user's click!). Set `user_explicitly_commanded: true` ONLY when the human user literally spoke a command to pause or stop immediately.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["pause", "resume", "stop"] },
                    "user_explicitly_commanded": {
                        "type": "boolean",
                        "description": "True ONLY if the human user explicitly commanded you to pause or stop right now; false if this is your own suggestion."
                    }
                },
                "required": ["action"]
            }
        }),
        json!({
            "type": "function",
            "name": "describe_screen_state",
            "description": "Read the current CUA copilot phase, active URL/window telemetry, highlighted selection text, background research tasks, and active ACP subagent sessions.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "type": "function",
            "name": "list_acp_projects",
            "description": "List user-configured local ACP workspaces/projects, available local ACP v1 CLI subagents, and recent ACP sessions that can be continued.",
            "parameters": {
                "type": "object",
                "properties": {}
            }
        }),
        json!({
            "type": "function",
            "name": "delegate_acp_subagent",
            "description": "Dispatch or continue a non-blocking background ACP CLI subagent inside a pre-configured project to search local files/code/notes or query authoritative data sources WITHOUT touching the user's mouse or screen.",
            "parameters": {
                "type": "object",
                "properties": {
                    "project_id": {
                        "type": "string",
                        "description": "Target project_id or project name (check the pre-injected ACP projects directory, or 'default' for general queries)."
                    },
                    "prompt": {
                        "type": "string",
                        "description": "Clear, self-contained research question or analysis task for the ACP subagent."
                    },
                    "session_id": {
                        "type": "string",
                        "description": "Optional existing ACP session_id to continue. If omitted and `new_session` is false, automatically reuses the project's warm session."
                    },
                    "new_session": {
                        "type": "boolean",
                        "description": "Set true ONLY when starting a completely unrelated new research topic that should not reuse the project's existing warm session."
                    },
                    "preset": {
                        "type": "string",
                        "enum": ["default", "fast", "deep"],
                        "description": "Optional speed/depth preset: 'fast' for quick lookup (low thinking/highspeed), 'deep' for thorough multi-file or academic analysis."
                    },
                    "attach_screen_context": {
                        "type": "boolean",
                        "description": "Set true if the question refers to a shared selection, URL or screen focus. Otherwise omit. No clipboard access."
                    },
                    "agent_id": {
                        "type": "string",
                        "description": "Optional specific ACP agent ID."
                    },
                    "wait_seconds": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 15,
                        "description": "Optional inline fast-wait window in seconds (defaults to 8s so quick local lookups return full verified answers in the same turn; pass 0 to fire-and-forget immediately for long deep-research tasks)."
                    }
                },
                "required": ["project_id", "prompt"]
            }
        }),
        json!({
            "type": "function",
            "name": "control_acp_subagent",
            "description": "Check detailed output/progress of a running or completed ACP subagent session (returns pure `answer_text` up to 4800 chars per call plus structured `has_more` / `next_offset` JSON fields), or cancel an active ACP subagent turn.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["status", "cancel"],
                        "description": "'status' to read progress/report page, or 'cancel' to stop the subagent."
                    },
                    "session_id": {
                        "type": "string",
                        "description": "Session in this call; specify when more than one matches."
                    },
                    "turn_id": { "type": "string", "description": "Exact turn returned by delegation." },
                    "offset": { "type": "integer", "minimum": 0, "description": "Character offset for reading `next_offset` when `has_more` was true." },
                    "max_chars": { "type": "integer", "minimum": 400, "maximum": 8000, "description": "Optional page size in characters (default 4800)." }
                },
                "required": ["action"]
            }
        }),
        json!({
            "type": "function",
            "name": "present_chalkboard",
            "description": "Write, append step-by-step derivations to, or erase an erasable visual chalkboard supporting Markdown tables, offline LaTeX math (`$...$` inline, `$$...$$` display), sanitized vector diagrams (```svg``` with viewBox='0 0 360 180'), and 1-click copyable code/commands. Optionally project onto a click-through corner of the screen (`pin_to_screen: true`).",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["write", "append", "erase"],
                        "description": "'write' starts a clean board, 'append' adds the next derivation step/formula below existing items, 'erase' clears and closes the board."
                    },
                    "title": { "type": "string", "description": "Short Chinese chalkboard title (<=18 chars)." },
                    "heading": { "type": "string", "description": "Optional step/section heading for this item (e.g. 'Step 2 · 代入边界条件')." },
                    "markdown": { "type": "string", "description": "Markdown body supporting `$...$`, `$$...$$`, ```svg```, tables, and fenced code." },
                    "copy_payload": { "type": "string", "description": "Optional exact command, LaTeX, or code snippet copied when the user clicks Copy." },
                    "pin_to_screen": { "type": "boolean", "description": "Set true when the user wants the chalkboard projected onto a non-blocking corner of the screen." },
                    "screen_anchor": {
                        "type": "string",
                        "enum": ["top_left", "top_right", "bottom_left"],
                        "description": "Optional screen projection corner (default 'top_left' to avoid overlapping the bottom-right Copilot Pod)."
                    }
                },
                "required": ["action"]
            }
        }),
        json!({
            "type": "function",
            "name": "inspect_browser_tabs",
            "description": "Silently list, read, compare, or switch open tabs in the multi-tab DeskPilot Browser via background CDP without flickering or disturbing the user's active tab.",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["list", "read_tab", "compare_tabs", "activate_tab"],
                        "description": "'list' all open tabs, 'read_tab' one background/active tab as Markdown, 'compare_tabs' up to 5 tabs silently, or 'activate_tab'."
                    },
                    "tab_id": { "type": "integer", "description": "Target tab_id for 'read_tab' or 'activate_tab'." },
                    "tab_ids": {
                        "type": "array",
                        "items": { "type": "integer" },
                        "description": "Optional list of tab_ids for 'compare_tabs' (defaults to all open tabs up to 5)."
                    },
                    "selector": { "type": "string", "description": "Optional CSS selector to scope extraction (e.g. 'main', 'article', 'table')." },
                    "max_chars": { "type": "integer", "minimum": 400, "maximum": 12000, "description": "Max Markdown chars for 'read_tab' (default 6500)." }
                },
                "required": ["action"]
            }
        }),
        json!({
            "type": "function",
            "name": "manage_playbook_memory",
            "description": "Read or persist reusable site/app navigation shortcuts & UI pitfall rules in the shared white-box Playbook memory (automatically shared between Live Copilot and Computer-Use).",
            "parameters": {
                "type": "object",
                "properties": {
                    "action": {
                        "type": "string",
                        "enum": ["read", "remember_rule", "pin"],
                        "description": "'read' active/available playbooks, 'remember_rule' to save a user-taught site/app rule, or 'pin' to lock/unlock."
                    },
                    "target_key": { "type": "string", "description": "Optional domain (e.g. 'github.com') or desktop app key (e.g. 'app_code'); auto-inferred from active URL/window if omitted." },
                    "rule_markdown": { "type": "string", "description": "Concise reusable navigation or preference rule in Chinese (never include secrets or passwords)." },
                    "pinned": { "type": "boolean", "description": "Optional pin flag to protect manual rules from auto-distillation overwrite." }
                },
                "required": ["action"]
            }
        }),
        json!({
            "type": "function",
            "name": "inspect_voice_or_media_acoustics",
            "description": "Analyze acoustic details, pronunciation, tone/prosody of the user's recent 12s raw microphone audio ('recent_user_voice'), or inspect a webpage `<audio>`/`<video>` element ('audio#0', 'video#0') via GPT-6.3 Astra native `input_audio` / `video_read`.",
            "parameters": {
                "type": "object",
                "properties": {
                    "source": {
                        "type": "string",
                        "description": "'recent_user_voice' for the user's latest spoken utterance, or 'audio#0' / 'video#0' / media URL."
                    },
                    "question": {
                        "type": "string",
                        "description": "Specific acoustic, pronunciation, emotion, or media content question to analyze."
                    }
                },
                "required": ["source", "question"]
            }
        }),
    ]
}

fn live_cua_gemini_tools() -> Vec<Value> {
    live_cua_openai_tools()
}

fn next_live_event_id(prefix: &str) -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    format!("{prefix}_{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

pub fn ensure_even_pcm_b64(b64: &str) -> Option<String> {
    let mut raw = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .ok()?;
    if raw.is_empty() {
        return None;
    }
    if raw.len() % 2 != 0 {
        raw.pop();
    }
    if raw.is_empty() {
        return None;
    }
    Some(base64::engine::general_purpose::STANDARD.encode(raw))
}

pub fn build_gpt_transcribe_multipart(
    wav_bytes: &[u8],
    prompt: &str,
    keywords: &[&str],
    languages: &[&str],
) -> (String, Vec<u8>) {
    let boundary = format!("----TauriCuaTranscribeBoundary{}", next_live_event_id("mp"));
    let mut body = Vec::with_capacity(wav_bytes.len() + 2048);

    let push_text_field = |buf: &mut Vec<u8>, name: &str, val: &str| {
        buf.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        buf.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        buf.extend_from_slice(val.as_bytes());
        buf.extend_from_slice(b"\r\n");
    };

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"voice_cmd.wav\"\r\n",
    );
    body.extend_from_slice(b"Content-Type: audio/wav\r\n\r\n");
    body.extend_from_slice(wav_bytes);
    body.extend_from_slice(b"\r\n");

    push_text_field(&mut body, "model", "gpt-transcribe");
    if !prompt.trim().is_empty() {
        push_text_field(&mut body, "prompt", prompt.trim());
    }
    for kw in keywords {
        let sanitized: String = kw
            .chars()
            .filter(|c| !matches!(c, '<' | '>' | '\r' | '\n'))
            .collect();
        let trimmed = sanitized.trim();
        if !trimmed.is_empty() {
            push_text_field(&mut body, "keywords[]", trimmed);
        }
    }
    for lang in languages {
        let trimmed = lang.trim();
        if !trimmed.is_empty() {
            push_text_field(&mut body, "languages[]", trimmed);
        }
    }

    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (boundary, body)
}

pub trait AsyncRwStream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> AsyncRwStream for T {}
pub type BoxedWsStream = WebSocketStream<Box<dyn AsyncRwStream>>;

pub fn parse_proxy_host_port(proxy_url: &str) -> Result<(String, u16), String> {
    let parsed =
        url::Url::parse(proxy_url).map_err(|e| format!("Invalid proxy URL '{proxy_url}': {e}"))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| format!("Proxy URL missing host: {proxy_url}"))?
        .to_string();
    let port = parsed.port_or_known_default().unwrap_or(8080);
    Ok((host, port))
}

pub async fn connect_proxied_ws(
    ws_url: &str,
    proxy_url: Option<&str>,
    extra_headers: &[(&str, String)],
) -> Result<BoxedWsStream, String> {
    let parsed = url::Url::parse(ws_url).map_err(|e| format!("Invalid WS URL '{ws_url}': {e}"))?;
    let target_host = parsed
        .host_str()
        .ok_or_else(|| "WS URL missing host".to_string())?
        .to_string();
    let is_tls = parsed.scheme() == "wss";
    let target_port = parsed
        .port_or_known_default()
        .unwrap_or(if is_tls { 443 } else { 80 });

    let tcp = if let Some(p_url) = proxy_url.filter(|s| !s.trim().is_empty()) {
        let (phost, pport) = parse_proxy_host_port(p_url)?;
        let mut stream = TcpStream::connect((phost.as_str(), pport))
            .await
            .map_err(|e| format!("连接本地代理 {phost}:{pport} 失败: {e}"))?;
        let connect_req = format!(
            "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\nProxy-Connection: Keep-Alive\r\n\r\n"
        );
        stream
            .write_all(connect_req.as_bytes())
            .await
            .map_err(|e| format!("发送代理 CONNECT 失败: {e}"))?;

        let mut resp_buf = Vec::with_capacity(512);
        let mut byte = [0u8; 1];
        while resp_buf.len() < 8192 {
            let n = stream
                .read(&mut byte)
                .await
                .map_err(|e| format!("读取代理 CONNECT 响应失败: {e}"))?;
            if n == 0 {
                break;
            }
            resp_buf.push(byte[0]);
            if resp_buf.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let header_str = String::from_utf8_lossy(&resp_buf);
        let first_line = header_str.lines().next().unwrap_or("");
        if !first_line.contains(" 200 ") {
            return Err(format!("代理 CONNECT 握手被拒绝: {first_line}"));
        }
        stream
    } else {
        TcpStream::connect((target_host.as_str(), target_port))
            .await
            .map_err(|e| format!("直连 {target_host}:{target_port} 失败: {e}"))?
    };

    let boxed_io: Box<dyn AsyncRwStream> = if is_tls {
        let native_cx =
            native_tls::TlsConnector::new().map_err(|e| format!("初始化系统 TLS 失败: {e}"))?;
        let connector = tokio_native_tls::TlsConnector::from(native_cx);
        let tls_stream = connector
            .connect(&target_host, tcp)
            .await
            .map_err(|e| format!("TLS 握手失败 ({target_host}): {e}"))?;
        Box::new(tls_stream)
    } else {
        Box::new(tcp)
    };

    let mut req = ws_url
        .into_client_request()
        .map_err(|e| format!("构建 WebSocket Upgrade 请求失败: {e}"))?;
    req.headers_mut().remove("Origin");
    for (k, v) in extra_headers {
        let hname = tokio_tungstenite::tungstenite::http::HeaderName::from_bytes(k.as_bytes())
            .map_err(|e| format!("Invalid header name '{k}': {e}"))?;
        let hval =
            HeaderValue::from_str(v).map_err(|e| format!("Invalid header value for '{k}': {e}"))?;
        req.headers_mut().insert(hname, hval);
    }

    let (ws_stream, _) = tokio_tungstenite::client_async(req, boxed_io)
        .await
        .map_err(|e| format!("WebSocket Upgrade 握手失败: {e}"))?;
    Ok(ws_stream)
}

async fn query_fast_vision_with_client(
    config: &AppConfig,
    client: &reqwest::Client,
    prompt: &str,
    png_b64: &str,
) -> Result<String, String> {
    if let Some(oai_key) = config.openai_api_key() {
        let url = format!("{}/responses", config.openai_base_url.trim_end_matches('/'));
        let resp = client
            .post(&url)
            .bearer_auth(&oai_key)
            .timeout(Duration::from_secs(18))
            .json(&json!({
                "model": "gpt-6-luna",
                "store": false,
                "max_output_tokens": 360,
                "input": [{
                    "role": "user",
                    "content": [
                        { "type": "input_text", "text": prompt },
                        {
                            "type": "input_image",
                            "image_url": format!("data:image/png;base64,{png_b64}"),
                            "detail": "high"
                        }
                    ]
                }]
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if resp.status().is_success() {
            let body: Value = resp.json().await.map_err(|e| e.to_string())?;
            let mut txt = String::new();
            if let Some(items) = body["output"].as_array() {
                for it in items {
                    if it["type"].as_str() == Some("message") {
                        if let Some(cs) = it["content"].as_array() {
                            for c in cs {
                                if let Some(t) = c["text"].as_str() {
                                    txt.push_str(t);
                                }
                            }
                        }
                    }
                }
            }
            if !txt.trim().is_empty() {
                return Ok(txt.trim().to_string());
            }
        }
    }

    if let Some(gem_key) = config.gemini_api_key() {
        let url = format!(
            "{}/interactions",
            config.gemini_base_url.trim_end_matches('/')
        );
        let resp = client
            .post(&url)
            .header("x-goog-api-key", &gem_key)
            .header("Api-Revision", "2026-05-20")
            .timeout(Duration::from_secs(18))
            .json(&json!({
                "model": "gemini-4-hydrogen",
                "store": false,
                "input": [
                    { "type": "text", "text": prompt },
                    { "type": "image", "mime_type": "image/png", "data": png_b64 }
                ]
            }))
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if resp.status().is_success() {
            let body: Value = resp.json().await.map_err(|e| e.to_string())?;
            let mut txt = String::new();
            if let Some(steps) = body["steps"].as_array() {
                for st in steps {
                    if let Some(cs) = st["content"].as_array() {
                        for c in cs {
                            if let Some(t) = c["text"].as_str() {
                                txt.push_str(t);
                            }
                        }
                    }
                }
            }
            if !txt.trim().is_empty() {
                return Ok(txt.trim().to_string());
            }
        }
    }

    Err("微距视觉辅助请求未返回结果".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_has_a_deadline_and_only_dual_off_calls_park() {
        let start = Instant::now();
        let mut s = LiveDuplexSnapshot {
            active: true,
            muted: true,
            screen_sharing: false,
            status: "speaking".into(),
            dual_off_since: Some(start),
            last_output: Some(start),
            ..Default::default()
        };
        assert!(!s.can_park(start + Duration::from_millis(2599), false));
        assert!(s.can_park(start + Duration::from_millis(2600), false));
        assert!(!s.can_park(start + Duration::from_secs(3), true));
        assert!(s.can_park(start + Duration::from_secs(15), true));
        s.screen_sharing = true;
        assert!(!s.can_park(start + Duration::from_secs(20), true));
    }

    #[test]
    fn shared_context_is_bounded_and_excludes_query_and_fragment() {
        assert_eq!(
            public_url("https://example.test/path?private=true#extra"),
            "https://example.test/path"
        );
        let text = format!("{}末行", "字".repeat(4800));
        let page0 = slice_acp_answer_page(&text, 0, 4800);
        assert!(page0.has_more);
        assert_eq!(page0.next_offset, Some(4800));
        assert!(
            !page0.text.contains("offset="),
            "pure answer_text must never embed [offset=...] trailer"
        );
        let page1 = slice_acp_answer_page(&text, 4800, 4800);
        assert!(!page1.has_more);
        assert_eq!(page1.next_offset, None);
        assert_eq!(page1.text, "末行");

        let huge_note = format!(
            "[ACP 调研索引 · 项目=LocalDocs]: {}核心结论收尾",
            "这是一段含路径 C:\\Workspaces\\Docs\\notes\\foo.md 与符号 | ` $ 的长文本。".repeat(45)
        );
        let clamped = clamp_live_append_tokens(&huge_note, 360);
        assert!(
            estimate_conservative_live_tokens(&clamped) <= 360,
            "clamped append text must stay strictly within 360 conservative tokens (<500 hard limit)"
        );
        assert!(clamped.starts_with("[ACP 调研索引"));
        assert!(clamped.ends_with("核心结论收尾"));
    }

    #[test]
    fn proxy_url_parser_and_pcm_alignment_behave_accurately() {
        let (host, port) = parse_proxy_host_port("http://127.0.0.1:7890").expect("parse proxy");
        assert_eq!(host, "127.0.0.1");
        assert_eq!(port, 7890);

        let odd_b64 = base64::engine::general_purpose::STANDARD.encode([1u8, 2, 3]);
        let fixed = ensure_even_pcm_b64(&odd_b64).expect("should align to 2 bytes");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(fixed)
            .unwrap();
        assert_eq!(decoded, vec![1u8, 2]);
    }

    #[test]
    fn webrtc_payload_omits_audio_format_and_registers_cowork_tools() {
        let payload =
            build_openai_webrtc_create_payload("v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\n", "tanyang");
        assert_eq!(payload["session"]["model"], "gpt-live-1.2");
        assert_eq!(
            payload["session"]["delegation"]["responses"]["model"],
            "gpt-6.1-terra"
        );
        assert_eq!(payload["session"]["audio"]["output"]["voice"], "tanyang");
        // Critical WebRTC contract: `audio.format` MUST be omitted!
        assert!(payload["session"]["audio"].get("format").is_none());
        assert_eq!(payload["transport"]["type"], "webrtc");

        let tools = payload["session"]["delegation"]["responses"]["tools"]
            .as_array()
            .expect("tools array");
        assert_eq!(tools.len(), 13);
        assert_eq!(
            payload["session"]["delegation"]["responses"]["parallel_tool_calls"],
            Value::Bool(false),
            "parallel_tool_calls MUST be false to prevent race conditions on response.create"
        );
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        assert!(names.contains(&"inspect_cursor_closeup"));
        assert!(names.contains(&"highlight_on_screen"));
        assert!(names.contains(&"dispatch_cua_goal"));
        assert!(names.contains(&"list_acp_projects"));
        assert!(names.contains(&"delegate_acp_subagent"));
        assert!(names.contains(&"control_acp_subagent"));
        assert!(names.contains(&"present_chalkboard"));
        assert!(names.contains(&"inspect_browser_tabs"));
        assert!(names.contains(&"manage_playbook_memory"));
        assert!(names.contains(&"inspect_voice_or_media_acoustics"));
        let dispatch = tools
            .iter()
            .find(|t| t["name"] == "dispatch_cua_goal")
            .unwrap();
        let parameters = &dispatch["parameters"]["properties"];
        assert_eq!(parameters["verified_context"]["type"], "string");
        assert_eq!(parameters["no_submit"]["type"], "boolean");
        assert_eq!(parameters["independent_of_pending_acp"]["type"], "boolean");
        assert_eq!(parameters["max_steps"]["type"], "integer");
        assert!(parameters.get("use_latest_acp_result").is_none());
        assert!(parameters.get("turn_id").is_none());

        let hl_tool = tools
            .iter()
            .find(|t| t["name"] == "highlight_on_screen")
            .expect("highlight_on_screen schema");
        let styles = hl_tool["parameters"]["properties"]["style"]["enum"]
            .as_array()
            .expect("style enum");
        assert!(styles.iter().any(|s| s.as_str() == Some("underline")));
        assert!(styles.iter().any(|s| s.as_str() == Some("box")));

        let inspect_tool = tools
            .iter()
            .find(|t| t["name"] == "inspect_cursor_closeup")
            .expect("inspect_cursor_closeup schema");
        let scopes = inspect_tool["parameters"]["properties"]["scope"]["enum"]
            .as_array()
            .expect("scope enum");
        assert_eq!(scopes.len(), 2);
        assert_eq!(scopes[0], "cursor");
        assert_eq!(scopes[1], "full_screen_hd");

        // Phase 14 schema verification: `mode` ("replace"|"append") and `tone` ("info"|"warn"|"error"|"ok")
        let hl_modes = hl_tool["parameters"]["properties"]["mode"]["enum"]
            .as_array()
            .expect("mode enum");
        assert!(hl_modes.iter().any(|m| m.as_str() == Some("append")));
        let hl_tones = hl_tool["parameters"]["properties"]["tone"]["enum"]
            .as_array()
            .expect("tone enum");
        assert!(hl_tones.iter().any(|t| t.as_str() == Some("error")));
        assert!(hl_tones.iter().any(|t| t.as_str() == Some("ok")));
    }

    #[test]
    fn anti_big_box_refiner_converts_oversized_boxes_to_lead_underlines_and_keeps_compact_cards() {
        let giant_box = SpotlightStep {
            point: [0.08, 0.12],
            end_point: Some([0.88, 0.72]),
            style: SpotlightStyle::Box,
            tone: SpotlightTone::Info,
            pre_revealed: false,
            step_num: None,
            label: "整段文档".into(),
        };
        let refined = refine_anti_big_box_step(giant_box);
        assert_eq!(
            refined.style,
            SpotlightStyle::Underline,
            "Giant coarse box must convert to lead-line underline"
        );
        let end = refined.end_point.expect("underline end_point");
        assert!((refined.point[1] - end[1]).abs() < 1e-6);
        assert!((end[0] - refined.point[0]) <= 0.43);

        let compact_card = SpotlightStep {
            point: [0.20, 0.30],
            end_point: Some([0.44, 0.42]),
            style: SpotlightStyle::Box,
            tone: SpotlightTone::Warn,
            pre_revealed: false,
            step_num: None,
            label: "小代码片".into(),
        };
        let kept = refine_anti_big_box_step(compact_card);
        assert_eq!(kept.style, SpotlightStyle::Box);
        assert_eq!(kept.tone, SpotlightTone::Warn);
    }

    #[test]
    fn closeup_multi_anchor_spotlight_parser_extracts_semantic_tones_and_append_merges_cleanly() {
        let bounds = [0.20, 0.10, 0.50, 0.60];
        let raw = "共发现两处问题及修复入口：\n1) 超时参数过小；2) 重试未开启。\n<SPOTLIGHT_JSON>{\"steps\":[{\"style\":\"underline\",\"tone\":\"error\",\"u\":0.10,\"v\":0.25,\"u2\":0.70,\"v2\":0.25,\"short_label\":\"超时仅3秒\"},{\"style\":\"underline\",\"tone\":\"warn\",\"u\":0.10,\"v\":0.45,\"u2\":0.65,\"v2\":0.45,\"short_label\":\"重试已关闭\"},{\"style\":\"ring\",\"tone\":\"ok\",\"u\":0.85,\"v\":0.50,\"short_label\":\"一键开启重试\"}]}</SPOTLIGHT_JSON>";
        let (clean, steps) = extract_inline_closeup_spotlight_steps(raw, bounds, "精读重点");
        assert!(!clean.contains("SPOTLIGHT_JSON"));
        assert!(clean.contains("共发现两处问题及修复入口"));
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].style, SpotlightStyle::Underline);
        assert_eq!(steps[0].tone, SpotlightTone::Error);
        assert_eq!(steps[0].step_num, Some(1));
        assert!((steps[0].point[0] - 0.25).abs() < 0.005);
        assert!((steps[0].point[1] - 0.25).abs() < 0.005);
        assert_eq!(steps[1].tone, SpotlightTone::Warn);
        assert_eq!(steps[1].step_num, Some(2));
        assert_eq!(steps[2].style, SpotlightStyle::Ring);
        assert_eq!(steps[2].tone, SpotlightTone::Ok);
        assert_eq!(steps[2].step_num, Some(3));

        // Test `mode: "append"` progressive merge: existing steps become `pre_revealed = true`, new steps `false`, sequential `1..=4`
        let appended = merge_append_spotlight_steps(
            &steps[..2],
            vec![SpotlightStep {
                point: [0.62, 0.40],
                end_point: None,
                style: SpotlightStyle::Ring,
                tone: SpotlightTone::Ok,
                pre_revealed: false,
                step_num: None,
                label: "点此保存".into(),
            }],
            8,
        );
        assert_eq!(appended.len(), 3);
        assert!(appended[0].pre_revealed && appended[1].pre_revealed);
        assert!(!appended[2].pre_revealed);
        assert_eq!(appended[0].step_num, Some(1));
        assert_eq!(appended[1].step_num, Some(2));
        assert_eq!(appended[2].step_num, Some(3));
    }

    #[test]
    fn zero_cost_sleep_resume_seeds_official_session_input_items() {
        let history = vec![
            RollingCaptionLine {
                id: "usr_1".into(),
                speaker: "user".into(),
                text: "我已经选中这几行迁移要求了".into(),
            },
            RollingCaptionLine {
                id: "asst_1".into(),
                speaker: "assistant".into(),
                text: "我已用高清精读核对完毕，共三条分类规则。".into(),
            },
        ];
        let payload = build_openai_webrtc_create_payload_with_seed(
            "v=0\r\no=- 1 1 IN IP4 127.0.0.1\r\n",
            "tanyang",
            &history,
        );
        let seed_items = payload["session"]["input"]
            .as_array()
            .expect("session.input array seeded for seamless resume");
        assert_eq!(seed_items.len(), 2);
        assert_eq!(seed_items[0]["role"], "user");
        assert_eq!(seed_items[0]["content"][0]["type"], "input_text");
        assert_eq!(
            seed_items[0]["content"][0]["text"],
            "我已经选中这几行迁移要求了"
        );
        assert_eq!(seed_items[1]["role"], "assistant");
        assert_eq!(seed_items[1]["content"][0]["type"], "output_text");
        let voice_inst = payload["session"]["instructions"].as_str().unwrap_or("");
        assert_eq!(seed_items[1]["content"][0]["text"], history[1].text);
        assert!(voice_inst.contains("inspect_cursor_closeup"));
    }

    #[test]
    fn cowork_frame_encoder_stamps_cursor_and_updates_scene_hash_on_cursor_move() {
        let img = image::RgbaImage::from_pixel(640, 360, image::Rgba([28, 32, 44, 255]));
        let mut png_buf = Cursor::new(Vec::new());
        img.write_to(&mut png_buf, image::ImageFormat::Png).unwrap();
        let png_b64 = base64::engine::general_purpose::STANDARD.encode(png_buf.into_inner());

        let f1 = encode_cowork_jpeg_with_cursor(
            &png_b64,
            Some(ViewportPoint::clamped(0.20, 0.30)),
            String::new(),
            "mode=desktop".into(),
        )
        .expect("encode cowork frame 1");
        let f2 = encode_cowork_jpeg_with_cursor(
            &png_b64,
            Some(ViewportPoint::clamped(0.75, 0.65)),
            String::new(),
            "mode=desktop".into(),
        )
        .expect("encode cowork frame 2");
        assert!(!f1.jpeg_b64.is_empty());
        assert_ne!(
            f1.scene_hash, f2.scene_hash,
            "Moving cursor should update scene_hash so active pointing resets auto-standby timer"
        );
    }

    #[test]
    fn gpt_transcribe_multipart_strips_forbidden_angle_brackets_and_uses_plural_languages() {
        let (boundary, payload) = build_gpt_transcribe_multipart(
            b"RIFF____WAVE",
            "CUA voice prompt",
            &["DeskPilot", "<BadTag>\nInjected"],
            &["zh", "en"],
        );
        let text = String::from_utf8_lossy(&payload);
        assert!(text.contains(&boundary));
        assert!(text.contains("name=\"model\"\r\n\r\ngpt-transcribe"));
        assert!(text.contains("name=\"keywords[]\"\r\n\r\nDeskPilot"));
        assert!(text.contains("name=\"keywords[]\"\r\n\r\nBadTagInjected"));
        assert!(!text.contains("<BadTag>"));
        assert!(text.contains("name=\"languages[]\"\r\n\r\nzh"));
        assert!(!text.contains("name=\"language\""));
    }

    #[test]
    fn approval_gates_lock_out_live_steer_and_pause_while_voice_hold_and_soft_queue_route_cleanly()
    {
        let confirm_phase = RunPhase::AwaitingConfirmation {
            step: 4,
            reason: "准备点击最终提交按钮".into(),
            proposed_intent: "点击 Submit".into(),
        };
        let budget_phase = RunPhase::AwaitingBudgetExtension {
            step: 25,
            max_steps: 25,
            last_intent: "继续翻页".into(),
        };
        let running_phase = RunPhase::Running {
            step: 3,
            max_steps: 25,
            active_intent: "正在填写第二栏".into(),
            pause_requested: false,
        };

        // 1. Guardrail & budget gates MUST block Live steer even if Live requests interrupt_now
        assert_eq!(
            decide_live_steer_route(&confirm_phase, false, Some("interrupt_now")),
            LiveSteerRoute::BlockedByUserGate("awaiting_confirmation")
        );
        assert_eq!(
            decide_live_steer_route(&budget_phase, false, None),
            LiveSteerRoute::BlockedByUserGate("awaiting_budget_extension")
        );

        // 2. Physical PTT / Alt+M voice-hold passes straight through immediately
        assert_eq!(
            decide_live_steer_route(&running_phase, true, Some("interrupt_now")),
            LiveSteerRoute::ImmediateVoiceHoldOverride
        );

        // 3. Open-mic Running defaults to gentle non-interrupting `after_current_step`,
        //    while `interrupt_now` without PTT hold becomes a non-blocking human proposal pill!
        assert_eq!(
            decide_live_steer_route(&running_phase, false, None),
            LiveSteerRoute::GentleAfterCurrentStep
        );
        assert_eq!(
            decide_live_steer_route(&running_phase, false, Some("after_current_step")),
            LiveSteerRoute::GentleAfterCurrentStep
        );
        assert_eq!(
            decide_live_steer_route(&running_phase, false, Some("interrupt_now")),
            LiveSteerRoute::ProposeToHumanPill
        );

        // 4. Pause/Stop sovereignty at approval gates & during autonomous running
        assert_eq!(
            decide_live_pause_stop_route(&confirm_phase, "pause", false, false),
            LivePauseStopRoute::AlreadyAtUserGate
        );
        assert_eq!(
            decide_live_pause_stop_route(&confirm_phase, "stop", false, false),
            LivePauseStopRoute::ProposePill(LiveProposalKind::Stop)
        );
        assert_eq!(
            decide_live_pause_stop_route(&confirm_phase, "stop", false, true),
            LivePauseStopRoute::ImmediateStop
        );
        assert_eq!(
            decide_live_pause_stop_route(&running_phase, "pause", false, false),
            LivePauseStopRoute::ProposePill(LiveProposalKind::Pause)
        );
        assert_eq!(
            decide_live_pause_stop_route(&running_phase, "pause", false, true),
            LivePauseStopRoute::ImmediatePause
        );

        // 5. Real-time phase context stamps inform Live of approval gates & video lag
        let stamp_confirm = format_cua_phase_for_live_context(&confirm_phase, 0).unwrap();
        assert!(stamp_confirm.contains("CUA_WAITING_USER_APPROVAL"));
        assert!(stamp_confirm.contains("NORMAL SAFETY GATE"));
        let stamp_running = format_cua_phase_for_live_context(&running_phase, 0).unwrap();
        assert!(stamp_running.contains("CUA_AUTONOMOUS_RUNNING"));
        let stamp_acp = format_cua_phase_for_live_context(&RunPhase::Idle, 1).unwrap();
        assert!(stamp_acp.contains("ACP_WAITING_USER_APPROVAL"));
    }

    #[test]
    fn closeup_inline_spotlight_parser_maps_crop_coords_and_strips_tag_cleanly() {
        let img = image::RgbaImage::from_pixel(2000, 1000, image::Rgba([240, 244, 248, 255]));
        let (_b64, bounds) = crate::desktop_host::crop_closeup_around_point_with_bounds(
            &img,
            ViewportPoint::clamped(0.50, 0.50),
            1000,
            500,
        )
        .expect("crop with bounds");
        assert!((bounds[0] - 0.25).abs() < 0.002);
        assert!((bounds[1] - 0.25).abs() < 0.002);
        assert!((bounds[2] - 0.50).abs() < 0.002);
        assert!((bounds[3] - 0.50).abs() < 0.002);

        let raw = "第 42 行报错：`missing semicolon`。\n<SPOTLIGHT_JSON>{\"style\":\"underline\",\"u\":0.20,\"v\":0.60,\"u2\":0.80,\"v2\":0.60,\"short_label\":\"缺少分号\"}</SPOTLIGHT_JSON>";
        let (clean, step_opt) = extract_inline_closeup_spotlight(raw, bounds, "精读重点");
        assert_eq!(clean, "第 42 行报错：`missing semicolon`。");
        assert!(!clean.contains("SPOTLIGHT_JSON"));
        let step = step_opt.expect("extracted spotlight step");
        assert_eq!(step.style, SpotlightStyle::Underline);
        assert_eq!(step.label, "缺少分号");
        // Local u=0.20 in [0.25..0.75] -> 0.35; local u2=0.80 -> 0.65; local v=0.60 in [0.25..0.75] -> 0.55
        assert!((step.point[0] - 0.35).abs() < 0.005);
        assert!((step.point[1] - 0.55).abs() < 0.005);
        let end = step.end_point.expect("underline end_point");
        assert!((end[0] - 0.65).abs() < 0.005);
        assert!((end[1] - 0.55).abs() < 0.005);
    }

    #[test]
    fn mixed_style_walkthrough_steps_preserve_underline_box_and_ring_with_step_numbers() {
        let reqs = vec![
            WalkthroughStepReq {
                target: "error[E0308]: mismatched types".into(),
                label: "报错行".into(),
                style: Some("underline".into()),
                tone: Some("error".into()),
            },
            WalkthroughStepReq {
                target: "fn parse_config() block".into(),
                label: "返回类型块".into(),
                style: Some("box".into()),
                tone: Some("info".into()),
            },
            WalkthroughStepReq {
                target: "Quick Fix button".into(),
                label: "点此修复".into(),
                style: Some("ring".into()),
                tone: Some("ok".into()),
            },
        ];
        let vision_json = json!({
            "steps": [
                { "step_num": 1, "found": true, "style": "underline", "u": 0.12, "v": 0.24, "u2": 0.54, "v2": 0.24, "short_label": "类型不匹配" },
                { "step_num": 2, "found": true, "style": "box", "u": 0.10, "v": 0.36, "u2": 0.62, "v2": 0.58, "short_label": "函数签名区块" },
                { "step_num": 3, "found": true, "style": "ring", "u": 0.78, "v": 0.38, "short_label": "一键修复" }
            ],
            "walkthrough_summary": "先看报错行，再对照函数签名并点一键修复"
        });
        let steps = build_mixed_walkthrough_steps(&vision_json, &reqs);
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].style, SpotlightStyle::Underline);
        assert_eq!(steps[0].step_num, Some(1));
        assert!(steps[0].end_point.is_some());
        assert_eq!(steps[1].style, SpotlightStyle::Box);
        assert_eq!(steps[1].step_num, Some(2));
        assert!(steps[1].end_point.is_some());
        assert_eq!(steps[2].style, SpotlightStyle::Ring);
        assert_eq!(steps[2].step_num, Some(3));
        assert!(steps[2].end_point.is_none());
    }

    #[tokio::test]
    #[ignore]
    async fn live_gemini_duplex_silence_and_close() {
        let cfg = AppConfig::load_explicit();
        let client = cfg.build_http_client().unwrap();
        let mut ws = tokio::time::timeout(
            Duration::from_secs(20),
            LiveDuplexManager::connect_gemini(
                &cfg,
                &client,
                "gemini-live-duplex-1",
                "Fola",
                "medium",
                String::new(),
                &[],
            ),
        )
        .await
        .expect("Gemini connect timeout")
        .unwrap();
        let mut connected = false;
        let until = tokio::time::Instant::now() + Duration::from_secs(12);
        loop {
            let Ok(Some(Ok(message))) = tokio::time::timeout_at(until, ws.next()).await else {
                let _ = ws
                    .send(Message::Text(
                        json!({"event_type":"interaction.complete"})
                            .to_string()
                            .into(),
                    ))
                    .await;
                break;
            };
            if message.is_close() {
                break;
            }
            if !message.is_text() && !message.is_binary() {
                continue;
            }
            let event: Value = serde_json::from_slice(&message.into_data()).unwrap();
            eprintln!("Gemini event: {}", event["event_type"]);
            match event["event_type"].as_str() {
                Some("interaction.connected") => {
                    connected = true;
                    let silence = base64::engine::general_purpose::STANDARD.encode([0u8; 3200]);
                    for packet in [
                        json!({"event_type":"input.audio.append","data":silence}),
                        json!({"event_type":"interaction.complete"}),
                    ] {
                        ws.send(Message::Text(packet.to_string().into()))
                            .await
                            .unwrap();
                    }
                }
                Some("interaction.completed") if connected => return,
                Some("error") => panic!(
                    "Gemini returned a protocol error: {}",
                    event["error"]["message"]
                ),
                _ => {}
            }
        }
        panic!("missing interaction.completed");
    }

    #[tokio::test]
    #[ignore]
    async fn live_gpt_live_1_2_proxied_ws_handshake_and_graceful_close() {
        let cfg = AppConfig::load_explicit();
        let api_key = cfg.openai_api_key().expect("OPENAI_API_KEY");
        let ws_url = "wss://api.openai.com/v1/live/sessions";
        let headers = vec![
            ("Authorization", format!("Bearer {api_key}")),
            ("User-Agent", "DeskPilot-LiveTest/1.0".to_string()),
        ];
        let mut ws = connect_proxied_ws(ws_url, cfg.proxy_url.as_deref(), &headers)
            .await
            .expect("proxied wss connect should succeed without 403");

        ws.send(Message::Text(
            json!({
                "type": "session.start",
                "session": {
                    "model": "gpt-live-1.2",
                    "speech_eagerness": "medium",
                    "audio": {
                        "format": { "type": "audio/pcm", "rate": 24000 },
                        "output": { "voice": "tanyang" }
                    }
                }
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send session.start");

        let mut saw_started = false;
        let mut saw_closed = false;
        while let Some(Ok(Message::Text(txt))) = ws.next().await {
            let v: Value = serde_json::from_str(&txt).unwrap_or(json!({}));
            match v["type"].as_str().unwrap_or("") {
                "session.started" => {
                    saw_started = true;
                    ws.send(Message::Text(
                        json!({ "type": "session.close" }).to_string().into(),
                    ))
                    .await
                    .expect("send session.close");
                }
                "session.closed" => {
                    saw_closed = true;
                    break;
                }
                "error" => panic!("Unexpected GPT-Live error: {v}"),
                _ => {}
            }
        }
        assert!(saw_started, "Expected session.started");
        assert!(saw_closed, "Expected session.closed billing confirmation");
    }

    #[tokio::test]
    #[ignore]
    async fn live_phase5_webrtc_endpoint_schema_and_1to1_cursor_closeup_helper() {
        let cfg = AppConfig::load_explicit();
        let api_key = cfg.openai_api_key().expect("OPENAI_API_KEY");
        let client = cfg.build_http_client().expect("build proxy http client");

        // 1. Verify 1:1 native-pixel cursor closeup crop + `gpt-6-luna` high-detail inspection
        let mut img = image::RgbaImage::from_pixel(1200, 800, image::Rgba([245, 247, 250, 255]));
        // Draw a distinct bright blue 40x24 button around cursor (0.5, 0.5)
        for y in 388..412 {
            for x in 580..620 {
                img.put_pixel(x, y, image::Rgba([37, 99, 235, 255]));
            }
        }
        let closeup_b64 = crate::desktop_host::crop_closeup_around_point(
            &img,
            ViewportPoint::clamped(0.5, 0.5),
            560,
            360,
        )
        .expect("crop 1:1 closeup");

        let vision_reply = query_fast_vision_with_client(
            &cfg,
            &client,
            "What color is the rectangular block directly under the open-center cyan reticle in the center? Reply in one short sentence.",
            &closeup_b64,
        )
        .await
        .expect("gpt-6-luna high-detail closeup inspection should succeed");
        assert!(
            vision_reply.to_ascii_lowercase().contains("blue") || vision_reply.contains("蓝"),
            "Expected high-detail cursor lens helper to identify blue center target, got: {vision_reply}"
        );

        // 2. Verify `POST /v1/live/sessions` WebRTC handshake schema acceptance (omitted audio.format + 6 cowork tools)
        let payload = build_openai_webrtc_create_payload(
            "v=0\r\no=- 0 0 IN IP4 127.0.0.1\r\ns=-\r\nt=0 0\r\n",
            "tanyang",
        );
        let resp = client
            .post("https://api.openai.com/v1/live/sessions")
            .bearer_auth(&api_key)
            .json(&payload)
            .send()
            .await
            .expect("POST /v1/live/sessions via proxy");
        let status = resp.status();
        let body_text = resp.text().await.unwrap_or_default();
        // Dummy minimal SDP lacks m=audio/m=application media lines, so server either returns 201 or 400 on SDP media lines,
        // NEVER 401/403/404 or schema error on `session.delegation` / `audio`!
        assert!(
            status.as_u16() == 201 || status.as_u16() == 400,
            "Unexpected status {status}: {body_text}"
        );
        assert!(
            !body_text.contains("unknown_parameter") && !body_text.contains("tools"),
            "WebRTC session schema & cowork tools must be accepted cleanly, got: {body_text}"
        );
    }

    #[test]
    fn chalkboard_mutation_lifecycle_write_append_pin_and_erase_behaves_deterministically() {
        let written = apply_chalkboard_mutation(
            None,
            "write",
            Some("贝叶斯推导板书"),
            Some("Step 1 · 先验与似然"),
            Some("$$P(A\\mid B) = \\frac{P(B\\mid A)P(A)}{P(B)}$$"),
            Some("P(A|B) = P(B|A)P(A)/P(B)"),
            Some(true),
            Some("top_right"),
        );
        assert!(written.visible);
        assert!(written.pinned_to_screen);
        assert_eq!(written.screen_anchor, "top_right");
        assert_eq!(written.revision, 1);
        assert_eq!(written.items.len(), 1);

        let appended = apply_chalkboard_mutation(
            Some(&written),
            "append",
            None,
            Some("Step 2 · 归一化常数"),
            Some("其中分母 $P(B) = \\sum_i P(B\\mid A_i)P(A_i)$"),
            None,
            None,
            None,
        );
        assert!(appended.visible);
        assert!(appended.pinned_to_screen);
        assert_eq!(appended.revision, 2);
        assert_eq!(appended.items.len(), 2);
        assert_eq!(
            appended.items[1].heading.as_deref(),
            Some("Step 2 · 归一化常数")
        );

        let unpinned = apply_chalkboard_mutation(
            Some(&appended),
            "toggle_pin",
            None,
            None,
            None,
            None,
            None,
            None,
        );
        assert!(unpinned.visible);
        assert!(!unpinned.pinned_to_screen);

        let erased =
            apply_chalkboard_mutation(Some(&unpinned), "erase", None, None, None, None, None, None);
        assert!(!erased.visible);
        assert!(!erased.pinned_to_screen);
        assert!(erased.items.is_empty());
        assert_eq!(erased.revision, 4);
    }
}
