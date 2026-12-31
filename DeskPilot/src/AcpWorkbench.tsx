import React, { useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  IconArrowUp,
  IconCheck,
  IconChevronDown,
  IconChevronRight,
  IconClose,
  IconCopy,
  IconFolder,
  IconPlus,
  IconRefresh,
  IconSliders,
  IconSquare,
  IconSubagent,
  IconTrash,
} from "./Icons";
import MarkdownView from "./MarkdownView";
import type {
  AcpAgentConfig,
  AcpApprovalRequest,
  AcpNativeSessionEntry,
  AcpOptionCatalog,
  AcpProbeResult,
  AcpProjectConfig,
  AcpProjectPolicy,
  AcpSessionOptions,
  AcpSessionRecord,
  AcpStateSnapshot,
  AcpTurnRecord,
} from "./types";

type AcpPresetKey = "default" | "fast" | "deep";
type ConfigDrawerTab = "project" | "agents" | null;

const COMMON_DOMAIN_HINTS: Array<{ id: string; label: string }> = [
  { id: "wind", label: "wind 万得" },
  { id: "gildata", label: "gildata 聚源" },
  { id: "finance_research", label: "研报库" },
  { id: "china_nbs", label: "china_nbs 统计局" },
  { id: "imf", label: "imf 国际宏观" },
  { id: "tianyancha", label: "tianyancha 工商" },
  { id: "yuandian_law", label: "法条判例" },
  { id: "scholar", label: "scholar 学术" },
  { id: "arxiv", label: "arxiv 预印本" },
];

function formatEffectiveBadge(opts?: AcpSessionOptions | null): string | null {
  if (!opts) return null;
  const parts: string[] = [];
  if (opts.model) {
    const shortModel = opts.model.includes("/")
      ? opts.model.split("/").pop() || opts.model
      : opts.model;
    parts.push(shortModel);
  }
  if (opts.thinking) {
    parts.push(`思考:${opts.thinking}`);
  }
  return parts.length > 0 ? parts.join(" · ") : null;
}

function buildCuaHandoffDraft(projectName: string, answer: string): string {
  return `参考「${projectName}」已核实的调研结论执行界面操作：\n${answer.trim()}`;
}

function AcpCopyBtn({ text }: { text: string }) {
  const [copied, setCopied] = useState(false);
  return (
    <button
      type="button"
      className="answer-copy-btn"
      onClick={() => {
        navigator.clipboard?.writeText(text).then(() => {
          setCopied(true);
          window.setTimeout(() => setCopied(false), 1400);
        });
      }}
    >
      {copied ? <IconCheck size={10} /> : <IconCopy size={10} />}
      <span>{copied ? "已复制" : "复制"}</span>
    </button>
  );
}

function formatSessionStatus(status: string): {
  label: string;
  tone: "running" | "warm" | "warn" | "idle";
} {
  switch (status) {
    case "starting":
      return { label: "启动中", tone: "running" };
    case "running":
      return { label: "调研中", tone: "running" };
    case "waiting_approval":
      return { label: "待审批", tone: "warn" };
    case "warm_idle":
      return { label: "热待机", tone: "warm" };
    case "standby":
      return { label: "待命", tone: "warm" };
    case "failed":
      return { label: "异常", tone: "warn" };
    case "cancelled":
      return { label: "已停止", tone: "idle" };
    default:
      return { label: "已归档", tone: "idle" };
  }
}

function OptionSelectOrInput({
  value,
  choices,
  placeholder,
  onChange,
}: {
  value: string;
  choices: Array<{ value: string; label: string }>;
  placeholder: string;
  onChange: (next: string) => void;
}) {
  if (choices.length > 0) {
    const hasCustom =
      Boolean(value) && !choices.some((c) => c.value === value);
    return (
      <select value={value} onChange={(e) => onChange(e.target.value)}>
        <option value="">{placeholder}</option>
        {hasCustom && <option value={value}>{value} (自定义)</option>}
        {choices.map((c) => (
          <option key={c.value} value={c.value}>
            {c.label !== c.value ? `${c.label} (${c.value})` : c.value}
          </option>
        ))}
      </select>
    );
  }
  return (
    <input
      type="text"
      value={value}
      onChange={(e) => onChange(e.target.value)}
      placeholder={placeholder}
    />
  );
}

export function AcpSubagentStrip({
  sessions,
  onInspectSession,
  onSendToCuaComposer,
}: {
  sessions: AcpSessionRecord[];
  onInspectSession: (sessionId: string) => void;
  onSendToCuaComposer?: (draft: string) => void;
}) {
  const [expandedId, setExpandedId] = useState<string | null>(null);

  const visible = sessions
    .filter(
      (s) =>
        s.status === "running" ||
        s.status === "starting" ||
        s.status === "waiting_approval" ||
        (s.delegated_by_live && (s.turns.length > 0 || Boolean(s.last_error))),
    )
    .slice(0, 3);

  if (visible.length === 0) return null;

  return (
    <div className="sidecar-strip acp-sidecar-strip">
      <div className="sidecar-strip-head">
        <span className="sidecar-kicker acp-kicker">
          <IconSubagent size={11} />
          <span>ACP 子智能体协同</span>
        </span>
        <span className="sidecar-count">{visible.length} 项</span>
      </div>

      <div className="sidecar-task-list">
        {visible.map((s) => {
          const isRunning =
            s.status === "running" ||
            s.status === "starting" ||
            s.status === "waiting_approval";
          const isFailed = s.status === "failed";
          const isOpen = expandedId === s.session_id;
          const lastTurn =
            s.turns.length > 0 ? s.turns[s.turns.length - 1] : null;
          const previewMd = isRunning
            ? s.streaming_answer || s.streaming_thought
            : (lastTurn?.answer ?? s.last_error ?? "");
          const effBadge = formatEffectiveBadge(
            lastTurn?.effective_options ?? s.effective_options,
          );

          return (
            <div key={s.session_id} className="sidecar-task-card">
              <div className="acp-strip-row">
                <button
                  type="button"
                  className="sidecar-task-row acp-strip-main"
                  onClick={() =>
                    setExpandedId((cur) =>
                      cur === s.session_id ? null : s.session_id,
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
                  <span className="acp-proj-tag">{s.project_name}</span>
                  <span className="sidecar-intent" title={s.title}>
                    {isRunning && s.active_activity
                      ? s.active_activity
                      : s.title}
                  </span>
                  {effBadge && !isRunning && (
                    <span className="acp-eff-pill">{effBadge}</span>
                  )}
                  {lastTurn && !isRunning && (
                    <span className="sidecar-time">
                      {(lastTurn.elapsed_ms / 1000).toFixed(1)}s
                    </span>
                  )}
                  <IconChevronRight
                    size={11}
                    className={`trail-chevron ${isOpen ? "is-open" : ""}`}
                  />
                </button>

                {isRunning ? (
                  <button
                    type="button"
                    className="acp-strip-action is-stop"
                    title="停止该子智能体任务"
                    onClick={() =>
                      void invoke("acp_cancel_session", {
                        sessionId: s.session_id,
                      })
                    }
                  >
                    <IconSquare size={9} />
                  </button>
                ) : (
                  <div className="acp-strip-btn-group">
                    {lastTurn?.ok && lastTurn.answer && onSendToCuaComposer && (
                      <button
                        type="button"
                        className="acp-strip-action"
                        title="将该调研结果交由界面操控引擎继续填表或执行"
                        onClick={() =>
                          onSendToCuaComposer(
                            buildCuaHandoffDraft(
                              s.project_name,
                              lastTurn.answer,
                            ),
                          )
                        }
                      >
                        ↗操控
                      </button>
                    )}
                    <button
                      type="button"
                      className="acp-strip-action"
                      title="在 ACP 工作台中展开并继续追问"
                      onClick={() => onInspectSession(s.session_id)}
                    >
                      追问
                    </button>
                  </div>
                )}
              </div>

              {isOpen && (
                <div className="sidecar-preview acp-strip-preview">
                  {(isRunning
                    ? s.streaming_tools
                    : (lastTurn?.tool_calls ?? [])
                  ).length > 0 && (
                    <div className="sidecar-sources">
                      {(isRunning
                        ? s.streaming_tools
                        : (lastTurn?.tool_calls ?? [])
                      )
                        .slice(-5)
                        .map((tc) => (
                          <span key={tc.id} className="sidecar-src-pill">
                            {tc.title}
                          </span>
                        ))}
                    </div>
                  )}
                  {previewMd ? (
                    <div className="acp-md-scroll">
                      <MarkdownView content={previewMd} />
                    </div>
                  ) : (
                    <div className="sidecar-query-line">
                      {s.active_activity || "正在等待子智能体输出..."}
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

export function AcpApprovalDock({
  approvals,
  onResolved,
}: {
  approvals: AcpApprovalRequest[];
  onResolved: (snap: AcpStateSnapshot) => void;
}) {
  const [submittingId, setSubmittingId] = useState<string | null>(null);
  if (approvals.length === 0) return null;
  const req = approvals[0];

  async function handleDecide(optionId: string | null) {
    if (submittingId) return;
    setSubmittingId(req.approval_id);
    try {
      const snap = await invoke<AcpStateSnapshot>("acp_resolve_approval", {
        approvalId: req.approval_id,
        optionId,
      });
      onResolved(snap);
    } finally {
      setSubmittingId(null);
    }
  }

  return (
    <div className="gate-dock acp-approval-dock luminous-float-box is-active">
      <div className="gate-dock-text">
        <span className="gate-kicker">
          ACP 子智能体协作审批 · {req.project_name}（{req.agent_name}）
        </span>
        <p>{req.title}</p>
        {req.detail_preview && (
          <pre className="acp-approval-pre">{req.detail_preview}</pre>
        )}
      </div>
      <div className="gate-dock-actions">
        {req.options.map((opt, idx) => (
          <button
            key={opt.option_id}
            type="button"
            disabled={submittingId === req.approval_id}
            className={
              idx === 0
                ? "btn-aurora-action aurora-sheath gate-approve-btn"
                : "gate-secondary-btn"
            }
            onClick={() => void handleDecide(opt.option_id)}
          >
            {opt.label}
          </button>
        ))}
        <button
          type="button"
          disabled={submittingId === req.approval_id}
          className="gate-cancel-btn"
          onClick={() => void handleDecide(null)}
        >
          取消
        </button>
      </div>
    </div>
  );
}

/**
 * Clean Two-Level `Project × Session` Unified ACP Workbench:
 * - Row 1: Project Pills (`web_research`, user workspaces, `+`) + single `⚙` Settings toggle;
 * - Row 2: Current Project's Session Switcher (`select` + `+ 新建` zero-scan empty session + inline rename + `📥 终端` + `🗑`);
 * - Main Stage: Session conversation stream (or compact project session list) + unified single input bar.
 */
export function AcpWorkbenchPopover({
  acpSnap,
  focusedSessionId,
  onSelectSession,
  onSnapshotChange,
  onNotice,
  onSendToCuaComposer,
}: {
  acpSnap: AcpStateSnapshot;
  focusedSessionId: string | null;
  onSelectSession: (id: string | null) => void;
  onSnapshotChange: (snap: AcpStateSnapshot) => void;
  onNotice: (msg: string) => void;
  onSendToCuaComposer?: (draft: string) => void;
}) {
  const focusedRecord = useMemo(
    () =>
      focusedSessionId
        ? (acpSnap.sessions.find((s) => s.session_id === focusedSessionId) ??
          null)
        : null,
    [acpSnap.sessions, focusedSessionId],
  );

  const [selectedProjId, setSelectedProjId] = useState<string>(
    () =>
      focusedRecord?.project_id ?? acpSnap.projects[0]?.project_id ?? "",
  );
  const [configTab, setConfigTab] = useState<ConfigDrawerTab>(null);
  const [showAdvancedProj, setShowAdvancedProj] = useState<boolean>(false);

  const [preset, setPreset] = useState<AcpPresetKey>("default");
  const [attachScreenCtx, setAttachScreenCtx] = useState<boolean>(false);
  const [promptInput, setPromptInput] = useState<string>("");
  const [dispatching, setDispatching] = useState<boolean>(false);

  // Inline session rename state
  const [renamingId, setRenamingId] = useState<string | null>(null);
  const [renameDraft, setRenameDraft] = useState<string>("");

  // Native CLI history drawer (`session/list` + `import`)
  const [nativeDrawerOpen, setNativeDrawerOpen] = useState<boolean>(false);
  const [nativeLoading, setNativeLoading] = useState<boolean>(false);
  const [nativeList, setNativeList] = useState<AcpNativeSessionEntry[]>([]);
  const [importingNid, setImportingNid] = useState<string | null>(null);

  // Project & Agent editor state (inside `⚙` drawer)
  const [editingProj, setEditingProj] = useState<AcpProjectConfig | null>(null);
  const [customHintsText, setCustomHintsText] = useState<string>("");
  const [editingAgent, setEditingAgent] = useState<AcpAgentConfig | null>(null);
  const [agentArgsText, setAgentArgsText] = useState<string>("acp");
  const [probingId, setProbingId] = useState<string | null>(null);
  const [catalogLoadingId, setCatalogLoadingId] = useState<string | null>(null);
  const [probeMsg, setProbeMsg] = useState<string | null>(null);

  // Keep `selectedProjId` valid and aligned when external `focusedSessionId` jumps in
  useEffect(() => {
    if (focusedRecord && focusedRecord.project_id !== selectedProjId) {
      setSelectedProjId(focusedRecord.project_id);
    }
  }, [focusedRecord, selectedProjId]);

  useEffect(() => {
    if (
      (!selectedProjId ||
        !acpSnap.projects.some((p) => p.project_id === selectedProjId)) &&
      acpSnap.projects.length > 0
    ) {
      setSelectedProjId(acpSnap.projects[0].project_id);
    }
  }, [acpSnap.projects, selectedProjId]);

  const currentProject = useMemo(
    () =>
      acpSnap.projects.find((p) => p.project_id === selectedProjId) ??
      acpSnap.projects[0] ??
      null,
    [acpSnap.projects, selectedProjId],
  );

  const projectSessions = useMemo(
    () =>
      currentProject
        ? acpSnap.sessions.filter(
            (s) => s.project_id === currentProject.project_id,
          )
        : [],
    [acpSnap.sessions, currentProject],
  );

  const activeSession =
    focusedRecord &&
    currentProject &&
    focusedRecord.project_id === currentProject.project_id
      ? focusedRecord
      : null;

  const turnCount = activeSession?.turn_count ?? 0;
  const [history, setHistory] = useState<{
    id: string;
    turns: AcpTurnRecord[];
  } | null>(null);
  const older =
    history?.id === activeSession?.session_id ? (history?.turns ?? []) : [];
  useEffect(
    () => setHistory(null),
    [activeSession?.session_id, turnCount],
  );

  function selectProject(projId: string) {
    setSelectedProjId(projId);
    setConfigTab(null);
    setNativeDrawerOpen(false);
    setRenamingId(null);
    const firstSess = acpSnap.sessions.find((s) => s.project_id === projId);
    onSelectSession(firstSess ? firstSess.session_id : null);
  }

  function openProjectEditor(proj: AcpProjectConfig) {
    setEditingProj({
      ...proj,
      allow_live_delegate: proj.allow_live_delegate ?? true,
      direct_options: proj.direct_options ?? {},
      delegate_options: proj.delegate_options ?? {},
      fast_preset: proj.fast_preset ?? {},
      deep_preset: proj.deep_preset ?? {},
      domain_hints: proj.domain_hints ?? [],
    });
    setCustomHintsText((proj.domain_hints ?? []).join(", "));
    setShowAdvancedProj(false);
    setConfigTab("project");
  }

  function openNewProjectEditor() {
    openProjectEditor({
      project_id: "",
      name: "",
      description: "",
      roots: [{ root_id: "main", name: "主目录", path: "" }],
      default_agent_id: acpSnap.agents[0]?.id ?? "kimi-acp",
      policy: "read_only",
      allow_live_delegate: true,
      direct_options: {},
      delegate_options: {},
      fast_preset: {},
      deep_preset: {},
      domain_hints: [],
    });
  }

  async function handleCreateStandbySession() {
    if (!currentProject) {
      openNewProjectEditor();
      return;
    }
    try {
      const rec = await invoke<AcpSessionRecord>("acp_create_session", {
        projectId: currentProject.project_id,
        title: null,
      });
      const fresh = await invoke<AcpStateSnapshot>("acp_get_state");
      onSnapshotChange(fresh);
      setNativeDrawerOpen(false);
      setRenamingId(null);
      onSelectSession(rec.session_id);
    } catch (err) {
      onNotice(String(err));
    }
  }

  async function handleCommitRename(e?: React.FormEvent) {
    e?.preventDefault();
    if (!renamingId || !renameDraft.trim()) {
      setRenamingId(null);
      return;
    }
    try {
      const snap = await invoke<AcpStateSnapshot>("acp_rename_session", {
        sessionId: renamingId,
        title: renameDraft.trim(),
      });
      onSnapshotChange(snap);
      setRenamingId(null);
    } catch (err) {
      onNotice(String(err));
    }
  }

  async function handleDeleteSession(sid: string) {
    try {
      const nextFallback =
        projectSessions.find((s) => s.session_id !== sid)?.session_id ?? null;
      if (focusedSessionId === sid) {
        onSelectSession(nextFallback);
      }
      const snap = await invoke<AcpStateSnapshot>("acp_delete_session", {
        sessionId: sid,
      });
      onSnapshotChange(snap);
    } catch (err) {
      onNotice(String(err));
    }
  }

  async function loadEarlier() {
    if (!activeSession) return;
    try {
      const turns = await invoke<AcpTurnRecord[]>("acp_read_turns", {
        sessionId: activeSession.session_id,
        before: turnCount - 1 - older.length,
      });
      setHistory({
        id: activeSession.session_id,
        turns: [...turns, ...older],
      });
    } catch (err) {
      onNotice(String(err));
    }
  }

  async function handleSendPrompt(e?: React.FormEvent) {
    e?.preventDefault();
    const text = promptInput.trim();
    if (!text || dispatching) return;
    if (!currentProject) {
      openNewProjectEditor();
      onNotice("请先添加一个本地项目目录");
      return;
    }
    setDispatching(true);
    try {
      let screenContext: string | null = null;
      if (attachScreenCtx) {
        setAttachScreenCtx(false);
        try {
          screenContext = await invoke<string | null>(
            "acp_capture_screen_context",
          );
        } catch (err) {
          onNotice(`未能读取屏幕焦点：${String(err)}`);
          return;
        }
      }
      const rec = await invoke<AcpSessionRecord>("acp_dispatch_prompt", {
        request: {
          project_id: currentProject.project_id,
          prompt: text,
          session_id: activeSession?.session_id ?? null,
          new_session: activeSession === null,
          preset: preset === "default" ? null : preset,
          screen_context: screenContext,
        },
      });
      setPromptInput("");
      onSelectSession(rec.session_id);
      const fresh = await invoke<AcpStateSnapshot>("acp_get_state");
      onSnapshotChange(fresh);
    } catch (err) {
      onNotice(String(err));
    } finally {
      setDispatching(false);
    }
  }

  async function handleLoadNativeSessions() {
    if (!currentProject || nativeLoading) return;
    setNativeDrawerOpen(true);
    setNativeLoading(true);
    try {
      const rows = await invoke<AcpNativeSessionEntry[]>(
        "acp_list_native_sessions",
        { projectId: currentProject.project_id },
      );
      setNativeList(rows);
    } catch (err) {
      onNotice(String(err));
      setNativeList([]);
    } finally {
      setNativeLoading(false);
    }
  }

  async function handleImportNative(item: AcpNativeSessionEntry) {
    if (item.linked_session_id) {
      setNativeDrawerOpen(false);
      onSelectSession(item.linked_session_id);
      return;
    }
    if (!currentProject || importingNid) return;
    setImportingNid(item.native_session_id);
    try {
      const rec = await invoke<AcpSessionRecord>("acp_import_native_session", {
        projectId: currentProject.project_id,
        nativeSessionId: item.native_session_id,
        title: item.title,
      });
      const fresh = await invoke<AcpStateSnapshot>("acp_get_state");
      onSnapshotChange(fresh);
      setNativeDrawerOpen(false);
      onSelectSession(rec.session_id);
    } catch (err) {
      onNotice(String(err));
    } finally {
      setImportingNid(null);
    }
  }

  function findAgentCatalog(agentId?: string): AcpOptionCatalog | null {
    const ag =
      acpSnap.agents.find((a) => a.id === agentId) ?? acpSnap.agents[0];
    return ag?.option_catalog ?? null;
  }

  async function handleProbeCatalog(agentId: string, previewModel?: string) {
    if (!agentId || catalogLoadingId) return;
    setCatalogLoadingId(agentId);
    try {
      const cat = await invoke<AcpOptionCatalog>("acp_probe_agent_catalog", {
        agentId,
        previewModel: previewModel || null,
      });
      const fresh = await invoke<AcpStateSnapshot>("acp_get_state");
      onSnapshotChange(fresh);
      setProbeMsg(
        `已同步档位：模型 ${cat.models.length} 项 · 思考 ${cat.thinkings.length} 项`,
      );
    } catch (err) {
      onNotice(String(err));
    } finally {
      setCatalogLoadingId(null);
    }
  }

  async function handlePickFolderForEditingProj() {
    if (!editingProj) return;
    try {
      const picked = await invoke<string | null>("acp_pick_directory");
      if (picked) {
        const baseName =
          picked
            .replace(/[\\/]+$/, "")
            .split(/[\\/]/)
            .pop() || "项目";
        const nextRoots =
          editingProj.roots.length > 0
            ? [
                { ...editingProj.roots[0], name: baseName, path: picked },
                ...editingProj.roots.slice(1),
              ]
            : [{ root_id: "main", name: baseName, path: picked }];
        setEditingProj({
          ...editingProj,
          name: editingProj.name || baseName,
          project_id:
            editingProj.project_id ||
            baseName.toLowerCase().replace(/\s+/g, "-"),
          roots: nextRoots,
        });
      }
    } catch (err) {
      onNotice(String(err));
    }
  }

  function toggleDomainHintChip(hintId: string) {
    if (!editingProj) return;
    const current = new Set(
      customHintsText
        .split(/[,，\s]+/)
        .map((s) => s.trim())
        .filter(Boolean),
    );
    if (current.has(hintId)) current.delete(hintId);
    else current.add(hintId);
    const arr = Array.from(current);
    setCustomHintsText(arr.join(", "));
    setEditingProj({ ...editingProj, domain_hints: arr });
  }

  async function handleSaveProject() {
    if (!editingProj) return;
    try {
      const parsedHints = customHintsText
        .split(/[,，\s]+/)
        .map((s) => s.trim())
        .filter(Boolean);
      const snap = await invoke<AcpStateSnapshot>("acp_upsert_project", {
        project: { ...editingProj, domain_hints: parsedHints },
      });
      onSnapshotChange(snap);
      const savedId =
        editingProj.project_id ||
        snap.projects[snap.projects.length - 1]?.project_id ||
        "";
      if (savedId) setSelectedProjId(savedId);
      setEditingProj(null);
      setConfigTab(null);
    } catch (err) {
      onNotice(String(err));
    }
  }

  async function handleDeleteProject(projId: string) {
    try {
      const snap = await invoke<AcpStateSnapshot>("acp_delete_project", {
        projectId: projId,
      });
      onSnapshotChange(snap);
      setEditingProj(null);
      setConfigTab(null);
    } catch (err) {
      onNotice(String(err));
    }
  }

  async function handleSaveAgent() {
    if (!editingAgent) return;
    try {
      const args = agentArgsText
        .split(/\s+/)
        .map((s) => s.trim())
        .filter(Boolean);
      const snap = await invoke<AcpStateSnapshot>("acp_upsert_agent", {
        agent: { ...editingAgent, args },
      });
      onSnapshotChange(snap);
      setEditingAgent(null);
    } catch (err) {
      onNotice(String(err));
    }
  }

  async function handleProbeAgent(agentId: string) {
    if (probingId) return;
    setProbingId(agentId);
    setProbeMsg(null);
    try {
      const res = await invoke<AcpProbeResult>("acp_probe_agent", { agentId });
      setProbeMsg(res.message);
      const fresh = await invoke<AcpStateSnapshot>("acp_get_state");
      onSnapshotChange(fresh);
    } catch (err) {
      setProbeMsg(String(err));
    } finally {
      setProbingId(null);
    }
  }

  const sessionBusy =
    activeSession?.status === "running" ||
    activeSession?.status === "starting" ||
    activeSession?.status === "waiting_approval";

  return (
    <div className="acp-popover lm-popover luminous-float-box">
      {/* Row 1: Clean Project Pill Strip + Single Gear Settings Button */}
      <div className="acp-proj-strip-bar">
        <div className="acp-proj-pills">
          {acpSnap.projects.map((p) => {
            const isSelected =
              configTab === null && currentProject?.project_id === p.project_id;
            const hasRunning = acpSnap.sessions.some(
              (s) =>
                s.project_id === p.project_id &&
                (s.status === "running" ||
                  s.status === "starting" ||
                  s.status === "waiting_approval"),
            );
            const shortName = p.name.split(/\s+/)[0] || p.name;
            return (
              <button
                key={p.project_id}
                type="button"
                className={`acp-proj-pill ${isSelected ? "is-active" : ""}`}
                title={`${p.name}（${p.policy === "read_only" ? "只读调研" : "协作读写"}）`}
                onClick={() => selectProject(p.project_id)}
              >
                {hasRunning ? (
                  <span className="sidecar-dot is-running" />
                ) : (
                  <IconFolder size={11} />
                )}
                <span>{shortName}</span>
                {p.policy === "collaborate" && (
                  <span className="acp-collab-tag">协</span>
                )}
              </button>
            );
          })}

          <button
            type="button"
            className="acp-proj-add-btn"
            title="添加新本地项目目录"
            onClick={openNewProjectEditor}
          >
            <IconPlus size={11} />
          </button>
        </div>

        <button
          type="button"
          className={`lm-icon-btn acp-gear-btn ${
            configTab !== null ? "is-active" : ""
          }`}
          title="项目配置与 ACP CLI Agent 管理"
          onClick={() => {
            if (configTab !== null) {
              setConfigTab(null);
              setEditingProj(null);
              setEditingAgent(null);
            } else if (currentProject) {
              openProjectEditor(currentProject);
            } else {
              setConfigTab("agents");
            }
          }}
        >
          <IconSliders size={12} />
        </button>
      </div>

      {/* ======================== CONFIG DRAWER (`⚙`) ======================== */}
      {configTab !== null ? (
        <div className="acp-tab-body">
          <div className="acp-config-nav">
            <div className="lm-seg">
              <button
                type="button"
                className={configTab === "project" ? "is-active" : ""}
                onClick={() => {
                  if (!editingProj && currentProject) {
                    openProjectEditor(currentProject);
                  } else if (!editingProj) {
                    openNewProjectEditor();
                  } else {
                    setConfigTab("project");
                  }
                }}
              >
                项目设置
              </button>
              <button
                type="button"
                className={configTab === "agents" ? "is-active" : ""}
                onClick={() => setConfigTab("agents")}
              >
                CLI Agent ({acpSnap.agents.length})
              </button>
            </div>
            <button
              type="button"
              className="acp-back-btn"
              onClick={() => {
                setConfigTab(null);
                setEditingProj(null);
                setEditingAgent(null);
              }}
            >
              返回对话
            </button>
          </div>

          {configTab === "project" && editingProj && (
            <div className="pb-editor acp-proj-editor-scroll">
              {!editingProj.roots[0]?.path &&
                acpSnap.suggested_roots.length > 0 && (
                  <div className="acp-suggest-chips">
                    {acpSnap.suggested_roots.map((sr) => (
                      <button
                        key={sr.path}
                        type="button"
                        className="acp-suggest-chip"
                        onClick={() =>
                          setEditingProj({
                            ...editingProj,
                            project_id: sr.root_id,
                            name: sr.name,
                            roots: [sr],
                          })
                        }
                      >
                        <IconFolder size={10} />
                        <span>{sr.name}</span>
                      </button>
                    ))}
                  </div>
                )}

              <div className="pb-editor-row">
                <input
                  type="text"
                  value={editingProj.name}
                  onChange={(e) =>
                    setEditingProj({ ...editingProj, name: e.target.value })
                  }
                  placeholder="项目名称（如 项目文档库）"
                />
                <select
                  value={editingProj.policy}
                  onChange={(e) =>
                    setEditingProj({
                      ...editingProj,
                      policy: e.target.value as AcpProjectPolicy,
                    })
                  }
                  style={{ width: "102px" }}
                >
                  <option value="read_only">只读调研</option>
                  <option value="collaborate">协作读写</option>
                </select>
              </div>

              <div className="pb-editor-row">
                <input
                  type="text"
                  value={editingProj.roots[0]?.path ?? ""}
                  onChange={(e) =>
                    setEditingProj({
                      ...editingProj,
                      roots: [
                        {
                          root_id: editingProj.roots[0]?.root_id || "main",
                          name: editingProj.name || "主目录",
                          path: e.target.value,
                        },
                      ],
                    })
                  }
                  placeholder="本地绝对目录路径（如 C:\Workspaces\MyProject）"
                />
                <button
                  type="button"
                  className="pb-new-btn"
                  style={{ height: "28px", flexShrink: 0 }}
                  onClick={() => void handlePickFolderForEditingProj()}
                >
                  <IconFolder size={11} />
                  <span>浏览</span>
                </button>
              </div>

              <input
                type="text"
                value={editingProj.description}
                onChange={(e) =>
                  setEditingProj({
                    ...editingProj,
                    description: e.target.value,
                  })
                }
                placeholder="一句话职责说明（供语音副驾自动识别何时查此项目）"
              />

              <label className="acp-check-row">
                <input
                  type="checkbox"
                  checked={editingProj.allow_live_delegate}
                  onChange={(e) =>
                    setEditingProj({
                      ...editingProj,
                      allow_live_delegate: e.target.checked,
                    })
                  }
                />
                <span>允许全双工语音副驾后台查询与复用此项目热会话</span>
              </label>

              {/* Collapsible Advanced Model & Datasource Section */}
              <button
                type="button"
                className="acp-adv-toggle"
                onClick={() => setShowAdvancedProj((v) => !v)}
              >
                <IconChevronRight
                  size={11}
                  className={`trail-chevron ${showAdvancedProj ? "is-open" : ""}`}
                />
                <span>高级模型档位与权威数据源提示（可选）</span>
              </button>

              {showAdvancedProj &&
                (() => {
                  const cat = findAgentCatalog(editingProj.default_agent_id);
                  const models = cat?.models ?? [];
                  const thinkings = cat?.thinkings ?? [];
                  return (
                    <div className="acp-opt-box">
                      <div className="acp-opt-box-head">
                        <span>模型与思考强度</span>
                        <button
                          type="button"
                          className="pb-tool-btn is-on"
                          disabled={Boolean(catalogLoadingId)}
                          onClick={() =>
                            void handleProbeCatalog(
                              editingProj.default_agent_id,
                              editingProj.direct_options?.model ?? undefined,
                            )
                          }
                        >
                          <IconRefresh size={10} />
                          <span>
                            {catalogLoadingId ? "探测中..." : "探测可选档位"}
                          </span>
                        </button>
                      </div>

                      <div className="acp-opt-grid">
                        <span className="acp-opt-lbl">默认直聊</span>
                        <OptionSelectOrInput
                          value={editingProj.direct_options?.model ?? ""}
                          choices={models}
                          placeholder={
                            cat?.current_model
                              ? `默认 (${cat.current_model})`
                              : "跟 CLI 默认模型"
                          }
                          onChange={(m) =>
                            setEditingProj({
                              ...editingProj,
                              direct_options: {
                                ...editingProj.direct_options,
                                model: m || null,
                              },
                            })
                          }
                        />
                        <OptionSelectOrInput
                          value={editingProj.direct_options?.thinking ?? ""}
                          choices={thinkings}
                          placeholder={
                            cat?.current_thinking
                              ? `默认 (${cat.current_thinking})`
                              : "默认思考强度"
                          }
                          onChange={(th) =>
                            setEditingProj({
                              ...editingProj,
                              direct_options: {
                                ...editingProj.direct_options,
                                thinking: th || null,
                              },
                            })
                          }
                        />

                        <span className="acp-opt-lbl">语音委派</span>
                        <OptionSelectOrInput
                          value={editingProj.delegate_options?.model ?? ""}
                          choices={models}
                          placeholder="沿用直聊模型"
                          onChange={(m) =>
                            setEditingProj({
                              ...editingProj,
                              delegate_options: {
                                ...editingProj.delegate_options,
                                model: m || null,
                              },
                            })
                          }
                        />
                        <OptionSelectOrInput
                          value={editingProj.delegate_options?.thinking ?? ""}
                          choices={thinkings}
                          placeholder="沿用默认思考"
                          onChange={(th) =>
                            setEditingProj({
                              ...editingProj,
                              delegate_options: {
                                ...editingProj.delegate_options,
                                thinking: th || null,
                              },
                            })
                          }
                        />
                      </div>

                      <div className="acp-hint-chips">
                        {COMMON_DOMAIN_HINTS.map((h) => {
                          const active = customHintsText
                            .split(/[,，\s]+/)
                            .includes(h.id);
                          return (
                            <button
                              key={h.id}
                              type="button"
                              className={`acp-hint-chip ${active ? "is-on" : ""}`}
                              onClick={() => toggleDomainHintChip(h.id)}
                            >
                              {h.label}
                            </button>
                          );
                        })}
                      </div>
                      <input
                        type="text"
                        value={customHintsText}
                        onChange={(e) => setCustomHintsText(e.target.value)}
                        placeholder="优先数据源标识（如 scholar, arxiv, wind, china_nbs）"
                      />
                    </div>
                  );
                })()}

              <div className="pb-editor-actions">
                <button
                  type="button"
                  className="btn-aurora-action aurora-sheath pb-save-btn"
                  onClick={() => void handleSaveProject()}
                >
                  保存项目
                </button>
                {editingProj.project_id &&
                  acpSnap.projects.some(
                    (p) => p.project_id === editingProj.project_id,
                  ) && (
                    <button
                      type="button"
                      className="gate-cancel-btn"
                      onClick={() =>
                        void handleDeleteProject(editingProj.project_id)
                      }
                    >
                      移除项目
                    </button>
                  )}
              </div>
            </div>
          )}

          {configTab === "agents" && (
            <>
              {editingAgent ? (
                <div className="pb-editor">
                  <input
                    type="text"
                    value={editingAgent.name}
                    onChange={(e) =>
                      setEditingAgent({ ...editingAgent, name: e.target.value })
                    }
                    placeholder="Agent 名称（如 本地 ACP CLI）"
                  />
                  <input
                    type="text"
                    value={editingAgent.executable}
                    onChange={(e) =>
                      setEditingAgent({
                        ...editingAgent,
                        executable: e.target.value,
                      })
                    }
                    placeholder="可执行路径或命令（如 kimi）"
                  />
                  <div className="pb-editor-row">
                    <input
                      type="text"
                      value={agentArgsText}
                      onChange={(e) => setAgentArgsText(e.target.value)}
                      placeholder="参数（如 acp）"
                    />
                    <label className="acp-shell-toggle">
                      <input
                        type="checkbox"
                        checked={editingAgent.shell}
                        onChange={(e) =>
                          setEditingAgent({
                            ...editingAgent,
                            shell: e.target.checked,
                          })
                        }
                      />
                      <span>Shell 解析</span>
                    </label>
                  </div>
                  <div className="pb-editor-actions">
                    <button
                      type="button"
                      className="btn-aurora-action aurora-sheath pb-save-btn"
                      onClick={() => void handleSaveAgent()}
                    >
                      保存 Agent
                    </button>
                    <button
                      type="button"
                      className="gate-cancel-btn"
                      onClick={() => setEditingAgent(null)}
                    >
                      取消
                    </button>
                  </div>
                </div>
              ) : (
                <>
                  <div className="acp-subbar">
                    <span className="pb-sub">已登记的本机 ACP v1 智能体</span>
                    <button
                      type="button"
                      className="pb-new-btn"
                      onClick={() => {
                        setAgentArgsText("acp");
                        setEditingAgent({
                          id: "",
                          name: "",
                          executable: "",
                          args: ["acp"],
                          shell: true,
                          enabled: true,
                          default_options: {},
                        });
                      }}
                    >
                      <IconPlus size={11} />
                      <span>登记 CLI</span>
                    </button>
                  </div>
                  {probeMsg && (
                    <div className="acp-probe-banner">
                      <span>{probeMsg}</span>
                      <button type="button" onClick={() => setProbeMsg(null)}>
                        <IconClose size={10} />
                      </button>
                    </div>
                  )}
                  <div className="pb-list">
                    {acpSnap.agents.map((a) => (
                      <div key={a.id} className="pb-item">
                        <div className="pb-item-top">
                          <button
                            type="button"
                            className="pb-item-name"
                            onClick={() => {
                              setAgentArgsText(a.args.join(" "));
                              setEditingAgent({
                                ...a,
                                default_options: a.default_options ?? {},
                              });
                            }}
                          >
                            <span>{a.name}</span>
                          </button>
                          <div className="pb-item-tools">
                            <button
                              type="button"
                              className="pb-tool-btn is-on"
                              disabled={probingId === a.id}
                              onClick={() => void handleProbeAgent(a.id)}
                            >
                              <IconRefresh size={10} />
                              <span>
                                {probingId === a.id ? "探测中..." : "探测握手"}
                              </span>
                            </button>
                            <button
                              type="button"
                              className="pb-tool-btn is-del"
                              onClick={() =>
                                void invoke<AcpStateSnapshot>(
                                  "acp_delete_agent",
                                  { agentId: a.id },
                                ).then(onSnapshotChange)
                              }
                            >
                              <IconTrash size={11} />
                            </button>
                          </div>
                        </div>
                        <div className="acp-path-line">
                          {a.executable} {a.args.join(" ")}
                        </div>
                      </div>
                    ))}
                  </div>
                </>
              )}
            </>
          )}
        </div>
      ) : (
        /* ======================== UNIFIED PROJECT × SESSION STAGE ======================== */
        <div className="acp-tab-body">
          {/* Row 2: Explicit Session Management Bar for Current Project */}
          <div className="acp-session-bar">
            {renamingId && activeSession?.session_id === renamingId ? (
              <form
                className="acp-rename-inline"
                onSubmit={(e) => void handleCommitRename(e)}
              >
                <input
                  type="text"
                  autoFocus
                  value={renameDraft}
                  onChange={(e) => setRenameDraft(e.target.value)}
                  onBlur={() => void handleCommitRename()}
                  placeholder="输入会话标题..."
                />
              </form>
            ) : (
              <div className="acp-sess-select-wrap">
                <select
                  className="acp-sess-select"
                  value={activeSession?.session_id ?? "__all__"}
                  onChange={(e) => {
                    const val = e.target.value;
                    onSelectSession(val === "__all__" ? null : val);
                  }}
                  title="切换或查看当前项目下的会话"
                >
                  <option value="__all__">
                    会话列表 ({projectSessions.length})
                  </option>
                  {projectSessions.map((s) => {
                    const st = formatSessionStatus(s.status);
                    return (
                      <option key={s.session_id} value={s.session_id}>
                        [{st.label}] {s.title} ({s.turn_count}轮)
                      </option>
                    );
                  })}
                </select>
                <IconChevronDown size={10} className="acp-select-caret" />
              </div>
            )}

            <button
              type="button"
              className="pb-new-btn acp-new-sess-btn"
              title="新建干净待命空会话（不预先启动 CLI、不扫描项目目录）"
              onClick={() => void handleCreateStandbySession()}
            >
              <IconPlus size={10} />
              <span>新建</span>
            </button>

            {activeSession && renamingId !== activeSession.session_id && (
              <button
                type="button"
                className="pb-tool-btn"
                title="重命名当前会话"
                onClick={() => {
                  setRenamingId(activeSession.session_id);
                  setRenameDraft(activeSession.title);
                }}
              >
                改名
              </button>
            )}

            <button
              type="button"
              className={`pb-tool-btn ${nativeDrawerOpen ? "is-on" : ""}`}
              title="导入本机 CLI 终端在该项目下聊过的历史会话"
              onClick={() => {
                if (nativeDrawerOpen) setNativeDrawerOpen(false);
                else void handleLoadNativeSessions();
              }}
            >
              终端历史
            </button>

            {activeSession && (
              <>
                {sessionBusy ? (
                  <button
                    type="button"
                    className="pb-tool-btn is-del"
                    title="停止当前正在执行的轮次"
                    onClick={() =>
                      void invoke<AcpStateSnapshot>("acp_cancel_session", {
                        sessionId: activeSession.session_id,
                      }).then(onSnapshotChange)
                    }
                  >
                    停止
                  </button>
                ) : (
                  <button
                    type="button"
                    className="pb-tool-btn is-del"
                    title="删除此会话记录"
                    onClick={() =>
                      void handleDeleteSession(activeSession.session_id)
                    }
                  >
                    <IconTrash size={11} />
                  </button>
                )}
              </>
            )}
          </div>

          {/* Optional Native CLI History Import Drawer */}
          {nativeDrawerOpen && (
            <div className="acp-native-drawer">
              <div className="acp-native-head">
                <span>导入终端原生历史会话（{currentProject?.name}）</span>
                <div className="pb-item-tools">
                  <button
                    type="button"
                    className="pb-tool-btn"
                    disabled={nativeLoading}
                    onClick={() => void handleLoadNativeSessions()}
                  >
                    <IconRefresh size={10} />
                  </button>
                  <button
                    type="button"
                    className="pb-tool-btn"
                    onClick={() => setNativeDrawerOpen(false)}
                  >
                    <IconClose size={10} />
                  </button>
                </div>
              </div>
              {nativeLoading ? (
                <div className="sidecar-query-line">正在读取终端会话...</div>
              ) : nativeList.length === 0 ? (
                <div className="sidecar-query-line">
                  该项目目录下暂无可导入的终端历史会话。
                </div>
              ) : (
                <div className="acp-native-list">
                  {nativeList.map((ns) => (
                    <div key={ns.native_session_id} className="acp-native-row">
                      <div className="acp-native-info">
                        <span className="acp-native-title">{ns.title}</span>
                        <span className="acp-native-sub">
                          {ns.native_session_id.slice(0, 12)}
                          {ns.updated_at ? ` · ${ns.updated_at}` : ""}
                        </span>
                      </div>
                      <button
                        type="button"
                        className="acp-strip-action"
                        disabled={importingNid === ns.native_session_id}
                        onClick={() => void handleImportNative(ns)}
                      >
                        {ns.linked_session_id
                          ? "打开"
                          : importingNid === ns.native_session_id
                            ? "接入中"
                            : "导入"}
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          )}

          {/* Main Stage: Either Active Session Stream OR Project's Compact Session List */}
          {activeSession ? (
            <div className="acp-turns-scroll">
              {activeSession.turns.length === 0 && !sessionBusy && (
                <div className="pb-empty acp-standby-empty">
                  {activeSession.native_session_id
                    ? `已关联终端会话 (${activeSession.native_session_id.slice(0, 12)})，输入问题即可续聊。`
                    : `「${currentProject?.name}」新会话已待命（不会预先扫描项目，发送问题时再按需响应）。`}
                </div>
              )}

              {turnCount > older.length + 1 && (
                <button
                  type="button"
                  className="pb-tool-btn"
                  onClick={loadEarlier}
                >
                  展开更早的 {turnCount - older.length - 1} 轮对话
                </button>
              )}

              {[...older, ...activeSession.turns].map((t) => {
                const turnEff = formatEffectiveBadge(t.effective_options);
                return (
                  <div key={t.turn_id} className="acp-turn-card">
                    <div className="acp-turn-q">
                      {t.source === "live" && (
                        <span className="acp-src-tag">语音</span>
                      )}
                      <span>{t.prompt}</span>
                    </div>
                    {t.tool_calls.length > 0 && (
                      <div className="sidecar-sources">
                        {t.tool_calls.slice(-4).map((tc) => (
                          <span key={tc.id} className="sidecar-src-pill">
                            {tc.title}
                          </span>
                        ))}
                        {t.tool_calls.length > 4 && (
                          <span className="sidecar-src-pill">
                            +{t.tool_calls.length - 4}
                          </span>
                        )}
                      </div>
                    )}
                    <div className="acp-turn-a">
                      <div className="acp-turn-a-bar">
                        <span>
                          {turnEff ? `${turnEff} · ` : ""}
                          {(t.elapsed_ms / 1000).toFixed(1)}s
                        </span>
                        <div className="acp-turn-actions">
                          {onSendToCuaComposer && t.ok && t.answer && (
                            <button
                              type="button"
                              className="answer-copy-btn"
                              title="将核实结果填入底部操控框交由 Computer-Use 执行"
                              onClick={() =>
                                onSendToCuaComposer(
                                  buildCuaHandoffDraft(
                                    activeSession.project_name,
                                    t.answer,
                                  ),
                                )
                              }
                            >
                              <span>↗ 交由操控</span>
                            </button>
                          )}
                          <AcpCopyBtn text={t.answer} />
                        </div>
                      </div>
                      <MarkdownView content={t.answer} />
                    </div>
                  </div>
                );
              })}

              {sessionBusy && (
                <div className="acp-turn-card is-streaming">
                  <div className="acp-stream-head">
                    <span className="sidecar-dot is-running" />
                    <span>
                      {activeSession.active_activity || "正在思考与核查..."}
                    </span>
                  </div>
                  {activeSession.streaming_tools.length > 0 && (
                    <div className="sidecar-sources">
                      {activeSession.streaming_tools.map((tc) => (
                        <span key={tc.id} className="sidecar-src-pill">
                          {tc.title}
                        </span>
                      ))}
                    </div>
                  )}
                  {activeSession.streaming_thought && (
                    <div className="acp-thought-snippet">
                      ✦ {activeSession.streaming_thought.slice(-200)}
                    </div>
                  )}
                  {activeSession.streaming_answer && (
                    <div className="acp-turn-a">
                      <MarkdownView content={activeSession.streaming_answer} />
                    </div>
                  )}
                </div>
              )}

              {activeSession.last_error && (
                <div className="live-err-line">{activeSession.last_error}</div>
              )}
            </div>
          ) : projectSessions.length === 0 ? (
            <div className="pb-empty">
              「{currentProject?.name || "当前项目"}」暂无会话。可直接下方提问、点上方「+ 新建」，或在看屏语音中随时让副驾后台核查。
            </div>
          ) : (
            <div className="pb-list acp-session-list">
              {projectSessions.map((s) => {
                const st = formatSessionStatus(s.status);
                return (
                  <div
                    key={s.session_id}
                    className="pb-item acp-sess-card"
                    onClick={() => onSelectSession(s.session_id)}
                  >
                    <div className="pb-item-top">
                      <span className="acp-sess-title">{s.title}</span>
                      <div className="pb-item-tools">
                        <span className={`acp-status-pill is-${st.tone}`}>
                          {st.label}
                        </span>
                        <button
                          type="button"
                          className="pb-tool-btn is-del"
                          title="删除此会话"
                          onClick={(e) => {
                            e.stopPropagation();
                            void handleDeleteSession(s.session_id);
                          }}
                        >
                          <IconTrash size={10} />
                        </button>
                      </div>
                    </div>
                    <div className="acp-sess-meta">
                      {s.delegated_by_live && (
                        <span className="acp-live-tag">语音协同</span>
                      )}
                      <span>{s.turn_count} 轮对话</span>
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          {/* Unified Single Input Composer + Compact Preset Footer */}
          <form
            className="acp-unified-composer"
            onSubmit={(e) => void handleSendPrompt(e)}
          >
            <div className="acp-followup-row">
              <input
                type="text"
                value={promptInput}
                disabled={dispatching || Boolean(sessionBusy)}
                onChange={(e) => setPromptInput(e.target.value)}
                placeholder={
                  activeSession
                    ? `在「${activeSession.title.slice(0, 14)}」继续追问...`
                    : `向「${currentProject?.name.split(/\s+/)[0] || "项目"}」发起新调研...`
                }
              />
              <button
                type="submit"
                className="btn-aurora-action aurora-sheath acp-send-mini"
                disabled={
                  !promptInput.trim() || dispatching || Boolean(sessionBusy)
                }
              >
                <IconArrowUp size={12} />
              </button>
            </div>

            <div className="acp-composer-foot">
              <div className="lm-seg acp-preset-seg">
                <button
                  type="button"
                  className={preset === "default" ? "is-active" : ""}
                  onClick={() => setPreset("default")}
                >
                  默认
                </button>
                <button
                  type="button"
                  className={preset === "fast" ? "is-active" : ""}
                  onClick={() => setPreset("fast")}
                >
                  ⚡快查
                </button>
                <button
                  type="button"
                  className={preset === "deep" ? "is-active" : ""}
                  onClick={() => setPreset("deep")}
                >
                  🧠深研
                </button>
              </div>
              <button
                type="button"
                className={`acp-chip-toggle ${attachScreenCtx ? "is-on" : ""}`}
                onClick={() => setAttachScreenCtx((v) => !v)}
                title="本次提问附带当前屏幕网页地址/划词或活动窗口标题"
              >
                📎 屏幕焦点
              </button>
            </div>
          </form>
        </div>
      )}
    </div>
  );
}
