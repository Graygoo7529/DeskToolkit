import { useEffect, useId, useRef, useState } from "react";
import { AuroraButton, LuminousSwitch, PointerSortable, Segmented } from "@desktoolkit/ui";
import Icon, { type IconName } from "../Icons";
import Modal from "../Modal";
import { errorText, uid } from "../model";
import {
  browseLaunchTarget,
  desktop,
  detectPathKind,
  launchResource,
  type LaunchItemPayload,
  type LaunchKind,
  type ShellKind,
} from "../storage";

export interface LaunchRow extends LaunchItemPayload {
  id: string;
}

const KIND_META: Record<LaunchKind, { label: string; icon: IconName; hue: string; placeholder: string }> = {
  folder: { label: "文件夹", icon: "folder", hue: "#60a5fa", placeholder: "例如 D:\\project\\DeskToolkit" },
  app: { label: "应用程序", icon: "rocket", hue: "#a78bfa", placeholder: "例如 C:\\Program Files\\...\\Code.exe" },
  file: { label: "文档文件", icon: "file", hue: "#38bdf8", placeholder: "例如 D:\\notes\\实验提纲.pdf" },
  web: { label: "网页链接", icon: "globe", hue: "#2dd4bf", placeholder: "例如 https://github.com/..." },
  command: { label: "终端命令", icon: "terminal", hue: "#34d399", placeholder: "支持多行命令，按行顺序执行…" },
};

function escapeField(val: string): string {
  return val.replace(/\\/g, "\\\\").replace(/\|/g, "\\|").replace(/\r?\n/g, "\\n");
}

function unescapeField(val: string): string {
  let out = "";
  for (let i = 0; i < val.length; i++) {
    if (val[i] === "\\" && i + 1 < val.length) {
      const next = val[i + 1];
      if (next === "n") out += "\n";
      else if (next === "|") out += "|";
      else if (next === "\\") out += "\\";
      else out += next;
      i++;
    } else {
      out += val[i];
    }
  }
  return out;
}

function splitEscapedPipe(line: string): string[] {
  const parts: string[] = [];
  let cur = "";
  for (let i = 0; i < line.length; i++) {
    if (line[i] === "\\" && i + 1 < line.length) {
      cur += line[i] + line[i + 1];
      i++;
    } else if (line[i] === "|") {
      parts.push(cur.trim());
      cur = "";
    } else {
      cur += line[i];
    }
  }
  parts.push(cur.trim());
  return parts;
}

export function parseLaunchItems(text: string, prevIds?: LaunchRow[]): LaunchRow[] {
  if (!text.trim()) return [];
  const used = new Set<string>();
  const rows: LaunchRow[] = [];

  const lines = text.split(/\r?\n/);
  lines.forEach((rawLine, idx) => {
    const trimmed = rawLine.trim();
    if (!trimmed) return;
    const body = trimmed.replace(/^[-*+]\s+/, "");
    const parts = splitEscapedPipe(body);
    const rawKind = (parts[0] || "").toLowerCase();
    const kind: LaunchKind =
      rawKind === "folder" || rawKind === "app" || rawKind === "file" || rawKind === "web" || rawKind === "command"
        ? rawKind
        : /^https?:\/\//i.test(body)
          ? "web"
          : "command";

    let name = "";
    let path = "";
    let extra = "";
    if (parts.length >= 3) {
      name = unescapeField(parts[1]);
      path = unescapeField(parts[2]);
      extra = parts[3] ? unescapeField(parts[3]) : "";
    } else if (parts.length === 2) {
      name = unescapeField(parts[0]);
      path = unescapeField(parts[1]);
    } else {
      path = unescapeField(body);
      name = path.split(/[\\/]/).filter(Boolean).pop() || "启动项";
    }

    let args = "";
    let shell: ShellKind = "cmd";
    let keepOpen = true;
    let loadProfile = false;

    if (kind === "command") {
      const tokens = extra
        .split(",")
        .map((s) => s.trim().toLowerCase())
        .filter(Boolean);
      if (tokens.includes("powershell") || tokens.includes("ps1")) shell = "powershell";
      if (tokens.includes("close") || tokens.includes("exit")) keepOpen = false;
      if (tokens.includes("profile")) loadProfile = true;
    } else if (kind === "app") {
      args = extra;
    }

    // Reconcile stable ID with previous list so drag/edit focus stays smooth
    let id = "";
    const candidateBySlot = prevIds?.[idx];
    if (candidateBySlot && !used.has(candidateBySlot.id) && candidateBySlot.name === name && candidateBySlot.path === path) {
      id = candidateBySlot.id;
    } else {
      const matched = prevIds?.find((p) => !used.has(p.id) && p.kind === kind && p.name === name && p.path === path);
      id = matched ? matched.id : uid();
    }
    used.add(id);

    rows.push({
      id,
      kind,
      name: name || KIND_META[kind].label,
      path,
      args,
      shell,
      keepOpen,
      loadProfile,
    });
  });

  return rows;
}

export function serializeLaunchItems(rows: LaunchRow[]): string {
  return rows
    .map((item) => {
      const base = `- ${item.kind} | ${escapeField(item.name.trim() || KIND_META[item.kind].label)} | ${escapeField(item.path.trim())}`;
      if (item.kind === "app" && item.args.trim()) {
        return `${base} | ${escapeField(item.args.trim())}`;
      }
      if (item.kind === "command") {
        const flags: string[] = [item.shell];
        flags.push(item.keepOpen ? "keep" : "close");
        if (item.loadProfile) flags.push("profile");
        return `${base} | ${flags.join(",")}`;
      }
      return base;
    })
    .join("\n");
}

function defaultNameFromPath(path: string, kind: LaunchKind): string {
  const trimmed = path.trim().replace(/[\\/]+$/, "");
  if (!trimmed) return KIND_META[kind].label;
  if (kind === "web") {
    try {
      const u = new URL(trimmed);
      return u.hostname.replace(/^www\./, "");
    } catch {
      return trimmed.slice(0, 28);
    }
  }
  if (kind === "command") {
    const firstLine = trimmed.split(/\r?\n/)[0]?.trim() || "";
    return firstLine.slice(0, 28) || "终端命令";
  }
  const base = trimmed.split(/[\\/]/).pop() || trimmed;
  return kind === "app" ? base.replace(/\.(exe|lnk|bat|cmd)$/i, "") : base;
}

export interface LaunchBlockProps {
  text: string;
  flags: Set<string>;
  onUpdateFlags: (next: Set<string>) => void;
  replace: (text: string, separate?: boolean) => void;
  remove: () => void;
}

export default function LaunchPaper({
  text,
  flags,
  onUpdateFlags,
  replace,
  remove,
}: LaunchBlockProps) {
  const blockId = useId();
  const prevRowsRef = useRef<LaunchRow[]>([]);
  const rows = parseLaunchItems(text, prevRowsRef.current);
  prevRowsRef.current = rows;

  const collapsed = flags.has("collapsed");
  const viewMode: "grid" | "list" = flags.has("list") ? "list" : "grid";

  const [editing, setEditing] = useState<LaunchRow | "new" | null>(null);
  const [dropActive, setDropActive] = useState(false);
  const [statusMsg, setStatusMsg] = useState("");
  const [launchingId, setLaunchingId] = useState<string | null>(null);

  // Modal draft fields
  const [kind, setKind] = useState<LaunchKind>("folder");
  const [name, setName] = useState("");
  const [targetPath, setTargetPath] = useState("");
  const [args, setArgs] = useState("");
  const [shell, setShell] = useState<ShellKind>("powershell");
  const [keepOpen, setKeepOpen] = useState(true);
  const [loadProfile, setLoadProfile] = useState(false);

  const commit = (next: LaunchRow[]) => {
    prevRowsRef.current = next;
    replace(serializeLaunchItems(next), true);
  };

  const openEditor = (row: LaunchRow | "new") => {
    if (row === "new") {
      setKind("folder");
      setName("");
      setTargetPath("");
      setArgs("");
      setShell("powershell");
      setKeepOpen(true);
      setLoadProfile(false);
    } else {
      setKind(row.kind);
      setName(row.name);
      setTargetPath(row.path);
      setArgs(row.args);
      setShell(row.shell);
      setKeepOpen(row.keepOpen);
      setLoadProfile(row.loadProfile);
    }
    setEditing(row);
  };

  const flashStatus = (msg: string) => {
    setStatusMsg(msg);
    window.setTimeout(() => setStatusMsg((cur) => (cur === msg ? "" : cur)), 2400);
  };

  const appendPaths = async (paths: string[]) => {
    const valid = paths.map((p) => p.trim()).filter(Boolean);
    if (!valid.length) return;
    const added: LaunchRow[] = [];
    for (const p of valid) {
      const inferred = /^https?:\/\//i.test(p) ? "web" : await detectPathKind(p);
      added.push({
        id: uid(),
        kind: inferred,
        name: defaultNameFromPath(p, inferred),
        path: p,
        args: "",
        shell: "cmd",
        keepOpen: true,
        loadProfile: false,
      });
    }
    commit([...prevRowsRef.current, ...added]);
    flashStatus(`已拖入 ${added.length} 个启动项`);
  };

  // Receive external Tauri file-drop events routed to this LaunchPaper
  useEffect(() => {
    const onExternalDrop = (event: Event) => {
      const detail = (event as CustomEvent<{ targetBlockId: string | null; paths: string[] }>).detail;
      if (!detail?.paths?.length) return;
      if (detail.targetBlockId === blockId) {
        setDropActive(false);
        void appendPaths(detail.paths);
      }
    };
    const onExternalHover = (event: Event) => {
      const detail = (event as CustomEvent<{ targetBlockId: string | null }>).detail;
      setDropActive(detail?.targetBlockId === blockId);
    };
    window.addEventListener("desktodo:launch-drop", onExternalDrop);
    window.addEventListener("desktodo:launch-hover", onExternalHover);
    return () => {
      window.removeEventListener("desktodo:launch-drop", onExternalDrop);
      window.removeEventListener("desktodo:launch-hover", onExternalHover);
    };
  }, [blockId]);

  const toggleFlag = (flag: string, enabled: boolean) => {
    const next = new Set(flags);
    if (enabled) next.add(flag);
    else next.delete(flag);
    onUpdateFlags(next);
  };

  const handleLaunch = async (item: LaunchRow) => {
    setLaunchingId(item.id);
    try {
      await launchResource(item);
      flashStatus(`已启动：${item.name}`);
    } catch (e) {
      flashStatus(`启动失败：${errorText(e)}`);
    } finally {
      window.setTimeout(() => setLaunchingId((cur) => (cur === item.id ? null : cur)), 360);
    }
  };

  const handleSaveModal = () => {
    const trimmedPath = targetPath.trim();
    if (!trimmedPath) return;
    const finalName = name.trim() || defaultNameFromPath(trimmedPath, kind);
    const entry: LaunchRow = {
      id: editing === "new" || !editing ? uid() : editing.id,
      kind,
      name: finalName,
      path: trimmedPath,
      args: kind === "app" ? args.trim() : "",
      shell: kind === "command" ? shell : "cmd",
      keepOpen: kind === "command" ? keepOpen : true,
      loadProfile: kind === "command" ? loadProfile : false,
    };
    if (editing === "new" || !editing) {
      commit([...rows, entry]);
    } else {
      commit(rows.map((r) => (r.id === entry.id ? entry : r)));
    }
    setEditing(null);
  };

  return (
    <section
      className={`launch-paper ${collapsed ? "is-collapsed" : ""} ${dropActive ? "is-drop-target aurora-sheath" : ""}`.trim()}
      aria-label="启动台"
      data-launch-block-id={blockId}
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes("Files") || e.dataTransfer.types.includes("text/uri-list")) {
          e.preventDefault();
          setDropActive(true);
        }
      }}
      onDragLeave={() => setDropActive(false)}
      onDrop={(e) => {
        setDropActive(false);
        const uri = e.dataTransfer.getData("text/uri-list") || "";
        if (uri && /^https?:\/\//i.test(uri.trim())) {
          e.preventDefault();
          void appendPaths([uri.trim()]);
          return;
        }
        if (e.dataTransfer.files?.length) {
          e.preventDefault();
          const extracted = Array.from(e.dataTransfer.files)
            .map((f) => (f as File & { path?: string }).path || f.name)
            .filter(Boolean);
          void appendPaths(extracted);
        }
      }}
    >
      <header className="paper-head launch-head">
        <button
          type="button"
          className="paper-collapse-btn"
          aria-label={collapsed ? "展开启动台" : "折叠启动台"}
          aria-expanded={!collapsed}
          title={collapsed ? "展开启动台" : "折叠启动台"}
          onClick={() => toggleFlag("collapsed", !collapsed)}
        >
          <span className={`chevron-rot ${collapsed ? "" : "is-open"}`}>
            <Icon name="chevron" size={13} />
          </span>
        </button>
        <span className="paper-glyph launch-glyph">⚡</span>
        <strong>启动台</strong>
        <span className="paper-count tabular-nums">{rows.length} 项</span>
        {statusMsg && <span className="launch-status-msg" role="status">{statusMsg}</span>}

        <div className="paper-actions">
          {!collapsed && rows.length > 0 && (
            <button
              type="button"
              className="launch-view-toggle"
              aria-label={viewMode === "grid" ? "切换为列表视图" : "切换为卡片视图"}
              title={viewMode === "grid" ? "切换为紧凑列表" : "切换为双列卡片"}
              onClick={() => toggleFlag("list", viewMode === "grid")}
            >
              <Icon name={viewMode === "grid" ? "list" : "grid"} size={13} />
            </button>
          )}
          <button
            type="button"
            className="launch-add-head"
            aria-label="添加启动项"
            onClick={() => {
              if (collapsed) toggleFlag("collapsed", false);
              openEditor("new");
            }}
          >
            ＋ 添加
          </button>
          <button
            type="button"
            title="删除启动台（可撤销）"
            aria-label="删除启动台"
            onClick={remove}
          >
            ×
          </button>
        </div>
      </header>

      {!collapsed && (
        <div className="launch-body">
          {rows.length === 0 ? (
            <div className="launch-empty" onClick={() => openEditor("new")} role="button" tabIndex={0}
              onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); openEditor("new"); } }}>
              <span className="launch-empty-icon">⚡</span>
              <div>
                <strong>拖入文件夹、应用程序或文档，或点击添加</strong>
                <small>支持目录、软件快捷方式、参考网页及多行 PowerShell / CMD 命令单击启动</small>
              </div>
            </div>
          ) : (
            <PointerSortable
              items={rows}
              getKey={(r) => r.id}
              label={(r) => r.name}
              layout={viewMode === "grid" ? "grid" : "vertical"}
              className={`launch-items ${viewMode === "grid" ? "is-grid" : "is-list"}`}
              onReorder={(ids) => {
                const map = new Map(rows.map((r) => [r.id, r]));
                commit(ids.map((id) => map.get(id)!).filter(Boolean));
              }}
              render={(item) => {
                const meta = KIND_META[item.kind];
                const launching = launchingId === item.id;
                const badge =
                  item.kind === "command"
                    ? `${meta.label} · ${item.shell === "powershell" ? "PS" : "CMD"}`
                    : meta.label;

                return (
                  <div
                    data-drag-surface
                    className={`launch-card aurora-sheath-hover ${launching ? "is-launching" : ""}`}
                  >
                    <button
                      type="button"
                      data-drag-surface
                      className="launch-card-trigger"
                      aria-label={`启动 ${item.name}`}
                      title={`点击启动：${item.path}`}
                      onClick={() => void handleLaunch(item)}
                    >
                      <span
                        className="launch-kind-box"
                        style={{ "--kind-hue": meta.hue } as React.CSSProperties}
                      >
                        <Icon name={meta.icon} size={15} />
                      </span>
                      <span className="launch-card-copy">
                        <span className="launch-card-title-row">
                          <strong>{item.name}</strong>
                          <em className="launch-kind-pill">{badge}</em>
                        </span>
                        <small className="launch-card-path">{item.path.replace(/\r?\n/g, "  ↵  ")}</small>
                      </span>
                    </button>

                    <div className="launch-card-tools">
                      <button
                        type="button"
                        aria-label={`编辑启动项 ${item.name}`}
                        title="编辑"
                        onClick={(e) => {
                          e.stopPropagation();
                          openEditor(item);
                        }}
                      >
                        <Icon name="edit" size={12.5} />
                      </button>
                      <button
                        type="button"
                        className="is-danger"
                        aria-label={`删除启动项 ${item.name}`}
                        title="移除"
                        onClick={(e) => {
                          e.stopPropagation();
                          commit(rows.filter((r) => r.id !== item.id));
                        }}
                      >
                        ×
                      </button>
                    </div>
                  </div>
                );
              }}
            />
          )}
        </div>
      )}

      {editing && (
        <Modal
          title={editing === "new" ? "添加启动项" : `编辑「${editing.name}」`}
          onClose={() => setEditing(null)}
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              handleSaveModal();
            }}
          >
            <div className="field">
              <span>资源类型</span>
              <Segmented
                ariaLabel="启动项类型"
                value={kind}
                onChange={(next) => setKind(next)}
                options={[
                  { value: "folder", label: "文件夹" },
                  { value: "app", label: "应用" },
                  { value: "file", label: "文档" },
                  { value: "web", label: "网页" },
                  { value: "command", label: "命令" },
                ]}
              />
            </div>

            <label className="field">
              <span>显示名称（留空自动提取）</span>
              <input
                aria-label="启动项名称"
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder="例如 实验代码仓库 / 启动环境"
              />
            </label>

            {kind === "command" ? (
              <>
                <label className="field">
                  <span>终端命令内容（支持多行顺序执行）</span>
                  <textarea
                    aria-label="终端命令内容"
                    className="launch-cmd-textarea"
                    rows={4}
                    value={targetPath}
                    onChange={(e) => setTargetPath(e.target.value)}
                    placeholder={KIND_META.command.placeholder}
                    spellCheck={false}
                  />
                </label>
                <div className="launch-cmd-options">
                  <div className="launch-cmd-shell">
                    <span>终端环境</span>
                    <Segmented
                      ariaLabel="终端类型"
                      value={shell}
                      onChange={setShell}
                      options={[
                        { value: "powershell", label: "PowerShell" },
                        { value: "cmd", label: "CMD" },
                      ]}
                    />
                  </div>
                  <label className="launch-switch-row">
                    <span>执行后保持终端窗口打开</span>
                    <LuminousSwitch checked={keepOpen} onChange={setKeepOpen} label="保持终端窗口打开" />
                  </label>
                  {shell === "powershell" && (
                    <label className="launch-switch-row">
                      <span>加载 PowerShell Profile</span>
                      <LuminousSwitch checked={loadProfile} onChange={setLoadProfile} label="加载 PowerShell Profile" />
                    </label>
                  )}
                </div>
              </>
            ) : (
              <label className="field">
                <span>{kind === "web" ? "网页 URL" : "目标路径"}</span>
                <div className="input-with-button">
                  <input
                    aria-label="启动目标路径"
                    value={targetPath}
                    onChange={(e) => setTargetPath(e.target.value)}
                    placeholder={KIND_META[kind].placeholder}
                  />
                  {desktop && (kind === "folder" || kind === "app" || kind === "file") && (
                    <button
                      type="button"
                      className="button"
                      onClick={async () => {
                        const picked = await browseLaunchTarget(kind);
                        if (picked) {
                          setTargetPath(picked);
                          if (!name.trim()) setName(defaultNameFromPath(picked, kind));
                        }
                      }}
                    >
                      浏览…
                    </button>
                  )}
                </div>
              </label>
            )}

            {kind === "app" && (
              <label className="field">
                <span>启动参数（可选）</span>
                <input
                  aria-label="启动参数"
                  value={args}
                  onChange={(e) => setArgs(e.target.value)}
                  placeholder='例如 "D:\project\workspace" --reuse-window'
                />
              </label>
            )}

            <div className="modal-actions">
              <button type="button" className="button" onClick={() => setEditing(null)}>
                取消
              </button>
              <AuroraButton
                type="submit"
                className="button primary"
                disabled={!targetPath.trim()}
              >
                保存启动项
              </AuroraButton>
            </div>
          </form>
        </Modal>
      )}
    </section>
  );
}
