use crate::async_sidecar::{AsyncSidecarManager, BackgroundTaskInfo, SidecarChangeCallback};
use crate::auto_gear::{AutoAdaptation, AutoGearController};
use crate::browser_host::{
    animate_omnibox_and_navigate, capture_browser_observation,
    dismiss_browser_spotlight_gracefully, execute_browser_action, show_browser_spotlight_steps_ext,
    BrowserTabManager, OmniboxAnimEvent,
};
use crate::config::{
    clamp_max_steps_budget, AppConfig, BrowserPreferences, CaptureVisibilityMode, SafetyGuardLevel,
    DEFAULT_MAX_STEPS_BUDGET, MAX_MAX_STEPS_BUDGET, MIN_MAX_STEPS_BUDGET,
};
use crate::desktop_host::{
    capture_desktop_observation, capture_desktop_observation_masked,
    dismiss_desktop_spotlight_gracefully, execute_desktop_action, foreground_window_signature,
    show_desktop_spotlight_steps_ext, DesktopFxEvent, HostActionOutcome, SpotlightStep,
    SpotlightStyle, SpotlightTone,
};
use crate::media_inspector::{AstraMediaAndReplayInspector, ReplayDiagnosisReport};
use crate::playbook_store::{PlaybookEntry, PlaybookStore};
use crate::providers::registry::{is_auto_model, resolve_engine_for_model};
use crate::providers::types::{
    ActionTempo, BrowserTrack, CanonicalAction, EngineId, ExecutionMode, LedgerEntry,
    ObservationFrame, PlannedActionBatch, StreamProgressFn, ThinkingSpeed, TranscriptLedger,
    TurnOutcome, VendorCursor, ViewportPoint,
};
use crate::providers::DualEngineCoordinator;
use crate::safety_judge::{PreActionSafetyJudge, SafetyVerdict};
use crate::window_choreographer::{
    animate_window_rect, copilot_physical_rect_on_primary, current_logical_rect,
    gentle_wakeup_pod_no_activate, morph_copilot_orb_anchored, sync_capture_visibility,
    transition_workspace_mode, COPILOT_WINDOW, DEFAULT_POD_HEIGHT, DEFAULT_POD_WIDTH,
    MAX_POD_HEIGHT, MIN_POD_HEIGHT,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::{oneshot, Mutex, Notify};

mod control;
pub use control::{GateDecisionPayload, GateResolution, RunOwner};
use control::{GateReply, RunControl};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum RunPhase {
    Idle,
    Running {
        step: usize,
        max_steps: usize,
        active_intent: String,
        #[serde(default)]
        pause_requested: bool,
    },
    AwaitingConfirmation {
        step: usize,
        reason: String,
        proposed_intent: String,
    },
    AwaitingUserTakeover {
        step: usize,
        reason: String,
        url: Option<String>,
    },
    AwaitingBudgetExtension {
        step: usize,
        max_steps: usize,
        last_intent: String,
    },
    Completed {
        summary: String,
    },
    Stopped {
        reason: String,
    },
    Failed {
        error: String,
    },
}

impl RunPhase {
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            Self::Running { .. }
                | Self::AwaitingConfirmation { .. }
                | Self::AwaitingUserTakeover { .. }
                | Self::AwaitingBudgetExtension { .. }
        )
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct TimelineItem {
    pub id: usize,
    pub kind: &'static str,
    pub engine: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
    pub title: String,
    pub detail: String,
    pub badges: Vec<String>,
    pub input_tokens: u64,
    pub cached_tokens: u64,
    pub output_tokens: u64,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveProposalKind {
    Steer,
    Pause,
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveProposalDecision {
    ApplyNow,
    QueueAfterStep,
    Dismiss,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingLiveProposal {
    pub proposal_id: u64,
    pub run_id: u64,
    pub kind: LiveProposalKind,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instruction: Option<String>,
    pub no_submit: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollabStageItem {
    pub index: u32,
    pub label: String,
    /// `"done"` | `"active"` | `"pending"`
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollabStageFlow {
    pub visible: bool,
    pub stages: Vec<CollabStageItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verified_context: Option<String>,
    pub pause_after_stage: bool,
    pub awaiting_stage_continue: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComposerAttachment {
    /// `"image"` | `"audio"` | `"video"`
    pub kind: String,
    pub name: String,
    pub mime_type: String,
    pub data_b64: String,
    #[serde(default)]
    pub size_bytes: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct RuntimeSnapshot {
    pub run_id: u64,
    pub revision: u64,
    pub sequence: u64,
    pub gate_id: Option<String>,
    pub capsule_active: bool,
    pub phase: RunPhase,
    pub mode: ExecutionMode,
    pub track: BrowserTrack,
    pub speed: ThinkingSpeed,
    pub tempo: ActionTempo,
    pub hud_compact: bool,
    pub pod_height: f64,
    pub capture_stealth_active: bool,
    pub capture_visibility: CaptureVisibilityMode,
    pub safety_level: SafetyGuardLevel,
    pub playbooks_auto_learn: bool,
    pub default_max_steps: usize,
    pub auto_mode_enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auto_gear_reason: Option<String>,
    pub active_engine: Option<EngineId>,
    pub active_model: Option<String>,
    pub current_url: Option<String>,
    pub last_telemetry: Option<String>,
    pub timeline: Vec<TimelineItem>,
    pub ledger_steps: usize,
    pub queued_steerings: usize,
    pub background_tasks: Vec<BackgroundTaskInfo>,
    pub flight_frames_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_playbook_notice: Option<PlaybookEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_live_proposal: Option<PendingLiveProposal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub collab_stage_flow: Option<CollabStageFlow>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RunTaskRequest {
    pub goal: String,
    #[serde(default = "default_model")]
    pub model: String,
    #[serde(default = "default_mode")]
    pub mode: ExecutionMode,
    #[serde(default)]
    pub track: BrowserTrack,
    #[serde(default)]
    pub speed: ThinkingSpeed,
    #[serde(default)]
    pub tempo: Option<ActionTempo>,
    pub start_url: Option<String>,
    #[serde(default = "default_max_steps")]
    pub max_steps: usize,
    #[serde(default)]
    pub reset_session: bool,
    #[serde(default)]
    pub non_interactive: bool,
    /// When `Some(true)`, hitting a Login/CAPTCHA/Safety gate gently wakes `copilot-pod` in the
    /// bottom-right corner (`SW_SHOWNOACTIVATE`) and waits up to `gate_timeout_secs` for user help!
    #[serde(default)]
    pub interactive_wakeup: Option<bool>,
    #[serde(default)]
    pub gate_timeout_secs: Option<u64>,
    #[serde(default)]
    pub attachments: Vec<ComposerAttachment>,
}

fn default_model() -> String {
    "auto".to_string()
}
fn default_mode() -> ExecutionMode {
    ExecutionMode::Browser
}
fn default_max_steps() -> usize {
    DEFAULT_MAX_STEPS_BUDGET
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskReceipt {
    pub status: &'static str,
    pub engine: EngineId,
    pub model: String,
    pub mode: ExecutionMode,
    pub track: BrowserTrack,
    pub steps_executed: usize,
    pub total_input_tokens: u64,
    pub total_cached_tokens: u64,
    pub total_output_tokens: u64,
    pub elapsed_ms: u64,
    pub final_url: Option<String>,
    pub summary: String,
    pub step_digest: Vec<String>,
}

struct MutableSession {
    control: RunControl,
    phase: RunPhase,
    mode: ExecutionMode,
    track: BrowserTrack,
    speed: ThinkingSpeed,
    tempo: ActionTempo,
    hud_compact: bool,
    pod_height: f64,
    capture_stealth_active: bool,
    capture_visibility: CaptureVisibilityMode,
    safety_level: SafetyGuardLevel,
    playbooks_auto_learn: bool,
    default_max_steps: usize,
    auto_mode_enabled: bool,
    auto_gear_reason: Option<String>,
    last_playbook_notice: Option<PlaybookEntry>,
    pending_live_proposal: Option<PendingLiveProposal>,
    collab_stage_flow: Option<CollabStageFlow>,
    next_proposal_id: u64,
    session_cache_key: String,
    cursor: Option<VendorCursor>,
    ledger: TranscriptLedger,
    current_url: Option<String>,
    last_telemetry: Option<String>,
    timeline: Vec<TimelineItem>,
    next_event_id: usize,
}

fn fresh_cache_key() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("cua-copilot-{ts}-{}", SEQ.fetch_add(1, Ordering::Relaxed))
}

impl MutableSession {
    fn control_steps(&self) -> usize {
        self.timeline
            .iter()
            .rev()
            .take_while(|e| e.kind != "goal")
            .filter(|e| e.kind == "action")
            .count()
    }

    fn with_prefs(prefs: &BrowserPreferences) -> Self {
        Self {
            control: RunControl::default(),
            phase: RunPhase::Idle,
            mode: ExecutionMode::Browser,
            track: BrowserTrack::HybridSom,
            speed: ThinkingSpeed::Fast,
            tempo: ActionTempo::Showcase,
            hud_compact: false,
            pod_height: DEFAULT_POD_HEIGHT,
            capture_stealth_active: false,
            capture_visibility: prefs.capture_visibility,
            safety_level: prefs.safety_level,
            playbooks_auto_learn: prefs.playbooks_auto_learn,
            default_max_steps: clamp_max_steps_budget(prefs.default_max_steps),
            auto_mode_enabled: true,
            auto_gear_reason: None,
            last_playbook_notice: None,
            pending_live_proposal: None,
            collab_stage_flow: None,
            next_proposal_id: 1,
            session_cache_key: fresh_cache_key(),
            cursor: None,
            ledger: TranscriptLedger::default(),
            current_url: None,
            last_telemetry: None,
            timeline: Vec::new(),
            next_event_id: 1,
        }
    }
}

pub struct CuaLoopRunner {
    app: AppHandle,
    config: AppConfig,
    tabs: Arc<BrowserTabManager>,
    coordinator: DualEngineCoordinator,
    sidecar: Arc<AsyncSidecarManager>,
    safety_judge: PreActionSafetyJudge,
    playbooks: Arc<PlaybookStore>,
    media_inspector: Arc<AstraMediaAndReplayInspector>,
    state: Mutex<MutableSession>,
    run_guard: Arc<Mutex<()>>,
    sequence: AtomicU64,
    progress_epoch: AtomicU64,
    morph_guard: Mutex<()>,
    stop_flag: AtomicBool,
    manual_pause_flag: AtomicBool,
    voice_hold_pause_flag: AtomicBool,
    steering_interrupt_flag: AtomicBool,
    interrupt_notify: Notify,
    live_active_flag: AtomicBool,
    acp_active_flag: AtomicBool,
    live_budget_steps: AtomicUsize,
    progress_tx: tokio::sync::broadcast::Sender<RuntimeSnapshot>,
}

impl CuaLoopRunner {
    pub fn new(
        app: AppHandle,
        config: AppConfig,
        tabs: Arc<BrowserTabManager>,
    ) -> Result<Arc<Self>, String> {
        let client = config.build_http_client()?;
        let init_prefs = tabs.snapshot().prefs;
        let sidecar = AsyncSidecarManager::new(config.clone(), client.clone());
        let safety_judge = PreActionSafetyJudge::new(config.clone(), client.clone());
        let playbooks = Arc::new(PlaybookStore::new(config.clone(), client.clone()));
        let media_inspector = Arc::new(AstraMediaAndReplayInspector::new(
            config.clone(),
            client.clone(),
        ));

        let (progress_tx, _) = tokio::sync::broadcast::channel(48);

        Ok(Arc::new(Self {
            app,
            config: config.clone(),
            tabs,
            coordinator: DualEngineCoordinator::new(config, client),
            sidecar,
            safety_judge,
            playbooks,
            media_inspector,
            state: Mutex::new(MutableSession::with_prefs(&init_prefs)),
            run_guard: Arc::new(Mutex::new(())),
            sequence: AtomicU64::new(0),
            progress_epoch: AtomicU64::new(0),
            morph_guard: Mutex::new(()),
            stop_flag: AtomicBool::new(false),
            manual_pause_flag: AtomicBool::new(false),
            voice_hold_pause_flag: AtomicBool::new(false),
            steering_interrupt_flag: AtomicBool::new(false),
            interrupt_notify: Notify::new(),
            live_active_flag: AtomicBool::new(false),
            acp_active_flag: AtomicBool::new(false),
            live_budget_steps: AtomicUsize::new(clamp_max_steps_budget(
                init_prefs.default_max_steps,
            )),
            progress_tx,
        }))
    }

    pub fn tabs_manager(&self) -> &Arc<BrowserTabManager> {
        &self.tabs
    }

    pub fn playbooks(&self) -> &Arc<PlaybookStore> {
        &self.playbooks
    }

    pub fn media_inspector(&self) -> &Arc<AstraMediaAndReplayInspector> {
        &self.media_inspector
    }

    pub fn subscribe_progress(&self) -> tokio::sync::broadcast::Receiver<RuntimeSnapshot> {
        self.progress_tx.subscribe()
    }

    pub async fn notify_playbook_updated(&self, entry: PlaybookEntry) -> RuntimeSnapshot {
        self.state.lock().await.last_playbook_notice = Some(entry);
        self.emit_snapshot().await
    }

    pub async fn is_collab_stage_checkpoint_waiting(&self) -> bool {
        self.state
            .lock()
            .await
            .collab_stage_flow
            .as_ref()
            .is_some_and(|f| f.visible && f.awaiting_stage_continue)
    }

    pub async fn begin_collab_stage(
        &self,
        stage_label: Option<&str>,
        stage_index: Option<u32>,
        stage_total: Option<u32>,
        next_stage_hint: Option<&str>,
        verified_context: Option<&str>,
        had_acp_research: bool,
    ) -> RuntimeSnapshot {
        let has_stage_meta = stage_label.is_some_and(|s| !s.trim().is_empty())
            || stage_index.is_some()
            || stage_total.unwrap_or(0) >= 2
            || next_stage_hint.is_some_and(|s| !s.trim().is_empty())
            || verified_context.is_some_and(|s| !s.trim().is_empty())
            || had_acp_research;
        if !has_stage_meta {
            return self.snapshot().await;
        }

        {
            let mut s = self.state.lock().await;
            let preserve_pause = s
                .collab_stage_flow
                .as_ref()
                .is_some_and(|f| f.pause_after_stage);
            let cur_lbl: String = stage_label
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .unwrap_or("执行当前阶段")
                .chars()
                .take(18)
                .collect();
            let idx = stage_index.unwrap_or(1).max(1);
            let mut stages = Vec::new();
            let offset = if had_acp_research && idx == 1 {
                stages.push(CollabStageItem {
                    index: 1,
                    label: "ACP 查证".to_string(),
                    status: "done".to_string(),
                });
                1u32
            } else if let Some(prev) = s.collab_stage_flow.as_ref() {
                for item in &prev.stages {
                    if item.status == "done" {
                        stages.push(item.clone());
                    }
                }
                stages.len() as u32
            } else {
                0u32
            };

            let active_idx = offset + 1;
            stages.push(CollabStageItem {
                index: active_idx,
                label: cur_lbl,
                status: "active".to_string(),
            });

            if let Some(nxt) = next_stage_hint.map(str::trim).filter(|l| !l.is_empty()) {
                stages.push(CollabStageItem {
                    index: active_idx + 1,
                    label: nxt.chars().take(18).collect(),
                    status: "pending".to_string(),
                });
            } else if let Some(tot) = stage_total {
                let target_tot = tot + u32::from(had_acp_research && idx == 1);
                if target_tot > active_idx {
                    stages.push(CollabStageItem {
                        index: active_idx + 1,
                        label: "后续阶段".to_string(),
                        status: "pending".to_string(),
                    });
                }
            }

            s.collab_stage_flow = Some(CollabStageFlow {
                visible: true,
                stages,
                verified_context: verified_context
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(|v| v.chars().take(900).collect()),
                pause_after_stage: preserve_pause,
                awaiting_stage_continue: false,
            });
        }
        self.emit_snapshot().await
    }

    pub async fn complete_active_collab_stage(&self, succeeded: bool) -> bool {
        let mut paused_at_checkpoint = false;
        {
            let mut s = self.state.lock().await;
            if let Some(ref mut flow) = s.collab_stage_flow {
                let has_pending = flow.stages.iter().any(|st| st.status == "pending");
                for st in &mut flow.stages {
                    if st.status == "active" && succeeded {
                        st.status = "done".to_string();
                    }
                }
                if succeeded && flow.pause_after_stage && has_pending {
                    flow.awaiting_stage_continue = true;
                    paused_at_checkpoint = true;
                }
            }
        }
        self.emit_snapshot().await;
        paused_at_checkpoint
    }

    pub async fn set_collab_stage_pause_after(&self, pause_after: bool) -> RuntimeSnapshot {
        {
            let mut s = self.state.lock().await;
            if let Some(ref mut flow) = s.collab_stage_flow {
                flow.pause_after_stage = pause_after;
                if !pause_after {
                    flow.awaiting_stage_continue = false;
                }
            }
        }
        self.emit_snapshot().await
    }

    pub async fn continue_paused_collab_stage(&self) -> RuntimeSnapshot {
        {
            let mut s = self.state.lock().await;
            if let Some(ref mut flow) = s.collab_stage_flow {
                flow.awaiting_stage_continue = false;
                flow.pause_after_stage = false;
            }
        }
        self.emit_snapshot().await
    }

    pub async fn clear_collab_stage_flow(&self) -> RuntimeSnapshot {
        self.state.lock().await.collab_stage_flow = None;
        self.emit_snapshot().await
    }

    pub async fn diagnose_replay(
        &self,
        focus: Option<String>,
    ) -> Result<ReplayDiagnosisReport, String> {
        self.media_inspector
            .diagnose_flight_replay(focus.as_deref())
            .await
    }

    pub async fn update_runtime_preferences(
        &self,
        capture_visibility: CaptureVisibilityMode,
        safety_level: SafetyGuardLevel,
        playbooks_auto_learn: bool,
    ) -> Result<RuntimeSnapshot, String> {
        let cur_mode = {
            let mut s = self.state.lock().await;
            s.capture_visibility = capture_visibility;
            s.safety_level = safety_level;
            s.playbooks_auto_learn = playbooks_auto_learn;
            s.mode
        };
        let stealth_ok = sync_capture_visibility(&self.app, cur_mode, capture_visibility);
        {
            let mut s = self.state.lock().await;
            s.capture_stealth_active = stealth_ok;
        }
        let mut prefs = self.tabs.snapshot().prefs;
        prefs.capture_visibility = capture_visibility;
        prefs.safety_level = safety_level;
        prefs.playbooks_auto_learn = playbooks_auto_learn;
        let _ = self.tabs.update_full_preferences(&self.app, prefs);
        Ok(self.emit_snapshot().await)
    }

    /// Persist default step budget (`5..=80`) to `browser-prefs.json` AND dynamically adjust
    /// any actively running task's live `budget_steps` immediately without requiring a restart.
    pub async fn update_max_steps_budget(
        &self,
        max_steps: usize,
    ) -> Result<RuntimeSnapshot, String> {
        let clamped = clamp_max_steps_budget(max_steps);
        {
            let mut s = self.state.lock().await;
            s.default_max_steps = clamped;
            if let RunPhase::Running {
                step,
                ref active_intent,
                pause_requested,
                ..
            } = s.phase.clone()
            {
                let effective = clamped.max(step);
                self.live_budget_steps.store(effective, Ordering::SeqCst);
                s.phase = RunPhase::Running {
                    step,
                    max_steps: effective,
                    active_intent: active_intent.clone(),
                    pause_requested,
                };
            } else {
                self.live_budget_steps.store(clamped, Ordering::SeqCst);
            }
        }
        let mut prefs = self.tabs.snapshot().prefs;
        prefs.default_max_steps = clamped;
        let _ = self.tabs.update_full_preferences(&self.app, prefs);
        Ok(self.emit_snapshot().await)
    }

    pub async fn snapshot(&self) -> RuntimeSnapshot {
        let background_tasks = self.sidecar.snapshot_list().await;
        let flight_frames_count = self.media_inspector.flight_frame_count();
        let s = self.state.lock().await;
        RuntimeSnapshot {
            run_id: s.control.id,
            revision: s.control.revision,
            gate_id: s.control.gate_id(),
            sequence: self.sequence.fetch_add(1, Ordering::Relaxed) + 1,
            capsule_active: s.phase.is_busy() || self.companion_active(),
            phase: s.phase.clone(),
            mode: s.mode,
            track: s.track,
            speed: s.speed,
            tempo: s.tempo,
            hud_compact: s.hud_compact,
            pod_height: s.pod_height,
            capture_stealth_active: s.capture_stealth_active,
            capture_visibility: s.capture_visibility,
            safety_level: s.safety_level,
            playbooks_auto_learn: s.playbooks_auto_learn,
            default_max_steps: s.default_max_steps,
            auto_mode_enabled: s.auto_mode_enabled,
            auto_gear_reason: s.auto_gear_reason.clone(),
            active_engine: s.cursor.as_ref().map(|c| c.engine),
            active_model: s.cursor.as_ref().map(|c| c.model.clone()),
            current_url: s.current_url.clone().or_else(|| self.tabs.active_url()),
            last_telemetry: s.last_telemetry.clone(),
            timeline: s.timeline.clone(),
            ledger_steps: s.ledger.entries.len(),
            queued_steerings: s.control.pending.len() + s.control.soft_followups.len(),
            background_tasks,
            flight_frames_count,
            last_playbook_notice: s.last_playbook_notice.clone(),
            pending_live_proposal: s.pending_live_proposal.clone(),
            collab_stage_flow: s.collab_stage_flow.clone(),
        }
    }

    /// Toggle between Floating Pod (`compact = false`) and Floating Orb / Live Co-Work Mini-Pill
    /// (`compact = true`) anchored smoothly to the bottom-right corner. Serialized by `morph_guard`!
    pub async fn set_hud_compact_mode(&self, compact: bool) -> Result<RuntimeSnapshot, String> {
        let _morph = self.morph_guard.lock().await;
        let (capsule_active, pod_h) = {
            let mut s = self.state.lock().await;
            if !s.hud_compact && compact {
                if let Some(pod) = self.app.get_webview_window(COPILOT_WINDOW) {
                    if let Some((_, _, _, cur_h)) = current_logical_rect(&pod) {
                        if cur_h >= MIN_POD_HEIGHT {
                            s.pod_height = cur_h.clamp(MIN_POD_HEIGHT, MAX_POD_HEIGHT);
                        }
                    }
                }
            }
            s.hud_compact = compact;
            (s.phase.is_busy() || self.companion_active(), s.pod_height)
        };
        // Emit `hud_compact` to React immediately so DOM unmounts compact pill / mounts full pod cleanly
        let snap = self.emit_snapshot().await;

        if let Some(pod) = self.app.get_webview_window(COPILOT_WINDOW) {
            let _ = pod.show();
            morph_copilot_orb_anchored(&pod, compact, capsule_active, pod_h, true).await;
            if !compact {
                let _ = pod.set_focus();
            }
        }
        Ok(snap)
    }

    /// Keep compact-mode window geometry synchronized (`304x78` Live Co-Work Mini-Pill vs `84x84` Idle Orb)
    /// whenever a Full-Duplex Live Screen Co-Work session starts or stops while `hud_compact == true`.
    fn companion_active(&self) -> bool {
        self.live_active_flag.load(Ordering::SeqCst) || self.acp_active_flag.load(Ordering::SeqCst)
    }

    pub async fn sync_live_active_capsule(&self, active: bool) {
        self.sync_companion(&self.live_active_flag, active).await;
    }

    pub async fn sync_acp_active_capsule(&self, active: bool) {
        self.sync_companion(&self.acp_active_flag, active).await;
    }

    async fn sync_companion(&self, flag: &AtomicBool, active: bool) {
        if flag.swap(active, Ordering::SeqCst) == active {
            return;
        }
        self.emit_snapshot().await;
        let _morph = self.morph_guard.lock().await;
        let (is_compact, is_busy, pod_h) = {
            let s = self.state.lock().await;
            (s.hud_compact, s.phase.is_busy(), s.pod_height)
        };
        let live_now = self.companion_active();
        if is_compact {
            if let Some(pod) = self.app.get_webview_window(COPILOT_WINDOW) {
                morph_copilot_orb_anchored(&pod, true, is_busy || live_now, pod_h, true).await;
            }
        }
    }

    pub async fn set_pod_height(&self, height: f64) -> Result<RuntimeSnapshot, String> {
        let _morph = self.morph_guard.lock().await;
        let clamped = height.clamp(MIN_POD_HEIGHT, MAX_POD_HEIGHT);
        let is_compact = {
            let mut s = self.state.lock().await;
            s.pod_height = clamped;
            s.hud_compact
        };
        if !is_compact {
            if let Some(pod) = self.app.get_webview_window(COPILOT_WINDOW) {
                if let Some((sx, sy, _, sh)) = current_logical_rect(&pod) {
                    let anchor_bottom = sy + sh;
                    let ny = anchor_bottom - clamped;
                    animate_window_rect(&pod, (sx, ny, DEFAULT_POD_WIDTH, clamped), 140).await;
                }
            }
        }
        Ok(self.emit_snapshot().await)
    }

    /// Switch workspace mode (`Browser` <-> `Desktop`) immediately with smooth window animation,
    /// without requiring a model call or involuntarily collapsing the Floating Pod.
    pub async fn switch_mode_layout(&self, mode: ExecutionMode) -> Result<RuntimeSnapshot, String> {
        let _morph = self.morph_guard.lock().await;
        let (vis_mode, orb_compact, capsule_active, pod_h) = {
            let mut s = self.state.lock().await;
            s.mode = mode;
            (
                s.capture_visibility,
                s.hud_compact,
                s.phase.is_busy() || self.companion_active(),
                s.pod_height,
            )
        };
        let stealth_ok = transition_workspace_mode(
            &self.app,
            mode,
            vis_mode,
            orb_compact,
            capsule_active,
            pod_h,
            true,
        )
        .await;
        {
            let mut s = self.state.lock().await;
            s.capture_stealth_active = stealth_ok;
        }
        if mode == ExecutionMode::Browser {
            let _ = self.tabs.sync_layout(&self.app);
        }
        Ok(self.emit_snapshot().await)
    }

    pub async fn summon_copilot(&self) -> Result<RuntimeSnapshot, String> {
        let was_compact = self.state.lock().await.hud_compact;
        if was_compact {
            return self.set_hud_compact_mode(false).await;
        }
        if let Some(pod) = self.app.get_webview_window(COPILOT_WINDOW) {
            let _ = pod.show();
            let _ = pod.unminimize();
            let _ = pod.set_focus();
        }
        Ok(self.emit_snapshot().await)
    }

    pub async fn reset_session(&self) -> RuntimeSnapshot {
        self.request_emergency_stop("会话已手动重置").await;
        let _guard = self.run_guard.lock().await;
        self.steering_interrupt_flag.store(false, Ordering::SeqCst);
        self.voice_hold_pause_flag.store(false, Ordering::SeqCst);
        self.sidecar.clear().await;
        self.media_inspector.clear_flight_recorder();
        let mut s = self.state.lock().await;
        s.cursor = None;
        s.session_cache_key = fresh_cache_key();
        s.ledger = TranscriptLedger::default();
        s.timeline.clear();
        s.last_telemetry = None;
        s.auto_gear_reason = None;
        s.last_playbook_notice = None;
        s.pending_live_proposal = None;
        s.collab_stage_flow = None;
        s.phase = RunPhase::Idle;
        drop(s);
        self.emit_snapshot().await
    }

    pub async fn append_instruction(
        &self,
        run_id: u64,
        instruction: String,
        no_submit: bool,
    ) -> Result<RuntimeSnapshot, String> {
        self.append_instruction_with_source(run_id, instruction, no_submit, false)
            .await
    }

    pub async fn append_instruction_with_source(
        &self,
        run_id: u64,
        instruction: String,
        no_submit: bool,
        from_voice: bool,
    ) -> Result<RuntimeSnapshot, String> {
        let trimmed = instruction.trim().to_string();
        if trimmed.is_empty() {
            return Err("追加指令不能为空".to_string());
        }

        {
            let mut s = self.state.lock().await;
            if !s.phase.is_busy() || s.control.id != run_id || self.stop_flag.load(Ordering::SeqCst)
            {
                return Err("原任务已结束，未将追加内容发送到其他任务".into());
            }
            let phase = s.phase.clone();
            s.pending_live_proposal = None;
            s.control.no_submit |= no_submit;
            if from_voice {
                let _ = s.control.steer_from_voice(&phase, trimmed.clone());
                if self.voice_hold_pause_flag.swap(false, Ordering::SeqCst) {
                    self.manual_pause_flag.store(false, Ordering::SeqCst);
                    s.control.voice_hold_paused = false;
                }
            } else {
                s.control.steer(&phase, trimmed.clone());
            }
            self.steering_interrupt_flag.store(true, Ordering::SeqCst);
            self.progress_epoch.fetch_add(1, Ordering::Relaxed);
            let badge_lbl = if from_voice {
                "语音改口"
            } else {
                "追加指令"
            };
            if let Some(ref mut goal) = s.ledger.original_goal {
                goal.push_str(&format!(" | [{badge_lbl}]: {trimmed}"));
            }
            let id = s.next_event_id;
            s.next_event_id += 1;
            s.timeline.push(TimelineItem {
                id,
                kind: "steering",
                engine: "user".to_string(),
                model: String::new(),
                reasoning: None,
                title: trimmed,
                detail: if from_voice {
                    "语音实时引导重规划".to_string()
                } else {
                    "运行中追加指令".to_string()
                },
                badges: vec![badge_lbl.to_string()],
                input_tokens: 0,
                cached_tokens: 0,
                output_tokens: 0,
                elapsed_ms: 0,
            });
            if let RunPhase::Running {
                step,
                max_steps,
                pause_requested,
                ..
            } = s.phase
            {
                if !pause_requested || from_voice {
                    s.phase = RunPhase::Running {
                        step,
                        max_steps,
                        active_intent: "已收到你的追加指令，即刻中断旧推理重规划...".to_string(),
                        pause_requested: false,
                    };
                }
            }
        }
        self.interrupt_notify.notify_waiters();
        Ok(self.emit_snapshot().await)
    }

    /// Returns `true` when CUA was paused automatically because the user physically pressed/held
    /// a voice recording hotkey/button (`Alt+M` / `Alt+Space` / `🎙`), proving any incoming voice
    /// steering utterance is an intentional human override (`WP67`).
    pub async fn is_voice_hold_takeover_active(&self) -> bool {
        if self.voice_hold_pause_flag.load(Ordering::SeqCst) {
            return true;
        }
        let s = self.state.lock().await;
        s.control.voice_hold_paused
    }

    /// Queue a non-interrupting follow-up (`delivery: "after_current_step"`) that lets CUA finish
    /// its current action batch / sub-stage smoothly without aborting SSE streams or yanking gates (`WP67`).
    pub async fn append_soft_followup(
        &self,
        run_id: u64,
        instruction: String,
        no_submit: bool,
    ) -> Result<RuntimeSnapshot, String> {
        let trimmed = instruction.trim().to_string();
        if trimmed.is_empty() {
            return Err("追加建议不能为空".to_string());
        }
        {
            let mut s = self.state.lock().await;
            if !s.phase.is_busy() || s.control.id != run_id || self.stop_flag.load(Ordering::SeqCst)
            {
                return Err("原任务已结束，未将步后补充发送到其他任务".into());
            }
            s.control.no_submit |= no_submit;
            s.control.queue_soft_followup(trimmed.clone());
            if let Some(ref mut goal) = s.ledger.original_goal {
                goal.push_str(&format!(" | [步后衔接]: {trimmed}"));
            }
            let id = s.next_event_id;
            s.next_event_id += 1;
            s.timeline.push(TimelineItem {
                id,
                kind: "steering",
                engine: "live".to_string(),
                model: String::new(),
                reasoning: None,
                title: trimmed,
                detail: "不打断当前步骤，将在本步/本阶段自然落定后无缝接续".to_string(),
                badges: vec!["步后衔接".to_string()],
                input_tokens: 0,
                cached_tokens: 0,
                output_tokens: 0,
                elapsed_ms: 0,
            });
        }
        Ok(self.emit_snapshot().await)
    }

    /// Surface a non-blocking confirmation pill in the Copilot HUD instead of unilaterally
    /// interrupting a healthy running CUA loop from lagging open-mic Live commentary (`WP67`).
    pub async fn propose_live_intervention(
        &self,
        run_id: u64,
        kind: LiveProposalKind,
        instruction: Option<String>,
        no_submit: bool,
    ) -> Result<PendingLiveProposal, String> {
        let clean_instr = instruction
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if kind == LiveProposalKind::Steer && clean_instr.is_none() {
            return Err("建议调整内容不能为空".to_string());
        }
        let proposal = {
            let mut s = self.state.lock().await;
            if !s.phase.is_busy() || s.control.id != run_id || self.stop_flag.load(Ordering::SeqCst)
            {
                return Err("当前操控任务已结束".into());
            }
            let pid = s.next_proposal_id;
            s.next_proposal_id += 1;
            let summary = match (&kind, clean_instr.as_deref()) {
                (LiveProposalKind::Steer, Some(txt)) => {
                    let short: String = txt.chars().take(96).collect();
                    format!("副驾建议调整：{short}")
                }
                (LiveProposalKind::Pause, _) => "副驾建议暂停当前操作交由你检查".to_string(),
                (LiveProposalKind::Stop, _) => "副驾建议终止当前操控任务".to_string(),
                (LiveProposalKind::Steer, None) => "副驾建议调整当前路线".to_string(),
            };
            let prop = PendingLiveProposal {
                proposal_id: pid,
                run_id,
                kind,
                summary,
                instruction: clean_instr,
                no_submit,
            };
            s.pending_live_proposal = Some(prop.clone());
            prop
        };
        let _ = self.emit_snapshot().await;
        Ok(proposal)
    }

    pub async fn resolve_live_proposal(
        &self,
        proposal_id: u64,
        decision: LiveProposalDecision,
    ) -> Result<RuntimeSnapshot, String> {
        let prop = {
            let mut s = self.state.lock().await;
            let Some(ref cur) = s.pending_live_proposal else {
                return Err("该副驾建议已过期或已处理".to_string());
            };
            if cur.proposal_id != proposal_id {
                return Err("该副驾建议已被新建议替换".to_string());
            }
            s.pending_live_proposal.take().unwrap()
        };

        match decision {
            LiveProposalDecision::Dismiss => Ok(self.emit_snapshot().await),
            LiveProposalDecision::QueueAfterStep => match prop.kind {
                LiveProposalKind::Steer => {
                    let instr = prop.instruction.unwrap_or_default();
                    self.append_soft_followup(prop.run_id, instr, prop.no_submit)
                        .await
                }
                _ => Ok(self.emit_snapshot().await),
            },
            LiveProposalDecision::ApplyNow => match prop.kind {
                LiveProposalKind::Steer => {
                    let instr = prop.instruction.unwrap_or_default();
                    self.append_instruction_with_source(prop.run_id, instr, prop.no_submit, true)
                        .await
                }
                LiveProposalKind::Pause => {
                    self.request_manual_takeover_pause().await;
                    Ok(self.snapshot().await)
                }
                LiveProposalKind::Stop => {
                    self.stop_matching(Some(prop.run_id), "你确认采纳了副驾的停止建议")
                        .await;
                    Ok(self.snapshot().await)
                }
            },
        }
    }

    async fn drain_pending_steerings(&self) -> Option<String> {
        let mut s = self.state.lock().await;
        self.steering_interrupt_flag.store(false, Ordering::SeqCst);
        let guard = &mut s.control.pending;
        if guard.is_empty() {
            None
        } else {
            let joined = std::mem::take(guard).join("\n");
            Some(joined)
        }
    }

    async fn drain_all_queued_followups(&self) -> Option<String> {
        let mut s = self.state.lock().await;
        self.steering_interrupt_flag.store(false, Ordering::SeqCst);
        let mut combined = std::mem::take(&mut s.control.pending);
        combined.extend(std::mem::take(&mut s.control.soft_followups));
        if combined.is_empty() {
            None
        } else {
            Some(combined.join("\n"))
        }
    }

    async fn merge_with_pending_steerings(&self, extra: Option<String>) -> Option<String> {
        let queued = self.drain_all_queued_followups().await;
        match (queued, extra.filter(|s| !s.trim().is_empty())) {
            (Some(q), Some(e)) => Some(format!("{q}\n{e}")),
            (Some(q), None) => Some(q),
            (None, Some(e)) => Some(e),
            (None, None) => None,
        }
    }

    pub async fn request_manual_takeover_pause(&self) {
        let _ = self.app.emit("cua://desktop-fx", &DesktopFxEvent::Clear);
        let _ = self.app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
        {
            let mut s = self.state.lock().await;
            s.pending_live_proposal = None;
            if let RunPhase::Running {
                step, max_steps, ..
            } = s.phase
            {
                self.voice_hold_pause_flag.store(false, Ordering::SeqCst);
                s.control.voice_hold_paused = false;
                self.manual_pause_flag.store(true, Ordering::SeqCst);
                self.progress_epoch.fetch_add(1, Ordering::Relaxed);
                s.control.interrupt();
                s.phase = RunPhase::Running {
                    step,
                    max_steps,
                    active_intent: "已锁定暂停接管：拦截后续键鼠下发，正在安全挂起...".to_string(),
                    pause_requested: true,
                };
            } else if matches!(s.phase, RunPhase::AwaitingUserTakeover { .. }) {
                // Upgrade a voice-hold pause into an explicit manual takeover if user clicked `[⏸ 接管]`
                self.voice_hold_pause_flag.store(false, Ordering::SeqCst);
                s.control.voice_hold_paused = false;
            }
        }
        self.interrupt_notify.notify_waiters();
        let _ = self.emit_snapshot().await;
    }

    /// Freeze active CUA cursor/keyboard motion immediately when the user presses or holds a voice
    /// recording button (`🎙 / 🎤 / Alt+Space / Alt+M hold`) so `SendInput` never snatches the mouse!
    /// Marks `voice_hold_paused = true` so a spoken steering instruction auto-resumes seamlessly.
    pub async fn request_voice_hold_takeover(&self) -> bool {
        let paused = {
            let mut s = self.state.lock().await;
            if let RunPhase::Running {
                step,
                max_steps,
                pause_requested: false,
                ..
            } = s.phase
            {
                self.voice_hold_pause_flag.store(true, Ordering::SeqCst);
                self.manual_pause_flag.store(true, Ordering::SeqCst);
                self.progress_epoch.fetch_add(1, Ordering::Relaxed);
                s.control.voice_hold_paused = true;
                s.control.interrupt();
                s.phase = RunPhase::Running {
                    step,
                    max_steps,
                    active_intent: "正在聆听你的语音：已临时停住键鼠防止抢走鼠标...".to_string(),
                    pause_requested: true,
                };
                true
            } else {
                false
            }
        };
        if paused {
            let _ = self.app.emit("cua://desktop-fx", &DesktopFxEvent::Clear);
            let _ = self.app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
            self.interrupt_notify.notify_waiters();
            let _ = self.emit_snapshot().await;
        }
        paused
    }

    pub async fn request_emergency_stop(&self, reason: &str) {
        self.stop_matching(None, reason).await;
    }

    pub async fn owned_run(&self, owner: &RunOwner) -> Option<u64> {
        let s = self.state.lock().await;
        (s.phase.is_busy() && s.control.owner == *owner).then_some(s.control.id)
    }

    pub async fn active_human_run(&self) -> Option<u64> {
        let s = self.state.lock().await;
        (s.phase.is_busy() && s.control.owner.is_human()).then_some(s.control.id)
    }

    async fn wait_for_inference_interrupt(&self) {
        loop {
            let notified = self.interrupt_notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.manual_pause_flag.load(Ordering::SeqCst)
                || self.steering_interrupt_flag.load(Ordering::SeqCst)
                || self.stop_flag.load(Ordering::SeqCst)
            {
                return;
            }
            notified.await;
        }
    }

    pub async fn stop_matching(&self, expected: Option<u64>, reason: &str) {
        {
            let mut s = self.state.lock().await;
            if expected.is_some_and(|id| id != s.control.id) || !s.phase.is_busy() {
                return;
            }
            s.pending_live_proposal = None;
            self.stop_flag.store(true, Ordering::SeqCst);
            self.progress_epoch.fetch_add(1, Ordering::Relaxed);
            s.control.interrupt();
            if let Some(tx) = &s.control.stop {
                tx.send_replace(true);
            }
            s.cursor = None;
            s.phase = RunPhase::Stopped {
                reason: reason.to_owned(),
            };
        }
        self.interrupt_notify.notify_waiters();
        self.emit_snapshot().await;
        let _ = self.app.emit("cua://desktop-fx", &DesktopFxEvent::Clear);
        let _ = self.app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
        if let Some(fx_win) = self
            .app
            .get_webview_window(crate::window_choreographer::DESKTOP_FX_WINDOW)
        {
            crate::window_choreographer::set_desktop_fx_visible_no_activate(&fx_win, false);
        }
    }

    pub async fn resolve_gate(&self, payload: GateDecisionPayload) -> Result<(), String> {
        let mut s = self.state.lock().await;
        let phase = s.phase.clone();
        if !phase.is_busy() {
            return Err("任务已结束".into());
        }
        s.control.decide(&phase, payload)
    }

    pub async fn run_task(self: &Arc<Self>, req: RunTaskRequest) -> Result<TaskReceipt, String> {
        self.launch_task(req, RunOwner::Panel, false)
            .await?
            .1
            .await
            .map_err(|e| e.to_string())?
    }

    pub async fn launch_task(
        self: &Arc<Self>,
        req: RunTaskRequest,
        owner: RunOwner,
        no_submit: bool,
    ) -> Result<(u64, tokio::task::JoinHandle<Result<TaskReceipt, String>>), String> {
        let Ok(guard) = self.run_guard.clone().try_lock_owned() else {
            return Err("已有正在执行的 CUA 任务，请先等待完成或点击急停".to_string());
        };
        let mut s = self.state.lock().await;
        self.stop_flag.store(false, Ordering::SeqCst);
        self.manual_pause_flag.store(false, Ordering::SeqCst);
        self.voice_hold_pause_flag.store(false, Ordering::SeqCst);
        self.steering_interrupt_flag.store(false, Ordering::SeqCst);
        self.progress_epoch.fetch_add(1, Ordering::Relaxed);
        if !s.control.owner.same_principal(&owner) {
            s.cursor = None;
            s.session_cache_key = fresh_cache_key();
            s.ledger = TranscriptLedger::default();
        }
        let mut cancel = s.control.begin(owner, no_submit);
        s.pending_live_proposal = None;
        s.ledger.original_goal = Some(req.goal.clone());
        let id = s.control.id;
        let effective_init_steps = if req.max_steps == 0 {
            s.default_max_steps
        } else {
            req.max_steps
                .clamp(MIN_MAX_STEPS_BUDGET, MAX_MAX_STEPS_BUDGET)
        };
        self.live_budget_steps
            .store(effective_init_steps, Ordering::SeqCst);
        s.phase = RunPhase::Running {
            step: 1,
            max_steps: effective_init_steps,
            active_intent: "准备观察当前界面".into(),
            pause_requested: false,
        };
        drop(s);
        let r = self.clone();
        let job = tokio::spawn(async move {
            let _guard = guard;
            let started = Instant::now();
            let result = tokio::select! {
                biased;
                _=cancel.changed()=> {
                    let (reason,steps)={
                        let s=r.state.lock().await;
                        let reason=match &s.phase {RunPhase::Stopped{reason}=>reason.clone(), _=>"已停止操控".into()};
                        (reason,s.control_steps())
                    };
                    Ok(r.finish_stopped(resolve_engine_for_model(&req.model),&req.model,req.track,&req,steps,0,0,0,started,None,vec![],&reason).await)
                }
                res=r.run_reserved(&req)=>res,
            };
            r.progress_epoch.fetch_add(1, Ordering::Relaxed);
            {
                let mut s = r.state.lock().await;
                s.pending_live_proposal = None;
                s.control.finish();
                match &result {
                    Ok(receipt) if s.phase.is_busy() => {
                        s.phase = RunPhase::Stopped {
                            reason: receipt.summary.clone(),
                        };
                        s.cursor = None;
                    }
                    Err(error) => {
                        s.phase = RunPhase::Failed {
                            error: error.clone(),
                        };
                        s.cursor = None;
                    }
                    _ => {}
                }
            }
            r.sidecar.cancel_pending().await;
            r.emit_snapshot().await;
            let _morph = r.morph_guard.lock().await;
            let (compact, h) = {
                let s = r.state.lock().await;
                (s.hud_compact, s.pod_height)
            };
            if compact {
                if let Some(pod) = r.app.get_webview_window(COPILOT_WINDOW) {
                    morph_copilot_orb_anchored(&pod, true, r.companion_active(), h, true).await;
                }
            }
            result
        });
        Ok((id, job))
    }

    async fn run_reserved(self: &Arc<Self>, req: &RunTaskRequest) -> Result<TaskReceipt, String> {
        self.sidecar.clear().await;
        let abort = self.state.lock().await.control.abort.clone();

        let is_auto = is_auto_model(&req.model);
        let nominal_engine = resolve_engine_for_model(&req.model);
        let initial_max_steps = self
            .live_budget_steps
            .load(Ordering::SeqCst)
            .clamp(MIN_MAX_STEPS_BUDGET, MAX_MAX_STEPS_BUDGET);
        let run_start = Instant::now();

        {
            let _morph = self.morph_guard.lock().await;
            let (cur_mode, vis_mode, orb_compact, pod_h) = {
                let mut s = self.state.lock().await;
                s.last_playbook_notice = None;
                (s.mode, s.capture_visibility, s.hud_compact, s.pod_height)
            };
            if cur_mode != req.mode {
                let stealth_ok = transition_workspace_mode(
                    &self.app,
                    req.mode,
                    vis_mode,
                    orb_compact,
                    true,
                    pod_h,
                    true,
                )
                .await;
                self.state.lock().await.capture_stealth_active = stealth_ok;
            } else {
                let stealth_ok = sync_capture_visibility(&self.app, req.mode, vis_mode);
                self.state.lock().await.capture_stealth_active = stealth_ok;
                if orb_compact {
                    if let Some(pod) = self.app.get_webview_window(COPILOT_WINDOW) {
                        morph_copilot_orb_anchored(&pod, true, true, pod_h, true).await;
                    }
                }
            }
        }

        let tempo = req.tempo.unwrap_or(if req.non_interactive {
            ActionTempo::Turbo
        } else {
            ActionTempo::Showcase
        });

        if req.mode == ExecutionMode::Browser {
            if let Some(ref u) = req.start_url {
                if !u.trim().is_empty() {
                    if let Some(snap) = animate_omnibox_and_navigate(
                        &self.app,
                        &self.tabs,
                        u,
                        tempo,
                        false,
                        None,
                        Some(&abort),
                    )
                    .await?
                    {
                        tokio::time::sleep(Duration::from_millis(520)).await;
                        let active_u = snap
                            .tabs
                            .iter()
                            .find(|t| t.id == snap.active_tab_id)
                            .map(|t| t.url.clone());
                        self.state.lock().await.current_url = active_u;
                    }
                }
            }
        }

        let (prev_cursor, cache_key) = {
            let mut s = self.state.lock().await;
            if req.reset_session {
                s.cursor = None;
                s.session_cache_key = fresh_cache_key();
                s.ledger = TranscriptLedger::default();
                s.timeline.clear();
                self.media_inspector.clear_flight_recorder();
            }
            s.mode = req.mode;
            s.track = req.track;
            s.speed = req.speed;
            s.tempo = tempo;
            s.auto_mode_enabled = is_auto;
            if !is_auto {
                s.auto_gear_reason = None;
            }
            if req.reset_session {
                s.ledger.original_goal = Some(req.goal.clone());
            }

            let id = s.next_event_id;
            s.next_event_id += 1;
            let track_label = match req.mode {
                ExecutionMode::Browser => match req.track {
                    BrowserTrack::HybridSom => {
                        "多标签浏览器 · 融合感知轨 (离线 SoM + [ref] + 批量填表)"
                    }
                    BrowserTrack::VisionPixel => "多标签浏览器 · 视觉像素轨 (+滚动焦点态势)",
                    BrowserTrack::A11yRef => "多标签浏览器 · A11y 极速语义轨",
                },
                ExecutionMode::Desktop => match s.capture_visibility {
                    CaptureVisibilityMode::StreamFriendly => {
                        "全桌面模式 · 录屏/远控可见流光舱 (离屏矩形遮罩防循环 + 全屏彗星轨迹)"
                    }
                    CaptureVisibilityMode::HardwareStealth => {
                        "全桌面模式 · DWM 硬件截屏隐身舱 + 全屏穿透彗星轨迹"
                    }
                },
            };
            let badge_model = if is_auto {
                "Auto 自适应".to_string()
            } else {
                req.model.clone()
            };
            s.timeline.push(TimelineItem {
                id,
                kind: "goal",
                engine: if is_auto {
                    "auto".to_string()
                } else {
                    nominal_engine.as_str().to_string()
                },
                model: req.model.clone(),
                reasoning: None,
                title: req.goal.clone(),
                detail: track_label.to_string(),
                badges: vec![badge_model],
                input_tokens: 0,
                cached_tokens: 0,
                output_tokens: 0,
                elapsed_ms: 0,
            });
            s.phase = RunPhase::Running {
                step: 1,
                max_steps: initial_max_steps,
                active_intent: "采集初始视图画面与环境态势标尺...".to_string(),
                pause_requested: false,
            };
            (s.cursor.clone(), s.session_cache_key.clone())
        };
        self.emit_snapshot().await;

        let result = self
            .pump_loop(
                req,
                tempo,
                initial_max_steps,
                &cache_key,
                prev_cursor,
                run_start,
            )
            .await;

        let _ = self.app.emit("cua://desktop-fx", &DesktopFxEvent::Clear);
        let _ = self.app.emit("cua://omnibox-anim", &OmniboxAnimEvent::Idle);
        if let Some(fx_win) = self
            .app
            .get_webview_window(crate::window_choreographer::DESKTOP_FX_WINDOW)
        {
            crate::window_choreographer::set_desktop_fx_visible_no_activate(&fx_win, false);
        }

        if let Err(ref err_msg) = result {
            let mut s = self.state.lock().await;
            s.cursor = None;
            let id = s.next_event_id;
            s.next_event_id += 1;
            s.phase = RunPhase::Failed {
                error: err_msg.clone(),
            };
            s.timeline.push(TimelineItem {
                id,
                kind: "error",
                engine: nominal_engine.as_str().to_string(),
                model: req.model.clone(),
                reasoning: None,
                title: "执行中断".to_string(),
                detail: err_msg.clone(),
                badges: vec!["Error".to_string()],
                input_tokens: 0,
                cached_tokens: 0,
                output_tokens: 0,
                elapsed_ms: run_start.elapsed().as_millis() as u64,
            });
            drop(s);
            self.emit_snapshot().await;
        }

        result
    }

    fn make_progress_callback(self: &Arc<Self>, step: usize, max_steps: usize) -> StreamProgressFn {
        let runner = Arc::clone(self);
        let epoch = runner.progress_epoch.fetch_add(1, Ordering::Relaxed) + 1;
        Arc::new(move |status_line: String| {
            let r = Arc::clone(&runner);
            tauri::async_runtime::spawn(async move {
                {
                    let mut s = r.state.lock().await;
                    if r.progress_epoch.load(Ordering::Relaxed) != epoch {
                        return;
                    }
                    if let RunPhase::Running {
                        pause_requested, ..
                    } = s.phase
                    {
                        if !pause_requested {
                            let live_max =
                                r.live_budget_steps.load(Ordering::Relaxed).max(max_steps);
                            s.phase = RunPhase::Running {
                                step,
                                max_steps: live_max,
                                active_intent: status_line,
                                pause_requested: false,
                            };
                            let _=r.app.emit_to(COPILOT_WINDOW,"cua://run-progress",serde_json::json!({
                                "run_id":s.control.id,"revision":s.control.revision,"phase":s.phase,
                                "sequence":r.sequence.load(Ordering::Relaxed)
                            }));
                        }
                    }
                }
            });
        })
    }

    fn make_sidecar_change_callback(self: &Arc<Self>) -> SidecarChangeCallback {
        let runner = Arc::clone(self);
        Arc::new(move || {
            let r = Arc::clone(&runner);
            tauri::async_runtime::spawn(async move {
                r.emit_snapshot().await;
            });
        })
    }

    fn should_wait_on_gate(req: &RunTaskRequest) -> bool {
        !req.non_interactive || req.interactive_wakeup.unwrap_or(false)
    }

    /// A rejected vendor safety check cannot be acknowledged as a shortcut
    /// to replanning. Start a new chain from verified history and a fresh view.
    async fn replan(
        self: &Arc<Self>,
        batch: &crate::providers::types::PlannedActionBatch,
        frame: &ObservationFrame,
        speed: ThinkingSpeed,
        step: usize,
        budget: usize,
    ) -> Result<TurnOutcome, String> {
        let cursor = &batch.next_cursor;
        let ledger = {
            let mut s = self.state.lock().await;
            s.cursor = None;
            s.ledger.clone()
        };
        let goal = format!(
            "上个计划已撤回，未获授权，不要重放。请根据新画面和最新要求重新规划：{}",
            ledger.original_goal.as_deref().unwrap_or_default()
        );
        self.coordinator
            .start_or_followup_goal(
                cursor.engine,
                &cursor.model,
                cursor.mode,
                cursor.track,
                speed,
                &cursor.cache_key,
                &goal,
                None,
                None,
                &ledger,
                frame,
                Some(self.make_progress_callback(step, budget)),
            )
            .await
    }

    async fn maybe_gentle_wakeup_for_gate(&self, req: &RunTaskRequest) {
        if req.non_interactive && req.interactive_wakeup.unwrap_or(false) {
            let (was_compact, pod_h) = {
                let mut s = self.state.lock().await;
                let was = s.hud_compact;
                s.hud_compact = false;
                (was, s.pod_height)
            };
            gentle_wakeup_pod_no_activate(&self.app, was_compact, pod_h).await;
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn pump_loop(
        self: &Arc<Self>,
        req: &RunTaskRequest,
        tempo: ActionTempo,
        initial_max_steps: usize,
        cache_key: &str,
        prev_cursor: Option<VendorCursor>,
        run_start: Instant,
    ) -> Result<TaskReceipt, String> {
        let mut total_in = 0u64;
        let mut total_cached = 0u64;
        let mut total_out = 0u64;
        let mut step_digest: Vec<String> = Vec::new();
        let mut budget_steps = initial_max_steps;
        let mut had_steering_or_retry = false;

        let mut frame = self.capture_frame(req.mode, req.track).await?;
        let run_id = self.state.lock().await.control.id;
        let mut this_run = TranscriptLedger::default();
        self.state.lock().await.last_telemetry = Some(frame.telemetry_line());

        // Turn-0 Adaptive Triage (`model == "auto"`) vs Fixed Model Selection
        let is_auto = is_auto_model(&req.model);
        let cred = self.config.status();
        let (
            mut active_engine,
            mut active_model,
            mut active_track,
            mut active_speed,
            mut auto_ctrl,
        ) = if is_auto {
            let ctrl = AutoGearController::initialize(
                &req.goal,
                req.mode,
                req.track,
                &frame,
                cred.openai_ready,
                cred.gemini_ready,
            );
            let g = ctrl.current.clone();
            {
                let mut s = self.state.lock().await;
                s.track = g.track;
                s.speed = g.speed;
                s.auto_mode_enabled = true;
                s.auto_gear_reason = Some(format!("{} · {}", g.model, g.reason));
            }
            self.emit_snapshot().await;
            (g.engine, g.model, g.track, g.speed, Some(ctrl))
        } else {
            let eng = resolve_engine_for_model(&req.model);
            (eng, req.model.clone(), req.track, req.speed, None)
        };

        // Emit hot-handoff timeline note if switching away from a previous turn's engine/model
        let ledger_len = self.state.lock().await.ledger.entries.len();
        if let Some((prev_eng, prev_mod)) = prev_cursor
            .as_ref()
            .filter(|c| c.engine != active_engine || c.model != active_model)
            .map(|c| (c.engine.as_str(), c.model.clone()))
        {
            if ledger_len > 0 {
                let mut s = self.state.lock().await;
                let id = s.next_event_id;
                s.next_event_id += 1;
                s.timeline.push(TimelineItem {
                    id,
                    kind: "handoff",
                    engine: active_engine.as_str().to_string(),
                    model: active_model.clone(),
                    reasoning: None,
                    title: format!(
                        "双引擎无缝热切换：{prev_eng} ({prev_mod}) → {} ({active_model})",
                        active_engine.as_str()
                    ),
                    detail: format!(
                        "已自动注入前序 {ledger_len} 步折叠轨迹账本（不含历史截图冗余）接力执行"
                    ),
                    badges: vec!["Ledger Handoff".to_string()],
                    input_tokens: 0,
                    cached_tokens: 0,
                    output_tokens: 0,
                    elapsed_ms: 0,
                });
                drop(s);
                self.emit_snapshot().await;
            }
        }

        let mut initial_goal_text = req.goal.clone();
        if !req.attachments.is_empty() {
            let mut att_notes = Vec::new();
            for att in req.attachments.iter().take(3) {
                let q = format!(
                    "Extract all actionable reference details, UI field values, text, formulas, or events from this attached {} ('{}') to guide the task: {}",
                    att.kind, att.name, req.goal
                );
                if let Ok(summary) = self
                    .media_inspector
                    .analyze_composer_media(&att.kind, &att.mime_type, &att.data_b64, &q)
                    .await
                {
                    if !summary.trim().is_empty() {
                        att_notes.push(format!(
                            "- [附件 {} ({})]: {}",
                            att.name,
                            att.kind,
                            summary.trim()
                        ));
                    }
                }
            }
            if !att_notes.is_empty() {
                initial_goal_text.push_str(&format!(
                    "\n\n[用户随指令粘贴/附带的参考截图或媒体解析结果（直接作为权威参照）]:\n{}",
                    att_notes.join("\n")
                ));
            }
        }
        if let Some(ref gate) = frame.gate_detected {
            match self
                .handle_takeover_gate(
                    1,
                    gate,
                    false,
                    &frame,
                    req,
                    active_engine,
                    &active_model,
                    active_track,
                    0,
                    0,
                    0,
                    run_start,
                    &step_digest,
                )
                .await?
            {
                TakeoverOutcome::Stopped(early) => return Ok(early),
                TakeoverOutcome::Resumed { user_note } => {
                    had_steering_or_retry = true;
                    if let Some(note) = user_note {
                        self.record_steering_note(&note, "插话引导").await;
                        initial_goal_text.push_str(&format!("\n[用户补充引导]: {note}"));
                    }
                    self.set_running_phase(
                        1,
                        budget_steps,
                        "已完成初始接管，正在重新采集画面启动规划...",
                    )
                    .await;
                    frame = self.capture_frame(req.mode, active_track).await?;
                }
            }
        }

        let mut outcome = match self
            .start_or_followup_goal_interruptible(
                1,
                budget_steps,
                active_engine,
                &active_model,
                req,
                active_track,
                active_speed,
                cache_key,
                &mut initial_goal_text,
                prev_cursor.as_ref(),
                &mut frame,
                total_in,
                total_cached,
                total_out,
                run_start,
                &step_digest,
                &mut had_steering_or_retry,
            )
            .await?
        {
            Ok(out) => out,
            Err(early) => return Ok(early),
        };

        let sidecar_cb = self.make_sidecar_change_callback();
        let mut step = 1usize;

        loop {
            budget_steps = self
                .live_budget_steps
                .load(Ordering::SeqCst)
                .max(MIN_MAX_STEPS_BUDGET);
            if self.stop_flag.load(Ordering::SeqCst) {
                return Ok(self
                    .finish_stopped(
                        active_engine,
                        &active_model,
                        active_track,
                        req,
                        step.saturating_sub(1),
                        total_in,
                        total_cached,
                        total_out,
                        run_start,
                        frame.current_url,
                        step_digest,
                        "已响应急停指令终止执行",
                    )
                    .await);
            }

            match outcome {
                TurnOutcome::Completed {
                    next_cursor,
                    final_text,
                    usage,
                } => {
                    self.manual_pause_flag.store(false, Ordering::SeqCst);
                    total_in += usage.input_tokens;
                    total_cached += usage.cached_tokens;
                    total_out += usage.output_tokens;

                    if let Some(mut live_followup) = self.drain_all_queued_followups().await {
                        if !self.stop_flag.load(Ordering::SeqCst) {
                            had_steering_or_retry = true;
                            self.set_running_phase(
                                step,
                                budget_steps,
                                "正在无缝衔接后续步骤指令继续领航...",
                            )
                            .await;
                            frame = self.capture_frame(req.mode, active_track).await?;
                            {
                                let mut s = self.state.lock().await;
                                s.control.abort = Arc::new(AtomicBool::new(false));
                                s.cursor = Some(next_cursor.clone());
                                s.current_url = frame.current_url.clone();
                                s.last_telemetry = Some(frame.telemetry_line());
                            }
                            outcome = match self
                                .start_or_followup_goal_interruptible(
                                    step,
                                    budget_steps,
                                    active_engine,
                                    &active_model,
                                    req,
                                    active_track,
                                    active_speed,
                                    cache_key,
                                    &mut live_followup,
                                    Some(&next_cursor),
                                    &mut frame,
                                    total_in,
                                    total_cached,
                                    total_out,
                                    run_start,
                                    &step_digest,
                                    &mut had_steering_or_retry,
                                )
                                .await?
                            {
                                Ok(out) => out,
                                Err(early) => return Ok(early),
                            };
                            continue;
                        }
                    }

                    let steps_executed = step.saturating_sub(1);
                    let summary = if final_text.trim().is_empty() {
                        "已完成全部界面操作流程。".to_string()
                    } else {
                        final_text
                    };
                    let auto_learn = {
                        let mut s = self.state.lock().await;
                        s.pending_live_proposal = None;
                        s.cursor = Some(next_cursor);
                        s.current_url = frame.current_url.clone();
                        s.phase = RunPhase::Completed {
                            summary: summary.clone(),
                        };
                        let id = s.next_event_id;
                        s.next_event_id += 1;
                        s.timeline.push(TimelineItem {
                            id,
                            kind: "result",
                            engine: active_engine.as_str().to_string(),
                            model: active_model.clone(),
                            reasoning: None,
                            title: "任务完成".to_string(),
                            detail: summary.clone(),
                            badges: vec![format!("共 {} 步", steps_executed)],
                            input_tokens: usage.input_tokens,
                            cached_tokens: usage.cached_tokens,
                            output_tokens: usage.output_tokens,
                            elapsed_ms: usage.elapsed_ms,
                        });
                        s.playbooks_auto_learn
                    };
                    self.emit_snapshot().await;

                    // Non-blocking post-run Site/App Playbook auto-distillation (`WP20`)
                    if auto_learn {
                        let runner_bg = Arc::clone(self);
                        let pb_mode = req.mode;
                        let target = crate::playbook_store::derive_target_key(pb_mode, &frame);
                        let ledger_for_distill = this_run;
                        tauri::async_runtime::spawn(async move {
                            if let Some(updated_pb) = runner_bg
                                .playbooks
                                .maybe_auto_distill(
                                    pb_mode,
                                    target,
                                    &ledger_for_distill,
                                    steps_executed,
                                    had_steering_or_retry,
                                )
                                .await
                            {
                                let mut s = runner_bg.state.lock().await;
                                if s.control.id != run_id {
                                    return;
                                }
                                s.last_playbook_notice = Some(updated_pb);
                                drop(s);
                                runner_bg.emit_snapshot().await;
                            }
                        });
                    }

                    return Ok(TaskReceipt {
                        status: "completed",
                        engine: active_engine,
                        model: active_model,
                        mode: req.mode,
                        track: active_track,
                        steps_executed,
                        total_input_tokens: total_in,
                        total_cached_tokens: total_cached,
                        total_output_tokens: total_out,
                        elapsed_ms: run_start.elapsed().as_millis() as u64,
                        final_url: frame.current_url,
                        summary,
                        step_digest,
                    });
                }
                TurnOutcome::Execute(mut batch) => {
                    total_in += batch.usage.input_tokens;
                    total_cached += batch.usage.cached_tokens;
                    total_out += batch.usage.output_tokens;

                    // =========================================================
                    // CHECKPOINT A: Zero-Leakage Pre-Batch Pause Gate
                    // =========================================================
                    if self.manual_pause_flag.swap(false, Ordering::SeqCst) {
                        let is_voice_hold =
                            self.voice_hold_pause_flag.swap(false, Ordering::SeqCst);
                        {
                            let mut s = self.state.lock().await;
                            s.cursor = Some(batch.next_cursor.clone());
                            let id = s.next_event_id;
                            s.next_event_id += 1;
                            s.timeline.push(TimelineItem {
                                id,
                                kind: "action",
                                engine: active_engine.as_str().to_string(),
                                model: active_model.clone(),
                                reasoning: batch.reasoning.clone(),
                                title: format!("已拦截待下发动作：{}", batch.intent_summary),
                                detail: if is_voice_hold {
                                    "因你按下录音说话，本批动作已在执行前安全挂起，防止抢走你的鼠标。".to_string()
                                } else {
                                    "因你点击了暂停接管，本批动作已在执行前 100% 拦截，未触发任何点击或按键。".to_string()
                                },
                                badges: vec![if is_voice_hold {
                                    "语音防抢鼠".to_string()
                                } else {
                                    "零泄漏拦截".to_string()
                                }],
                                input_tokens: batch.usage.input_tokens,
                                cached_tokens: batch.usage.cached_tokens,
                                output_tokens: batch.usage.output_tokens,
                                elapsed_ms: batch.usage.elapsed_ms,
                            });
                        }
                        self.emit_snapshot().await;

                        let reason_msg = if is_voice_hold {
                            "按住录音期间已自动停住键鼠（直接说出修改指令将自动接续，也可手动操作后点继续）"
                        } else {
                            "你点击了暂停接管，待执行动作已在下发前安全锁定"
                        };
                        match self
                            .handle_takeover_gate(
                                step,
                                reason_msg,
                                is_voice_hold,
                                &frame,
                                req,
                                active_engine,
                                &active_model,
                                active_track,
                                total_in,
                                total_cached,
                                total_out,
                                run_start,
                                &step_digest,
                            )
                            .await?
                        {
                            TakeoverOutcome::Stopped(early) => return Ok(early),
                            TakeoverOutcome::Resumed { user_note } => {
                                had_steering_or_retry = true;
                                self.manual_pause_flag.store(false, Ordering::SeqCst);
                                if let Some(ref note) = user_note {
                                    self.record_steering_note(note, "插话引导").await;
                                }
                                let merged_note =
                                    self.merge_with_pending_steerings(user_note).await;
                                self.set_running_phase(
                                    step,
                                    budget_steps,
                                    "已完成人工接管，正在采集最新画面继续规划...",
                                )
                                .await;
                                frame = self.capture_frame(req.mode, active_track).await?;
                                if batch.safety_prompt.is_some() {
                                    outcome = self
                                        .replan(&batch, &frame, active_speed, step, budget_steps)
                                        .await?;
                                    continue;
                                }
                                let skipped_notes = vec![
                                    "paused_by_user_before_execution: planned action was skipped so user could manually adjust screen; inspect latest frame and continue".to_string();
                                    batch.call_bindings.len().max(1)
                                ];
                                let opp_oai = self
                                    .sidecar
                                    .drain_opportunistic_openai_outputs(Some(&sidecar_cb))
                                    .await;
                                let opp_gem = self
                                    .sidecar
                                    .drain_opportunistic_gemini_results(Some(&sidecar_cb))
                                    .await;
                                outcome = match self
                                    .continue_after_execution_interruptible(
                                        step,
                                        budget_steps,
                                        &batch,
                                        &skipped_notes,
                                        opp_oai,
                                        opp_gem,
                                        false,
                                        active_speed,
                                        merged_note,
                                        &mut frame,
                                        req,
                                        active_engine,
                                        &active_model,
                                        active_track,
                                        total_in,
                                        total_cached,
                                        total_out,
                                        run_start,
                                        &step_digest,
                                        &sidecar_cb,
                                        &mut had_steering_or_retry,
                                    )
                                    .await?
                                {
                                    Ok(out) => out,
                                    Err(early) => return Ok(early),
                                };
                                continue;
                            }
                        }
                    }

                    // =========================================================
                    // CHECKPOINT A2: Live Appended Instruction Pre-Batch Re-Plan
                    // =========================================================
                    if let Some(live_note) = self.drain_pending_steerings().await {
                        had_steering_or_retry = true;
                        self.set_running_phase(
                            step,
                            budget_steps,
                            "已收到你的追加指令，正在跳过旧动作重新规划...",
                        )
                        .await;
                        frame = self.capture_frame(req.mode, active_track).await?;
                        if batch.safety_prompt.is_some() {
                            outcome = self
                                .replan(&batch, &frame, active_speed, step, budget_steps)
                                .await?;
                            continue;
                        }
                        let skipped_notes = vec![
                            "skipped_stale_planned_action_to_immediately_apply_new_user_instruction".to_string();
                            batch.call_bindings.len().max(1)
                        ];
                        let opp_oai = self
                            .sidecar
                            .drain_opportunistic_openai_outputs(Some(&sidecar_cb))
                            .await;
                        let opp_gem = self
                            .sidecar
                            .drain_opportunistic_gemini_results(Some(&sidecar_cb))
                            .await;
                        outcome = match self
                            .continue_after_execution_interruptible(
                                step,
                                budget_steps,
                                &batch,
                                &skipped_notes,
                                opp_oai,
                                opp_gem,
                                false,
                                active_speed,
                                Some(live_note),
                                &mut frame,
                                req,
                                active_engine,
                                &active_model,
                                active_track,
                                total_in,
                                total_cached,
                                total_out,
                                run_start,
                                &step_digest,
                                &sidecar_cb,
                                &mut had_steering_or_retry,
                            )
                            .await?
                        {
                            Ok(out) => out,
                            Err(early) => return Ok(early),
                        };
                        continue;
                    }

                    // =========================================================
                    // Step Budget Top-Up Gate (`step > budget_steps`)
                    // =========================================================
                    budget_steps = self
                        .live_budget_steps
                        .load(Ordering::SeqCst)
                        .max(budget_steps);
                    if step > budget_steps {
                        if req.non_interactive {
                            self.state.lock().await.cursor = None;
                            break;
                        }
                        let payload = self
                            .await_budget_extension_ui(
                                budget_steps,
                                budget_steps,
                                &batch.intent_summary,
                            )
                            .await;
                        if payload.decision == GateResolution::CancelTask {
                            return Ok(self
                                .finish_stopped(
                                    active_engine,
                                    &active_model,
                                    active_track,
                                    req,
                                    budget_steps,
                                    total_in,
                                    total_cached,
                                    total_out,
                                    run_start,
                                    frame.current_url,
                                    step_digest,
                                    &format!("已在 {budget_steps} 步预算点结束本次任务"),
                                )
                                .await);
                        }
                        let add = payload.extra_steps.unwrap_or(10).clamp(1, 50);
                        budget_steps = budget_steps.saturating_add(add);
                        self.live_budget_steps.store(budget_steps, Ordering::SeqCst);
                        let gate_note = payload
                            .user_note
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        if let Some(ref note) = gate_note {
                            self.record_steering_note(note, "续杯引导").await;
                        }
                        let combined_note = self.merge_with_pending_steerings(gate_note).await;
                        {
                            let mut s = self.state.lock().await;
                            let id = s.next_event_id;
                            s.next_event_id += 1;
                            s.timeline.push(TimelineItem {
                                id,
                                kind: "gate",
                                engine: "budget".to_string(),
                                model: String::new(),
                                reasoning: None,
                                title: format!(
                                    "已补充 +{add} 步执行预算（当前上限 {budget_steps} 步）"
                                ),
                                detail: String::new(),
                                badges: vec![format!("+{add} Steps")],
                                input_tokens: 0,
                                cached_tokens: 0,
                                output_tokens: 0,
                                elapsed_ms: 0,
                            });
                            s.phase = RunPhase::Running {
                                step,
                                max_steps: budget_steps,
                                active_intent: if combined_note.is_some() {
                                    "已续杯并纳入补充指示，正在结合最新画面重规划...".to_string()
                                } else {
                                    format!("已续杯继续执行：{}", batch.intent_summary)
                                },
                                pause_requested: false,
                            };
                        }
                        self.emit_snapshot().await;

                        if let Some(ref note) = combined_note {
                            had_steering_or_retry = true;
                            frame = self.capture_frame(req.mode, active_track).await?;
                            if batch.safety_prompt.is_some() {
                                outcome = self
                                    .replan(&batch, &frame, active_speed, step, budget_steps)
                                    .await?;
                                continue;
                            }
                            let skipped_notes = vec![
                                "skipped_planned_action_to_apply_user_guidance_on_budget_extension".to_string();
                                batch.call_bindings.len().max(1)
                            ];
                            let opp_oai = self
                                .sidecar
                                .drain_opportunistic_openai_outputs(Some(&sidecar_cb))
                                .await;
                            let opp_gem = self
                                .sidecar
                                .drain_opportunistic_gemini_results(Some(&sidecar_cb))
                                .await;
                            outcome = self
                                .coordinator
                                .continue_after_execution(
                                    &batch,
                                    &skipped_notes,
                                    &opp_oai,
                                    &opp_gem,
                                    false,
                                    active_speed,
                                    Some(note),
                                    &frame,
                                    Some(self.make_progress_callback(step, budget_steps)),
                                )
                                .await?;
                            continue;
                        }
                    }

                    // =========================================================
                    // CHECKPOINT A3: Independent Discriminative Pre-Action Safety & Auth-Wall Guardrail (`WP17`)
                    // =========================================================
                    let (active_goal, no_submit) = {
                        let s = self.state.lock().await;
                        (
                            s.ledger
                                .original_goal
                                .clone()
                                .unwrap_or_else(|| req.goal.clone()),
                            s.control.no_submit,
                        )
                    };
                    let mut independent_confirm_reason: Option<String> = None;
                    if no_submit && batch.actions.iter().any(|a| a.may_commit(&frame)) {
                        independent_confirm_reason = Some(
                            "已按『仅草拟不提交』要求在最终提交前安全停靠，确认无误可点批准继续"
                                .to_string(),
                        );
                    }
                    if independent_confirm_reason.is_none() && batch.safety_prompt.is_none() {
                        let safety_level = self.state.lock().await.safety_level;
                        if safety_level != SafetyGuardLevel::Off {
                            match self
                                .safety_judge
                                .evaluate_batch(
                                    safety_level,
                                    req.mode,
                                    &active_goal,
                                    &batch.intent_summary,
                                    &batch.actions,
                                    &frame,
                                )
                                .await
                            {
                                SafetyVerdict::Allow => {}
                                SafetyVerdict::RequireUserTakeover { reason, .. } => {
                                    match self
                                        .handle_takeover_gate(
                                            step,
                                            &reason,
                                            false,
                                            &frame,
                                            req,
                                            active_engine,
                                            &active_model,
                                            active_track,
                                            total_in,
                                            total_cached,
                                            total_out,
                                            run_start,
                                            &step_digest,
                                        )
                                        .await?
                                    {
                                        TakeoverOutcome::Stopped(early) => return Ok(early),
                                        TakeoverOutcome::Resumed { user_note } => {
                                            had_steering_or_retry = true;
                                            if let Some(ref note) = user_note {
                                                self.record_steering_note(note, "插话引导").await;
                                            }
                                            let merged =
                                                self.merge_with_pending_steerings(user_note).await;
                                            self.set_running_phase(
                                                step,
                                                budget_steps,
                                                "已完成登录/验证接管，正在采集最新画面继续执行...",
                                            )
                                            .await;
                                            frame =
                                                self.capture_frame(req.mode, active_track).await?;
                                            let skipped_notes = vec![
                                                "auth_or_captcha_completed_by_human_takeover: inspect updated frame and proceed".to_string();
                                                batch.call_bindings.len().max(1)
                                            ];
                                            let opp_oai = self
                                                .sidecar
                                                .drain_opportunistic_openai_outputs(Some(
                                                    &sidecar_cb,
                                                ))
                                                .await;
                                            let opp_gem = self
                                                .sidecar
                                                .drain_opportunistic_gemini_results(Some(
                                                    &sidecar_cb,
                                                ))
                                                .await;
                                            outcome = self
                                                .coordinator
                                                .continue_after_execution(
                                                    &batch,
                                                    &skipped_notes,
                                                    &opp_oai,
                                                    &opp_gem,
                                                    false,
                                                    active_speed,
                                                    merged.as_deref(),
                                                    &frame,
                                                    Some(self.make_progress_callback(
                                                        step,
                                                        budget_steps,
                                                    )),
                                                )
                                                .await?;
                                            continue;
                                        }
                                    }
                                }
                                SafetyVerdict::RequireConfirmation { reason, .. } => {
                                    independent_confirm_reason = Some(reason);
                                }
                            }
                        }
                    }

                    let mut safety_ack = false;
                    let confirm_reason_opt = batch
                        .safety_prompt
                        .as_ref()
                        .map(|p| p.reason.clone())
                        .or(independent_confirm_reason);

                    if let Some(ref confirm_reason) = confirm_reason_opt {
                        if !Self::should_wait_on_gate(req) {
                            self.state.lock().await.cursor = None;
                            return Ok(TaskReceipt {
                                status: "needs_confirmation",
                                engine: active_engine,
                                model: active_model,
                                mode: req.mode,
                                track: active_track,
                                steps_executed: step.saturating_sub(1),
                                total_input_tokens: total_in,
                                total_cached_tokens: total_cached,
                                total_output_tokens: total_out,
                                elapsed_ms: run_start.elapsed().as_millis() as u64,
                                final_url: frame.current_url,
                                summary: format!(
                                    "待人工确认高风险动作：{} ({})",
                                    confirm_reason, batch.intent_summary
                                ),
                                step_digest,
                            });
                        }

                        self.maybe_gentle_wakeup_for_gate(req).await;
                        self.show_confirmation_target_preview(req.mode, &batch.actions, &frame)
                            .await;
                        let gate_reply_opt = self
                            .await_confirmation_ui(
                                step,
                                confirm_reason,
                                &batch.intent_summary,
                                req.gate_timeout_secs,
                            )
                            .await;
                        self.clear_confirmation_target_preview(req.mode).await;
                        let Some(payload) = gate_reply_opt else {
                            self.state.lock().await.cursor = None;
                            return Ok(TaskReceipt {
                                status: "needs_confirmation",
                                engine: active_engine,
                                model: active_model,
                                mode: req.mode,
                                track: active_track,
                                steps_executed: step.saturating_sub(1),
                                total_input_tokens: total_in,
                                total_cached_tokens: total_cached,
                                total_output_tokens: total_out,
                                elapsed_ms: run_start.elapsed().as_millis() as u64,
                                final_url: frame.current_url,
                                summary: format!("等待确认超时，已结束本轮：{confirm_reason}"),
                                step_digest,
                            });
                        };

                        if payload.decision == GateResolution::CancelTask {
                            return Ok(self
                                .finish_stopped(
                                    active_engine,
                                    &active_model,
                                    active_track,
                                    req,
                                    step.saturating_sub(1),
                                    total_in,
                                    total_cached,
                                    total_out,
                                    run_start,
                                    frame.current_url,
                                    step_digest,
                                    "用户拒绝了高风险动作确认，任务已安全终止",
                                )
                                .await);
                        }
                        if payload.decision == GateResolution::Replan {
                            if self.manual_pause_flag.load(Ordering::SeqCst) {
                                batch.usage = Default::default();
                                outcome = TurnOutcome::Execute(batch);
                                continue;
                            }
                            had_steering_or_retry = true;
                            self.drain_pending_steerings().await;
                            self.set_running_phase(
                                step,
                                budget_steps,
                                "已撤回旧操作，按新要求重新观察",
                            )
                            .await;
                            frame = self.capture_frame(req.mode, active_track).await?;
                            outcome = self
                                .replan(&batch, &frame, active_speed, step, budget_steps)
                                .await?;
                            continue;
                        }
                        safety_ack = batch.safety_prompt.is_some();
                    }

                    let abort_action_flag = {
                        let mut s = self.state.lock().await;
                        if !s.control.pending.is_empty()
                            || self.manual_pause_flag.load(Ordering::SeqCst)
                        {
                            batch.usage = Default::default();
                            outcome = TurnOutcome::Execute(batch);
                            continue;
                        }
                        if self.stop_flag.load(Ordering::SeqCst) {
                            outcome = TurnOutcome::Execute(batch);
                            continue;
                        }
                        self.progress_epoch.fetch_add(1, Ordering::Relaxed);
                        s.control.abort = Arc::new(AtomicBool::new(false));
                        s.cursor = Some(batch.next_cursor.clone());
                        s.phase = RunPhase::Running {
                            step,
                            max_steps: budget_steps,
                            active_intent: format!("执行：{}", batch.intent_summary),
                            pause_requested: false,
                        };
                        s.control.abort.clone()
                    };
                    self.emit_snapshot().await;

                    let pre_action_frame = frame.clone();
                    let baseline_url_path = frame
                        .current_url
                        .as_deref()
                        .and_then(|u| url::Url::parse(u).ok())
                        .map(|u| format!("{}{}", u.origin().ascii_serialization(), u.path()));
                    let baseline_tab_id = self.tabs.snapshot().active_tab_id;
                    let mut baseline_fg_hwnd = foreground_window_signature().0;

                    let mut effects = Vec::with_capacity(batch.actions.len());
                    let mut executed_badges = Vec::with_capacity(batch.actions.len());
                    let mut deferred_openai_outputs: Vec<(String, String)> = Vec::new();
                    let mut paused_mid_batch = false;
                    let mut pending_crop: Option<String> = None;
                    let mut pending_extract: Option<String> = None;

                    let action_count = batch.actions.len();
                    for (idx, act) in batch.actions.iter().enumerate() {
                        if self.stop_flag.load(Ordering::SeqCst)
                            || self.steering_interrupt_flag.load(Ordering::SeqCst)
                        {
                            break;
                        }
                        if self.manual_pause_flag.load(Ordering::SeqCst) {
                            paused_mid_batch = true;
                            effects.push("skipped_remaining_actions_due_to_user_pause".to_string());
                            break;
                        }

                        if action_count > 1 {
                            {
                                let mut s = self.state.lock().await;
                                s.phase = RunPhase::Running {
                                    step,
                                    max_steps: budget_steps,
                                    active_intent: format!(
                                        "连贯执行 ({}/{})：{}",
                                        idx + 1,
                                        action_count,
                                        act.human_badge()
                                    ),
                                    pause_requested: false,
                                };
                            }
                            self.emit_snapshot().await;
                        }

                        match act {
                            CanonicalAction::BackgroundWebResearch {
                                query,
                                task_handle,
                                allowed_domains,
                                intent,
                            } => {
                                let (call_id, is_async) = batch
                                    .call_bindings
                                    .get(idx)
                                    .map(|b| (b.call_id.clone(), b.is_async))
                                    .unwrap_or_else(|| (format!("bg_{step}_{idx}"), false));
                                self.sidecar
                                    .spawn_web_research(
                                        task_handle.clone(),
                                        call_id,
                                        is_async,
                                        query.clone(),
                                        allowed_domains.clone(),
                                        intent.clone(),
                                        Some(Arc::clone(&sidecar_cb)),
                                    )
                                    .await;
                                executed_badges.push(act.human_badge());
                                effects.push(format!(
                                    "started_async_background_research(handle={task_handle})"
                                ));
                            }
                            CanonicalAction::WaitForBackgroundTasks { task_handles, .. } => {
                                self.set_running_phase(
                                    step,
                                    budget_steps,
                                    &format!(
                                        "正在汇合后台并行查证结果 ({})...",
                                        task_handles.join(", ")
                                    ),
                                )
                                .await;
                                let (oai_ready, summary_val) = self
                                    .sidecar
                                    .await_handles(task_handles, 35, Some(&sidecar_cb))
                                    .await;
                                deferred_openai_outputs.extend(oai_ready);
                                executed_badges.push(act.human_badge());
                                effects.push(summary_val.to_string());
                            }
                            CanonicalAction::InspectMediaClip {
                                source, question, ..
                            } => {
                                self.set_running_phase(
                                    step,
                                    budget_steps,
                                    &format!("GPT-6.3 Astra 原生音视频检视：{source}..."),
                                )
                                .await;
                                match self
                                    .media_inspector
                                    .inspect_media_clip(&self.app, &self.tabs, source, question)
                                    .await
                                {
                                    Ok(analysis) => {
                                        executed_badges.push(act.human_badge());
                                        effects.push(format!(
                                            "astra_media_analysis({source})_succeeded"
                                        ));
                                        pending_extract = Some(format!(
                                            "[GPT-6.3 Astra Media Inspection ({source})]\n{analysis}"
                                        ));
                                    }
                                    Err(err) => {
                                        executed_badges.push(act.human_badge());
                                        effects.push(format!(
                                            "astra_media_analysis_error({source}): {err}"
                                        ));
                                    }
                                }
                            }
                            _ => {
                                let host_out = match req.mode {
                                    ExecutionMode::Browser => {
                                        execute_browser_action(
                                            &self.app,
                                            &self.tabs,
                                            frame.target.as_ref(),
                                            act,
                                            tempo,
                                            Some(abort_action_flag.clone()),
                                        )
                                        .await?
                                    }
                                    ExecutionMode::Desktop => {
                                        execute_desktop_action(
                                            Some(&self.app),
                                            frame.target.as_ref(),
                                            act,
                                            tempo,
                                            Some(abort_action_flag.clone()),
                                        )
                                        .await?
                                    }
                                };
                                match host_out {
                                    HostActionOutcome::Executed(note) => {
                                        executed_badges.push(act.human_badge());
                                        effects.push(note);
                                    }
                                    HostActionOutcome::RegionCropped { note, crop_b64 } => {
                                        executed_badges.push(act.human_badge());
                                        effects.push(note);
                                        pending_crop = Some(crop_b64);
                                    }
                                    HostActionOutcome::ExtractedContent { note, content } => {
                                        executed_badges.push(act.human_badge());
                                        effects.push(note);
                                        pending_extract = Some(content);
                                    }
                                    HostActionOutcome::InterruptedByPause => {
                                        effects.push(
                                            "interrupted_mid_glide_by_user_pause".to_string(),
                                        );
                                        paused_mid_batch =
                                            !self.steering_interrupt_flag.load(Ordering::SeqCst);
                                        break;
                                    }
                                }
                            }
                        }

                        if idx + 1 < action_count
                            && self.steering_interrupt_flag.swap(false, Ordering::SeqCst)
                        {
                            effects.push(
                                "mid_batch_interrupted_to_apply_new_user_instruction".to_string(),
                            );
                            executed_badges.push("新指令重规划".to_string());
                            break;
                        }

                        if idx + 1 < batch.actions.len()
                            && (batch.actions[idx + 1].is_coordinate_dependent()
                                || matches!(
                                    batch.actions[idx + 1],
                                    CanonicalAction::TypeText { .. }
                                        | CanonicalAction::PressKeys { .. }
                                ))
                        {
                            if req.mode == ExecutionMode::Browser {
                                let now_snap = self.tabs.snapshot();
                                let now_url_path = self
                                    .tabs
                                    .active_url()
                                    .and_then(|u| url::Url::parse(&u).ok())
                                    .map(|u| {
                                        format!("{}{}", u.origin().ascii_serialization(), u.path())
                                    });
                                if now_snap.active_tab_id != baseline_tab_id
                                    || (baseline_url_path.is_some()
                                        && now_url_path.is_some()
                                        && baseline_url_path != now_url_path)
                                {
                                    effects.push(
                                        "mid_batch_route_or_tab_changed_early_refresh".to_string(),
                                    );
                                    break;
                                }
                            } else {
                                let now_hwnd = foreground_window_signature().0;
                                if now_hwnd != 0 && baseline_fg_hwnd != now_hwnd {
                                    if baseline_fg_hwnd == 0
                                        || crate::desktop_host::is_own_process_hwnd(
                                            baseline_fg_hwnd,
                                        )
                                    {
                                        // First Click in a Click+TypeText batch naturally transfers focus
                                        // from our own Copilot window to the user's target external window.
                                        baseline_fg_hwnd = now_hwnd;
                                    } else {
                                        effects.push(
                                            "mid_batch_window_changed_early_refresh".to_string(),
                                        );
                                        break;
                                    }
                                }
                            }
                        }

                        if idx + 1 < action_count
                            && !self.stop_flag.load(Ordering::SeqCst)
                            && !self.manual_pause_flag.load(Ordering::SeqCst)
                        {
                            let pause_ms = tempo.batch_pause_ms();
                            if pause_ms > 0 {
                                tokio::time::sleep(Duration::from_millis(pause_ms)).await;
                            }
                        }
                    }

                    if self.stop_flag.load(Ordering::SeqCst) {
                        outcome = TurnOutcome::Execute(batch);
                        continue;
                    }
                    if paused_mid_batch {
                        executed_badges.push("中途暂停拦截".to_string());
                    }
                    let effect_joined = effects.join("; ");
                    step_digest.push(format!("Step {step}: {}", batch.intent_summary));

                    // Record flight step onto 24-step Flight Recorder with target crosshair (`WP18`)
                    let target_pt = extract_first_point(&batch.actions, &pre_action_frame);
                    self.media_inspector.record_flight_step(
                        step,
                        &batch.intent_summary,
                        &effect_joined,
                        target_pt,
                        &pre_action_frame,
                    );

                    frame = self.capture_frame(req.mode, active_track).await?;
                    frame.region_crop_b64 = pending_crop.clone();
                    frame.extracted_content = pending_extract.clone();

                    {
                        let mut s = self.state.lock().await;
                        s.current_url = frame.current_url.clone();
                        s.last_telemetry = Some(frame.telemetry_line());
                        let total_ledger_idx = s.ledger.entries.len() + 1;
                        let mut entry = LedgerEntry {
                            step: total_ledger_idx,
                            engine: active_engine,
                            model: active_model.clone(),
                            intent: batch.intent_summary.clone(),
                            host_outcome: effect_joined.clone(),
                            url: pre_action_frame.current_url.clone(),
                        };
                        s.ledger.record(entry.clone());
                        if req.mode == ExecutionMode::Desktop {
                            entry.url = crate::playbook_store::derive_target_key(
                                req.mode,
                                &pre_action_frame,
                            )
                            .map(|x| x.0);
                        }
                        this_run.record(entry);
                        let id = s.next_event_id;
                        s.next_event_id += 1;
                        s.timeline.push(TimelineItem {
                            id,
                            kind: "action",
                            engine: active_engine.as_str().to_string(),
                            model: active_model.clone(),
                            reasoning: batch.reasoning.clone(),
                            title: batch.intent_summary.clone(),
                            detail: frame.telemetry_line(),
                            badges: executed_badges,
                            input_tokens: batch.usage.input_tokens,
                            cached_tokens: batch.usage.cached_tokens,
                            output_tokens: batch.usage.output_tokens,
                            elapsed_ms: batch.usage.elapsed_ms,
                        });
                    }
                    self.emit_snapshot().await;
                    let sync_live_id = match self.state.lock().await.control.owner {
                        RunOwner::Live(live_id) => live_id,
                        _ => 0,
                    };
                    if self.companion_active() || sync_live_id != 0 {
                        let note = format!(
                            "[CUA 自主推进中 · 第 {step}/{budget_steps} 步已完成（视频流可能滞后 1-3 秒，严禁盲目语音改口打断）] 本步动作：{}；执行结果：{}。",
                            batch.intent_summary.chars().take(150).collect::<String>(),
                            effect_joined.chars().take(180).collect::<String>()
                        );
                        let _ = self.app.emit(
                            crate::live_duplex::LIVE_STEP_SYNC_EVENT,
                            (sync_live_id, note),
                        );
                    }

                    let manual_pause =
                        paused_mid_batch || self.manual_pause_flag.swap(false, Ordering::SeqCst);
                    let is_voice_hold = if manual_pause {
                        self.voice_hold_pause_flag.swap(false, Ordering::SeqCst)
                    } else {
                        false
                    };
                    let gate_reason = if manual_pause {
                        if is_voice_hold {
                            Some("按住录音期间已自动停住键鼠（直接说出修改指令将自动接续，也可手动操作后点继续）".to_string())
                        } else {
                            Some("你点击了暂停接管，后续动作已安全冻结挂起".to_string())
                        }
                    } else {
                        frame.gate_detected.clone()
                    };

                    let mut gate_note: Option<String> = None;

                    if let Some(ref reason) = gate_reason {
                        match self
                            .handle_takeover_gate(
                                step,
                                reason,
                                is_voice_hold,
                                &frame,
                                req,
                                active_engine,
                                &active_model,
                                active_track,
                                total_in,
                                total_cached,
                                total_out,
                                run_start,
                                &step_digest,
                            )
                            .await?
                        {
                            TakeoverOutcome::Stopped(early) => return Ok(early),
                            TakeoverOutcome::Resumed { user_note } => {
                                had_steering_or_retry = true;
                                self.manual_pause_flag.store(false, Ordering::SeqCst);
                                if let Some(ref note) = user_note {
                                    self.record_steering_note(note, "插话引导").await;
                                }
                                gate_note = user_note;
                                self.set_running_phase(
                                    step + 1,
                                    budget_steps,
                                    "已完成人工接管，正在采集最新画面继续规划...",
                                )
                                .await;
                                frame = self.capture_frame(req.mode, active_track).await?;
                            }
                        }
                    }

                    // Opportunistically piggyback any completed background research outputs (`WP16`)
                    deferred_openai_outputs.extend(
                        self.sidecar
                            .drain_opportunistic_openai_outputs(Some(&sidecar_cb))
                            .await,
                    );
                    let opportunistic_gemini = self
                        .sidecar
                        .drain_opportunistic_gemini_results(Some(&sidecar_cb))
                        .await;

                    let steering_for_next_turn = self.merge_with_pending_steerings(gate_note).await;
                    if steering_for_next_turn.is_some() {
                        had_steering_or_retry = true;
                        if gate_reason.is_none() {
                            self.set_running_phase(
                                step + 1,
                                budget_steps,
                                "已纳入你的追加指令，正在结合最新画面规划下一步...",
                            )
                            .await;
                        }
                    }

                    // =========================================================
                    // Cache-Preserving 4-Stage Lifecycle `AutoGearController` (`WP15`)
                    // =========================================================
                    if gate_reason.is_none() && steering_for_next_turn.is_none() {
                        if let Some(ref mut ctrl) = auto_ctrl {
                            match ctrl.observe_step_and_adapt(req.mode, &batch.actions, &frame) {
                                None => {}
                                Some(AutoAdaptation::SameModelBoost {
                                    new_track,
                                    new_speed,
                                    reason,
                                }) => {
                                    had_steering_or_retry = true;
                                    let track_changed = new_track != active_track;
                                    active_track = new_track;
                                    active_speed = new_speed;
                                    batch.next_cursor.track = active_track;
                                    if track_changed {
                                        frame = self.capture_frame(req.mode, active_track).await?;
                                        frame.region_crop_b64 = pending_crop;
                                        frame.extracted_content = pending_extract;
                                    }
                                    {
                                        let mut s = self.state.lock().await;
                                        s.track = active_track;
                                        s.speed = active_speed;
                                        s.auto_gear_reason =
                                            Some(format!("{active_model} · {reason}"));
                                    }
                                    self.emit_snapshot().await;
                                }
                                Some(AutoAdaptation::ModelEscalation {
                                    next_engine,
                                    next_model,
                                    next_track,
                                    next_speed,
                                    reason,
                                }) => {
                                    had_steering_or_retry = true;
                                    let prev_mod = active_model.clone();
                                    active_engine = next_engine;
                                    active_model = next_model.clone();
                                    if next_track != active_track {
                                        active_track = next_track;
                                        frame = self.capture_frame(req.mode, active_track).await?;
                                        frame.region_crop_b64 = pending_crop;
                                        frame.extracted_content = pending_extract;
                                    }
                                    active_speed = next_speed;
                                    let ledger_snap = {
                                        let mut s = self.state.lock().await;
                                        s.cursor = None;
                                        s.track = active_track;
                                        s.speed = active_speed;
                                        s.auto_gear_reason =
                                            Some(format!("{active_model} · {reason}"));
                                        let id = s.next_event_id;
                                        s.next_event_id += 1;
                                        s.timeline.push(TimelineItem {
                                            id,
                                            kind: "handoff",
                                            engine: active_engine.as_str().to_string(),
                                            model: active_model.clone(),
                                            reasoning: None,
                                            title: format!(
                                                "⚡ Auto 升档救援：{prev_mod} → {active_model}"
                                            ),
                                            detail: reason,
                                            badges: vec!["Auto Escalation".to_string()],
                                            input_tokens: 0,
                                            cached_tokens: 0,
                                            output_tokens: 0,
                                            elapsed_ms: 0,
                                        });
                                        s.ledger.clone()
                                    };
                                    self.emit_snapshot().await;

                                    let _ = ledger_snap;
                                    let mut rescue_goal = format!(
                                        "Continue accomplishing the user's goal from the current screen state without repeating stalled clicks: {}",
                                        active_goal
                                    );
                                    outcome = match self
                                        .start_or_followup_goal_interruptible(
                                            step + 1,
                                            budget_steps,
                                            active_engine,
                                            &active_model,
                                            req,
                                            active_track,
                                            active_speed,
                                            cache_key,
                                            &mut rescue_goal,
                                            None,
                                            &mut frame,
                                            total_in,
                                            total_cached,
                                            total_out,
                                            run_start,
                                            &step_digest,
                                            &mut had_steering_or_retry,
                                        )
                                        .await?
                                    {
                                        Ok(out) => out,
                                        Err(early) => return Ok(early),
                                    };
                                    step += 1;
                                    continue;
                                }
                            }
                        }
                    }

                    outcome = match self
                        .continue_after_execution_interruptible(
                            step + 1,
                            budget_steps,
                            &batch,
                            &effects,
                            deferred_openai_outputs,
                            opportunistic_gemini,
                            safety_ack,
                            active_speed,
                            steering_for_next_turn,
                            &mut frame,
                            req,
                            active_engine,
                            &active_model,
                            active_track,
                            total_in,
                            total_cached,
                            total_out,
                            run_start,
                            &step_digest,
                            &sidecar_cb,
                            &mut had_steering_or_retry,
                        )
                        .await?
                    {
                        Ok(out) => out,
                        Err(early) => return Ok(early),
                    };
                    step += 1;
                }
            }
        }

        let msg = format!("已达到单次步数预算上限（{budget_steps} 步），执行泵已安全停机。");
        {
            let mut s = self.state.lock().await;
            s.phase = RunPhase::Stopped {
                reason: msg.clone(),
            };
        }
        self.emit_snapshot().await;

        Ok(TaskReceipt {
            status: "max_steps_reached",
            engine: active_engine,
            model: active_model,
            mode: req.mode,
            track: active_track,
            steps_executed: budget_steps,
            total_input_tokens: total_in,
            total_cached_tokens: total_cached,
            total_output_tokens: total_out,
            elapsed_ms: run_start.elapsed().as_millis() as u64,
            final_url: frame.current_url,
            summary: msg,
            step_digest,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn start_or_followup_goal_interruptible(
        self: &Arc<Self>,
        step: usize,
        budget_steps: usize,
        active_engine: EngineId,
        active_model: &str,
        req: &RunTaskRequest,
        active_track: BrowserTrack,
        active_speed: ThinkingSpeed,
        cache_key: &str,
        goal_text: &mut String,
        existing_cursor: Option<&VendorCursor>,
        frame: &mut ObservationFrame,
        total_in: u64,
        total_cached: u64,
        total_out: u64,
        run_start: Instant,
        step_digest: &[String],
        had_steering_or_retry: &mut bool,
    ) -> Result<Result<TurnOutcome, TaskReceipt>, String> {
        loop {
            let pb_hint = self.playbooks.match_active_hint(req.mode, frame);
            let ledger_snap = self.state.lock().await.ledger.clone();
            let progress_cb = Some(self.make_progress_callback(step, budget_steps));
            let infer_fut = self.coordinator.start_or_followup_goal(
                active_engine,
                active_model,
                req.mode,
                active_track,
                active_speed,
                cache_key,
                goal_text,
                pb_hint.as_deref(),
                existing_cursor,
                &ledger_snap,
                frame,
                progress_cb,
            );
            tokio::select! {
                biased;
                _ = self.wait_for_inference_interrupt() => {
                    if self.stop_flag.load(Ordering::SeqCst) {
                        return Ok(Err(self
                            .finish_stopped(
                                active_engine,
                                active_model,
                                active_track,
                                req,
                                step.saturating_sub(1),
                                total_in,
                                total_cached,
                                total_out,
                                run_start,
                                frame.current_url.clone(),
                                step_digest.to_vec(),
                                "已响应急停指令终止执行",
                            )
                            .await));
                    }
                    if self.manual_pause_flag.swap(false, Ordering::SeqCst) {
                        let is_voice_hold =
                            self.voice_hold_pause_flag.swap(false, Ordering::SeqCst);
                        let reason_msg = if is_voice_hold {
                            "按住录音期间已自动停住键鼠（直接说出修改指令将自动接续，也可手动操作后点继续）"
                        } else {
                            "你点击了暂停接管，云端推理已即时中断并安全挂起"
                        };
                        match self
                            .handle_takeover_gate(
                                step,
                                reason_msg,
                                is_voice_hold,
                                frame,
                                req,
                                active_engine,
                                active_model,
                                active_track,
                                total_in,
                                total_cached,
                                total_out,
                                run_start,
                                step_digest,
                            )
                            .await?
                        {
                            TakeoverOutcome::Stopped(early) => return Ok(Err(early)),
                            TakeoverOutcome::Resumed { user_note } => {
                                *had_steering_or_retry = true;
                                self.manual_pause_flag.store(false, Ordering::SeqCst);
                                if let Some(ref note) = user_note {
                                    self.record_steering_note(note, "插话引导").await;
                                }
                                if let Some(merged) = self.merge_with_pending_steerings(user_note).await {
                                    goal_text.push_str(&format!("\n[用户补充引导]: {merged}"));
                                }
                                self.set_running_phase(
                                    step,
                                    budget_steps,
                                    "已完成人工接管，正在重新采集画面启动规划...",
                                )
                                .await;
                                *frame = self.capture_frame(req.mode, active_track).await?;
                                continue;
                            }
                        }
                    }
                    if let Some(steered) = self.drain_pending_steerings().await {
                        *had_steering_or_retry = true;
                        goal_text.push_str(&format!("\n[用户补充引导]: {steered}"));
                        self.set_running_phase(
                            step,
                            budget_steps,
                            "已即时纳入你的追加指令，正在结合最新画面重规划...",
                        )
                        .await;
                        *frame = self.capture_frame(req.mode, active_track).await?;
                        continue;
                    }
                }
                res = infer_fut => return Ok(Ok(res?)),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn continue_after_execution_interruptible(
        self: &Arc<Self>,
        step: usize,
        budget_steps: usize,
        batch: &PlannedActionBatch,
        effects: &[String],
        mut deferred_openai_outputs: Vec<(String, String)>,
        mut opportunistic_gemini: Vec<serde_json::Value>,
        safety_ack: bool,
        active_speed: ThinkingSpeed,
        mut steering_note: Option<String>,
        frame: &mut ObservationFrame,
        req: &RunTaskRequest,
        active_engine: EngineId,
        active_model: &str,
        active_track: BrowserTrack,
        total_in: u64,
        total_cached: u64,
        total_out: u64,
        run_start: Instant,
        step_digest: &[String],
        sidecar_cb: &SidecarChangeCallback,
        had_steering_or_retry: &mut bool,
    ) -> Result<Result<TurnOutcome, TaskReceipt>, String> {
        loop {
            let progress_cb = Some(self.make_progress_callback(step, budget_steps));
            let infer_fut = self.coordinator.continue_after_execution(
                batch,
                effects,
                &deferred_openai_outputs,
                &opportunistic_gemini,
                safety_ack,
                active_speed,
                steering_note.as_deref(),
                frame,
                progress_cb,
            );
            tokio::select! {
                biased;
                _ = self.wait_for_inference_interrupt() => {
                    if self.stop_flag.load(Ordering::SeqCst) {
                        return Ok(Err(self
                            .finish_stopped(
                                active_engine,
                                active_model,
                                active_track,
                                req,
                                step.saturating_sub(1),
                                total_in,
                                total_cached,
                                total_out,
                                run_start,
                                frame.current_url.clone(),
                                step_digest.to_vec(),
                                "已响应急停指令终止执行",
                            )
                            .await));
                    }
                    if self.manual_pause_flag.swap(false, Ordering::SeqCst) {
                        let is_voice_hold =
                            self.voice_hold_pause_flag.swap(false, Ordering::SeqCst);
                        let reason_msg = if is_voice_hold {
                            "按住录音期间已自动停住键鼠（直接说出修改指令将自动接续，也可手动操作后点继续）"
                        } else {
                            "你点击了暂停接管，云端推理已即时中断并安全挂起"
                        };
                        match self
                            .handle_takeover_gate(
                                step.saturating_sub(1).max(1),
                                reason_msg,
                                is_voice_hold,
                                frame,
                                req,
                                active_engine,
                                active_model,
                                active_track,
                                total_in,
                                total_cached,
                                total_out,
                                run_start,
                                step_digest,
                            )
                            .await?
                        {
                            TakeoverOutcome::Stopped(early) => return Ok(Err(early)),
                            TakeoverOutcome::Resumed { user_note } => {
                                *had_steering_or_retry = true;
                                self.manual_pause_flag.store(false, Ordering::SeqCst);
                                if let Some(ref note) = user_note {
                                    self.record_steering_note(note, "插话引导").await;
                                }
                                let newly_queued = self.merge_with_pending_steerings(user_note).await;
                                steering_note = match (steering_note.take(), newly_queued) {
                                    (Some(a), Some(b)) => Some(format!("{a}\n{b}")),
                                    (Some(a), None) => Some(a),
                                    (None, Some(b)) => Some(b),
                                    (None, None) => Some("用户已在中途暂停并手动接管调整界面，现已交还控制权，请结合最新画面继续。".to_string()),
                                };
                                deferred_openai_outputs.extend(
                                    self.sidecar
                                        .drain_opportunistic_openai_outputs(Some(sidecar_cb))
                                        .await,
                                );
                                opportunistic_gemini.extend(
                                    self.sidecar
                                        .drain_opportunistic_gemini_results(Some(sidecar_cb))
                                        .await,
                                );
                                self.set_running_phase(
                                    step,
                                    budget_steps,
                                    "已完成人工接管，正在采集最新画面继续规划...",
                                )
                                .await;
                                *frame = self.capture_frame(req.mode, active_track).await?;
                                continue;
                            }
                        }
                    }
                    if let Some(extra) = self.drain_pending_steerings().await {
                        *had_steering_or_retry = true;
                        steering_note = match steering_note.take() {
                            Some(prev) => Some(format!("{prev}\n{extra}")),
                            None => Some(extra),
                        };
                        deferred_openai_outputs.extend(
                            self.sidecar
                                .drain_opportunistic_openai_outputs(Some(sidecar_cb))
                                .await,
                        );
                        opportunistic_gemini.extend(
                            self.sidecar
                                .drain_opportunistic_gemini_results(Some(sidecar_cb))
                                .await,
                        );
                        self.set_running_phase(
                            step,
                            budget_steps,
                            "已即时纳入你的追加指令，正在结合最新画面重规划...",
                        )
                        .await;
                        *frame = self.capture_frame(req.mode, active_track).await?;
                        continue;
                    }
                }
                res = infer_fut => return Ok(Ok(res?)),
            }
        }
    }

    async fn set_running_phase(&self, step: usize, max_steps: usize, intent: &str) {
        {
            let mut s = self.state.lock().await;
            s.phase = RunPhase::Running {
                step,
                max_steps,
                active_intent: intent.to_string(),
                pause_requested: false,
            };
        }
        self.emit_snapshot().await;
    }

    async fn record_steering_note(&self, note: &str, badge_label: &str) {
        let trimmed = note.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut s = self.state.lock().await;
        if let Some(ref mut goal) = s.ledger.original_goal {
            goal.push_str(&format!(" | [{badge_label}]: {trimmed}"));
        }
        let id = s.next_event_id;
        s.next_event_id += 1;
        s.timeline.push(TimelineItem {
            id,
            kind: "steering",
            engine: "user".to_string(),
            model: String::new(),
            reasoning: None,
            title: trimmed.to_string(),
            detail: badge_label.to_string(),
            badges: vec![badge_label.to_string()],
            input_tokens: 0,
            cached_tokens: 0,
            output_tokens: 0,
            elapsed_ms: 0,
        });
    }

    async fn capture_frame(
        &self,
        mode: ExecutionMode,
        track: BrowserTrack,
    ) -> Result<ObservationFrame, String> {
        match mode {
            ExecutionMode::Browser => {
                capture_browser_observation(&self.app, &self.tabs, track).await
            }
            ExecutionMode::Desktop => {
                let (vis_mode, hw_stealth_ok) = {
                    let s = self.state.lock().await;
                    (s.capture_visibility, s.capture_stealth_active)
                };
                if vis_mode == CaptureVisibilityMode::HardwareStealth && hw_stealth_ok {
                    capture_desktop_observation().await
                } else {
                    // StreamFriendly (Default): ZERO window hiding / ZERO flicker!
                    // OBS, screen share, and RustDesk/ToDesk/Parsec always see the Floating Pod,
                    // while we mask `copilot-pod`'s physical rectangle off-screen in Rust memory!
                    let mask_rect = self
                        .app
                        .get_webview_window(COPILOT_WINDOW)
                        .and_then(|pod| copilot_physical_rect_on_primary(&pod));
                    capture_desktop_observation_masked(mask_rect).await
                }
            }
        }
    }

    async fn await_confirmation_ui(
        &self,
        step: usize,
        reason: &str,
        proposed_intent: &str,
        timeout_secs: Option<u64>,
    ) -> Option<GateReply> {
        let mut s = self.state.lock().await;
        if !s.control.pending.is_empty() || self.manual_pause_flag.load(Ordering::SeqCst) {
            return Some(GateReply {
                decision: GateResolution::Replan,
                ..GateReply::cancel()
            });
        }
        let sync_live_id = match s.control.owner {
            RunOwner::Live(id) => id,
            _ => 0,
        };
        s.pending_live_proposal = None;
        let rx = s.control.park();
        s.phase = RunPhase::AwaitingConfirmation {
            step,
            reason: reason.to_string(),
            proposed_intent: proposed_intent.to_string(),
        };
        let id = s.next_event_id;
        s.next_event_id += 1;
        s.timeline.push(TimelineItem {
            id,
            kind: "gate",
            engine: "guardrail".to_string(),
            model: String::new(),
            reasoning: None,
            title: "等待高风险动作确认".to_string(),
            detail: format!("{reason} — 拟执行：{proposed_intent}"),
            badges: vec!["Require Confirmation".to_string()],
            input_tokens: 0,
            cached_tokens: 0,
            output_tokens: 0,
            elapsed_ms: 0,
        });
        drop(s);
        self.emit_snapshot().await;

        let short_reason: String = reason.chars().take(110).collect();
        let short_intent: String = proposed_intent.chars().take(110).collect();
        let gate_note = format!(
            "[正常安全护栏审批 · 严禁干预或叫停] CUA 已按预期停靠在确认卡（原因：{short_reason}；待批准动作：{short_intent}），正等待用户本人点击『批准继续』或『取消任务』。这是完全正常的预期保护流程，绝不要惊慌，绝不要调用 steer_active_cua 或 pause_or_stop_cua！"
        );
        let _ = self.app.emit(
            crate::live_duplex::LIVE_STEP_SYNC_EVENT,
            (sync_live_id, gate_note),
        );
        let spoken_nudge = format!(
            "界面操作已按安全护栏正常停靠确认（{short_intent}）。请用一句平静简短的中文提醒用户在右下角点『批准继续』即可，不要叫停任务。"
        );
        let _ = self.app.emit(
            crate::live_duplex::LIVE_COMMENTARY_SYNC_EVENT,
            (sync_live_id, spoken_nudge),
        );

        Self::wait_for_gate(rx, timeout_secs).await
    }

    async fn show_confirmation_target_preview(
        &self,
        mode: ExecutionMode,
        actions: &[CanonicalAction],
        frame: &ObservationFrame,
    ) {
        let preview_steps = extract_confirmation_preview_steps(actions, frame);
        if preview_steps.is_empty() {
            return;
        }
        match mode {
            ExecutionMode::Browser => {
                let _ = show_browser_spotlight_steps_ext(
                    &self.app,
                    &self.tabs,
                    &preview_steps,
                    180_000,
                    true,
                )
                .await;
            }
            ExecutionMode::Desktop => {
                show_desktop_spotlight_steps_ext(&self.app, preview_steps, 180_000, true);
            }
        }
    }

    async fn clear_confirmation_target_preview(&self, mode: ExecutionMode) {
        match mode {
            ExecutionMode::Browser => {
                dismiss_browser_spotlight_gracefully(&self.app, &self.tabs).await;
            }
            ExecutionMode::Desktop => {
                dismiss_desktop_spotlight_gracefully(&self.app);
            }
        }
    }

    async fn wait_for_gate(
        rx: oneshot::Receiver<GateReply>,
        timeout: Option<u64>,
    ) -> Option<GateReply> {
        let result = match timeout {
            Some(secs) => tokio::time::timeout(Duration::from_secs(secs.max(1)), rx)
                .await
                .ok()?,
            None => rx.await,
        };
        Some(result.unwrap_or_else(|_| GateReply::cancel()))
    }

    async fn await_budget_extension_ui(
        &self,
        step: usize,
        max_steps: usize,
        last_intent: &str,
    ) -> GateReply {
        let (rx, sync_live_id) = {
            let mut s = self.state.lock().await;
            let lid = match s.control.owner {
                RunOwner::Live(id) => id,
                _ => 0,
            };
            s.pending_live_proposal = None;
            s.phase = RunPhase::AwaitingBudgetExtension {
                step,
                max_steps,
                last_intent: last_intent.to_string(),
            };
            (s.control.park(), lid)
        };
        self.emit_snapshot().await;
        let short_intent: String = last_intent.chars().take(100).collect();
        let _ = self.app.emit(
            crate::live_duplex::LIVE_STEP_SYNC_EVENT,
            (
                sync_live_id,
                format!(
                    "[正常步数续杯门禁 · 严禁干预] CUA 已执行 {step}/{max_steps} 步并在右下角弹出『+10步继续』续杯卡（下一步：{short_intent}），正静候用户点击，请勿调用 steer 或 pause。"
                ),
            ),
        );
        let _ = self.app.emit(
            crate::live_duplex::LIVE_COMMENTARY_SYNC_EVENT,
            (
                sync_live_id,
                format!("当前已到达 {max_steps} 步预算上限并安全停靠，请用一句平静简短的话提醒用户在右下角点『+10步继续』即可。"),
            ),
        );
        rx.await.unwrap_or_else(|_| GateReply::cancel())
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_takeover_gate(
        &self,
        step: usize,
        reason: &str,
        is_voice_hold: bool,
        frame: &ObservationFrame,
        req: &RunTaskRequest,
        engine: EngineId,
        active_model: &str,
        active_track: BrowserTrack,
        total_in: u64,
        total_cached: u64,
        total_out: u64,
        run_start: Instant,
        step_digest: &[String],
    ) -> Result<TakeoverOutcome, String> {
        let (rx, sync_live_id) = {
            let mut s = self.state.lock().await;
            let lid = match s.control.owner {
                RunOwner::Live(id) => id,
                _ => 0,
            };
            s.pending_live_proposal = None;
            s.control.voice_hold_paused = is_voice_hold;
            s.phase = RunPhase::AwaitingUserTakeover {
                step,
                reason: reason.to_string(),
                url: frame.current_url.clone(),
            };
            let id = s.next_event_id;
            s.next_event_id += 1;
            s.timeline.push(TimelineItem {
                id,
                kind: "gate",
                engine: "takeover".to_string(),
                model: String::new(),
                reasoning: None,
                title: "已挂起等待人工接管".to_string(),
                detail: format!("{reason}。手动调整完成后点击继续即可无缝恢复上下文。"),
                badges: vec!["Human Takeover".to_string()],
                input_tokens: 0,
                cached_tokens: 0,
                output_tokens: 0,
                elapsed_ms: 0,
            });
            (
                Self::should_wait_on_gate(req).then(|| s.control.park()),
                lid,
            )
        };

        let Some(rx) = rx else {
            return Ok(TakeoverOutcome::Stopped(TaskReceipt {
                status: "needs_user_takeover",
                engine,
                model: active_model.to_string(),
                mode: req.mode,
                track: active_track,
                steps_executed: step,
                total_input_tokens: total_in,
                total_cached_tokens: total_cached,
                total_output_tokens: total_out,
                elapsed_ms: run_start.elapsed().as_millis() as u64,
                final_url: frame.current_url.clone(),
                summary: format!("需要人工介入（{reason}），本轮已结束。"),
                step_digest: step_digest.to_vec(),
            }));
        };

        self.emit_snapshot().await;
        if !is_voice_hold {
            let short_reason: String = reason.chars().take(120).collect();
            let _ = self.app.emit(
                crate::live_duplex::LIVE_STEP_SYNC_EVENT,
                (
                    sync_live_id,
                    format!(
                        "[正常人工接管挂起 · 静候用户] CUA 已安全挂起（{short_reason}），等待用户手动处理后点击继续，请勿重复调用暂停或叫停。"
                    ),
                ),
            );
        }
        self.maybe_gentle_wakeup_for_gate(req).await;

        let Some(payload) = Self::wait_for_gate(rx, req.gate_timeout_secs).await else {
            return Ok(TakeoverOutcome::Stopped(TaskReceipt {
                status: "needs_user_takeover",
                engine,
                model: active_model.to_string(),
                mode: req.mode,
                track: active_track,
                steps_executed: step,
                total_input_tokens: total_in,
                total_cached_tokens: total_cached,
                total_output_tokens: total_out,
                elapsed_ms: run_start.elapsed().as_millis() as u64,
                final_url: frame.current_url.clone(),
                summary: format!("遇到需人工介入环节（{reason}），等待接管超时，本轮已结束。"),
                step_digest: step_digest.to_vec(),
            }));
        };

        if payload.decision == GateResolution::CancelTask {
            let stopped = self
                .finish_stopped(
                    engine,
                    active_model,
                    active_track,
                    req,
                    step,
                    total_in,
                    total_cached,
                    total_out,
                    run_start,
                    frame.current_url.clone(),
                    step_digest.to_vec(),
                    "人工接管期间取消了本次任务",
                )
                .await;
            return Ok(TakeoverOutcome::Stopped(stopped));
        }
        let clean_note = payload
            .user_note
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Ok(TakeoverOutcome::Resumed {
            user_note: clean_note,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn finish_stopped(
        &self,
        engine: EngineId,
        active_model: &str,
        active_track: BrowserTrack,
        req: &RunTaskRequest,
        steps_executed: usize,
        total_in: u64,
        total_cached: u64,
        total_out: u64,
        run_start: Instant,
        final_url: Option<String>,
        step_digest: Vec<String>,
        reason: &str,
    ) -> TaskReceipt {
        {
            let mut s = self.state.lock().await;
            s.pending_live_proposal = None;
            s.cursor = None;
            s.phase = RunPhase::Stopped {
                reason: reason.to_string(),
            };
        }
        self.emit_snapshot().await;
        TaskReceipt {
            status: "stopped",
            engine,
            model: active_model.to_string(),
            mode: req.mode,
            track: active_track,
            steps_executed,
            total_input_tokens: total_in,
            total_cached_tokens: total_cached,
            total_output_tokens: total_out,
            elapsed_ms: run_start.elapsed().as_millis() as u64,
            final_url,
            summary: reason.to_string(),
            step_digest,
        }
    }

    async fn emit_snapshot(&self) -> RuntimeSnapshot {
        let snap = self.snapshot().await;
        let _ = self.app.emit_to(COPILOT_WINDOW, "cua://state", &snap);
        let _ = self.progress_tx.send(snap.clone());
        snap
    }
}

fn extract_first_point(
    actions: &[CanonicalAction],
    frame: &ObservationFrame,
) -> Option<ViewportPoint> {
    for act in actions {
        match act {
            CanonicalAction::Click { point, .. } => return Some(*point),
            CanonicalAction::TypeText {
                point: Some(pt), ..
            } => return Some(*pt),
            CanonicalAction::Drag { from, .. } => return Some(*from),
            CanonicalAction::A11yClick { target_ref }
            | CanonicalAction::A11yType { target_ref, .. } => {
                if let Some(ref snap) = frame.a11y_snapshot {
                    if let Some(el) = snap.elements.iter().find(|e| &e.ref_id == target_ref) {
                        if let Some([u, v]) = el.center {
                            return Some(ViewportPoint::clamped(u, v));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    None
}

/// Extract Amber Gold X-Ray preview waypoints (`SpotlightTone::Warn`, `0ms` zero-LLM cost) for
/// `RunPhase::AwaitingConfirmation` so the user can visually verify the exact button/field CUA
/// intends to click or submit before clicking `[批准继续]` (`WP74`).
pub fn extract_confirmation_preview_steps(
    actions: &[CanonicalAction],
    frame: &ObservationFrame,
) -> Vec<SpotlightStep> {
    let mut out = Vec::new();
    let resolve_ref_step = |target_ref: &str, badge: String| -> Option<SpotlightStep> {
        let snap = frame.a11y_snapshot.as_ref()?;
        let el = snap.elements.iter().find(|e| e.ref_id == target_ref)?;
        if let Some([u1, v1, u2, v2]) = el.bbox {
            let w = (u2 - u1).abs();
            let h = (v2 - v1).abs();
            if (0.02..=0.45).contains(&w) && (0.015..=0.20).contains(&h) {
                return Some(SpotlightStep {
                    point: [u1.clamp(0.01, 0.98), v1.clamp(0.01, 0.98)],
                    end_point: Some([u2.clamp(0.02, 0.99), v2.clamp(0.02, 0.99)]),
                    style: SpotlightStyle::Box,
                    tone: SpotlightTone::Warn,
                    pre_revealed: false,
                    step_num: None,
                    label: badge,
                });
            }
        }
        let [cu, cv] = el.center?;
        Some(SpotlightStep {
            point: [cu.clamp(0.01, 0.99), cv.clamp(0.01, 0.99)],
            end_point: None,
            style: SpotlightStyle::Ring,
            tone: SpotlightTone::Warn,
            pre_revealed: false,
            step_num: None,
            label: badge,
        })
    };

    for act in actions.iter().take(6) {
        let lbl = format!("待批准：{}", act.human_badge());
        match act {
            CanonicalAction::Click { point, .. }
            | CanonicalAction::Move { point }
            | CanonicalAction::Scroll { point, .. } => out.push(SpotlightStep {
                point: [point.u.clamp(0.01, 0.99), point.v.clamp(0.01, 0.99)],
                end_point: None,
                style: SpotlightStyle::Ring,
                tone: SpotlightTone::Warn,
                pre_revealed: false,
                step_num: None,
                label: lbl,
            }),
            CanonicalAction::TypeText {
                point: Some(pt), ..
            } => out.push(SpotlightStep {
                point: [pt.u.clamp(0.01, 0.99), pt.v.clamp(0.01, 0.99)],
                end_point: None,
                style: SpotlightStyle::Ring,
                tone: SpotlightTone::Warn,
                pre_revealed: false,
                step_num: None,
                label: lbl,
            }),
            CanonicalAction::Drag { from, to } => {
                out.push(SpotlightStep {
                    point: [from.u.clamp(0.01, 0.99), from.v.clamp(0.01, 0.99)],
                    end_point: None,
                    style: SpotlightStyle::Ring,
                    tone: SpotlightTone::Warn,
                    pre_revealed: false,
                    step_num: None,
                    label: "待批准：拖拽起点".to_string(),
                });
                out.push(SpotlightStep {
                    point: [to.u.clamp(0.01, 0.99), to.v.clamp(0.01, 0.99)],
                    end_point: None,
                    style: SpotlightStyle::Ring,
                    tone: SpotlightTone::Warn,
                    pre_revealed: false,
                    step_num: None,
                    label: "待批准：拖拽落点".to_string(),
                });
            }
            CanonicalAction::A11yClick { target_ref }
            | CanonicalAction::A11yType { target_ref, .. } => {
                if let Some(st) = resolve_ref_step(target_ref, lbl) {
                    out.push(st);
                }
            }
            CanonicalAction::FillForm { fields, submit_ref } => {
                for f in fields.iter().take(4) {
                    if let Some(st) =
                        resolve_ref_step(&f.target_ref, format!("待填写 [{}]", f.target_ref))
                    {
                        out.push(st);
                    }
                }
                if let Some(ref sub) = submit_ref {
                    if let Some(st) = resolve_ref_step(sub, format!("待批准提交 [{sub}]")) {
                        out.push(st);
                    }
                }
            }
            _ => {}
        }
    }
    if out.len() >= 2 {
        for (i, st) in out.iter_mut().enumerate() {
            st.step_num = Some((i + 1) as u32);
        }
    }
    out
}

enum TakeoverOutcome {
    Resumed { user_note: Option<String> },
    Stopped(TaskReceipt),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn budget_extension_and_steering_gate_payloads_deserialize_accurately() {
        let raw_topup = serde_json::json!({
            "gate_id": "budget",
            "decision": "extend_steps",
            "extra_steps": 15,
            "user_note": "不要点登录，直接总结当前列表"
        });
        let parsed: GateDecisionPayload =
            serde_json::from_value(raw_topup).expect("parse extend_steps payload");
        assert_eq!(parsed.decision, GateResolution::ExtendSteps);
        assert_eq!(parsed.extra_steps, Some(15));
        assert_eq!(
            parsed.user_note.as_deref(),
            Some("不要点登录，直接总结当前列表")
        );

        let raw_resume = serde_json::json!({
            "gate_id":"takeover",
            "decision": "resume",
            "user_note": null
        });
        let parsed_resume: GateDecisionPayload =
            serde_json::from_value(raw_resume).expect("parse resume payload");
        assert_eq!(parsed_resume.decision, GateResolution::Resume);
        assert_eq!(parsed_resume.extra_steps, None);
    }

    #[test]
    fn run_phase_busy_classification_covers_all_active_and_gate_states() {
        assert!(!RunPhase::Idle.is_busy());
        assert!(!RunPhase::Completed {
            summary: "ok".into()
        }
        .is_busy());
        assert!(!RunPhase::Stopped {
            reason: "stop".into()
        }
        .is_busy());
        assert!(RunPhase::Running {
            step: 3,
            max_steps: 20,
            active_intent: "click".into(),
            pause_requested: false,
        }
        .is_busy());
        assert!(RunPhase::AwaitingBudgetExtension {
            step: 20,
            max_steps: 20,
            last_intent: "scroll".into(),
        }
        .is_busy());
        assert!(RunPhase::AwaitingUserTakeover {
            step: 4,
            reason: "pause".into(),
            url: None,
        }
        .is_busy());
    }

    #[test]
    fn run_owner_same_principal_unifies_panel_and_live_while_isolating_bridge() {
        assert!(RunOwner::Panel.is_human());
        assert!(RunOwner::Live(7).is_human());
        assert!(!RunOwner::Bridge("ext-1".into()).is_human());
        assert!(RunOwner::Panel.same_principal(&RunOwner::Live(42)));
        assert!(RunOwner::Live(1).same_principal(&RunOwner::Live(2)));
        assert!(!RunOwner::Panel.same_principal(&RunOwner::Bridge("ext-1".into())));
        assert!(!RunOwner::Live(1).same_principal(&RunOwner::Bridge("ext-1".into())));
        assert!(RunOwner::Bridge("ext-1".into()).same_principal(&RunOwner::Bridge("ext-1".into())));
        assert!(!RunOwner::Bridge("ext-1".into()).same_principal(&RunOwner::Bridge("ext-2".into())));
    }

    #[test]
    fn confirmation_preview_extractor_builds_amber_warn_targets_for_pixel_and_a11y_actions() {
        use crate::providers::types::{BrowserElementRef, BrowserReadV1, MouseButton};

        let mut frame = ObservationFrame {
            target: None,
            screenshot_b64: None,
            image_width: 1280,
            image_height: 800,
            current_url: Some("https://example.test/submit".into()),
            window_title: Some("Form".into()),
            tabs_summary: None,
            scroll_summary: None,
            focused_element: None,
            foreground_window: None,
            a11y_snapshot: Some(BrowserReadV1 {
                version: 1,
                url: "https://example.test/submit".into(),
                title: "Form".into(),
                gate_detected: None,
                scroll_ruler: String::new(),
                focused_element: None,
                headings_outline: Vec::new(),
                has_canvas: false,
                media_summary: None,
                text: String::new(),
                elements: vec![BrowserElementRef {
                    ref_id: "e7".into(),
                    role: "button".into(),
                    label: "确认发布".into(),
                    value: None,
                    center: Some([0.82, 0.74]),
                    bbox: Some([0.74, 0.70, 0.90, 0.78]),
                }],
            }),
            region_crop_b64: None,
            extracted_content: None,
            gate_detected: None,
        };

        let actions = vec![
            CanonicalAction::Click {
                point: ViewportPoint::clamped(0.25, 0.40),
                button: MouseButton::Left,
                double: false,
                modifiers: Vec::new(),
            },
            CanonicalAction::A11yClick {
                target_ref: "e7".into(),
            },
        ];
        let previews = extract_confirmation_preview_steps(&actions, &frame);
        assert_eq!(previews.len(), 2);
        assert_eq!(previews[0].tone, SpotlightTone::Warn);
        assert_eq!(previews[0].style, SpotlightStyle::Ring);
        assert_eq!(previews[0].step_num, Some(1));
        assert_eq!(previews[1].tone, SpotlightTone::Warn);
        assert_eq!(previews[1].style, SpotlightStyle::Box);
        assert_eq!(previews[1].step_num, Some(2));

        // If bbox is oversized, falls back cleanly to Ring at center
        frame.a11y_snapshot.as_mut().unwrap().elements[0].bbox = Some([0.05, 0.05, 0.95, 0.85]);
        let fallback_previews = extract_confirmation_preview_steps(&actions[1..], &frame);
        assert_eq!(fallback_previews.len(), 1);
        assert_eq!(fallback_previews[0].style, SpotlightStyle::Ring);
        assert_eq!(fallback_previews[0].tone, SpotlightTone::Warn);
    }
}
