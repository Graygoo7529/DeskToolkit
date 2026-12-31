export type EngineId = "openai" | "gemini";
export type ExecutionMode = "browser" | "desktop";
export type BrowserTrack = "hybrid_som" | "vision_pixel" | "a11y_ref";
export type ThinkingSpeed = "fast" | "balanced";
export type ActionTempo = "showcase" | "brisk" | "turbo";
export type CaptureVisibilityMode = "stream_friendly" | "hardware_stealth";
export type SafetyGuardLevel = "balanced" | "strict" | "off";

export interface BrowserPreferences {
  homepage_url: string;
  search_engine_template: string;
  capture_visibility?: CaptureVisibilityMode;
  safety_level?: SafetyGuardLevel;
  playbooks_auto_learn?: boolean;
  default_max_steps?: number;
}

export interface BrowserTabInfo {
  id: number;
  webview_label: string;
  title: string;
  url: string;
  is_loading: boolean;
  can_go_back: boolean;
  can_go_forward: boolean;
}

export interface BrowserStateSnapshot {
  tabs: BrowserTabInfo[];
  active_tab_id: number;
  chrome_drawer_open: boolean;
  prefs: BrowserPreferences;
}

export type OmniboxAnimEvent =
  | {
      phase: "glide_to";
      target: "new_tab" | "omnibox";
      from_u: number;
      from_bottom: boolean;
      duration_ms: number;
      badge: string;
    }
  | {
      phase: "typing";
      text: string;
      is_new_tab: boolean;
    }
  | {
      phase: "submit";
      final_url: string;
    }
  | {
      phase: "idle";
    };

export interface CredentialStatus {
  openai_ready: boolean;
  gemini_ready: boolean;
  openai_masked?: string | null;
  gemini_masked?: string | null;
  openai_source?: "local" | "env" | "missing";
  gemini_source?: "local" | "env" | "missing";
  proxy_url: string | null;
  bridge_bind_addr: string;
  data_root_dir: string;
  pending_data_root_dir?: string | null;
  browser_profile_dir: string;
}

export interface ModelCatalogEntry {
  id: string;
  engine: EngineId;
  label: string;
  price_hint: string;
  supports_pixel_cua: boolean;
  supports_browser_a11y: boolean;
  recommended_role: string;
  is_default_for_engine: boolean;
}

export interface BootstrapInfo {
  credentials: CredentialStatus;
  models: ModelCatalogEntry[];
  emergency_hotkey: string;
  ptt_hotkey?: string;
  mic_hotkey?: string;
  browser_prefs: BrowserPreferences;
}

export type RunPhase =
  | { state: "idle" }
  | {
      state: "running";
      step: number;
      max_steps: number;
      active_intent: string;
      pause_requested?: boolean;
    }
  | {
      state: "awaiting_confirmation";
      step: number;
      reason: string;
      proposed_intent: string;
    }
  | {
      state: "awaiting_user_takeover";
      step: number;
      reason: string;
      url: string | null;
    }
  | {
      state: "awaiting_budget_extension";
      step: number;
      max_steps: number;
      last_intent: string;
    }
  | { state: "completed"; summary: string }
  | { state: "stopped"; reason: string }
  | { state: "failed"; error: string };

export interface TimelineItem {
  id: number;
  kind: "goal" | "steering" | "action" | "gate" | "handoff" | "result" | "error";
  engine: string;
  model: string;
  reasoning?: string | null;
  title: string;
  detail: string;
  badges: string[];
  input_tokens: number;
  cached_tokens: number;
  output_tokens: number;
  elapsed_ms: number;
}

export type SidecarTaskStatus = "running" | "completed" | "delivered" | "failed";

export interface BackgroundTaskInfo {
  handle: string;
  call_id: string;
  kind: string;
  intent: string;
  query: string;
  status: SidecarTaskStatus;
  elapsed_ms: number;
  sources: string[];
  result_preview?: string | null;
}

export interface PlaybookEntry {
  key: string;
  kind: "site" | "app" | string;
  title: string;
  revision: number;
  enabled: boolean;
  pinned: boolean;
  updated_at: number;
  rules_markdown: string;
}

export interface ReplayDiagnosisReport {
  frames_inspected: number;
  model: string;
  diagnosis_markdown: string;
  suggested_followup: string;
}

export interface RollingCaptionLine {
  id: string;
  speaker: "user" | "assistant" | "system" | string;
  text: string;
}

export type SpeechEagerness = "low" | "medium" | "high";
export type ChalkboardScreenAnchor = "top_right" | "top_left" | "bottom_left";

export interface ChalkboardItem {
  id: string;
  heading?: string | null;
  markdown: string;
  copy_payload?: string | null;
}

export interface ChalkboardSnapshot {
  visible: boolean;
  title: string;
  pinned_to_screen: boolean;
  screen_anchor: ChalkboardScreenAnchor;
  revision: number;
  items: ChalkboardItem[];
}

export interface LiveDuplexSnapshot {
  sequence: number;
  live_id: number;
  close_confirmed: boolean;
  active: boolean;
  transport: "webrtc" | "websocket" | string;
  engine: "openai" | "gemini" | string;
  model: string;
  voice: string;
  speech_eagerness?: SpeechEagerness;
  screen_sharing: boolean;
  auto_standby: boolean;
  muted: boolean;
  sleeping_zero_cost: boolean;
  billed_seconds: number;
  input_sample_rate: number;
  output_sample_rate: number;
  status: string;
  captions: RollingCaptionLine[];
  chalkboard?: ChalkboardSnapshot | null;
  last_error?: string | null;
}

export interface WebRtcSessionHandshake {
  live_id: number;
  session_id: string;
  answer_sdp: string;
  voice: string;
}

export interface LiveCoworkFrame {
  jpeg_b64: string;
  width: number;
  height: number;
  cursor_uv: [number, number] | null;
  selected_text: string;
  context_line: string;
  scene_hash: number;
}

export type LiveDuplexFrontendEvent =
  | {
      kind: "state";
      snapshot: LiveDuplexSnapshot;
    }
  | {
      kind: "audio_delta";
      live_id: number;
      pcm_b64: string;
      sample_rate: number;
    }
  | {
      kind: "barge_in";
    }
  | {
      kind: "commentary" | "context";
      live_id: number;
      content: string;
    }
  | {
      kind: "eagerness";
      live_id: number;
      eagerness: SpeechEagerness;
    };

export interface CollabStageItem {
  index: number;
  label: string;
  status: "done" | "active" | "pending";
}

export interface CollabStageFlow {
  visible: boolean;
  stages: CollabStageItem[];
  verified_context?: string | null;
  pause_after_stage: boolean;
  awaiting_stage_continue: boolean;
}

export interface ComposerAttachment {
  kind: "image" | "audio" | "video";
  name: string;
  mime_type: string;
  data_b64: string;
  size_bytes: number;
}

export type LiveProposalKind = "steer" | "pause" | "stop";
export type LiveProposalDecision = "apply_now" | "queue_after_step" | "dismiss";

export interface PendingLiveProposal {
  proposal_id: number;
  run_id: number;
  kind: LiveProposalKind;
  summary: string;
  instruction?: string | null;
  no_submit: boolean;
}

export interface RuntimeSnapshot {
  run_id: number;
  revision: number;
  sequence: number;
  gate_id: string | null;
  capsule_active: boolean;
  phase: RunPhase;
  mode: ExecutionMode;
  track: BrowserTrack;
  speed: ThinkingSpeed;
  tempo: ActionTempo;
  hud_compact: boolean;
  pod_height: number;
  capture_stealth_active: boolean;
  capture_visibility: CaptureVisibilityMode;
  safety_level: SafetyGuardLevel;
  playbooks_auto_learn: boolean;
  default_max_steps: number;
  auto_mode_enabled: boolean;
  auto_gear_reason?: string | null;
  active_engine: EngineId | null;
  active_model: string | null;
  current_url: string | null;
  last_telemetry: string | null;
  timeline: TimelineItem[];
  ledger_steps: number;
  queued_steerings?: number;
  background_tasks: BackgroundTaskInfo[];
  flight_frames_count: number;
  last_playbook_notice?: PlaybookEntry | null;
  pending_live_proposal?: PendingLiveProposal | null;
  collab_stage_flow?: CollabStageFlow | null;
}

export type GateResolution = "approve" | "resume" | "extend_steps" | "cancel_task";

export interface GateDecisionPayload {
  gate_id: string;
  decision: GateResolution;
  extra_steps?: number;
  user_note?: string;
}

export type SpotlightStyle = "ring" | "underline" | "box";
export type SpotlightTone = "info" | "warn" | "error" | "ok";

export interface SpotlightStep {
  point: [number, number];
  end_point?: [number, number];
  style?: SpotlightStyle;
  tone?: SpotlightTone;
  pre_revealed?: boolean;
  step_num?: number;
  label: string;
}

export type DesktopFxEvent =
  | {
      kind: "glide";
      from: [number, number];
      to: [number, number];
      duration_ms: number;
      badge: string;
      will_click: boolean;
    }
  | {
      kind: "drag";
      from: [number, number];
      to: [number, number];
      duration_ms: number;
      badge: string;
    }
  | {
      kind: "ripple";
      point: [number, number];
      button: string;
      double: boolean;
    }
  | {
      kind: "scroll";
      point: [number, number];
      delta_y: number;
    }
  | {
      kind: "key_toast";
      label: string;
    }
  | {
      kind: "spotlight";
      point: [number, number];
      label: string;
      duration_ms: number;
    }
  | {
      kind: "spotlight_steps";
      steps: SpotlightStep[];
      duration_ms: number;
      pinned_for_gate?: boolean;
    }
  | {
      kind: "spotlight_hold";
      hold_ms: number;
    }
  | {
      kind: "spotlight_dismiss";
    }
  | {
      kind: "lens_shutter";
      point: [number, number];
      duration_ms: number;
    }
  | {
      kind: "chalkboard";
      board: ChalkboardSnapshot | null;
    }
  | {
      kind: "clear";
    };

// ---- Phase 7: Native ACP v1 Subagent, Projects & Warm Sessions ----

export type AcpProjectPolicy = "read_only" | "collaborate";

export interface AcpAgentCapabilities {
  protocol_version: number;
  agent_name: string;
  agent_version: string;
  can_resume: boolean;
  can_load: boolean;
  can_close: boolean;
  can_list: boolean;
  additional_dirs: boolean;
}

export interface AcpSessionOptions {
  model?: string | null;
  thinking?: string | null;
}

export interface AcpConfigChoice {
  value: string;
  label: string;
}

export interface AcpOptionCatalog {
  current_model?: string | null;
  current_thinking?: string | null;
  current_mode?: string | null;
  models: AcpConfigChoice[];
  thinkings: AcpConfigChoice[];
  modes: AcpConfigChoice[];
}

export interface AcpNativeSessionEntry {
  native_session_id: string;
  title: string;
  cwd: string;
  updated_at: string;
  linked_session_id?: string | null;
  can_load: boolean;
  can_resume: boolean;
}

export interface AcpProbeResult {
  ok: boolean;
  latency_ms: number;
  capabilities?: AcpAgentCapabilities | null;
  catalog?: AcpOptionCatalog | null;
  message: string;
}

export interface AcpAgentConfig {
  id: string;
  name: string;
  executable: string;
  args: string[];
  shell: boolean;
  enabled: boolean;
  default_options?: AcpSessionOptions;
  last_probe?: AcpAgentCapabilities | null;
  option_catalog?: AcpOptionCatalog | null;
}

export interface AcpRootDir {
  root_id: string;
  name: string;
  path: string;
}

export interface AcpProjectConfig {
  project_id: string;
  name: string;
  description: string;
  roots: AcpRootDir[];
  default_agent_id: string;
  policy: AcpProjectPolicy;
  allow_live_delegate: boolean;
  direct_options?: AcpSessionOptions;
  delegate_options?: AcpSessionOptions;
  fast_preset?: AcpSessionOptions;
  deep_preset?: AcpSessionOptions;
  domain_hints?: string[];
}

export interface AcpToolCallTrace {
  id: string;
  title: string;
  kind: string;
  status: string;
}

export interface AcpTurnRecord {
  turn_id: string;
  prompt: string;
  thought: string;
  answer: string;
  tool_calls: AcpToolCallTrace[];
  ok: boolean;
  stop_reason: string;
  elapsed_ms: number;
  source: string;
  effective_options?: AcpSessionOptions;
  created_at: number;
}

export interface AcpSessionRecord {
  session_id: string;
  native_session_id: string;
  project_id: string;
  project_name: string;
  agent_id: string;
  agent_name: string;
  policy: AcpProjectPolicy;
  title: string;
  delegated_by_live: boolean;
  bound_roots?: string[];
  effective_options?: AcpSessionOptions;
  status: string;
  active_activity?: string | null;
  streaming_thought: string;
  streaming_answer: string;
  streaming_tools: AcpToolCallTrace[];
  turns: AcpTurnRecord[];
  turn_count: number;
  updated_at: number;
  last_error?: string | null;
}

export interface AcpApprovalOption {
  option_id: string;
  label: string;
}

export interface AcpApprovalRequest {
  approval_id: string;
  session_id: string;
  project_name: string;
  agent_name: string;
  action_kind: string;
  title: string;
  detail_preview: string;
  options: AcpApprovalOption[];
  expires_at_ms: number;
}

export interface AcpStateSnapshot {
  sequence: number;
  agents: AcpAgentConfig[];
  projects: AcpProjectConfig[];
  sessions: AcpSessionRecord[];
  pending_approvals: AcpApprovalRequest[];
  suggested_roots: AcpRootDir[];
}
