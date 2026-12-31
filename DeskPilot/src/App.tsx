import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  IconArrowUp,
  IconBook,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconClose,
  IconCopy,
  IconExpand,
  IconEye,
  IconEyeOff,
  IconFilm,
  IconGlobe,
  IconLayers,
  IconMic,
  IconMicOff,
  IconMonitor,
  IconOrb,
  IconPause,
  IconPin,
  IconPlus,
  IconRefresh,
  IconSliders,
  IconSparkles,
  IconSquare,
  IconSubagent,
  IconTempo,
  IconTrash,
  IconWave,
} from "./Icons";
import {
  AcpApprovalDock,
  AcpSubagentStrip,
  AcpWorkbenchPopover,
} from "./AcpWorkbench";
import MarkdownView from "./MarkdownView";
import {
  LiveDuplexAudioEngine,
  OpenAiWebRtcCoWorkSession,
  VoicePttRecorder,
} from "./VoiceDuplexController";
import type {
  AcpStateSnapshot,
  AcpSessionRecord,
  ActionTempo,
  BackgroundTaskInfo,
  BootstrapInfo,
  BrowserStateSnapshot,
  BrowserTrack,
  CaptureVisibilityMode,
  ChalkboardSnapshot,
  CollabStageFlow,
  ComposerAttachment,
  ExecutionMode,
  GateResolution,
  LiveDuplexFrontendEvent,
  LiveDuplexSnapshot,
  LiveProposalDecision,
  ModelCatalogEntry,
  PlaybookEntry,
  ReplayDiagnosisReport,
  RuntimeSnapshot,
  SafetyGuardLevel,
  SpeechEagerness,
  ThinkingSpeed,
  TimelineItem,
} from "./types";

type BackdropStyle = "starfield" | "aurora" | "plain";
type BackdropMotion = "subtle" | "vivid" | "off";
type OpenPopover =
  | "studio"
  | "playbooks"
  | "acp"
  | "model"
  | "tempo"
  | "perception"
  | null;
type LiveVoicePreset =
  | "openai:tanyang"
  | "openai:bailin"
  | "gemini-live-1:Aoede"
  | "gemini:Fola";

interface ConversationTurn {
  id: number;
  goal: TimelineItem | null;
  steerings: TimelineItem[];
  steps: TimelineItem[];
  result: TimelineItem | null;
  error: TimelineItem | null;
}

const INITIAL_SNAPSHOT: RuntimeSnapshot = {
  run_id: 0,
  revision: 0,
  sequence: 0,
  gate_id: null,
  capsule_active: false,
  phase: { state: "idle" },
  mode: "browser",
  track: "hybrid_som",
  speed: "fast",
  tempo: "showcase",
  hud_compact: false,
  pod_height: 560,
  capture_stealth_active: false,
  capture_visibility: "stream_friendly",
  safety_level: "balanced",
  playbooks_auto_learn: true,
  default_max_steps: 25,
  auto_mode_enabled: true,
  auto_gear_reason: null,
  active_engine: null,
  active_model: null,
  current_url: "https://www.bing.com",
  last_telemetry: null,
  timeline: [],
  ledger_steps: 0,
  queued_steerings: 0,
  background_tasks: [],
  flight_frames_count: 0,
  last_playbook_notice: null,
};

const INITIAL_LIVE_DUPLEX: LiveDuplexSnapshot = {
  sequence: 0,
  live_id: 0,
  close_confirmed: false,
  active: false,
  engine: "openai",
  model: "gpt-live-1.2",
  voice: "tanyang",
  speech_eagerness: "medium",
  transport: "webrtc",
  screen_sharing: true,
  auto_standby: false,
  muted: false,
  sleeping_zero_cost: false,
  billed_seconds: 0,
  input_sample_rate: 24000,
  output_sample_rate: 24000,
  status: "idle",
  captions: [],
  last_error: null,
};

const INITIAL_ACP_STATE: AcpStateSnapshot = {
  sequence: 0,
  agents: [],
  projects: [],
  sessions: [],
  pending_approvals: [],
  suggested_roots: [],
};

function formatLiveDuration(secs: number): string {
  const s = Math.max(0, Math.floor(secs));
  const mm = String(Math.floor(s / 60)).padStart(2, "0");
  const ss = String(s % 60).padStart(2, "0");
  return `${mm}:${ss}`;
}

const TRACK_META: Record<
  BrowserTrack,
  { short: string; tag: string; desc: string }
> = {
  hybrid_som: {
    short: "融合",
    tag: "SoM + A11y",
    desc: "离线内存画框 + [ref] 锚点，兼顾视觉与精准定位",
  },
  vision_pixel: {
    short: "像素",
    tag: "纯净截图",
    desc: "无框原图直传，适合 Canvas、PDF 与复杂图表",
  },
  a11y_ref: {
    short: "语义",
    tag: "省流极速",
    desc: "纯无障碍语义树 [ref] 操控，免传截图",
  },
};

const TEMPO_META: Record<
  ActionTempo,
  { short: string; badge: string; desc: string }
> = {
  showcase: {
    short: "舒展",
    badge: "560ms 微弧",
    desc: "舒展彗星轨迹、可见键入与步间停顿",
  },
  brisk: {
    short: "轻快",
    badge: "280ms 紧凑",
    desc: "保留平滑轨迹与波纹，缩短步间等待",
  },
  turbo: {
    short: "极速",
    badge: "瞬时到位",
    desc: "压缩动画与等待，追求最短耗时",
  },
};

const QUICK_SUGGESTIONS: Record<
  ExecutionMode,
  { label: string; prompt?: string; url?: string; startLive?: boolean }[]
> = {
  browser: [
    {
      label: "开启看屏共创",
      startLive: true,
    },
    {
      label: "总结当前网页",
      prompt:
        "仔细阅读当前浏览器标签页的核心内容，用清晰的 Markdown 分点总结关键信息与结论。",
    },
    {
      label: "边看边后台查证",
      prompt:
        "在当前搜索引擎中检索 'Tauri 2 multi-webview architecture'，同时在后台异步查证 Tauri 官方文档要点，汇总对比后呈现给我。",
    },
  ],
  desktop: [
    {
      label: "开启看屏共创",
      startLive: true,
    },
    {
      label: "审视当前桌面窗口",
      prompt:
        "观察当前桌面屏幕画面与活动窗口态势，用 Markdown 列表告诉我目前屏幕上可见的窗口和主要内容（无需点击任何按钮）。",
    },
    {
      label: "演示桌面微弧滑行",
      prompt:
        "平滑移动鼠标依次悬停到屏幕中央偏左和偏右的两个可见区域观察界面，无需点击破坏性按钮，完成后简要汇报你看到的内容。",
    },
  ],
};

function groupTimelineIntoTurns(items: TimelineItem[]): ConversationTurn[] {
  const turns: ConversationTurn[] = [];
  let current: ConversationTurn | null = null;

  for (const item of items) {
    if (item.kind === "goal") {
      current = {
        id: item.id,
        goal: item,
        steerings: [],
        steps: [],
        result: null,
        error: null,
      };
      turns.push(current);
      continue;
    }

    if (!current) {
      current = {
        id: item.id,
        goal: null,
        steerings: [],
        steps: [],
        result: null,
        error: null,
      };
      turns.push(current);
    }

    if (item.kind === "steering") {
      current.steerings.push(item);
    } else if (item.kind === "result") {
      current.result = item;
    } else if (item.kind === "error") {
      current.error = item;
    } else {
      current.steps.push(item);
    }
  }

  return turns;
}

function StageBackdropFx() {
  return (
    <div className="stage-fx-host" aria-hidden="true">
      <div className="stage-fx-a" />
      <div className="stage-fx-b" />
      <div className="stage-fx-c" />
      <div className="stage-fx-d" />
    </div>
  );
}

const EAGERNESS_META: Record<
  SpeechEagerness,
  { label: string; next: SpeechEagerness; hint: string }
> = {
  low: {
    label: "沉稳",
    next: "medium",
    hint: "沉稳倾听 (low)：容忍更长思考停顿，不抢话（点击切至均衡）",
  },
  medium: {
    label: "均衡",
    next: "high",
    hint: "均衡轮次 (medium)：自然对话节奏（点击切至敏捷）",
  },
  high: {
    label: "敏捷",
    next: "low",
    hint: "敏捷快答 (high)：落音即应、快速反馈（点击切至沉稳）",
  },
};

function PodChalkboardCard({
  board,
  onTogglePin,
  onErase,
}: {
  board: ChalkboardSnapshot;
  onTogglePin: () => void;
  onErase: () => void;
}) {
  const [collapsed, setCollapsed] = useState(false);
  const [copied, setCopied] = useState(false);
  if (!board.visible || board.items.length === 0) return null;

  const copyText =
    board.items
      .map((it) => it.copy_payload?.trim() || it.markdown.trim())
      .filter(Boolean)
      .join("\n\n") || "";

  return (
    <section className="pod-chalkboard-card" aria-label="副驾可擦除板书">
      <div className="pod-chalkboard-head">
        <button
          type="button"
          className="pod-chalkboard-title-btn"
          onClick={() => setCollapsed((v) => !v)}
          title={collapsed ? "点击展开板书内容" : "点击折叠板书内容"}
        >
          <span>📐</span>
          <span className="pod-chalkboard-title-txt">
            {board.title || "副驾板书"}
          </span>
          <span className="pod-chalkboard-rev">v{board.revision}</span>
          <IconChevronRight
            size={11}
            className={`trail-chevron ${collapsed ? "" : "is-open"}`}
          />
        </button>

        <div className="pod-chalkboard-actions">
          <button
            type="button"
            className="chalk-act-btn"
            onClick={() => {
              navigator.clipboard?.writeText(copyText).then(() => {
                setCopied(true);
                window.setTimeout(() => setCopied(false), 1400);
              });
            }}
            title="复制板书公式、代码或推导文本"
          >
            {copied ? <IconCheck size={10} /> : <IconCopy size={10} />}
            <span>{copied ? "已复制" : "复制"}</span>
          </button>
          <button
            type="button"
            className={`chalk-act-btn ${board.pinned_to_screen ? "is-pinned" : ""}`}
            onClick={onTogglePin}
            title={
              board.pinned_to_screen
                ? "已投屏至屏幕角落（点击收回舱内，或按 Esc 收回）"
                : "将板书无遮挡投屏至屏幕角落对照阅读（鼠标点击完全穿透）"
            }
          >
            <IconPin size={10} />
            <span>{board.pinned_to_screen ? "已投屏" : "投屏"}</span>
          </button>
          <button
            type="button"
            className="chalk-act-btn is-erase"
            onClick={onErase}
            title="擦除并关闭板书"
          >
            <span>擦除</span>
          </button>
        </div>
      </div>

      {!collapsed && (
        <div className="pod-chalkboard-body">
          {board.items.map((item, idx) => (
            <div key={item.id || idx} className="chalk-step-item">
              {(item.heading || board.items.length > 1) && (
                <div className="chalk-step-heading">
                  {board.items.length > 1 && (
                    <span className="chalk-step-num">{idx + 1}</span>
                  )}
                  {item.heading && <span>{item.heading}</span>}
                </div>
              )}
              <MarkdownView content={item.markdown} />
            </div>
          ))}
        </div>
      )}
    </section>
  );
}

function CollabStageStrip({
  flow,
  onTogglePause,
  onContinue,
  onClear,
}: {
  flow: CollabStageFlow;
  onTogglePause: (next: boolean) => void;
  onContinue: () => void;
  onClear: () => void;
}) {
  const [truthOpen, setTruthOpen] = useState(false);
  if (!flow.visible || flow.stages.length === 0) return null;

  return (
    <div className="collab-stage-wrap">
      <div className="collab-stage-strip">
        <div className="collab-stage-nodes">
          {flow.stages.map((st, idx) => (
            <React.Fragment key={`${st.index}-${st.label}`}>
              {idx > 0 && <span className="collab-stage-sep">⇢</span>}
              <span className={`collab-stage-node is-${st.status}`}>
                <span>
                  {st.status === "done"
                    ? "✓"
                    : st.status === "active"
                      ? "●"
                      : "○"}
                </span>
                <span>
                  {st.index}. {st.label}
                </span>
              </span>
            </React.Fragment>
          ))}
        </div>

        <div className="collab-stage-ctrls">
          {flow.verified_context && (
            <button
              type="button"
              className="collab-mini-btn"
              onClick={() => setTruthOpen((v) => !v)}
              title="查看副驾提炼注入给本阶段操控的已核实参考真值"
            >
              <span>真值</span>
              <IconChevronDown size={9} />
            </button>
          )}
          {flow.awaiting_stage_continue ? (
            <button
              type="button"
              className="collab-mini-btn is-continue"
              onClick={onContinue}
              title="已完成本段审阅，放行继续下一阶段"
            >
              <span>▶ 继续</span>
            </button>
          ) : (
            <button
              type="button"
              className={`collab-mini-btn ${flow.pause_after_stage ? "is-armed" : ""}`}
              onClick={() => onTogglePause(!flow.pause_after_stage)}
              title="开启后，本阶段跑完将自动驻停，等你确认后再进入下一阶段"
            >
              <span>{flow.pause_after_stage ? "⏸ 已设驻停" : "⏸ 段后驻停"}</span>
            </button>
          )}
          <button
            type="button"
            className="collab-mini-btn"
            onClick={onClear}
            title="收起阶段脉络条"
          >
            ×
          </button>
        </div>
      </div>
      {truthOpen && flow.verified_context && (
        <div className="collab-truth-drawer">{flow.verified_context}</div>
      )}
    </div>
  );
}

function CopyAnswerButton({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      className="answer-copy-btn"
      onClick={() => {
        navigator.clipboard?.writeText(text).then(() => {
          setCopied(true);
          setTimeout(() => setCopied(false), 1500);
        });
      }}
      title="复制 Markdown 结论"
    >
      {copied ? <IconCheck size={11} /> : <IconCopy size={11} />}
      <span>{copied ? "已复制" : "复制"}</span>
    </button>
  );
}

function BackgroundSidecarStrip({ tasks }: { tasks: BackgroundTaskInfo[] }) {
  const [expandedHandle, setExpandedHandle] = useState<string | null>(null);
  if (!tasks || tasks.length === 0) return null;

  return (
    <div className="sidecar-strip">
      <div className="sidecar-strip-head">
        <span className="sidecar-kicker">并行后台查证侧车 · 边看边查</span>
        <span className="sidecar-count">{tasks.length} 项</span>
      </div>
      <div className="sidecar-task-list">
        {tasks.map((t) => {
          const isRunning = t.status === "running";
          const isFailed = t.status === "failed";
          const isOpen = expandedHandle === t.handle;
          return (
            <div key={t.handle} className="sidecar-task-card">
              <button
                type="button"
                className="sidecar-task-row"
                onClick={() =>
                  setExpandedHandle((cur) =>
                    cur === t.handle ? null : t.handle,
                  )
                }
              >
                <span
                  className={`sidecar-dot ${
                    isRunning
                      ? "is-running"
                      : isFailed
                        ? "is-failed"
                        : "is-done"
                  }`}
                />
                <span className="sidecar-intent" title={t.query}>
                  {t.intent || t.query}
                </span>
                {t.sources.length > 0 && (
                  <span className="sidecar-badge">
                    {t.sources.length} 来源
                  </span>
                )}
                {t.elapsed_ms > 0 && (
                  <span className="sidecar-time">
                    {(t.elapsed_ms / 1000).toFixed(1)}s
                  </span>
                )}
                <IconChevronRight
                  size={11}
                  className={`trail-chevron ${isOpen ? "is-open" : ""}`}
                />
              </button>
              {isOpen && (
                <div className="sidecar-preview">
                  <div className="sidecar-query-line">检索：{t.query}</div>
                  {t.result_preview && (
                    <div className="sidecar-preview-body">
                      {t.result_preview}
                    </div>
                  )}
                  {t.sources.length > 0 && (
                    <div className="sidecar-sources">
                      {t.sources.slice(0, 4).map((src, idx) => {
                        let host = src;
                        try {
                          host = new URL(src).host;
                        } catch {}
                        return (
                          <span key={`${t.handle}-s-${idx}`} className="sidecar-src-pill" title={src}>
                            {host}
                          </span>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}

export default function App() {
  const [bootstrap, setBootstrap] = useState<BootstrapInfo | null>(null);
  const [snapshot, updateSnapshot] = useState<RuntimeSnapshot>(INITIAL_SNAPSHOT);
  const setSnapshot = useCallback((next: RuntimeSnapshot) => {
    updateSnapshot(prev => next.sequence > prev.sequence ? next : prev);
  }, []);
  const [browserSnap, setBrowserSnap] = useState<BrowserStateSnapshot | null>(
    null,
  );

  const [mode, setMode] = useState<ExecutionMode>("browser");
  const [track, setTrack] = useState<BrowserTrack>("hybrid_som");
  const [speed, setSpeed] = useState<ThinkingSpeed>("fast");
  const [tempo, setTempo] = useState<ActionTempo>(() => {
    const saved = localStorage.getItem("cua.tempo");
    return saved === "brisk" || saved === "turbo" || saved === "showcase"
      ? saved
      : "showcase";
  });
  const [backdrop, setBackdrop] = useState<BackdropStyle>(() => {
    const saved = localStorage.getItem("cua.backdrop");
    return saved === "aurora" || saved === "plain" || saved === "starfield"
      ? saved
      : "starfield";
  });
  const [backdropMotion, setBackdropMotion] = useState<BackdropMotion>(() => {
    const saved = localStorage.getItem("cua.motion");
    return saved === "vivid" || saved === "off" || saved === "subtle"
      ? saved
      : "subtle";
  });

  const [selectedModel, setSelectedModel] = useState<string>("auto");
  const [goalInput, setGoalInput] = useState<string>("");
  const [steeringInput, setSteeringInput] = useState<string>("");
  const [uiNotice, setUiNotice] = useState<string | null>(null);
  const [gateSubmitting, setGateSubmitting] = useState<boolean>(false);
  const [composerTarget, setComposerTarget] = useState<"cua" | "live">("cua");
  const [composerAttachments, setComposerAttachments] = useState<
    ComposerAttachment[]
  >([]);
  const [liveTextSending, setLiveTextSending] = useState<boolean>(false);
  const [livePttHolding, setLivePttHolding] = useState<boolean>(false);
  const maxSteps = snapshot.default_max_steps || 25;

  const [openPopover, setOpenPopover] = useState<OpenPopover>(null);
  const [openaiKeyDraft, setOpenaiKeyDraft] = useState<string>("");
  const [geminiKeyDraft, setGeminiKeyDraft] = useState<string>("");
  const [credSaving, setCredSaving] = useState<boolean>(false);

  const handleSaveProviderKey = useCallback(
    async (provider: "openai" | "gemini", value: string) => {
      setCredSaving(true);
      try {
        const nextCreds = await invoke<BootstrapInfo["credentials"]>(
          "save_api_credentials",
          {
            openaiApiKey: provider === "openai" ? value : null,
            geminiApiKey: provider === "gemini" ? value : null,
          },
        );
        setBootstrap((prev) =>
          prev ? { ...prev, credentials: nextCreds } : prev,
        );
        if (provider === "openai") setOpenaiKeyDraft("");
        else setGeminiKeyDraft("");
        setUiNotice(
          value.trim()
            ? `${provider === "openai" ? "OpenAI" : "Google Gemini"} 密钥已保存在本地数据目录并即时生效`
            : `已清除本地保存的 ${provider === "openai" ? "OpenAI" : "Google Gemini"} 密钥`,
        );
      } catch (err) {
        setUiNotice(String(err));
      } finally {
        setCredSaving(false);
      }
    },
    [],
  );

  const handlePickDataDir = useCallback(async () => {
    try {
      const nextCreds = await invoke<BootstrapInfo["credentials"] | null>(
        "pick_and_set_data_dir",
      );
      if (!nextCreds) return;
      setBootstrap((prev) =>
        prev ? { ...prev, credentials: nextCreds } : prev,
      );
      setUiNotice(
        nextCreds.pending_data_root_dir
          ? "已迁移本地配置至新数据目录；重启 DeskPilot 后浏览器缓存将一并切换"
          : "已更新本地数据目录",
      );
    } catch (err) {
      setUiNotice(String(err));
    }
  }, []);

  const handleOpenDataDir = useCallback(async () => {
    try {
      await invoke("open_data_dir");
    } catch (err) {
      setUiNotice(String(err));
    }
  }, []);
  const [expandedTurns, setExpandedTurns] = useState<Record<number, boolean>>(
    {},
  );
  const [expandedTelemetry, setExpandedTelemetry] = useState<
    Record<number, boolean>
  >({});

  // ---- Push-to-Talk & Full-Duplex Live Companion State ----
  const [pttState, setPttState] = useState<
    "idle" | "recording" | "transcribing"
  >("idle");
  const [pttLevel, setPttLevel] = useState<number>(0);
  const [livePanelOpen, setLivePanelOpen] = useState<boolean>(false);
  const [liveSnap, updateLiveSnap] =
    useState<LiveDuplexSnapshot>(INITIAL_LIVE_DUPLEX);
  const setLiveSnap = useCallback((next: LiveDuplexSnapshot) => {
    updateLiveSnap(old => next.sequence > old.sequence ? next : old);
  }, []);
  const [livePreset, setLivePreset] =
    useState<LiveVoicePreset>("openai:tanyang");
  const [liveLevel, setLiveLevel] = useState<number>(0);
  const [liveStarting, setLiveStarting] = useState<boolean>(false);
  const [displayLiveSeconds, setDisplayLiveSeconds] = useState<number>(0);
  const [screenWatchPref, setScreenWatchPref] = useState<boolean>(() => {
    return localStorage.getItem("cua.screenWatch") !== "0";
  });

  // ---- ACP v1 Subagent Workbench State ----
  const [acpSnap, updateAcpSnap] = useState<AcpStateSnapshot>(INITIAL_ACP_STATE);
  const setAcpSnap = useCallback((snap:AcpStateSnapshot) => {
    updateAcpSnap(old => snap.sequence >= old.sequence ? snap : old);
  }, []);
  const [focusedAcpSessionId, setFocusedAcpSessionId] = useState<string | null>(
    null,
  );

  // ---- White-Box Site & App Playbooks State ----
  const [playbooks, setPlaybooks] = useState<PlaybookEntry[]>([]);
  const [editingPlaybook, setEditingPlaybook] = useState<PlaybookEntry | null>(
    null,
  );

  // ---- Astra Trajectory Replay Post-Mortem Diagnosis State ----
  const [replayLoading, setReplayLoading] = useState<boolean>(false);
  const [replayReport, setReplayReport] =
    useState<ReplayDiagnosisReport | null>(null);

  const timelineEndRef = useRef<HTMLDivElement | null>(null);
  const liveCaptionsBoxRef = useRef<HTMLDivElement | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement | null>(null);
  const fileInputRef = useRef<HTMLInputElement | null>(null);
  const pttRecorderRef = useRef<VoicePttRecorder | null>(null);
  const duplexAudioRef = useRef<LiveDuplexAudioEngine | null>(null);
  const webrtcSessionRef = useRef<OpenAiWebRtcCoWorkSession | null>(null);
  const liveStartingRef = useRef<boolean>(false);
  const activeLiveId = useRef(0);
  const snapshotRef = useRef(snapshot);
  snapshotRef.current = snapshot;
  const pttStateRef = useRef(pttState);
  pttStateRef.current = pttState;
  const liveMicGestureRef = useRef<{
    active: boolean;
    startedAt: number;
    wasMutedBeforePress: boolean;
    releaseTimer: number | null;
    holdBadgeTimer: number | null;
  }>({
    active: false,
    startedAt: 0,
    wasMutedBeforePress: true,
    releaseTimer: null,
    holdBadgeTimer: null,
  });

  useEffect(() => {
    document.documentElement.dataset.backdrop = backdrop;
    localStorage.setItem("cua.backdrop", backdrop);
  }, [backdrop]);

  useEffect(() => {
    document.documentElement.dataset.backdropMotion = backdropMotion;
    localStorage.setItem("cua.motion", backdropMotion);
  }, [backdropMotion]);

  useEffect(() => {
    localStorage.setItem("cua.tempo", tempo);
  }, [tempo]);

  // Allow `Esc` to quickly retract a screen-projected Chalkboard back into the Pod
  useEffect(() => {
    if (!liveSnap.chalkboard?.visible || !liveSnap.chalkboard?.pinned_to_screen) {
      return;
    }
    function onEscChalkboard(ev: KeyboardEvent) {
      if (ev.key === "Escape" && !openPopover) {
        void invoke<LiveDuplexSnapshot>("live_update_chalkboard", {
          action: "toggle_pin",
        })
          .then((s) => setLiveSnap(s))
          .catch(() => {});
      }
    }
    window.addEventListener("keydown", onEscChalkboard);
    return () => window.removeEventListener("keydown", onEscChalkboard);
  }, [
    liveSnap.chalkboard?.visible,
    liveSnap.chalkboard?.pinned_to_screen,
    openPopover,
    setLiveSnap,
  ]);

  const ingestComposerFiles = useCallback((fileList: FileList | File[]) => {
    const files = Array.from(fileList);
    if (files.length === 0) return;
    const MAX_BYTES = 18 * 1024 * 1024;
    for (const file of files) {
      const mime = (file.type || "").toLowerCase();
      const kind: ComposerAttachment["kind"] | null = mime.startsWith("image/")
        ? "image"
        : mime.startsWith("audio/")
          ? "audio"
          : mime.startsWith("video/")
            ? "video"
            : null;
      if (!kind) {
        setUiNotice(`暂不支持的文件类型：${file.name}（支持图片/音频/视频）`);
        continue;
      }
      if (file.size > MAX_BYTES) {
        setUiNotice(`附件 ${file.name} 超过 18 MiB 上限`);
        continue;
      }
      const reader = new FileReader();
      reader.onload = () => {
        const res = typeof reader.result === "string" ? reader.result : "";
        const b64 = res.includes(";base64,") ? res.split(";base64,")[1] : res;
        if (!b64) return;
        setComposerAttachments((prev) => {
          if (prev.length >= 4) return prev;
          return [
            ...prev,
            {
              kind,
              name: file.name || `${kind}-${prev.length + 1}`,
              mime_type: mime,
              data_b64: b64,
              size_bytes: file.size,
            },
          ];
        });
      };
      reader.readAsDataURL(file);
    }
  }, []);

  const refreshPlaybooks = useCallback(async () => {
    try {
      const list = await invoke<PlaybookEntry[]>("playbook_list");
      setPlaybooks(list);
    } catch {}
  }, []);

  const refreshAcpState = useCallback(async () => {
    try {
      const st = await invoke<AcpStateSnapshot>("acp_get_state");
      setAcpSnap(st);
    } catch {}
  }, []);

  useEffect(() => {
    if (!openPopover) return;
    if (openPopover === "playbooks") {
      refreshPlaybooks();
    } else if (openPopover === "acp") {
      refreshAcpState();
    }
    function onPointerDown(ev: MouseEvent) {
      const target = ev.target as HTMLElement | null;
      if (target?.closest("[data-popover-root]")) return;
      setOpenPopover(null);
    }
    function onKeyDown(ev: KeyboardEvent) {
      if (ev.key === "Escape") setOpenPopover(null);
    }
    window.addEventListener("mousedown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("mousedown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [openPopover, refreshPlaybooks, refreshAcpState]);

  const isBusy =
    snapshot.phase.state === "running" ||
    snapshot.phase.state === "awaiting_confirmation" ||
    snapshot.phase.state === "awaiting_user_takeover" ||
    snapshot.phase.state === "awaiting_budget_extension";

  const isLiveSessionPresent = liveSnap.active || liveSnap.sleeping_zero_cost;

  const activeAcpRunningCount = useMemo(
    () =>
      acpSnap.sessions.filter(
        (s) =>
          s.status === "running" ||
          s.status === "starting" ||
          s.status === "waiting_approval",
      ).length,
    [acpSnap.sessions],
  );

  const isLiveCollaborating =
    liveSnap.active &&
    (liveSnap.status === "delegating" || isBusy || activeAcpRunningCount > 0);

  // Monotonic `1Hz` local duration clock calibrated smoothly against server `billed_seconds` (`WP35`)
  useEffect(() => {
    if (!liveSnap.active && !liveSnap.sleeping_zero_cost) {
      setDisplayLiveSeconds(0);
      return;
    }
    if (liveSnap.billed_seconds > 0) {
      setDisplayLiveSeconds((prev) => Math.max(prev, liveSnap.billed_seconds));
    }
  }, [
    liveSnap.active,
    liveSnap.sleeping_zero_cost,
    liveSnap.billed_seconds,
  ]);

  useEffect(() => {
    if (
      !liveSnap.active ||
      liveSnap.status === "connecting" ||
      liveSnap.status === "closing"
    ) {
      return;
    }
    const id = window.setInterval(() => {
      setDisplayLiveSeconds((prev) => prev + 1);
    }, 1000);
    return () => window.clearInterval(id);
  }, [liveSnap.active, liveSnap.status]);

  const startOrResumeLiveSession = useCallback(
    async (opts: {
      resumeContext: boolean;
      initialScreen: boolean;
      startMuted?: boolean;
    }): Promise<boolean> => {
      if (liveStartingRef.current) return false;
      const [eng, voice] = livePreset.split(":");
      if (!opts.resumeContext) {
        setDisplayLiveSeconds(0);
      }
      setLivePanelOpen(true);
      liveStartingRef.current = true;
      setLiveStarting(true);
      setUiNotice(null);
      try {
        if (eng === "openai") {
          const rtc = new OpenAiWebRtcCoWorkSession();
          webrtcSessionRef.current = rtc;
          try {
            await rtc.start(
              voice,
              opts.initialScreen,
              (rms: number) => setLiveLevel(rms),
              opts.resumeContext,
              (snap: LiveDuplexSnapshot) => setLiveSnap(snap),
              !!opts.startMuted,
            );
            const snap = await invoke<LiveDuplexSnapshot>(
              "live_duplex_get_state",
            );
            setLiveSnap(snap);
            return true;
          } catch (rtcErr) {
            rtc.forceCleanup();
            webrtcSessionRef.current = null;
            const errText = String(rtcErr);
            const canFallbackWs =
              errText.includes("WEBRTC_") ||
              errText.includes("ICE") ||
              errText.includes("RTCPeerConnection");
            if (!canFallbackWs) {
              throw rtcErr;
            }
            setUiNotice(
              "WebRTC 媒体通道受网络限制，已自动降级为代理 WebSocket 语音通道",
            );
          }
        }

        const started = await invoke<LiveDuplexSnapshot>("live_duplex_start", {
          engine: eng,
          voice,
          screenEnabled: opts.initialScreen,
          resumeContext: opts.resumeContext,
          muted: !!opts.startMuted,
        });
        activeLiveId.current=started.live_id;
        setLiveSnap(started);
        if (!duplexAudioRef.current) {
          duplexAudioRef.current = new LiveDuplexAudioEngine();
        }
        let lastVoiceClipPushAt = 0;
        await duplexAudioRef.current.startMicPump(
          started.input_sample_rate || 24000,
          (pcmB64) => {
            invoke("live_duplex_push_audio", { pcmB64,liveId:started.live_id }).catch(() => {});
          },
          (rms) => {
            setLiveLevel(rms);
            const now = Date.now();
            if (rms > 0.08 && now - lastVoiceClipPushAt > 4200) {
              lastVoiceClipPushAt = now;
              const wavB64 = duplexAudioRef.current?.exportRecentVoiceClipWavB64() ?? "";
              if (wavB64) {
                invoke("live_push_recent_voice_clip", {
                  liveId: started.live_id,
                  wavB64,
                }).catch(() => {});
              }
            }
          },
          !!opts.startMuted,
        );
        return true;
      } catch (err) {
        webrtcSessionRef.current?.forceCleanup();
        webrtcSessionRef.current = null;
        duplexAudioRef.current?.stopAll();
        if (activeLiveId.current) await invoke("live_duplex_stop",{liveId:activeLiveId.current}).catch(()=>{});
        setUiNotice(String(err));
        return false;
      } finally {
        liveStartingRef.current = false;
        setLiveStarting(false);
      }
    },
    [livePreset],
  );

  // Rust owns the deadline and knows which work belongs to this call.
  useEffect(() => {
    if (!liveSnap.active || liveSnap.screen_sharing || !liveSnap.muted || liveStarting) return;
    const liveId=liveSnap.live_id;
    let disposed=false;
    let timer:number;
    const park=async () => {
        try {
          const ready=await invoke<boolean>("live_sleep_ready",{liveId});
          if (disposed) return;
          if (!ready) {
            timer=window.setTimeout(park,400);
            return;
          }
          if (webrtcSessionRef.current) {
            const rtc = webrtcSessionRef.current;
            webrtcSessionRef.current = null;
            await rtc.parkForZeroCostSleep();
            setLiveLevel(0);
            const s = await invoke<LiveDuplexSnapshot>(
              "live_duplex_get_state",
            );
            setLiveSnap(s);
          } else {
            duplexAudioRef.current?.stopAll();
            setLiveLevel(0);
            const s = await invoke<LiveDuplexSnapshot>(
              "live_enter_zero_cost_sleep",
              {liveId},
            );
            setLiveSnap(s);
          }
          } catch (err) { setUiNotice(String(err)); }
    };
    timer=window.setTimeout(park,2600);
    return () => {disposed=true;window.clearTimeout(timer);};
  }, [
    liveSnap.live_id,
    liveSnap.active,
    liveSnap.screen_sharing,
    liveSnap.muted,
    liveStarting,
  ]);

  const handleSendGoal = useCallback(
    async (customPrompt?: string, customUrl?: string, fromVoice = false) => {
      const pendingAttachments = customPrompt ? [] : composerAttachments;
      const rawGoal = (customPrompt ?? goalInput).trim();
      const goal =
        rawGoal ||
        (pendingAttachments.length > 0
          ? "请结合我附上的截图/媒体材料分析并在当前界面执行对应操作。"
          : "");
      if (!goal) return;
      setUiNotice(null);
      setOpenPopover(null);
      setReplayReport(null);
      if (isBusy) {
        try {
          const snap = await invoke<RuntimeSnapshot>("append_cua_instruction", {
            runId: snapshot.run_id,
            instruction: goal,
            fromVoice,
          });
          setSnapshot(snap);
          if (!customPrompt) setGoalInput(prev => prev.trim() === rawGoal ? "" : prev);
          if (snap.phase.state === "awaiting_budget_extension" || snap.phase.state === "awaiting_user_takeover") {
            setUiNotice("已记下补充要求，仍在等你选择是否继续。");
          }
        } catch (err) {
          setUiNotice(String(err));
        }
        return;
      }

      // Orthogonal Decoupling: Bottom composer ALWAYS drives Browser-Use / Computer-Use
      // (`start_cua_task`), completely independent of the top Live Co-Work audio/video HUD!
      if (!customPrompt) {
        setGoalInput("");
        setComposerAttachments([]);
      }

      try {
        await invoke("start_cua_task", {
          request: {
            goal,
            model: selectedModel,
            mode,
            track,
            speed,
            tempo,
            start_url: customUrl ?? undefined,
            max_steps: maxSteps,
            reset_session: false,
            attachments: pendingAttachments,
          },
        });
      } catch (err) {
        setUiNotice(String(err));
      } finally {
        invoke<RuntimeSnapshot>("get_runtime_snapshot")
          .then((s) => setSnapshot(s))
          .catch(() => {});
      }
    },
    [
      goalInput,
      composerAttachments,
      isBusy,
      snapshot.run_id,
      setSnapshot,
      selectedModel,
      mode,
      track,
      speed,
      tempo,
      maxSteps,
    ],
  );

  const handleSendLiveText = useCallback(
    async (customText?: string) => {
      const pendingAttachments = customText ? [] : composerAttachments;
      const text = (customText ?? goalInput).trim();
      if ((!text && pendingAttachments.length === 0) || liveTextSending) return;
      setUiNotice(null);
      setOpenPopover(null);
      if (!customText) {
        setGoalInput("");
        setComposerAttachments([]);
      }
      setLivePanelOpen(true);
      setLiveTextSending(true);
      try {
        const includeScreen = liveSnap.active
          ? liveSnap.screen_sharing
          : screenWatchPref;
        const updated = await invoke<LiveDuplexSnapshot>(
          "live_send_text_turn",
          {
            text,
            includeScreen,
            attachments: pendingAttachments,
          },
        );
        if (updated.live_id >= activeLiveId.current) {
          activeLiveId.current = updated.live_id;
          setLiveSnap(updated);
        }
      } catch (err) {
        setUiNotice(String(err));
      } finally {
        setLiveTextSending(false);
      }
    },
    [
      goalInput,
      composerAttachments,
      liveTextSending,
      liveSnap.active,
      liveSnap.screen_sharing,
      screenWatchPref,
      setLiveSnap,
    ],
  );

  const setLiveMuteExplicit = useCallback(
    async (nextMuted: boolean, allowColdStart = false) => {
      if (!nextMuted) {
        if (liveSnap.sleeping_zero_cost && !liveSnap.active) {
          await startOrResumeLiveSession({
            resumeContext: true,
            initialScreen: false,
            startMuted: false,
          });
          return;
        }
        if (!liveSnap.active && allowColdStart && !liveStartingRef.current) {
          await startOrResumeLiveSession({
            resumeContext: false,
            initialScreen: screenWatchPref,
            startMuted: false,
          });
          return;
        }
      }
      if (!liveSnap.active || liveSnap.muted === nextMuted) return;
      try {
        if (liveSnap.transport === "webrtc" && webrtcSessionRef.current) {
          await webrtcSessionRef.current.setMuted(nextMuted);
        } else {
          duplexAudioRef.current?.setMuted(nextMuted);
          const updated = await invoke<LiveDuplexSnapshot>(
            "live_set_mic_muted",
            {
              liveId: liveSnap.live_id,
              muted: nextMuted,
            },
          );
          setLiveSnap(updated);
          if (nextMuted) setLiveLevel(0);
        }
      } catch (err) {
        setUiNotice(String(err));
      }
    },
    [
      liveSnap.sleeping_zero_cost,
      liveSnap.active,
      liveSnap.muted,
      liveSnap.transport,
      liveSnap.live_id,
      screenWatchPref,
      startOrResumeLiveSession,
      setLiveSnap,
    ],
  );
  const setLiveMuteExplicitRef = useRef(setLiveMuteExplicit);
  setLiveMuteExplicitRef.current = setLiveMuteExplicit;

  const handleToggleLiveMute = useCallback(async () => {
    const g = liveMicGestureRef.current;
    if (g.releaseTimer !== null) {
      window.clearTimeout(g.releaseTimer);
      g.releaseTimer = null;
    }
    if (g.holdBadgeTimer !== null) {
      window.clearTimeout(g.holdBadgeTimer);
      g.holdBadgeTimer = null;
    }
    g.active = false;
    setLivePttHolding(false);
    if (liveSnap.sleeping_zero_cost && !liveSnap.active) {
      await setLiveMuteExplicit(false, false);
      return;
    }
    if (!liveSnap.active) return;
    await setLiveMuteExplicit(!liveSnap.muted, false);
  }, [
    liveSnap.sleeping_zero_cost,
    liveSnap.active,
    liveSnap.muted,
    setLiveMuteExplicit,
  ]);

  const handleLiveMicPressStart = useCallback(
    (allowColdStart: boolean, fromPointer = false) => {
      const g = liveMicGestureRef.current;
      const hadPendingTailRemute = g.releaseTimer !== null;
      if (g.releaseTimer !== null) {
        window.clearTimeout(g.releaseTimer);
        g.releaseTimer = null;
      }
      if (g.holdBadgeTimer !== null) {
        window.clearTimeout(g.holdBadgeTimer);
        g.holdBadgeTimer = null;
      }
      if (g.active) return;
      const wasMuted =
        hadPendingTailRemute || !liveSnap.active || liveSnap.muted;
      g.active = true;
      g.startedAt = performance.now();
      g.wasMutedBeforePress = wasMuted;

      // Immediately protect physical mouse when pressing UI Mic button while CUA is running
      // (unless merely tapping an already-open mic in Browser mode to mute it).
      if (
        fromPointer &&
        snapshotRef.current.phase.state === "running" &&
        !snapshotRef.current.phase.pause_requested &&
        (wasMuted || snapshotRef.current.mode === "desktop")
      ) {
        void invoke("pause_cua_for_voice_hold").catch(() => {});
      }

      if (wasMuted) {
        void setLiveMuteExplicitRef.current(false, allowColdStart);
        g.holdBadgeTimer = window.setTimeout(() => {
          if (liveMicGestureRef.current.active) {
            setLivePttHolding(true);
            // Also auto-pause running CUA when holding global `Alt+M` to talk (`>= 220ms`)
            if (
              snapshotRef.current.phase.state === "running" &&
              !snapshotRef.current.phase.pause_requested
            ) {
              void invoke("pause_cua_for_voice_hold").catch(() => {});
            }
          }
        }, 220);
      }
    },
    [liveSnap.active, liveSnap.muted],
  );

  const handleLiveMicPressEnd = useCallback(() => {
    const g = liveMicGestureRef.current;
    if (!g.active) return;
    g.active = false;
    if (g.holdBadgeTimer !== null) {
      window.clearTimeout(g.holdBadgeTimer);
      g.holdBadgeTimer = null;
    }
    const heldMs = performance.now() - g.startedAt;
    if (!g.wasMutedBeforePress) {
      setLivePttHolding(false);
      void setLiveMuteExplicitRef.current(true, false);
      return;
    }
    if (heldMs < 260) {
      // Short press (<260ms): toggle open-mic (stays unmuted)
      setLivePttHolding(false);
      return;
    }
    // Long press (>=260ms): Hold-to-Talk with 320ms trailing-syllable release buffer
    setLivePttHolding(true);
    g.releaseTimer = window.setTimeout(() => {
      liveMicGestureRef.current.releaseTimer = null;
      setLivePttHolding(false);
      void setLiveMuteExplicitRef.current(true, false);
    }, 320);
  }, []);

  const handleLiveMicPressStartRef = useRef(handleLiveMicPressStart);
  handleLiveMicPressStartRef.current = handleLiveMicPressStart;
  const handleLiveMicPressEndRef = useRef(handleLiveMicPressEnd);
  handleLiveMicPressEndRef.current = handleLiveMicPressEnd;

  const handleTogglePtt = useCallback(
    async (fillOnly = false, _fromHotkey = false) => {
      if (pttStateRef.current === "transcribing") return;

      if (pttStateRef.current === "idle") {
        // Freeze running CUA cursor immediately when starting voice recording so CUA never snatches the mouse!
        if (
          snapshotRef.current.phase.state === "running" &&
          !snapshotRef.current.phase.pause_requested
        ) {
          void invoke("pause_cua_for_voice_hold").catch(() => {});
        }
        try {
          if (!pttRecorderRef.current) {
            pttRecorderRef.current = new VoicePttRecorder();
          }
          await pttRecorderRef.current.start((rms) => setPttLevel(rms));
          setPttState("recording");
          setUiNotice(null);
        } catch (err) {
          setPttState("idle");
          setUiNotice(`麦克风启动失败：${String(err)}`);
        }
        return;
      }

      // Stop recording -> transcribe -> send or fill
      setPttState("transcribing");
      setPttLevel(0);
      try {
        const wavB64 = pttRecorderRef.current?.stopAndEncodeWavB64() ?? "";
        const text = await invoke<string>("transcribe_voice_command", {
          wavB64,
        });
        setPttState("idle");
        if (text.trim()) {
          if (fillOnly) {
            setGoalInput((prev) =>
              prev.trim() ? `${prev.trim()} ${text.trim()}` : text.trim(),
            );
          } else {
            await handleSendGoal(text.trim(), undefined, true);
          }
        }
      } catch (err) {
        setPttState("idle");
        setUiNotice(String(err));
      }
    },
      [handleSendGoal],
  );

  const handleTogglePttRef = useRef(handleTogglePtt);
  handleTogglePttRef.current = handleTogglePtt;

  useEffect(() => {
    let disposed = false;
    let unlistenState: (() => void) | undefined;
    let unlistenTabs: (() => void) | undefined;
    let unlistenLive: (() => void) | undefined;
    let unlistenAcp: (() => void) | undefined;
    let unlistenProgress: (() => void) | undefined;
    let unlistenRunProgress: (() => void) | undefined;
    let unlistenPtt: (() => void) | undefined;
    let unlistenMicMute: (() => void) | undefined;
    let unlistenShutdown: (() => void) | undefined;

    (async () => {
      const fnState = await listen<RuntimeSnapshot>("cua://state", (ev) => {
        if (disposed) return;
        setSnapshot(ev.payload);
      });
      if (disposed) {
        fnState();
        return;
      }
      unlistenState = fnState;
      type RunProgress = Pick<RuntimeSnapshot, "run_id" | "revision" | "phase" | "sequence">;
      const runProgress=await listen<RunProgress>("cua://run-progress",({payload:p})=>{
        if (disposed) return;
        updateSnapshot(s=> s.run_id === p.run_id && s.revision === p.revision &&
          s.sequence <= p.sequence && s.phase.state === "running" && !s.phase.pause_requested
          ? {...s, phase:p.phase} : s);
      });
      if (disposed) {runProgress();return;}
      unlistenRunProgress=runProgress;

      const fnTabs = await listen<BrowserStateSnapshot>(
        "cua://browser-tabs",
        (ev) => {
          if (!disposed) setBrowserSnap(ev.payload);
        },
      );
      if (disposed) {
        fnTabs();
        return;
      }
      unlistenTabs = fnTabs;

      const fnLive = await listen<LiveDuplexFrontendEvent>(
        "cua://live-duplex",
        (ev) => {
          if (disposed) return;
          const p = ev.payload;
          if (p.kind === "state") {
            if (p.snapshot.live_id < activeLiveId.current) return;
            activeLiveId.current=p.snapshot.live_id;
            if (p.snapshot.status !== "closing") setLiveSnap(p.snapshot);
            if (!p.snapshot.active && p.snapshot.transport !== "webrtc") {
              duplexAudioRef.current?.stopAll();
              setLiveLevel(0);
            }
          } else if (p.kind === "audio_delta" && activeLiveId.current===p.live_id) {
            duplexAudioRef.current?.enqueueOutputPcm16(
              p.pcm_b64,
              p.sample_rate || 24000,
            );
          } else if (p.kind === "barge_in") {
            duplexAudioRef.current?.clearPlaybackForBargeIn();
          } else if (p.kind === "commentary" || p.kind === "context") {
            const rtc=webrtcSessionRef.current;
            if (!rtc || p.live_id!==rtc.liveId) return;
            if (p.kind==="commentary") rtc.sendCommentary(p.content);
            else rtc.sendSubconsciousStep(p.content);
          } else if (p.kind === "eagerness") {
            const rtc = webrtcSessionRef.current;
            if (rtc && p.live_id === rtc.liveId) {
              rtc.sendSpeechEagerness(p.eagerness);
            }
          }
        },
      );
      if (disposed) {
        fnLive();
        return;
      }
      unlistenLive = fnLive;

      const fnAcp = await listen<AcpStateSnapshot>("cua://acp-state", (ev) => {
        if (!disposed) {
          setAcpSnap(ev.payload);
        }
      });
      if (disposed) {
        fnAcp();
        return;
      }
      unlistenAcp = fnAcp;

      type Progress = Pick<AcpSessionRecord, "session_id" | "streaming_answer" | "streaming_thought" | "streaming_tools" | "updated_at" | "active_activity"> & {sequence:number};
      const progress = await listen<Progress>("cua://acp-progress", ({payload}) => {
        if (disposed) return;
        const {sequence, ...change}=payload;
        updateAcpSnap(prev => {
          if (prev.sequence >= sequence) return prev;
          return {...prev,sequence,sessions:prev.sessions.map(s =>
            s.session_id === change.session_id ? {...s,...change} : s)};
        });
      });
      if (disposed) {progress();return;}
      unlistenProgress=progress;

      try {
        const [info,snap,bSnap,lSnap,aSnap] = await Promise.all([
          invoke<BootstrapInfo>("get_bootstrap_info"),
          invoke<RuntimeSnapshot>("get_runtime_snapshot"),
          invoke<BrowserStateSnapshot>("browser_get_state"),
          invoke<LiveDuplexSnapshot>("live_duplex_get_state"),
          invoke<AcpStateSnapshot>("acp_get_state"),
        ]);
        if (disposed) return;
        setBootstrap(info);
        if (!info.credentials.openai_ready && info.credentials.gemini_ready) setLivePreset("gemini-live-1:Aoede");
        setSnapshot(snap);
        setTrack(snap.track);
        setSpeed(snap.speed);
        setBrowserSnap(bSnap);
        if (lSnap.live_id>=activeLiveId.current) {
          activeLiveId.current=lSnap.live_id;
          setLiveSnap(lSnap);
        }
        setAcpSnap(aSnap);
        refreshPlaybooks();
      } catch (err) {
        if (!disposed) setUiNotice(String(err));
      }

      const fnPtt = await listen("cua://ptt-toggle", () => {
        if (!disposed) {
          void handleTogglePttRef.current(false, true);
        }
      });
      if (disposed) {
        fnPtt();
        return;
      }
      unlistenPtt = fnPtt;

      const fnMicMute = await listen<{ phase?: string }>(
        "cua://mic-hotkey",
        (ev) => {
          if (disposed) return;
          if (ev.payload?.phase === "released") {
            handleLiveMicPressEndRef.current();
          } else {
            handleLiveMicPressStartRef.current(true);
          }
        },
      );
      if (disposed) {
        fnMicMute();
        return;
      }
      unlistenMicMute = fnMicMute;

      const fnShutdown = await listen("cua://app-shutting-down", () => {
        webrtcSessionRef.current?.immediateShutdownClose();
        webrtcSessionRef.current = null;
        duplexAudioRef.current?.stopAll();
      });
      if (disposed) {
        fnShutdown();
        return;
      }
      unlistenShutdown = fnShutdown;
    })();

    return () => {
      disposed = true;
      if (unlistenState) unlistenState();
      if (unlistenTabs) unlistenTabs();
      if (unlistenLive) unlistenLive();
      if (unlistenAcp) unlistenAcp();
      if (unlistenProgress) unlistenProgress();
      if (unlistenRunProgress) unlistenRunProgress();
      if (unlistenPtt) unlistenPtt();
      if (unlistenMicMute) unlistenMicMute();
      if (unlistenShutdown) unlistenShutdown();
      const g = liveMicGestureRef.current;
      if (g.releaseTimer !== null) window.clearTimeout(g.releaseTimer);
      if (g.holdBadgeTimer !== null) window.clearTimeout(g.holdBadgeTimer);
      pttRecorderRef.current?.cleanup();
      duplexAudioRef.current?.stopAll();
      webrtcSessionRef.current?.forceCleanup();
      webrtcSessionRef.current = null;
    };
  }, [refreshPlaybooks]);

  useEffect(() => setMode(snapshot.mode), [snapshot.mode]);
  useEffect(() => {
    setGateSubmitting(false);
  }, [snapshot.gate_id, snapshot.phase.state]);

  useEffect(() => {
    const sync = () => {
      if (!document.hidden) void invoke<RuntimeSnapshot>("get_runtime_snapshot").then(setSnapshot).catch(() => {});
    };
    document.addEventListener("visibilitychange", sync);
    const timer = isBusy ? window.setTimeout(sync, 5000) : undefined;
    return () => {
      document.removeEventListener("visibilitychange", sync);
      window.clearTimeout(timer);
    };
  }, [isBusy, snapshot.sequence, setSnapshot]);

  useEffect(() => {
    timelineEndRef.current?.scrollIntoView({ behavior: "smooth" });
  }, [snapshot.timeline.length, snapshot.phase.state]);

  useEffect(() => {
    const el = liveCaptionsBoxRef.current;
    if (el) {
      el.scrollTop = el.scrollHeight;
    }
  }, [liveSnap.captions]);

  useEffect(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    el.style.height = `${Math.min(el.scrollHeight, 112)}px`;
  }, [goalInput]);

  const activeModelMeta: ModelCatalogEntry | undefined = useMemo(
    () => bootstrap?.models.find((m) => m.id === selectedModel),
    [bootstrap, selectedModel],
  );

  const turns = useMemo(
    () => groupTimelineIntoTurns(snapshot.timeline),
    [snapshot.timeline],
  );

  const tokenTotals = useMemo(() => {
    return snapshot.timeline.reduce(
      (acc, item) => ({
        input: acc.input + item.input_tokens,
        cached: acc.cached + item.cached_tokens,
        output: acc.output + item.output_tokens,
      }),
      { input: 0, cached: 0, output: 0 },
    );
  }, [snapshot.timeline]);

  const engineReady =
    selectedModel === "auto"
      ? Boolean(
          bootstrap?.credentials.openai_ready ||
            bootstrap?.credentials.gemini_ready,
        )
      : activeModelMeta?.engine === "gemini"
        ? (bootstrap?.credentials.gemini_ready ?? true)
        : (bootstrap?.credentials.openai_ready ?? true);

  const statusBadge = useMemo(() => {
    const p = snapshot.phase;
    if (p.state === "running") {
      if (p.pause_requested) {
        return { tone: "warn", text: "暂停锁定" };
      }
      return { tone: "pending", text: `${p.step}/${p.max_steps}` };
    }
    if (p.state === "awaiting_budget_extension") {
      return { tone: "warn", text: "待续杯" };
    }
    if (
      p.state === "awaiting_confirmation" ||
      p.state === "awaiting_user_takeover"
    ) {
      return { tone: "warn", text: "待接管" };
    }
    if (p.state === "failed" || !engineReady) {
      return { tone: "error", text: !engineReady ? "缺密钥" : "中断" };
    }
    return { tone: "ok", text: "就绪" };
  }, [snapshot.phase, engineReady]);

  const activeBrowserHost = useMemo(() => {
    const activeTab =
      browserSnap?.tabs.find((t) => t.id === browserSnap.active_tab_id) ??
      browserSnap?.tabs[0];
    const raw = activeTab?.url || snapshot.current_url || "";
    try {
      return new URL(raw).host;
    } catch {
      return raw || "www.bing.com";
    }
  }, [browserSnap, snapshot.current_url]);

  const modelChipDisplay = useMemo(() => {
    if (selectedModel === "auto") {
      if (snapshot.active_model) {
        return `Auto · ${snapshot.active_model.replace("gpt-", "").replace("gemini-", "")}`;
      }
      return "Auto";
    }
    return activeModelMeta ? activeModelMeta.id : selectedModel;
  }, [selectedModel, snapshot.active_model, activeModelMeta]);

  function handleHeaderDrag(e: React.MouseEvent) {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest("button, input, textarea, select, [data-no-drag]")) {
      return;
    }
    getCurrentWindow()
      .startDragging()
      .catch(() => {});
  }

  async function handleToggleTallPod() {
    const nextH = snapshot.pod_height > 640 ? 560 : 750;
    try {
      const snap = await invoke<RuntimeSnapshot>("set_copilot_pod_height", {
        height: nextH,
      });
      setSnapshot(snap);
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleModeSwitch(nextMode: ExecutionMode) {
    if (isBusy || nextMode === mode) return;
    setMode(nextMode);
    setOpenPopover(null);
    try {
      const snap = await invoke<RuntimeSnapshot>("set_layout_mode", {
        mode: nextMode,
      });
      setSnapshot(snap);
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleToggleCompact(compact: boolean) {
    setOpenPopover(null);
    try {
      const snap = await invoke<RuntimeSnapshot>("toggle_hud_compact", {
        compact,
      });
      setSnapshot(snap);
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleUpdateRuntimePrefs(
    nextVis: CaptureVisibilityMode,
    nextSafety: SafetyGuardLevel,
    nextAutoLearn: boolean,
  ) {
    try {
      const snap = await invoke<RuntimeSnapshot>("update_runtime_preferences", {
        captureVisibility: nextVis,
        safetyLevel: nextSafety,
        playbooksAutoLearn: nextAutoLearn,
      });
      setSnapshot(snap);
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleUpdateMaxSteps(nextSteps: number) {
    const clamped = Math.max(5, Math.min(80, nextSteps));
    try {
      const snap = await invoke<RuntimeSnapshot>("update_max_steps_budget", {
        maxSteps: clamped,
      });
      setSnapshot(snap);
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  function handleCompactPointerDown(e: React.PointerEvent) {
    if (e.button !== 0) return;
    const target = e.target as Element | null;
    if (target?.closest("button, input, textarea, select, [data-no-drag]")) {
      return;
    }
    const startX = e.clientX;
    const startY = e.clientY;
    let settled = false;

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
    };
    const onMove = (ev: PointerEvent) => {
      if (settled) return;
      if (Math.hypot(ev.clientX - startX, ev.clientY - startY) > 5) {
        settled = true;
        cleanup();
        getCurrentWindow()
          .startDragging()
          .catch(() => {});
      }
    };
    const onUp = () => {
      if (settled) return;
      settled = true;
      cleanup();
      void handleToggleCompact(false);
    };
    const onCancel = () => {
      settled = true;
      cleanup();
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
  }

  async function handleStartOrStopLiveDuplex() {
    if (liveSnap.active || liveSnap.sleeping_zero_cost) {
      // Optimistic `<10ms` instant UI teardown so clicking Stop in Pod or Mini-Pill NEVER blocks (`WP34`)!
      const rtc = webrtcSessionRef.current;
      webrtcSessionRef.current = null;
      duplexAudioRef.current?.stopAll();
      setLiveLevel(0);
      setDisplayLiveSeconds(0);
      updateLiveSnap((prev) => ({
        ...prev,
        active: false,
        sleeping_zero_cost: false,
        status: "idle",
        auto_standby: false,
        muted: false,
      }));

      void (async () => {
        try {
          if (rtc) {
            await rtc.stop(false);
          }
          const stopped = await invoke<LiveDuplexSnapshot>("live_duplex_stop",{liveId:liveSnap.live_id});
          if (activeLiveId.current===stopped.live_id) setLiveSnap(stopped);
        } catch (err) {
          setUiNotice(String(err));
        }
      })();
      return;
    }

    if (liveStartingRef.current) return;
    await startOrResumeLiveSession({
      resumeContext: false,
      initialScreen: screenWatchPref,
      startMuted: false,
    });
  }

  async function handleToggleScreenWatch() {
    if (liveSnap.sleeping_zero_cost && !liveSnap.active) {
      setScreenWatchPref(true);
      localStorage.setItem("cua.screenWatch", "1");
      await startOrResumeLiveSession({
        resumeContext: true,
        initialScreen: true,
        startMuted: true,
      });
      return;
    }
    const currentlySharing = liveSnap.active
      ? liveSnap.screen_sharing
      : screenWatchPref;
    const next = !currentlySharing;
    setScreenWatchPref(next);
    localStorage.setItem("cua.screenWatch", next ? "1" : "0");
    if (!liveSnap.active) return;

    try {
      if (liveSnap.transport === "webrtc" && webrtcSessionRef.current) {
        await webrtcSessionRef.current.setScreenWatch(next, false);
      } else {
        const updated = await invoke<LiveDuplexSnapshot>(
          "live_set_screen_watch",
          {
            enabled: next,
            liveId:liveSnap.live_id,
            autoStandby: false,
          },
        );
        setLiveSnap(updated);
      }
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleDiagnoseReplay() {
    if (replayLoading) return;
    setReplayLoading(true);
    setUiNotice(null);
    try {
      const rep = await invoke<ReplayDiagnosisReport>("diagnose_cua_replay", {
        focus: null,
      });
      setReplayReport(rep);
    } catch (err) {
      setUiNotice(String(err));
    } finally {
      setReplayLoading(false);
    }
  }

  async function handleSavePlaybook(entry: PlaybookEntry) {
    try {
      await invoke<PlaybookEntry>("playbook_upsert", { entry });
      setEditingPlaybook(null);
      await refreshPlaybooks();
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleTogglePlaybookFlag(
    pb: PlaybookEntry,
    field: "enabled" | "pinned",
  ) {
    try {
      await invoke<PlaybookEntry>("playbook_upsert", {
        entry: { ...pb, [field]: !pb[field] },
      });
      await refreshPlaybooks();
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleDeletePlaybook(key: string) {
    try {
      const list = await invoke<PlaybookEntry[]>("playbook_delete", { key });
      setPlaybooks(list);
      if (editingPlaybook?.key === key) setEditingPlaybook(null);
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleGateDecision(
    decision: GateResolution,
    extraSteps?: number,
  ) {
    if (gateSubmitting || !snapshot.gate_id) return;
    setGateSubmitting(true);
    try {
      await invoke("resolve_user_gate", {
        payload: {
          gate_id: snapshot.gate_id,
          decision,
          extra_steps: extraSteps,
          user_note: decision === "resume" || decision === "extend_steps" ? steeringInput.trim() || null : null,
        },
      });
      setSteeringInput("");
    } catch (err) {
      setGateSubmitting(false);
      setUiNotice(String(err));
    }
  }

  async function handleEmergencyStop() {
    try {
      await invoke("stop_cua_task");
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleManualPause() {
    try {
      await invoke("pause_for_takeover");
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleResolveLiveProposal(
    proposalId: number,
    decision: LiveProposalDecision,
  ) {
    try {
      const snap = await invoke<RuntimeSnapshot>("resolve_live_proposal", {
        proposalId,
        decision,
      });
      setSnapshot(snap);
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  async function handleResetSession() {
    setOpenPopover(null);
    setExpandedTurns({});
    setExpandedTelemetry({});
    setReplayReport(null);
    try {
      const snap = await invoke<RuntimeSnapshot>("reset_cua_session");
      setSnapshot(snap);
      setUiNotice(null);
    } catch (err) {
      setUiNotice(String(err));
    }
  }

  // =========================================================================
  // State B: Luminous Floating Orb & Live Co-Work Mini-Pill (`hud_compact === true`)
  // =========================================================================
  if (snapshot.hud_compact) {
    const p = snapshot.phase;

    const hasAcpApproval = acpSnap.pending_approvals.length > 0;

    if (
      !snapshot.capsule_active
    ) {
      return (
        <div className="orb-host">
          <div
            role="button"
            tabIndex={0}
            className="orb-sphere luminous-stage aurora-sheath"
            title="轻点展开 CUA 流光领航舱（按住拖动位置）"
            onPointerDown={handleCompactPointerDown}
            onKeyDown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                void handleToggleCompact(false);
              }
            }}
          >
            <span className="orb-ring-outer" />
            <span className="orb-core">
              <IconSparkles size={20} />
            </span>
          </div>
        </div>
      );
    }

    // Compact Live Screen Co-Work Mini-Pill (active, `$0` Smart Sleep, ACP background research, or pending approval)
    if (
      !isBusy &&
      (isLiveSessionPresent || activeAcpRunningCount > 0 || hasAcpApproval)
    ) {
      const lastCap =
        liveSnap.captions.length > 0
          ? liveSnap.captions[liveSnap.captions.length - 1]
          : null;
      const glowPx =
        !liveSnap.muted && !liveSnap.sleeping_zero_cost
          ? Math.round(liveLevel * 18)
          : 0;
      return (
        <div className="orb-capsule-host">
          <div
            className={`orb-capsule is-live-cowork luminous-stage luminous-float-box ${
              liveSnap.sleeping_zero_cost ? "" : "is-active"
            }`}
            onPointerDown={handleCompactPointerDown}
          >
            <StageBackdropFx />
            <button
              type="button"
              className={`orb-cap-emblem is-live ${
                liveSnap.sleeping_zero_cost
                  ? "is-sleeping"
                  : liveSnap.muted
                    ? "is-muted"
                    : liveSnap.status === "speaking"
                      ? "is-speaking"
                      : ""
              }`}
              style={
                glowPx > 1
                  ? {
                      boxShadow: `0 0 ${8 + glowPx}px rgba(45, 212, 191, 0.55)`,
                    }
                  : undefined
              }
              onClick={() => void handleToggleCompact(false)}
              title="点击展开完整领航舱"
            >
              {liveSnap.muted || liveSnap.sleeping_zero_cost ? (
                <IconMicOff size={15} />
              ) : (
                <IconWave size={15} />
              )}
            </button>

            <div className="orb-cap-main" title="轻点展开 · 按住可拖动位置">
              <span
                className={`orb-cap-kicker ${
                  hasAcpApproval
                    ? "is-approval"
                    : liveSnap.sleeping_zero_cost || liveSnap.muted
                      ? "is-muted"
                      : "is-live"
                }`}
              >
                {hasAcpApproval
                  ? "ACP 协作操作待你审批 · 轻点展开确认"
                  : liveSnap.sleeping_zero_cost
                    ? (liveSnap.close_confirmed ? "已休眠 · 点麦或看屏唤醒" : "本地已停 · 远端未确认")
                    : !isLiveSessionPresent && activeAcpRunningCount > 0
                      ? `ACP 子智能体调研中 (${activeAcpRunningCount}) · 点此展开`
                      : livePttHolding
                        ? "对讲收音中 · 松开自动闭麦"
                        : liveSnap.muted
                          ? `已闭麦 · ${bootstrap?.mic_hotkey ?? "Alt+M"} 开麦或按住对讲`
                          : liveSnap.auto_standby
                          ? "静止省流待机 · 说话即唤醒"
                          : isLiveCollaborating
                            ? `协同中 · ${formatLiveDuration(displayLiveSeconds)}`
                            : liveSnap.status === "speaking"
                              ? `播报中 · ${formatLiveDuration(displayLiveSeconds)}`
                              : liveSnap.screen_sharing
                                ? `看屏共创 · ${formatLiveDuration(displayLiveSeconds)}`
                                : `语音伴航 · ${formatLiveDuration(displayLiveSeconds)}`}
              </span>
              <span className="orb-cap-intent">
                {hasAcpApproval
                  ? acpSnap.pending_approvals[0].title
                  : lastCap
                    ? `${lastCap.speaker === "user" ? "你：" : "副驾："}${lastCap.text}`
                    : activeAcpRunningCount > 0
                      ? "后台子智能体正在检索分析项目资料..."
                      : "轻点任意处展开 · 随时开口讨论或委派"}
              </span>
            </div>

            <div className="orb-cap-actions" data-no-drag>
              {isLiveSessionPresent && (
                <>
                  <button
                    type="button"
                    className={`orb-mini-btn ${
                      livePttHolding
                        ? "is-ptt-hold"
                        : liveSnap.muted || liveSnap.sleeping_zero_cost
                          ? "is-muted"
                          : ""
                    }`}
                    onPointerDown={(e) => {
                      if (e.button !== 0) return;
                      e.stopPropagation();
                      (e.currentTarget as HTMLElement).setPointerCapture?.(
                        e.pointerId,
                      );
                      handleLiveMicPressStart(false, true);
                    }}
                    onPointerUp={(e) => {
                      e.stopPropagation();
                      handleLiveMicPressEnd();
                    }}
                    onPointerCancel={() => handleLiveMicPressEnd()}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        void handleToggleLiveMute();
                      }
                    }}
                    title={
                      liveSnap.sleeping_zero_cost
                        ? `短按唤醒收音 / 长按对讲 (${bootstrap?.mic_hotkey ?? "Alt+M"})`
                        : liveSnap.muted
                          ? `短按开麦 / 按住对讲松开即静 (${bootstrap?.mic_hotkey ?? "Alt+M"})`
                          : `短按闭麦静音 (${bootstrap?.mic_hotkey ?? "Alt+M"})`
                    }
                  >
                    {liveSnap.muted || liveSnap.sleeping_zero_cost ? (
                      <IconMicOff size={12} />
                    ) : (
                      <IconMic size={12} />
                    )}
                  </button>
                  <button
                    type="button"
                    className={`orb-mini-btn ${
                      liveSnap.auto_standby
                        ? "is-standby"
                        : liveSnap.active && liveSnap.screen_sharing
                          ? "is-watching"
                          : ""
                    }`}
                    onClick={handleToggleScreenWatch}
                    title={
                      liveSnap.sleeping_zero_cost
                        ? "唤醒实时看屏"
                        : liveSnap.screen_sharing
                          ? "暂停看屏"
                          : "恢复实时看屏"
                    }
                  >
                    {liveSnap.active && liveSnap.screen_sharing ? (
                      <IconEye size={12} />
                    ) : (
                      <IconEyeOff size={12} />
                    )}
                  </button>
                </>
              )}
              <button
                type="button"
                className="orb-mini-btn"
                onClick={() => void handleToggleCompact(false)}
                title="展开完整领航舱"
              >
                <IconExpand size={11} />
              </button>
              {isLiveSessionPresent && (
                <button
                  type="button"
                  className="orb-mini-btn is-stop"
                  onClick={handleStartOrStopLiveDuplex}
                  title="结束共创会话"
                >
                  <IconClose size={11} />
                </button>
              )}
            </div>
          </div>
        </div>
      );
    }

    return (
      <div className="orb-capsule-host">
        <div
          className="orb-capsule luminous-stage luminous-float-box is-active"
          onPointerDown={handleCompactPointerDown}
        >
          <StageBackdropFx />
          <button
            type="button"
            className="orb-cap-emblem aurora-sheath"
            onClick={() => void handleToggleCompact(false)}
            title="点击展开完整领航舱"
          >
            <IconSparkles size={15} />
          </button>

          <div className="orb-cap-main" title="轻点展开 · 按住拖动位置">
            <span className="orb-cap-kicker">
              {p.state === "running"
                ? p.pause_requested
                  ? `步骤 ${p.step}/${p.max_steps} · 正在锁定暂停`
                  : snapshot.pending_live_proposal
                    ? `领航中 ${p.step}/${p.max_steps} · 副驾有新建议`
                    : `领航中 ${p.step}/${p.max_steps} · 轻点展开`
                : p.state === "awaiting_confirmation"
                  ? "安全护栏 · 待你批准继续"
                  : p.state === "awaiting_budget_extension"
                    ? `已完成 ${p.step} 步 · 待补充步数`
                    : "已让出控制权 · 待接管恢复"}
            </span>
            <span className="orb-cap-intent shine-text">
              {p.state === "running"
                ? snapshot.pending_live_proposal
                  ? snapshot.pending_live_proposal.summary
                  : p.active_intent
                : p.state === "awaiting_budget_extension"
                  ? p.last_intent
                  : p.state === "awaiting_confirmation" ||
                      p.state === "awaiting_user_takeover"
                    ? p.reason
                    : ""}
            </span>
          </div>

          <div className="orb-cap-actions" data-no-drag>
            {isLiveSessionPresent && (
              <button
                type="button"
                className={`orb-mini-btn ${
                  livePttHolding
                    ? "is-ptt-hold"
                    : liveSnap.muted || liveSnap.sleeping_zero_cost
                      ? "is-muted"
                      : ""
                }`}
                onPointerDown={(e) => {
                  if (e.button !== 0) return;
                  e.stopPropagation();
                  (e.currentTarget as HTMLElement).setPointerCapture?.(
                    e.pointerId,
                  );
                  handleLiveMicPressStart(false, true);
                }}
                onPointerUp={(e) => {
                  e.stopPropagation();
                  handleLiveMicPressEnd();
                }}
                onPointerCancel={() => handleLiveMicPressEnd()}
                onKeyDown={(e) => {
                  if (e.key === "Enter" || e.key === " ") {
                    e.preventDefault();
                    void handleToggleLiveMute();
                  }
                }}
                title={`共创短按开关 / 按住对讲 (${bootstrap?.mic_hotkey ?? "Alt+M"})`}
              >
                {liveSnap.muted || liveSnap.sleeping_zero_cost ? (
                  <IconMicOff size={11} />
                ) : (
                  <IconMic size={11} />
                )}
              </button>
            )}
            {p.state === "running" ? (
              <>
                <button
                  type="button"
                  className="orb-mini-btn"
                  disabled={Boolean(p.pause_requested)}
                  onClick={handleManualPause}
                  title="零泄漏暂停接管"
                >
                  <IconPause size={11} />
                </button>
                <button
                  type="button"
                  className="orb-mini-btn is-stop"
                  onClick={handleEmergencyStop}
                  title="停止当前操控任务"
                >
                  <IconSquare size={10} />
                </button>
              </>
            ) : (
              <>
                {p.state === "awaiting_budget_extension" && (
                  <button
                    type="button"
                    className="orb-topup-pill aurora-sheath"
                    disabled={gateSubmitting}
                    onClick={() => handleGateDecision("extend_steps", 10)}
                    title="直接补充 +10 步继续执行"
                  >
                    +10
                  </button>
                )}
              </>
            )}
            <button
              type="button"
              className="orb-mini-btn is-resume"
              onClick={() => void handleToggleCompact(false)}
              title="展开完整领航舱"
            >
              <IconExpand size={11} />
            </button>
          </div>
        </div>
      </div>
    );
  }

  // =========================================================================
  // State A: Unified Frameless Luminous Floating Pod (`428 x 560..750`)
  // =========================================================================
  return (
    <div className="pod-outer-frame">
      <div
        className={`pod-shell luminous-stage luminous-float-box ${
          isBusy || liveSnap.active ? "is-active" : ""
        }`}
      >
        <StageBackdropFx />

        {/* 1. Frameless Draggable Smoked-Crystal TopBar */}
        <header
          className="topbar chrome-header"
          onMouseDown={handleHeaderDrag}
          onDoubleClick={handleToggleTallPod}
        >
          <div className="topbar-left">
            <span className="brand-emblem aurora-sheath-calm">
              <IconSparkles size={13} />
            </span>
            <span className="brand-name">DeskPilot</span>
            <span className="lm-status-pill" data-tone={statusBadge.tone}>
              <span className="lm-status-dot" />
              <span>{statusBadge.text}</span>
            </span>
          </div>

          <div className="topbar-right" data-popover-root data-no-drag>
            <div className="lm-seg" role="tablist" aria-label="运行舞台切换">
              <button
                type="button"
                className={mode === "browser" ? "is-active" : ""}
                disabled={isBusy}
                onClick={() => handleModeSwitch("browser")}
                title="切换至多标签真实浏览器舞台"
              >
                <IconGlobe size={12} />
                <span>浏览器</span>
              </button>
              <button
                type="button"
                className={mode === "desktop" ? "is-active" : ""}
                disabled={isBusy}
                onClick={() => handleModeSwitch("desktop")}
                title="收起浏览器并丝滑落位至右下角全桌面控制（免先调模型）"
              >
                <IconMonitor size={12} />
                <span>全桌面</span>
              </button>
            </div>

            <button
              type="button"
              className={`lm-icon-btn ${
                isLiveSessionPresent
                  ? "is-live-on"
                  : livePanelOpen
                    ? "is-active"
                    : ""
              }`}
              onClick={() => setLivePanelOpen((v) => !v)}
              title="实时看屏共创 & 边聊边控"
            >
              <IconWave size={14} />
            </button>

            <button
              type="button"
              className={`lm-icon-btn acp-top-btn ${
                activeAcpRunningCount > 0 || acpSnap.pending_approvals.length > 0
                  ? "is-live-on"
                  : openPopover === "acp"
                    ? "is-active"
                    : ""
              }`}
              onClick={() =>
                setOpenPopover((p) => (p === "acp" ? null : "acp"))
              }
              title="ACP 子智能体工作台（预设项目沙盒 · 会话管理 · 语音委派）"
            >
              <IconSubagent size={14} />
              {(activeAcpRunningCount > 0 ||
                acpSnap.pending_approvals.length > 0) && (
                <span className="acp-top-dot" />
              )}
            </button>

            <button
              type="button"
              className={`lm-icon-btn ${
                openPopover === "playbooks" ? "is-active" : ""
              }`}
              onClick={() =>
                setOpenPopover((p) => (p === "playbooks" ? null : "playbooks"))
              }
              title="站点与软件操作记忆手册 (Playbooks)"
            >
              <IconBook size={14} />
            </button>

            <button
              type="button"
              className={`lm-icon-btn ${
                openPopover === "studio" ? "is-active" : ""
              }`}
              title="OpenAI / Google 密钥、数据目录、录屏可见性、安全护栏与外观偏好"
              onClick={() =>
                setOpenPopover((p) => (p === "studio" ? null : "studio"))
              }
            >
              <IconSliders size={14} />
            </button>

            <button
              type="button"
              className="lm-icon-btn"
              title="收缩为右下角极简流光悬浮球"
              onClick={() => handleToggleCompact(true)}
            >
              <IconOrb size={15} />
            </button>

            {mode === "desktop" && (
              <button
                type="button"
                className="lm-icon-btn is-close-pod"
                title="退出 CUA 领航员"
                onClick={() => invoke("exit_application")}
              >
                <IconClose size={14} />
              </button>
            )}

            {/* ACP v1 Subagent & Projects Workbench Popover */}
            {openPopover === "acp" && (
              <AcpWorkbenchPopover
                acpSnap={acpSnap}
                focusedSessionId={focusedAcpSessionId}
                onSelectSession={setFocusedAcpSessionId}
                onSnapshotChange={setAcpSnap}
                onNotice={(msg) => setUiNotice(msg)}
                onSendToCuaComposer={(draft) => {
                  setGoalInput(prev => [prev, draft].filter(Boolean).join("\n"));
                  setOpenPopover(null);
                  window.setTimeout(() => textareaRef.current?.focus(), 30);
                }}
              />
            )}

            {/* White-Box Site & App Playbooks Popover Drawer */}
            {openPopover === "playbooks" && (
              <div className="playbooks-popover lm-popover luminous-float-box">
                <div className="pb-header">
                  <div>
                    <span className="pb-title">站点与软件记忆手册</span>
                    <span className="pb-sub">
                      白盒 Markdown · 双引擎共享前缀缓存
                    </span>
                  </div>
                  <button
                    type="button"
                    className="pb-new-btn"
                    onClick={() =>
                      setEditingPlaybook({
                        key: mode === "browser" ? activeBrowserHost : "app_demo",
                        kind: mode === "browser" ? "site" : "app",
                        title:
                          mode === "browser" ? activeBrowserHost : "桌面应用",
                        revision: 1,
                        enabled: true,
                        pinned: true,
                        updated_at: 0,
                        rules_markdown:
                          "- 优先定位主搜索框或核心导航入口\n- 遇到弹窗遮挡时先关闭浮层再操作主体列表",
                      })
                    }
                  >
                    <IconPlus size={11} />
                    <span>新建</span>
                  </button>
                </div>

                {editingPlaybook ? (
                  <div className="pb-editor">
                    <div className="pb-editor-row">
                      <input
                        type="text"
                        value={editingPlaybook.key}
                        onChange={(e) =>
                          setEditingPlaybook({
                            ...editingPlaybook,
                            key: e.target.value,
                          })
                        }
                        placeholder="域名如 github.com 或 app_vscode"
                      />
                      <select
                        value={editingPlaybook.kind}
                        onChange={(e) =>
                          setEditingPlaybook({
                            ...editingPlaybook,
                            kind: e.target.value,
                          })
                        }
                      >
                        <option value="site">网站</option>
                        <option value="app">软件</option>
                      </select>
                    </div>
                    <input
                      type="text"
                      value={editingPlaybook.title}
                      onChange={(e) =>
                        setEditingPlaybook({
                          ...editingPlaybook,
                          title: e.target.value,
                        })
                      }
                      placeholder="手册显示标题"
                    />
                    <textarea
                      rows={5}
                      value={editingPlaybook.rules_markdown}
                      onChange={(e) =>
                        setEditingPlaybook({
                          ...editingPlaybook,
                          rules_markdown: e.target.value,
                        })
                      }
                      placeholder="- 记录该站点的快捷操作经验与避坑规则..."
                    />
                    <div className="pb-editor-actions">
                      <button
                        type="button"
                        className="btn-aurora-action aurora-sheath pb-save-btn"
                        onClick={() => handleSavePlaybook(editingPlaybook)}
                      >
                        保存手册
                      </button>
                      <button
                        type="button"
                        className="gate-cancel-btn"
                        onClick={() => setEditingPlaybook(null)}
                      >
                        返回列表
                      </button>
                    </div>
                  </div>
                ) : playbooks.length === 0 ? (
                  <div className="pb-empty">
                    暂无站点手册。完成 4 步以上复杂任务后将自动脱敏提炼，也可点击右上角手动新建。
                  </div>
                ) : (
                  <div className="pb-list">
                    {playbooks.map((pb) => (
                      <div
                        key={pb.key}
                        className={`pb-item ${pb.enabled ? "" : "is-muted"}`}
                      >
                        <div className="pb-item-top">
                          <button
                            type="button"
                            className="pb-item-name"
                            onClick={() => setEditingPlaybook(pb)}
                            title="点击查看或编辑 Markdown 规则"
                          >
                            <span>{pb.title}</span>
                            <span className="pb-rev-tag">v{pb.revision}</span>
                          </button>
                          <div className="pb-item-tools">
                            <button
                              type="button"
                              className={`pb-tool-btn ${
                                pb.pinned ? "is-pinned" : ""
                              }`}
                              onClick={() =>
                                handleTogglePlaybookFlag(pb, "pinned")
                              }
                              title={
                                pb.pinned
                                  ? "已锁定：防止自动沉淀覆盖手工规则"
                                  : "点击锁定：防止自动更新覆盖"
                              }
                            >
                              <IconPin size={11} />
                            </button>
                            <button
                              type="button"
                              className={`pb-tool-btn ${
                                pb.enabled ? "is-on" : ""
                              }`}
                              onClick={() =>
                                handleTogglePlaybookFlag(pb, "enabled")
                              }
                              title={pb.enabled ? "点击停用此手册" : "点击启用"}
                            >
                              {pb.enabled ? "启用" : "停用"}
                            </button>
                            <button
                              type="button"
                              className="pb-tool-btn is-del"
                              onClick={() => handleDeletePlaybook(pb.key)}
                              title="删除此手册"
                            >
                              <IconTrash size={11} />
                            </button>
                          </div>
                        </div>
                        <div
                          className="pb-item-preview"
                          onClick={() => setEditingPlaybook(pb)}
                        >
                          {pb.rules_markdown}
                        </div>
                      </div>
                    ))}
                  </div>
                )}
              </div>
            )}

            {/* Studio Credentials, Data Directory, Capture Visibility, Safety Guardrail & Budget Popover */}
            {openPopover === "studio" && (
              <div className="studio-popover lm-popover luminous-float-box">
                <div className="pop-section">
                  <div className="pop-row">
                    <span className="pop-label">OpenAI API Key</span>
                    <span
                      className={`cred-src-pill ${
                        bootstrap?.credentials.openai_ready ? "is-ok" : "is-empty"
                      }`}
                    >
                      {bootstrap?.credentials.openai_source === "local"
                        ? `本地 · ${bootstrap.credentials.openai_masked ?? "已保存"}`
                        : bootstrap?.credentials.openai_source === "env"
                          ? `终端环境 · ${bootstrap.credentials.openai_masked ?? "已就绪"}`
                          : "未配置"}
                    </span>
                  </div>
                  <div className="cred-input-row">
                    <input
                      type="password"
                      className="cred-key-input"
                      value={openaiKeyDraft}
                      onChange={(e) => setOpenaiKeyDraft(e.target.value)}
                      placeholder={
                        bootstrap?.credentials.openai_masked
                          ? `已生效 (${bootstrap.credentials.openai_masked})，粘贴可更新`
                          : "粘贴 sk-... 密钥"
                      }
                    />
                    <button
                      type="button"
                      className="cred-mini-btn is-save"
                      disabled={credSaving || !openaiKeyDraft.trim()}
                      onClick={() =>
                        void handleSaveProviderKey("openai", openaiKeyDraft)
                      }
                    >
                      保存
                    </button>
                    {bootstrap?.credentials.openai_source === "local" && (
                      <button
                        type="button"
                        className="cred-mini-btn"
                        disabled={credSaving}
                        onClick={() => void handleSaveProviderKey("openai", "")}
                        title="清除本地保存的密钥"
                      >
                        清除
                      </button>
                    )}
                  </div>
                </div>

                <div className="pop-section">
                  <div className="pop-row">
                    <span className="pop-label">Google Gemini API Key</span>
                    <span
                      className={`cred-src-pill ${
                        bootstrap?.credentials.gemini_ready ? "is-ok" : "is-empty"
                      }`}
                    >
                      {bootstrap?.credentials.gemini_source === "local"
                        ? `本地 · ${bootstrap.credentials.gemini_masked ?? "已保存"}`
                        : bootstrap?.credentials.gemini_source === "env"
                          ? `终端环境 · ${bootstrap.credentials.gemini_masked ?? "已就绪"}`
                          : "未配置"}
                    </span>
                  </div>
                  <div className="cred-input-row">
                    <input
                      type="password"
                      className="cred-key-input"
                      value={geminiKeyDraft}
                      onChange={(e) => setGeminiKeyDraft(e.target.value)}
                      placeholder={
                        bootstrap?.credentials.gemini_masked
                          ? `已生效 (${bootstrap.credentials.gemini_masked})，粘贴可更新`
                          : "粘贴 AIza... 密钥"
                      }
                    />
                    <button
                      type="button"
                      className="cred-mini-btn is-save"
                      disabled={credSaving || !geminiKeyDraft.trim()}
                      onClick={() =>
                        void handleSaveProviderKey("gemini", geminiKeyDraft)
                      }
                    >
                      保存
                    </button>
                    {bootstrap?.credentials.gemini_source === "local" && (
                      <button
                        type="button"
                        className="cred-mini-btn"
                        disabled={credSaving}
                        onClick={() => void handleSaveProviderKey("gemini", "")}
                        title="清除本地保存的密钥"
                      >
                        清除
                      </button>
                    )}
                  </div>
                </div>

                <div className="pop-section">
                  <div className="pop-row">
                    <span className="pop-label">
                      本地数据目录
                      {bootstrap?.credentials.pending_data_root_dir
                        ? "（重启切换缓存）"
                        : ""}
                    </span>
                    <div className="cred-dir-actions">
                      <button
                        type="button"
                        className="cred-mini-btn"
                        onClick={() => void handleOpenDataDir()}
                      >
                        打开
                      </button>
                      <button
                        type="button"
                        className="cred-mini-btn"
                        onClick={() => void handlePickDataDir()}
                      >
                        更改
                      </button>
                    </div>
                  </div>
                  <code
                    className="cred-dir-path"
                    title={
                      bootstrap?.credentials.pending_data_root_dir ??
                      bootstrap?.credentials.data_root_dir ??
                      ""
                    }
                  >
                    {bootstrap?.credentials.pending_data_root_dir ??
                      bootstrap?.credentials.data_root_dir ??
                      "—"}
                  </code>
                </div>

                <div className="pop-divider" />

                <div className="pop-section">
                  <span className="pop-label">
                    录屏与远程桌面可见性（防闪烁）
                  </span>
                  <div className="lm-seg">
                    <button
                      type="button"
                      className={
                        snapshot.capture_visibility === "stream_friendly"
                          ? "is-active"
                          : ""
                      }
                      onClick={() =>
                        handleUpdateRuntimePrefs(
                          "stream_friendly",
                          snapshot.safety_level,
                          snapshot.playbooks_auto_learn,
                        )
                      }
                      title="OBS 录屏与 RustDesk/ToDesk 远程桌面全程可见悬浮舱，全桌面截图采用离屏矩形遮罩防循环"
                    >
                      录屏/远控可见
                    </button>
                    <button
                      type="button"
                      className={
                        snapshot.capture_visibility === "hardware_stealth"
                          ? "is-active"
                          : ""
                      }
                      onClick={() =>
                        handleUpdateRuntimePrefs(
                          "hardware_stealth",
                          snapshot.safety_level,
                          snapshot.playbooks_auto_learn,
                        )
                      }
                      title="仅在全桌面模式下启用 Win32 DWM 硬件截屏隐身（录屏软件中会隐藏浮窗）"
                    >
                      DWM 硬件隐身
                    </button>
                  </div>
                </div>

                <div className="pop-section">
                  <span className="pop-label">
                    动作前独立判别护栏 (Decisions API)
                  </span>
                  <div className="lm-seg">
                    <button
                      type="button"
                      className={
                        snapshot.safety_level === "balanced" ? "is-active" : ""
                      }
                      onClick={() =>
                        handleUpdateRuntimePrefs(
                          snapshot.capture_visibility,
                          "balanced",
                          snapshot.playbooks_auto_learn,
                        )
                      }
                    >
                      智能判别
                    </button>
                    <button
                      type="button"
                      className={
                        snapshot.safety_level === "strict" ? "is-active" : ""
                      }
                      onClick={() =>
                        handleUpdateRuntimePrefs(
                          snapshot.capture_visibility,
                          "strict",
                          snapshot.playbooks_auto_learn,
                        )
                      }
                    >
                      严格拦截
                    </button>
                    <button
                      type="button"
                      className={
                        snapshot.safety_level === "off" ? "is-active" : ""
                      }
                      onClick={() =>
                        handleUpdateRuntimePrefs(
                          snapshot.capture_visibility,
                          "off",
                          snapshot.playbooks_auto_learn,
                        )
                      }
                    >
                      关闭
                    </button>
                  </div>
                </div>

                <div className="pop-section">
                  <div className="pop-row">
                    <span className="pop-label">自动脱敏沉淀站点记忆</span>
                    <div className="lm-seg">
                      <button
                        type="button"
                        className={
                          snapshot.playbooks_auto_learn ? "is-active" : ""
                        }
                        onClick={() =>
                          handleUpdateRuntimePrefs(
                            snapshot.capture_visibility,
                            snapshot.safety_level,
                            true,
                          )
                        }
                      >
                        开启
                      </button>
                      <button
                        type="button"
                        className={
                          !snapshot.playbooks_auto_learn ? "is-active" : ""
                        }
                        onClick={() =>
                          handleUpdateRuntimePrefs(
                            snapshot.capture_visibility,
                            snapshot.safety_level,
                            false,
                          )
                        }
                      >
                        关闭
                      </button>
                    </div>
                  </div>
                </div>

                <div className="pop-divider" />

                <div className="pop-section">
                  <div className="pop-row">
                    <span className="pop-label">浮窗高度（或双击顶栏）</span>
                    <div className="lm-seg">
                      <button
                        type="button"
                        className={snapshot.pod_height <= 640 ? "is-active" : ""}
                        onClick={() => {
                          if (snapshot.pod_height > 640) {
                            void handleToggleTallPod();
                          }
                        }}
                      >
                        标准 560
                      </button>
                      <button
                        type="button"
                        className={snapshot.pod_height > 640 ? "is-active" : ""}
                        onClick={() => {
                          if (snapshot.pod_height <= 640) {
                            void handleToggleTallPod();
                          }
                        }}
                      >
                        舒展 750
                      </button>
                    </div>
                  </div>
                </div>

                <div className="pop-section">
                  <span className="pop-label">深空画布意境</span>
                  <div className="lm-seg">
                    <button
                      type="button"
                      className={backdrop === "starfield" ? "is-active" : ""}
                      onClick={() => setBackdrop("starfield")}
                    >
                      深空星辰
                    </button>
                    <button
                      type="button"
                      className={backdrop === "aurora" ? "is-active" : ""}
                      onClick={() => setBackdrop("aurora")}
                    >
                      极光薄雾
                    </button>
                    <button
                      type="button"
                      className={backdrop === "plain" ? "is-active" : ""}
                      onClick={() => setBackdrop("plain")}
                    >
                      纯粹墨黑
                    </button>
                  </div>
                </div>

                <div className="pop-section">
                  <span className="pop-label">星辰闪烁节律</span>
                  <div className="lm-seg">
                    <button
                      type="button"
                      className={backdropMotion === "subtle" ? "is-active" : ""}
                      onClick={() => setBackdropMotion("subtle")}
                    >
                      静谧呼吸
                    </button>
                    <button
                      type="button"
                      className={backdropMotion === "vivid" ? "is-active" : ""}
                      onClick={() => setBackdropMotion("vivid")}
                    >
                      流光灵动
                    </button>
                    <button
                      type="button"
                      className={backdropMotion === "off" ? "is-active" : ""}
                      onClick={() => setBackdropMotion("off")}
                    >
                      静止
                    </button>
                  </div>
                </div>

                <div className="pop-divider" />

                <div className="pop-section">
                  <div className="pop-row">
                    <span className="pop-label">
                      步数预算（持久保存 · 运行中可调）
                    </span>
                    <div className="stepper-inline">
                      <button
                        type="button"
                        className="lm-step-btn"
                        disabled={maxSteps <= 5}
                        onClick={() =>
                          void handleUpdateMaxSteps(
                            maxSteps <= 10 ? maxSteps - 2 : maxSteps - 5,
                          )
                        }
                      >
                        −
                      </button>
                      <span className="stepper-val">{maxSteps} 步</span>
                      <button
                        type="button"
                        className="lm-step-btn"
                        disabled={maxSteps >= 80}
                        onClick={() =>
                          void handleUpdateMaxSteps(
                            maxSteps < 10 ? maxSteps + 2 : maxSteps + 5,
                          )
                        }
                      >
                        +
                      </button>
                    </div>
                  </div>
                </div>

                <div className="pop-divider" />

                <div className="pop-section diag-box">
                  <div className="diag-line">
                    <span>捕获策略</span>
                    <code>
                      {snapshot.capture_visibility === "stream_friendly"
                        ? "WDA_NONE + 离屏遮罩"
                        : "WDA_EXCLUDEFROMCAPTURE"}
                    </code>
                  </div>
                  <div className="diag-line">
                    <span>会话账本</span>
                    <code>
                      {snapshot.ledger_steps} 步 · 缓存 {tokenTotals.cached}/
                      {tokenTotals.input} tok
                    </code>
                  </div>
                  <div className="diag-line">
                    <span>话筒 / 语音 / 急停</span>
                    <code>
                      {bootstrap?.mic_hotkey ?? "Alt+M"} /{" "}
                      {bootstrap?.ptt_hotkey ?? "Alt+Space"} /{" "}
                      {bootstrap?.emergency_hotkey ?? "Ctrl+Shift+Space"}
                    </code>
                  </div>
                  <div className="diag-line">
                    <span>终端代理</span>
                    <code title={bootstrap?.credentials.proxy_url ?? "直连（未检测到终端代理环境变量）"}>
                      {bootstrap?.credentials.proxy_url ?? "直连（未设终端代理）"}
                    </code>
                  </div>
                  <div className="diag-line">
                    <span>本地 MCP / HTTP 桥</span>
                    <code>
                      {bootstrap?.credentials.bridge_bind_addr ??
                        "127.0.0.1:17635"}
                    </code>
                  </div>
                </div>

                <button
                  type="button"
                  className="pop-reset-btn"
                  disabled={isBusy}
                  onClick={handleResetSession}
                >
                  <IconRefresh size={12} />
                  <span>重置会话与上下文游标</span>
                </button>
              </div>
            )}
          </div>
        </header>

        <div
          className="stage-crest"
          data-active={isBusy || liveSnap.active ? "true" : "false"}
        />

        {/* Slim Full-Duplex Live Screen Co-Work Header Strip (`WP32`: zero manual clutter) */}
        {(livePanelOpen || isLiveSessionPresent) && (
          <div className="live-duplex-bar">
            <div className="live-duplex-top">
              <div className="live-duplex-left">
                <span
                  className={`live-wave-orb ${
                    liveSnap.sleeping_zero_cost
                      ? "is-sleeping"
                      : liveSnap.active
                        ? `is-${liveSnap.status}`
                        : ""
                  }`}
                  style={
                    liveSnap.active && !liveSnap.muted
                      ? {
                          transform: `scale(${1 + Math.min(0.28, liveLevel * 0.35)})`,
                        }
                      : undefined
                  }
                >
                  <IconWave size={12} />
                </span>
                <select
                  className="live-voice-select"
                  disabled={liveSnap.active || liveStarting}
                  value={livePreset}
                  onChange={(e) =>
                    setLivePreset(e.target.value as LiveVoicePreset)
                  }
                >
                  <option value="openai:tanyang">檀阳 · 普通话</option>
                  <option value="openai:bailin">柏林 · 普通话</option>
                  <option value="gemini-live-1:Aoede">Aoede · 中文多语</option>
                  <option value="gemini:Fola">Fola · English</option>
                </select>
                {(() => {
                  const curEag: SpeechEagerness =
                    liveSnap.speech_eagerness === "low" ||
                    liveSnap.speech_eagerness === "high"
                      ? liveSnap.speech_eagerness
                      : "medium";
                  const meta = EAGERNESS_META[curEag];
                  return (
                    <button
                      type="button"
                      className={`live-eagerness-pill is-${curEag}`}
                      disabled={liveStarting}
                      onClick={() => {
                        void invoke<LiveDuplexSnapshot>(
                          "live_set_speech_eagerness",
                          { eagerness: meta.next },
                        )
                          .then((s) => setLiveSnap(s))
                          .catch((err) => setUiNotice(String(err)));
                      }}
                      title={meta.hint}
                    >
                      {meta.label}
                    </button>
                  );
                })()}
              </div>

              <div className="live-duplex-right">
                {isLiveSessionPresent && (
                  <button
                    type="button"
                    className={`live-mute-pill ${
                      livePttHolding
                        ? "is-ptt-hold"
                        : liveSnap.muted || liveSnap.sleeping_zero_cost
                          ? "is-muted"
                          : ""
                    }`}
                    disabled={liveStarting}
                    onPointerDown={(e) => {
                      if (e.button !== 0 || liveStarting) return;
                      (e.currentTarget as HTMLElement).setPointerCapture?.(
                        e.pointerId,
                      );
                      handleLiveMicPressStart(false, true);
                    }}
                    onPointerUp={() => handleLiveMicPressEnd()}
                    onPointerCancel={() => handleLiveMicPressEnd()}
                    onKeyDown={(e) => {
                      if (e.key === "Enter" || e.key === " ") {
                        e.preventDefault();
                        void handleToggleLiveMute();
                      }
                    }}
                    title={
                      liveSnap.sleeping_zero_cost
                        ? `短按唤醒常开收音 / 按住对讲 (${bootstrap?.mic_hotkey ?? "Alt+M"})`
                        : liveSnap.muted
                          ? `短按开麦 / 按住对讲松开即闭麦 (${bootstrap?.mic_hotkey ?? "Alt+M"})`
                          : `短按闭麦静音 (${bootstrap?.mic_hotkey ?? "Alt+M"}；双关自动 $0 休眠)`
                    }
                  >
                    {liveSnap.muted || liveSnap.sleeping_zero_cost ? (
                      <IconMicOff size={11} />
                    ) : (
                      <IconMic size={11} />
                    )}
                  </button>
                )}

                {livePttHolding && (
                  <span
                    className="live-ptt-badge"
                    title="长按对讲收音中，松开按键/鼠标将自动保留尾音后恢复闭麦"
                  >
                    对讲中
                  </span>
                )}

                <button
                  type="button"
                  className={`live-screen-pill ${
                    liveSnap.active && liveSnap.auto_standby
                      ? "is-standby"
                      : (
                            isLiveSessionPresent
                              ? liveSnap.active && liveSnap.screen_sharing
                              : screenWatchPref
                          )
                        ? "is-watching"
                        : "is-voice-only"
                  }`}
                  disabled={liveStarting}
                  onClick={handleToggleScreenWatch}
                  title={
                    liveSnap.sleeping_zero_cost
                      ? "唤醒实时看屏"
                      : liveSnap.active && liveSnap.auto_standby
                        ? "静止满 180 秒省流待机（开口或点击即恢复）"
                        : (
                              liveSnap.active
                                ? liveSnap.screen_sharing
                                : screenWatchPref
                            )
                          ? "实时看屏开启中（点击暂停看屏）"
                          : "看屏已关闭（点击挂载实时画面）"
                  }
                >
                  {(
                    isLiveSessionPresent
                      ? liveSnap.active && liveSnap.screen_sharing
                      : screenWatchPref
                  ) ? (
                    <IconEye size={11} />
                  ) : (
                    <IconEyeOff size={11} />
                  )}
                  <span>
                    {liveSnap.active && liveSnap.auto_standby
                      ? "待机"
                      : (
                            isLiveSessionPresent
                              ? liveSnap.active && liveSnap.screen_sharing
                              : screenWatchPref
                          )
                        ? "看屏"
                        : "关屏"}
                  </span>
                </button>

                {isLiveCollaborating && (
                  <span
                    className="live-collab-badge"
                    title="正在协同执行屏幕工具、后台领航或 ACP 子智能体调研"
                  >
                    <span className="live-collab-dot" />
                    <span>协同</span>
                  </span>
                )}

                {isLiveSessionPresent && (
                  <span
                    className={`live-state-tag ${
                      liveSnap.sleeping_zero_cost ? "is-sleeping" : ""
                    }`}
                    title={
                      liveSnap.sleeping_zero_cost
                        ? (liveSnap.close_confirmed ? "连接已关闭，点麦或看屏续聊" : "本地已停，未收到远端关闭回执")
                        : "当前会话累计时长"
                    }
                  >
                    {liveSnap.sleeping_zero_cost
                      ? (liveSnap.close_confirmed ? "休眠" : "待确认")
                      : liveSnap.status === "connecting"
                        ? "连线"
                        : formatLiveDuration(displayLiveSeconds)}
                  </span>
                )}
                <button
                  type="button"
                  disabled={liveStarting}
                  className={`live-toggle-btn ${
                    isLiveSessionPresent ? "is-stop" : "aurora-sheath"
                  }`}
                  onClick={handleStartOrStopLiveDuplex}
                >
                  {liveStarting
                    ? "连线..."
                    : isLiveSessionPresent
                      ? "结束"
                      : "共创"}
                </button>
              </div>
            </div>

            {(liveSnap.captions.length > 0 ||
              liveSnap.active ||
              liveSnap.sleeping_zero_cost ||
              liveTextSending ||
              composerTarget === "live") && (
              <div
                ref={liveCaptionsBoxRef}
                className="live-rolling-captions"
              >
                {liveSnap.captions.length > 0 ? (
                  liveSnap.captions.map((line) => (
                    <div key={line.id} className="live-caption-line">
                      <span
                        className={`live-cap-spk ${
                          line.speaker === "user" ? "is-user" : "is-asst"
                        }`}
                      >
                        {line.speaker === "user" ? "你：" : "副驾："}
                      </span>
                      <span className="live-cap-txt">{line.text}</span>
                    </div>
                  ))
                ) : !liveTextSending ? (
                  <div className="live-caption-placeholder">
                    {liveSnap.sleeping_zero_cost
                      ? (liveSnap.close_confirmed
                          ? "已休眠（$0/min）：短按/按住麦唤醒语音，或切下方『副驾』静音打字聊屏幕"
                          : "本地已停，远端关闭尚未确认")
                      : liveSnap.active
                        ? liveSnap.muted
                          ? (liveSnap.screen_sharing
                              ? `麦克风已静音（短按/长按 ${bootstrap?.mic_hotkey ?? "Alt+M"} 开口，或下方『副驾』打字聊）`
                              : "看屏与麦克风已关闭，即将进入 $0 休眠")
                          : "正在倾听，随时开口讨论画面、指屏精读或语音委派操作..."
                        : "静音文字副驾就绪：免开麦直读当前画面、画下划线/方框指路或委派 ACP 查库（$0 语音费）"}
                  </div>
                ) : null}
                {liveTextSending && (
                  <div className="live-caption-line is-pending">
                    <span className="live-cap-spk is-asst">副驾：</span>
                    <span className="live-cap-txt shine-text">
                      正在审视当前画面与协同工具...
                    </span>
                  </div>
                )}
              </div>
            )}

            {liveSnap.last_error && (
              <div className="live-err-line">{liveSnap.last_error}</div>
            )}
          </div>
        )}

        {liveSnap.chalkboard?.visible && (
          <PodChalkboardCard
            board={liveSnap.chalkboard}
            onTogglePin={() => {
              void invoke<LiveDuplexSnapshot>("live_update_chalkboard", {
                action: "toggle_pin",
              })
                .then((s) => setLiveSnap(s))
                .catch((err) => setUiNotice(String(err)));
            }}
            onErase={() => {
              void invoke<LiveDuplexSnapshot>("live_update_chalkboard", {
                action: "erase",
              })
                .then((s) => setLiveSnap(s))
                .catch((err) => setUiNotice(String(err)));
            }}
          />
        )}

        {uiNotice && (
          <div className="notice-banner" role="alert">
            <span>{uiNotice}</span>
            <button type="button" onClick={() => setUiNotice(null)}>
              ×
            </button>
          </div>
        )}

        {bootstrap &&
          !bootstrap.credentials.openai_ready &&
          !bootstrap.credentials.gemini_ready &&
          openPopover !== "studio" && (
            <div className="cred-missing-strip">
              <span>请先配置 OpenAI 或 Google Gemini API Key</span>
              <button
                type="button"
                className="cred-mini-btn is-save"
                onClick={() => setOpenPopover("studio")}
              >
                前往设置
              </button>
            </div>
          )}

        {/* 2. Main Conversational Stage (100% Dedicated to Browser-Use / Computer-Use Turns & Steps + ACP Subagent Strip) */}
        <main className="chat-viewport">
          <AcpSubagentStrip
            sessions={acpSnap.sessions}
            onInspectSession={(sid) => {
              setFocusedAcpSessionId(sid);
              setOpenPopover("acp");
            }}
            onSendToCuaComposer={(draft) => {
              setGoalInput(prev => [prev, draft].filter(Boolean).join("\n"));
              window.setTimeout(() => textareaRef.current?.focus(), 30);
            }}
          />
          {snapshot.collab_stage_flow?.visible && (
            <CollabStageStrip
              flow={snapshot.collab_stage_flow}
              onTogglePause={(next) => {
                void invoke<RuntimeSnapshot>("collab_stage_set_pause", {
                  pauseAfter: next,
                })
                  .then(setSnapshot)
                  .catch((err) => setUiNotice(String(err)));
              }}
              onContinue={() => {
                void invoke<RuntimeSnapshot>("collab_stage_continue")
                  .then(setSnapshot)
                  .catch((err) => setUiNotice(String(err)));
              }}
              onClear={() => {
                void invoke<RuntimeSnapshot>("collab_stage_clear")
                  .then(setSnapshot)
                  .catch((err) => setUiNotice(String(err)));
              }}
            />
          )}
          {turns.length === 0 ? (
            <div className="empty-stage is-minimal">
              <div className="context-stage-pill">
                {mode === "browser" ? (
                  <>
                    <IconGlobe size={12} />
                    <span>
                      {activeBrowserHost} · {browserSnap?.tabs.length ?? 1} 页
                    </span>
                  </>
                ) : (
                  <>
                    <IconMonitor size={12} />
                    <span>
                      {snapshot.capture_visibility === "stream_friendly"
                        ? "全桌面 · 录屏可见"
                        : "全桌面 · 硬件隐身"}
                    </span>
                  </>
                )}
              </div>

              <div className="minimal-chip-row">
                {QUICK_SUGGESTIONS[mode].map((item) => (
                  <button
                    key={item.label}
                    type="button"
                    className={`minimal-action-pill aurora-sheath-hover ${
                      item.startLive ? "is-live-cta" : ""
                    }`}
                    onClick={() => {
                      if (item.startLive) {
                        setScreenWatchPref(true);
                        localStorage.setItem("cua.screenWatch", "1");
                        void startOrResumeLiveSession({
                          resumeContext: false,
                          initialScreen: true,
                          startMuted: false,
                        });
                      } else if (item.prompt) {
                        void handleSendGoal(item.prompt, item.url);
                      }
                    }}
                  >
                    {item.startLive ? (
                      <IconWave size={12} />
                    ) : (
                      <IconSparkles size={11} />
                    )}
                    <span>{item.label}</span>
                  </button>
                ))}
              </div>
            </div>
          ) : (
            <div className="turn-stream">
              {turns.map((turn, idx) => {
                const isLatestTurn = idx === turns.length - 1;
                const isTurnRunning = isLatestTurn && isBusy;
                const isExpanded = Boolean(expandedTurns[turn.id]);

                const totalMs = turn.steps.reduce(
                  (acc, s) => acc + s.elapsed_ms,
                  0,
                );
                const turnInputTok = turn.steps.reduce(
                  (acc, s) => acc + s.input_tokens,
                  0,
                );
                const turnCachedTok = turn.steps.reduce(
                  (acc, s) => acc + s.cached_tokens,
                  0,
                );
                const cachePct =
                  turnInputTok > 0
                    ? Math.round((turnCachedTok / turnInputTok) * 100)
                    : 0;

                return (
                  <section key={turn.id} className="turn-block">
                    {turn.goal && (
                      <div className="turn-user-row">
                        <div className="bubble-user turn-user-bubble">
                          {turn.goal.title}
                        </div>
                      </div>
                    )}

                    {turn.steerings.map((st) => (
                      <div key={st.id} className="turn-user-row">
                        <div className="bubble-user turn-user-bubble is-steering">
                          <span className="steering-kicker">
                            {st.badges[0] || "追加指令"}
                          </span>
                          <span>{st.title}</span>
                        </div>
                      </div>
                    ))}

                    {/* Live Running Stage Card */}
                    {isTurnRunning && (
                      <div className="live-stage-card luminous-float-box is-active">
                        <div className="live-stage-head">
                          <div className="live-intent-wrap">
                            <span className="live-pulse-dot" />
                            <span className="live-intent-text shine-text">
                              {snapshot.phase.state === "running"
                                ? snapshot.phase.active_intent
                                : snapshot.phase.state ===
                                    "awaiting_budget_extension"
                                  ? `已执行 ${snapshot.phase.step} 步，等待你选择补充步数继续...`
                                  : snapshot.phase.state ===
                                        "awaiting_confirmation" ||
                                      snapshot.phase.state ===
                                        "awaiting_user_takeover"
                                    ? snapshot.phase.reason
                                    : "正在连贯领航..."}
                            </span>
                          </div>

                          {snapshot.phase.state === "running" && (
                            <div className="live-controls">
                              {(snapshot.queued_steerings ?? 0) > 0 && (
                                <span
                                  className="live-queued-tag"
                                  title="已收到追加指令，即刻中断旧推理重规划"
                                >
                                  追加 ×{snapshot.queued_steerings}
                                </span>
                              )}
                              <span className="live-step-tag">
                                {snapshot.phase.step}/{snapshot.phase.max_steps}
                              </span>
                            </div>
                          )}
                        </div>

                        {snapshot.auto_mode_enabled &&
                          snapshot.auto_gear_reason &&
                          /(升档|切换|救援|受阻)/.test(
                            snapshot.auto_gear_reason,
                          ) && (
                            <div className="auto-gear-note">
                              ⚡ {snapshot.auto_gear_reason}
                            </div>
                          )}

                        {snapshot.phase.state === "running" && (
                          <div className="live-progress-track">
                            <div
                              className="live-progress-fill"
                              style={{
                                width: `${Math.min(
                                  100,
                                  Math.round(
                                    (snapshot.phase.step /
                                      Math.max(1, snapshot.phase.max_steps)) *
                                      100,
                                  ),
                                )}%`,
                              }}
                            />
                          </div>
                        )}

                        {isLatestTurn &&
                          snapshot.background_tasks.length > 0 && (
                            <BackgroundSidecarStrip
                              tasks={snapshot.background_tasks}
                            />
                          )}

                        {turn.steps.length > 0 && (
                          <div className="live-step-list">
                            {turn.steps.slice(-3).map((step) => (
                              <div key={step.id} className="live-step-item">
                                {step.reasoning && (
                                  <div className="live-step-thought">
                                    ✦ {step.reasoning}
                                  </div>
                                )}
                                <div className="live-step-row">
                                  <span className="step-bullet" />
                                  <span className="step-row-title">
                                    {step.title}
                                  </span>
                                  {step.elapsed_ms > 0 && (
                                    <span className="step-row-time">
                                      {(step.elapsed_ms / 1000).toFixed(1)}s
                                    </span>
                                  )}
                                </div>
                              </div>
                            ))}
                          </div>
                        )}
                      </div>
                    )}

                    {/* Show Background Research Sidecar on Settled Latest Turn too if used */}
                    {!isTurnRunning &&
                      isLatestTurn &&
                      snapshot.background_tasks.length > 0 && (
                        <BackgroundSidecarStrip
                          tasks={snapshot.background_tasks}
                        />
                      )}

                    {/* Settled Auto-Folded Execution Trail + Astra Flight Replay Button */}
                    {!isTurnRunning && turn.steps.length > 0 && (
                      <div className="trail-container">
                        <div className="trail-bar-row">
                          <button
                            type="button"
                            className={`trail-fold-bar aurora-sheath-hover ${
                              isExpanded ? "is-open" : ""
                            }`}
                            onClick={() =>
                              setExpandedTurns((prev) => ({
                                ...prev,
                                [turn.id]: !prev[turn.id],
                              }))
                            }
                          >
                            <span
                              className={`trail-check ${
                                turn.error ? "is-warn" : ""
                              }`}
                            >
                              <IconCheck size={11} />
                            </span>
                            <span className="trail-summary">
                              连贯执行 {turn.steps.length} 步
                              {totalMs > 0 && (
                                <span className="trail-meta">
                                  {" "}
                                  · {(totalMs / 1000).toFixed(1)}s
                                </span>
                              )}
                              {cachePct > 0 && (
                                <span className="trail-meta">
                                  {" "}
                                  · 缓存 {cachePct}%
                                </span>
                              )}
                            </span>
                            <span className="trail-toggle-hint">
                              <span>{isExpanded ? "收起" : "推理与轨迹"}</span>
                              <IconChevronRight
                                size={12}
                                className={`trail-chevron ${
                                  isExpanded ? "is-open" : ""
                                }`}
                              />
                            </span>
                          </button>

                          {isLatestTurn && snapshot.flight_frames_count > 0 && (
                            <button
                              type="button"
                              className="replay-diag-btn aurora-sheath-hover"
                              disabled={replayLoading}
                              onClick={handleDiagnoseReplay}
                              title={`使用 GPT-6.3 Astra video_read 逐帧裁剪复盘最近 ${snapshot.flight_frames_count} 步操作轨迹`}
                            >
                              <IconFilm size={12} />
                              <span>
                                {replayLoading ? "复盘中..." : "轨迹复盘"}
                              </span>
                            </button>
                          )}
                        </div>

                        {isExpanded && (
                          <div className="trail-steps-drawer">
                            {turn.steps.map((step, sIdx) => {
                              const telemOpen = Boolean(
                                expandedTelemetry[step.id],
                              );
                              const hasTelem =
                                Boolean(step.detail) &&
                                step.detail !== step.title;
                              return (
                                <div key={step.id} className="step-rich-card">
                                  <div className="step-rich-head">
                                    <span className="step-index-pill">
                                      {String(sIdx + 1).padStart(2, "0")}
                                    </span>
                                    {step.engine && (
                                      <span
                                        className="engine-dot"
                                        data-engine={step.engine}
                                      />
                                    )}
                                    <span className="step-model-label">
                                      {step.model || step.engine}
                                    </span>
                                    <span className="step-head-spacer" />
                                    {step.elapsed_ms > 0 && (
                                      <span className="step-time-tag">
                                        {(step.elapsed_ms / 1000).toFixed(1)}s
                                      </span>
                                    )}
                                    {hasTelem && (
                                      <button
                                        type="button"
                                        className={`step-telem-btn ${
                                          telemOpen ? "is-open" : ""
                                        }`}
                                        onClick={() =>
                                          setExpandedTelemetry((p) => ({
                                            ...p,
                                            [step.id]: !p[step.id],
                                          }))
                                        }
                                      >
                                        标尺
                                      </button>
                                    )}
                                  </div>

                                  {step.reasoning && (
                                    <div className="step-reasoning-box">
                                      <span className="reasoning-spark">✦</span>
                                      <div className="reasoning-text">
                                        <MarkdownView
                                          content={step.reasoning}
                                        />
                                      </div>
                                    </div>
                                  )}

                                  <div className="step-intent-line">
                                    {step.title}
                                  </div>

                                  {step.badges.length > 0 && (
                                    <div className="step-badges">
                                      {step.badges.map((b, bIdx) => (
                                        <span
                                          key={`${step.id}-${bIdx}`}
                                          className="step-badge"
                                        >
                                          {b}
                                        </span>
                                      ))}
                                    </div>
                                  )}

                                  {telemOpen && hasTelem && (
                                    <pre className="step-detail-pre">
                                      {step.detail}
                                    </pre>
                                  )}
                                </div>
                              );
                            })}
                          </div>
                        )}

                        {/* Astra Flight Replay Diagnosis Card */}
                        {isLatestTurn && replayReport && (
                          <article className="replay-report-card">
                            <div className="replay-report-head">
                              <span className="replay-kicker">
                                <IconFilm size={12} />
                                <span>
                                  Astra 逐帧操作复盘（共检视{" "}
                                  {replayReport.frames_inspected} 帧）
                                </span>
                              </span>
                              <button
                                type="button"
                                className="replay-close-btn"
                                onClick={() => setReplayReport(null)}
                              >
                                ×
                              </button>
                            </div>
                            <MarkdownView
                              content={replayReport.diagnosis_markdown}
                            />
                            {replayReport.suggested_followup && (
                              <div className="replay-followup-bar">
                                <button
                                  type="button"
                                  className="btn-aurora-action aurora-sheath replay-apply-btn"
                                  onClick={() =>
                                    handleSendGoal(
                                      replayReport.suggested_followup,
                                    )
                                  }
                                >
                                  <IconSparkles size={11} />
                                  <span>采纳复盘建议继续执行</span>
                                </button>
                              </div>
                            )}
                          </article>
                        )}
                      </div>
                    )}

                    {/* Recessed Corner-Etched Markdown Final Answer Card */}
                    {turn.result && (
                      <article className="answer-card turn-answer">
                        <div className="answer-card-bar">
                          <span className="answer-kicker">
                            <IconSparkles size={11} />
                            <span>领航结论</span>
                          </span>
                          <CopyAnswerButton
                            text={turn.result.detail || turn.result.title}
                          />
                        </div>
                        <MarkdownView
                          content={turn.result.detail || turn.result.title}
                        />
                      </article>
                    )}

                    {/* Auto-Distilled Playbook Toast Pill */}
                    {isLatestTurn &&
                      !isTurnRunning &&
                      snapshot.last_playbook_notice && (
                        <button
                          type="button"
                          className="playbook-toast-pill"
                          onClick={() => {
                            const pb = snapshot.last_playbook_notice!;
                            setEditingPlaybook(pb);
                            setOpenPopover("playbooks");
                          }}
                        >
                          <IconBook size={12} />
                          <span>
                            已自动沉淀《{snapshot.last_playbook_notice.title}》操作手册
                            (v{snapshot.last_playbook_notice.revision}) · 点击查看或锁定
                          </span>
                        </button>
                      )}

                    {turn.error && (
                      <div className="turn-error-card">
                        <strong>{turn.error.title}</strong>
                        {turn.error.detail &&
                          turn.error.detail !== turn.error.title && (
                            <p>{turn.error.detail}</p>
                          )}
                      </div>
                    )}
                  </section>
                );
              })}

              <div ref={timelineEndRef} className="scroll-anchor" />
            </div>
          )}
        </main>

        {/* 3. Bottom Floating Dock: Takeover / Budget Top-Up + ACP Approval + Luminous Composer */}
        <footer className="composer-dock">
          <div className="chat-scroll-fade" aria-hidden="true" />

          <AcpApprovalDock
            approvals={acpSnap.pending_approvals}
            onResolved={setAcpSnap}
          />

          {/* Unified Gate Dock: Human Takeover / Confirmation / Budget Extension */}
          {(snapshot.phase.state === "awaiting_user_takeover" ||
            snapshot.phase.state === "awaiting_confirmation" ||
            snapshot.phase.state === "awaiting_budget_extension") && (
            <div className="gate-dock luminous-float-box is-active">
              <div className="gate-dock-text">
                <span className="gate-kicker">
                  {snapshot.phase.state === "awaiting_confirmation"
                    ? "独立安全护栏 · 待批准执行"
                    : snapshot.phase.state === "awaiting_budget_extension"
                      ? `已执行 ${snapshot.phase.step}/${snapshot.phase.max_steps} 步 · 是否补充步数继续？`
                      : "人工协同 · 已安全冻结后续动作"}
                </span>
                <p>
                  {snapshot.phase.state === "awaiting_budget_extension"
                    ? `下一步拟执行：${snapshot.phase.last_intent}`
                    : snapshot.phase.state === "awaiting_confirmation"
                      ? `${snapshot.phase.reason} · ${snapshot.phase.proposed_intent}`
                      : snapshot.phase.reason}
                </p>
              </div>

              {snapshot.phase.state !== "awaiting_confirmation" && (
                <input
                  type="text"
                  className="gate-steering-input"
                  value={steeringInput}
                  disabled={gateSubmitting}
                  onChange={(e) => setSteeringInput(e.target.value)}
                  placeholder="顺手补一句引导（可选，如：我已登录好，直接看第二项）..."
                  onKeyDown={(e) => {
                    if (e.key === "Enter" && !e.nativeEvent.isComposing) {
                      e.preventDefault();
                      if (
                        snapshot.phase.state === "awaiting_budget_extension"
                      ) {
                        handleGateDecision("extend_steps", 10);
                      } else {
                        handleGateDecision("resume");
                      }
                    }
                  }}
                />
              )}

              <div className="gate-dock-actions">
                {snapshot.phase.state === "awaiting_budget_extension" ? (
                  <>
                    <button
                      type="button"
                      className="btn-aurora-action aurora-sheath gate-approve-btn"
                      disabled={gateSubmitting}
                      onClick={() => handleGateDecision("extend_steps", 10)}
                    >
                      <IconPlus size={12} />
                      <span>+10 步继续</span>
                    </button>
                    <button
                      type="button"
                      className="gate-secondary-btn"
                      disabled={gateSubmitting}
                      onClick={() => handleGateDecision("extend_steps", 5)}
                    >
                      +5 步
                    </button>
                    <button
                      type="button"
                      className="gate-secondary-btn"
                      disabled={gateSubmitting}
                      onClick={() => handleGateDecision("extend_steps", 20)}
                    >
                      +20 步
                    </button>
                    <button
                      type="button"
                      className="gate-cancel-btn"
                      disabled={gateSubmitting}
                      onClick={() => handleGateDecision("cancel_task")}
                    >
                      就此结束
                    </button>
                  </>
                ) : (
                  <>
                    <button
                      type="button"
                      className="btn-aurora-action aurora-sheath gate-approve-btn"
                      disabled={gateSubmitting}
                      onClick={() => handleGateDecision(snapshot.phase.state === "awaiting_confirmation" ? "approve" : "resume")}
                    >
                      {snapshot.phase.state === "awaiting_confirmation"
                        ? "批准继续"
                        : "已完成接管，继续"}
                    </button>
                    <button
                      type="button"
                      className="gate-cancel-btn"
                      disabled={gateSubmitting}
                      onClick={() => handleGateDecision("cancel_task")}
                    >
                      取消任务
                    </button>
                  </>
                )}
              </div>
            </div>
          )}

          {/* Non-Blocking Live Proposal Pill (`WP67` / `WP69`): prevents lagging Live video from fighting running CUA */}
          {snapshot.pending_live_proposal &&
            snapshot.phase.state === "running" && (
              <div className="live-proposal-dock luminous-float-box">
                <div className="live-prop-head">
                  <span className="live-prop-kicker">
                    {snapshot.pending_live_proposal.kind === "steer"
                      ? "副驾建议调整路线 · 未打断当前步骤"
                      : snapshot.pending_live_proposal.kind === "stop"
                        ? "副驾建议结束任务 · 未打断当前步骤"
                        : "副驾建议暂停检查 · 未打断当前步骤"}
                  </span>
                </div>
                {snapshot.pending_live_proposal.instruction && (
                  <p className="live-prop-body">
                    {snapshot.pending_live_proposal.instruction}
                  </p>
                )}
                <div className="live-prop-actions">
                  {snapshot.pending_live_proposal.kind === "steer" ? (
                    <>
                      <button
                        type="button"
                        className="btn-aurora-action aurora-sheath live-prop-apply-btn"
                        onClick={() =>
                          void handleResolveLiveProposal(
                            snapshot.pending_live_proposal!.proposal_id,
                            "queue_after_step",
                          )
                        }
                        title="让当前正在执行的这一小步自然跑完后无缝衔接该调整"
                      >
                        步后追加
                      </button>
                      <button
                        type="button"
                        className="live-prop-soft-btn"
                        onClick={() =>
                          void handleResolveLiveProposal(
                            snapshot.pending_live_proposal!.proposal_id,
                            "apply_now",
                          )
                        }
                        title="即刻中断当前动作并按此建议重新规划"
                      >
                        立即改口
                      </button>
                      <button
                        type="button"
                        className="live-prop-dismiss-btn"
                        onClick={() =>
                          void handleResolveLiveProposal(
                            snapshot.pending_live_proposal!.proposal_id,
                            "dismiss",
                          )
                        }
                      >
                        忽略
                      </button>
                    </>
                  ) : (
                    <>
                      <button
                        type="button"
                        className="live-prop-soft-btn"
                        onClick={() =>
                          void handleResolveLiveProposal(
                            snapshot.pending_live_proposal!.proposal_id,
                            "apply_now",
                          )
                        }
                      >
                        {snapshot.pending_live_proposal.kind === "stop"
                          ? "同意停止"
                          : "同意暂停"}
                      </button>
                      <button
                        type="button"
                        className="btn-aurora-action aurora-sheath live-prop-apply-btn"
                        onClick={() =>
                          void handleResolveLiveProposal(
                            snapshot.pending_live_proposal!.proposal_id,
                            "dismiss",
                          )
                        }
                      >
                        继续运行
                      </button>
                    </>
                  )}
                </div>
              </div>
            )}

          {/* Push-to-Talk Live Recording Banner */}
          {pttState !== "idle" && (
            <div className="ptt-live-pill">
              <span className="ptt-rec-dot" />
              <span className="ptt-rec-text">
                {pttState === "recording"
                  ? "正在聆听语音指令（再按一次或按 Alt+Space 即刻执行）..."
                  : "正在用热词增强转写语音指令..."}
              </span>
              {pttState === "recording" && (
                <div className="ptt-meter">
                  <div
                    className="ptt-meter-fill"
                    style={{ width: `${Math.round(Math.min(100, pttLevel * 100))}%` }}
                  />
                </div>
              )}
            </div>
          )}

          {/* Floating Luminous Composer Pod */}
          <div
            className="composer-pod luminous-float-box"
            data-popover-root
            onDragOver={(e) => {
              if (e.dataTransfer?.types?.includes("Files")) {
                e.preventDefault();
              }
            }}
            onDrop={(e) => {
              if (e.dataTransfer?.files && e.dataTransfer.files.length > 0) {
                e.preventDefault();
                ingestComposerFiles(e.dataTransfer.files);
              }
            }}
          >
            <input
              ref={fileInputRef}
              type="file"
              accept="image/*,audio/*,video/*"
              multiple
              style={{ display: "none" }}
              onChange={(e) => {
                if (e.target.files) {
                  ingestComposerFiles(e.target.files);
                }
                e.target.value = "";
              }}
            />
            {composerAttachments.length > 0 && (
              <div className="composer-attach-row">
                {composerAttachments.map((att, idx) => (
                  <span
                    key={`${att.name}-${idx}`}
                    className="composer-attach-chip"
                    title={`${att.name} (${Math.max(1, Math.round(att.size_bytes / 1024))} KB)`}
                  >
                    {att.kind === "image" ? (
                      <img
                        className="composer-attach-thumb"
                        src={`data:${att.mime_type};base64,${att.data_b64}`}
                        alt=""
                      />
                    ) : (
                      <span>{att.kind === "audio" ? "🎵" : "🎬"}</span>
                    )}
                    <span className="composer-attach-name">{att.name}</span>
                    <button
                      type="button"
                      className="composer-attach-rm"
                      onClick={() =>
                        setComposerAttachments((prev) =>
                          prev.filter((_, i) => i !== idx),
                        )
                      }
                      title="移除此附件"
                    >
                      ×
                    </button>
                  </span>
                ))}
              </div>
            )}
            <div className="composer-input-row">
              <span
                className={`composer-glyph ${
                  !isBusy &&
                  (livePanelOpen || isLiveSessionPresent) &&
                  composerTarget === "live"
                    ? "is-live-target"
                    : ""
                }`}
                aria-hidden="true"
              >
                {!isBusy &&
                (livePanelOpen || isLiveSessionPresent) &&
                composerTarget === "live"
                  ? "〰"
                  : "›"}
              </span>
              <textarea
                ref={textareaRef}
                rows={1}
                value={goalInput}
                placeholder={
                  snapshot.phase.state === "running"
                    ? "追加指令或插话引导（回车即刻中断旧推理重规划）..."
                    : snapshot.phase.state === "awaiting_budget_extension"
                      ? "追加要求，不增加步数..."
                      : snapshot.phase.state === "awaiting_user_takeover"
                        ? "追加要求，不交还控制权..."
                        : snapshot.phase.state === "awaiting_confirmation"
                          ? "修改要求并撤回当前操作，不会批准..."
                          : (livePanelOpen || isLiveSessionPresent) &&
                              composerTarget === "live"
                            ? (
                                liveSnap.active
                                  ? liveSnap.screen_sharing
                                  : screenWatchPref
                              )
                              ? "静音打字问看屏副驾：指读画面/画线指路/派 ACP 查库（Alt+Enter 直跑操控）..."
                              : "静音打字与副驾讨论或委派 ACP 查库（Alt+Enter 直跑操控）..."
                            : mode === "browser"
                              ? livePanelOpen || isLiveSessionPresent
                                ? "输入网页操控指令（回车直跑 · Alt+Enter 静音问副驾）..."
                                : "输入网页指令，或按 Alt+Space 语音..."
                              : livePanelOpen || isLiveSessionPresent
                                ? "输入桌面操控指令（回车直跑 · Alt+Enter 静音问副驾）..."
                                : "输入桌面指令，或按 Alt+Space 语音..."
                }
                onChange={(e) => setGoalInput(e.target.value)}
                onPaste={(e) => {
                  const items = e.clipboardData?.items;
                  if (!items) return;
                  const mediaFiles: File[] = [];
                  for (let i = 0; i < items.length; i += 1) {
                    const it = items[i];
                    if (
                      it.kind === "file" &&
                      /^(image|audio|video)\//i.test(it.type)
                    ) {
                      const f = it.getAsFile();
                      if (f) mediaFiles.push(f);
                    }
                  }
                  if (mediaFiles.length > 0) {
                    e.preventDefault();
                    ingestComposerFiles(mediaFiles);
                  }
                }}
                onKeyDown={(e) => {
                  if (
                    e.key === "Enter" &&
                    !e.shiftKey &&
                    !e.nativeEvent.isComposing
                  ) {
                    e.preventDefault();
                    if (isBusy) {
                      void handleSendGoal();
                      return;
                    }
                    const showSwitch = livePanelOpen || isLiveSessionPresent;
                    const targetNow = e.altKey
                      ? showSwitch && composerTarget === "live"
                        ? "cua"
                        : "live"
                      : showSwitch
                        ? composerTarget
                        : "cua";
                    if (targetNow === "live") {
                      void handleSendLiveText();
                    } else {
                      void handleSendGoal();
                    }
                  }
                }}
              />
            </div>

            <div className="composer-toolbar">
              <div className={`composer-chips ${isBusy ? "is-busy" : ""}`}>
                {!isBusy && (livePanelOpen || isLiveSessionPresent) && (
                  <div
                    className="composer-target-seg"
                    role="tablist"
                    aria-label="发送通道切换"
                  >
                    <button
                      type="button"
                      className={composerTarget === "cua" ? "is-active" : ""}
                      onClick={() => setComposerTarget("cua")}
                      title="发送给后台 GUI 操控引擎直接执行点击与输入（Alt+Enter 临时发给另一通道）"
                    >
                      操控
                    </button>
                    <button
                      type="button"
                      className={`is-live-tab ${
                        composerTarget === "live" ? "is-active" : ""
                      }`}
                      onClick={() => setComposerTarget("live")}
                      title="静音打字发给看屏共创副驾：支持无损读屏、画下划线/方框指路、委派 ACP 热会话与语音历史互通（免语音分钟费）"
                    >
                      副驾
                    </button>
                  </div>
                )}
                {!isBusy &&
                (livePanelOpen || isLiveSessionPresent) &&
                composerTarget === "live" ? (
                  <button
                    type="button"
                    className={`composer-chip is-live-screen-chip ${
                      (
                        liveSnap.active
                          ? liveSnap.screen_sharing
                          : screenWatchPref
                      )
                        ? "is-watching"
                        : ""
                    }`}
                    onClick={() => void handleToggleScreenWatch()}
                    title="切换静音文字副驾是否附带当前无损屏幕画面与光标位置"
                  >
                    {(
                      liveSnap.active
                        ? liveSnap.screen_sharing
                        : screenWatchPref
                    ) ? (
                      <IconEye size={11} />
                    ) : (
                      <IconEyeOff size={11} />
                    )}
                    <span className="chip-text">
                      {(
                        liveSnap.active
                          ? liveSnap.screen_sharing
                          : screenWatchPref
                      )
                        ? "附带当前画面 · 免语音费"
                        : "纯文字对话 · 免语音费"}
                    </span>
                  </button>
                ) : (
                  <>
                {/* Chip 1: Model Selector (Default `auto`) */}
                <div className="chip-anchor">
                  <button
                    type="button"
                    className={`composer-chip ${
                      openPopover === "model" ? "is-open" : ""
                    }`}
                    disabled={isBusy}
                    title={
                      selectedModel === "auto" && snapshot.auto_gear_reason
                        ? `Auto 当前选档：${snapshot.auto_gear_reason}`
                        : "选择模型底座（推荐 Auto 四阶段缓存保持自适应）"
                    }
                    onClick={() =>
                      setOpenPopover((p) => (p === "model" ? null : "model"))
                    }
                  >
                    <span
                      className="engine-dot"
                      data-engine={
                        selectedModel === "auto"
                          ? "auto"
                          : (activeModelMeta?.engine ?? "openai")
                      }
                    />
                    <span className="chip-text">{modelChipDisplay}</span>
                    <IconChevronDown size={11} />
                  </button>

                  {openPopover === "model" && (
                    <div className="up-popover model-popover lm-popover luminous-float-box">
                      <div className="up-pop-header">模型底座</div>
                      {(bootstrap?.models ?? []).map((m) => {
                        const ready =
                          m.id === "auto"
                            ? Boolean(
                                bootstrap?.credentials.openai_ready ||
                                  bootstrap?.credentials.gemini_ready,
                              )
                            : m.engine === "gemini"
                              ? bootstrap?.credentials.gemini_ready
                              : bootstrap?.credentials.openai_ready;
                        const active = m.id === selectedModel;
                        return (
                          <button
                            key={m.id}
                            type="button"
                            className={`menu-option ${
                              active ? "is-selected" : ""
                            }`}
                            onClick={() => {
                              setSelectedModel(m.id);
                              setOpenPopover(null);
                            }}
                          >
                            <div className="menu-opt-top">
                              <span className="menu-opt-title">
                                <span
                                  className="engine-dot"
                                  data-engine={
                                    m.id === "auto" ? "auto" : m.engine
                                  }
                                />
                                {m.label}
                              </span>
                              <span
                                className={`menu-opt-tag ${
                                  ready ? "" : "is-warn"
                                }`}
                              >
                                {ready ? m.price_hint : "未配 Key"}
                              </span>
                            </div>
                            <div className="menu-opt-desc">
                              {m.recommended_role}
                            </div>
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>

                {/* Chip 2: Action Tempo */}
                <div className="chip-anchor">
                  <button
                    type="button"
                    className={`composer-chip ${
                      openPopover === "tempo" ? "is-open" : ""
                    }`}
                    disabled={isBusy}
                    onClick={() =>
                      setOpenPopover((p) => (p === "tempo" ? null : "tempo"))
                    }
                  >
                    <IconTempo size={12} />
                    <span className="chip-text">{TEMPO_META[tempo].short}</span>
                    <IconChevronDown size={11} />
                  </button>

                  {openPopover === "tempo" && (
                    <div className="up-popover tempo-popover lm-popover luminous-float-box">
                      <div className="up-pop-header">动作节奏</div>
                      {(["showcase", "brisk", "turbo"] as ActionTempo[]).map(
                        (t) => (
                          <button
                            key={t}
                            type="button"
                            className={`menu-option ${
                              tempo === t ? "is-selected" : ""
                            }`}
                            onClick={() => {
                              setTempo(t);
                              setOpenPopover(null);
                            }}
                          >
                            <div className="menu-opt-top">
                              <span className="menu-opt-title">
                                {TEMPO_META[t].short}
                              </span>
                              <span className="menu-opt-tag">
                                {TEMPO_META[t].badge}
                              </span>
                            </div>
                            <div className="menu-opt-desc">
                              {TEMPO_META[t].desc}
                            </div>
                          </button>
                        ),
                      )}
                    </div>
                  )}
                </div>

                {/* Chip 3: Track & Thinking Depth */}
                <div className="chip-anchor">
                  {mode === "browser" ? (
                    <>
                      <button
                        type="button"
                        className={`composer-chip ${
                          openPopover === "perception" ? "is-open" : ""
                        }`}
                        disabled={isBusy}
                        onClick={() =>
                          setOpenPopover((p) =>
                            p === "perception" ? null : "perception",
                          )
                        }
                      >
                        <IconLayers size={12} />
                        <span className="chip-text">
                          {TRACK_META[track].short}·
                          {speed === "fast" ? "敏捷" : "深度"}
                        </span>
                        <IconChevronDown size={11} />
                      </button>

                      {openPopover === "perception" && (
                        <div className="up-popover perception-popover lm-popover luminous-float-box">
                          <div className="up-pop-header">网页感知轨道</div>
                          {(
                            [
                              "hybrid_som",
                              "vision_pixel",
                              "a11y_ref",
                            ] as BrowserTrack[]
                          ).map((tr) => (
                            <button
                              key={tr}
                              type="button"
                              className={`menu-option ${
                                track === tr ? "is-selected" : ""
                              }`}
                              onClick={() => setTrack(tr)}
                            >
                              <div className="menu-opt-top">
                                <span className="menu-opt-title">
                                  {TRACK_META[tr].short}
                                </span>
                                <span className="menu-opt-tag">
                                  {TRACK_META[tr].tag}
                                </span>
                              </div>
                              <div className="menu-opt-desc">
                                {TRACK_META[tr].desc}
                              </div>
                            </button>
                          ))}

                          <div className="pop-divider" />
                          <div className="up-pop-header">推理思考深度</div>
                          <div className="lm-seg">
                            <button
                              type="button"
                              className={speed === "fast" ? "is-active" : ""}
                              onClick={() => {
                                setSpeed("fast");
                                setOpenPopover(null);
                              }}
                            >
                              ⚡ 敏捷反射
                            </button>
                            <button
                              type="button"
                              className={
                                speed === "balanced" ? "is-active" : ""
                              }
                              onClick={() => {
                                setSpeed("balanced");
                                setOpenPopover(null);
                              }}
                            >
                              🔍 深度推理
                            </button>
                          </div>
                        </div>
                      )}
                    </>
                  ) : (
                    <button
                      type="button"
                      className="composer-chip"
                      disabled={isBusy}
                      onClick={() =>
                        setSpeed((s) => (s === "fast" ? "balanced" : "fast"))
                      }
                      title="切换桌面推理思考深度"
                    >
                      <span className="chip-text">
                        {speed === "fast" ? "⚡ 敏捷" : "🔍 深度"}
                      </span>
                    </button>
                  )}
                </div>
                  </>
                )}
              </div>

              <div className="composer-actions">
                {!isBusy && (
                  <button
                    type="button"
                    className="composer-attach-btn"
                    onClick={() => fileInputRef.current?.click()}
                    title="附加参考截图、音频或视频片段（也可直接在输入框 Ctrl+V 粘贴截图或拖拽文件）"
                  >
                    <IconPlus size={13} />
                  </button>
                )}
                {snapshot.timeline.length > 0 && !isBusy && (
                  <button
                    type="button"
                    className="lm-icon-btn reset-inline-btn"
                    onClick={handleResetSession}
                    title="清空当前对话与上下文"
                  >
                    <IconRefresh size={13} />
                  </button>
                )}

                {/* Push-to-Talk Voice Button (`Alt+Space` global hotkey; Shift+Click fills input) */}
                <button
                  type="button"
                  className={`composer-mic-btn ${
                    pttState === "recording"
                      ? "is-recording"
                      : pttState === "transcribing"
                        ? "is-busy"
                        : ""
                  }`}
                  disabled={pttState === "transcribing"}
                  onPointerDown={(e) => {
                    if (
                      e.button === 0 &&
                      pttStateRef.current === "idle" &&
                      snapshotRef.current.phase.state === "running" &&
                      !snapshotRef.current.phase.pause_requested
                    ) {
                      void invoke("pause_cua_for_voice_hold").catch(() => {});
                    }
                  }}
                  onClick={(e) => handleTogglePtt(e.shiftKey, false)}
                  title={`按键语音操控指令（全局热键 ${
                    bootstrap?.ptt_hotkey ?? "Alt+Space"
                  }；共创话筒开关热键 ${
                    bootstrap?.mic_hotkey ?? "Alt+M"
                  }；按住 Shift 点击填入输入框）`}
                >
                  <IconMic size={14} />
                </button>

                {isBusy ? (
                  <>
                    {goalInput.trim().length > 0 && (
                      <button
                        type="button"
                        className="btn-aurora-action aurora-sheath composer-append-btn"
                        onClick={() => void handleSendGoal()}
                        title="即刻中断旧推理并追加插入新指令 (Enter)"
                      >
                        <IconArrowUp size={13} />
                        <span>追加</span>
                      </button>
                    )}
                    {snapshot.phase.state === "running" && (
                      <button
                        type="button"
                        className="composer-takeover-btn"
                        disabled={Boolean(snapshot.phase.pause_requested)}
                        onClick={() => void handleManualPause()}
                        title="即时暂停接管：毫秒级中断推理/滑行并冻结后续键鼠，人工调整后可点继续无缝衔接"
                      >
                        <IconPause size={10} />
                        <span>
                          {snapshot.phase.pause_requested ? "挂起中" : "接管"}
                        </span>
                      </button>
                    )}
                    <button
                      type="button"
                      className="composer-stop-btn"
                      onClick={() => void handleEmergencyStop()}
                      title={`立即终止当前操控任务 (${
                        bootstrap?.emergency_hotkey ?? "Ctrl+Shift+Space"
                      })`}
                    >
                      <IconSquare size={10} />
                    </button>
                  </>
                ) : (
                  <button
                    type="button"
                    className={`btn-aurora-action aurora-sheath composer-send-btn ${
                      (livePanelOpen || isLiveSessionPresent) &&
                      composerTarget === "live"
                        ? "is-live-send"
                        : ""
                    }`}
                    disabled={
                      (!goalInput.trim() && composerAttachments.length === 0) ||
                      ((livePanelOpen || isLiveSessionPresent) &&
                        composerTarget === "live" &&
                        liveTextSending)
                    }
                    onClick={() => {
                      if (
                        (livePanelOpen || isLiveSessionPresent) &&
                        composerTarget === "live"
                      ) {
                        void handleSendLiveText();
                      } else {
                        void handleSendGoal();
                      }
                    }}
                    title={
                      (livePanelOpen || isLiveSessionPresent) &&
                      composerTarget === "live"
                        ? "静音发送给看屏副驾 (Enter；Alt+Enter 切发操控)"
                        : "发送执行操控 (Enter；Alt+Enter 静音发给副驾)"
                    }
                  >
                    <IconArrowUp size={15} />
                  </button>
                )}
              </div>
            </div>
          </div>
        </footer>
      </div>
    </div>
  );
}
