import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ComponentType,
  type KeyboardEvent,
} from "react";
import type { JSONContent } from "@tiptap/core";
import CodeBlock from "@tiptap/extension-code-block";
import { Plugin, PluginKey } from "@tiptap/pm/state";
import { Decoration, DecorationSet } from "@tiptap/pm/view";
import type { Node as ProseMirrorNode } from "@tiptap/pm/model";
import {
  NodeViewWrapper,
  NodeViewContent,
  ReactNodeViewRenderer,
  type NodeViewProps,
} from "@tiptap/react";
import { closeHistory } from "@tiptap/pm/history";
import { PointerSortable, moveItem } from "@desktoolkit/ui";
import katex from "katex";
import Icon from "../Icons";
import { uid } from "../model";
import LaunchPaper from "./LaunchBlock";
import LinkPopover, { type LinkTarget } from "./LinkPopover";
import { CODE_LANGUAGES, tokenizeCode } from "./syntaxHighlight";

export type BlockProps = {
  text: string;
  flags: Set<string>;
  onUpdateFlags: (next: Set<string>) => void;
  replace: (text: string, separate?: boolean) => void;
  remove: () => void;
  undo: () => void;
  redo: () => void;
};

type BlockPlugin = {
  id: string;
  label: string;
  description: string;
  symbol: string;
  initial: string;
  View: ComponentType<BlockProps>;
};

export type TodoLine = { text: string; done: boolean; task: boolean };
type TodoRowItem = TodoLine & { id: string; rawIndex: number };

export function parseTodos(text: string): TodoLine[] {
  if (!text) return [];
  return text.split("\n").map((line) => {
    const match = line.match(/^\s*[-*+]\s+\[([ xX])\](?:[ \t](.*))?$/);
    return match
      ? { task: true, done: match[1].toLowerCase() === "x", text: match[2] || "" }
      : { task: false, done: false, text: line };
  });
}

const serializeTodos = (rows: TodoLine[]) =>
  rows
    .map((row) =>
      row.task ? "- [" + (row.done ? "x" : " ") + "] " + row.text : row.text,
    )
    .join("\n");

const URL_IN_TEXT_RE = /https?:\/\/[^\s<>)"'`]+/i;

function extractFirstUrl(text: string): string | null {
  const m = URL_IN_TEXT_RE.exec(text);
  if (!m) return null;
  // Strip trailing punctuation like Chinese comma/period or closing parens
  return m[0].replace(/[，。；：！？、.,;:!?]+$/, "");
}

/**
 * IME-safe, auto-wrapping single/multi-line textarea for Todo rows.
 *
 * Keeps browser IME composition buffer & caret selection 100% isolated from
 * ProseMirror transactions until `compositionend`, eliminating `' ` syllable
 * leaks, double-bracket `（（））` glitches, and end-of-line caret jumps.
 */
function ImeSafeTextarea({
  value,
  ariaLabel,
  placeholder,
  inputRef,
  onCommit,
  onKeyDown,
  onPasteMultiLine,
}: {
  value: string;
  ariaLabel: string;
  placeholder: string;
  inputRef: (el: HTMLTextAreaElement | null) => void;
  onCommit: (next: string) => void;
  onKeyDown: (event: KeyboardEvent<HTMLTextAreaElement>) => void;
  onPasteMultiLine: (lines: string[]) => void;
}) {
  const [draft, setDraft] = useState(value);
  const composingRef = useRef(false);
  const lastCommittedRef = useRef(value);
  const elRef = useRef<HTMLTextAreaElement | null>(null);

  // Sync only external changes (e.g. Undo / Redo / Clear Completed) when not composing
  useEffect(() => {
    if (!composingRef.current && value !== lastCommittedRef.current) {
      lastCommittedRef.current = value;
      setDraft(value);
    }
  }, [value]);

  const adjustHeight = () => {
    const el = elRef.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = `${Math.max(24, el.scrollHeight)}px`;
  };

  useLayoutEffect(() => {
    adjustHeight();
  }, [draft]);

  useEffect(() => {
    const el = elRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    let prevWidth = el.clientWidth;
    const ro = new ResizeObserver(() => {
      if (el.clientWidth !== prevWidth) {
        prevWidth = el.clientWidth;
        adjustHeight();
      }
    });
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  return (
    <textarea
      ref={(node) => {
        elRef.current = node;
        inputRef(node);
      }}
      rows={1}
      className="task-text"
      aria-label={ariaLabel}
      placeholder={placeholder}
      value={draft}
      spellCheck={false}
      onCompositionStart={() => {
        composingRef.current = true;
      }}
      onCompositionEnd={(event) => {
        composingRef.current = false;
        // Strip newlines to preserve single-line GFM task contract
        const raw = event.currentTarget.value;
        const clean = raw.replace(/[\r\n]+/g, " ");
        setDraft(clean);
        if (clean !== lastCommittedRef.current) {
          lastCommittedRef.current = clean;
          onCommit(clean);
        }
      }}
      onChange={(event) => {
        const raw = event.target.value;
        const nativeComposing =
          composingRef.current ||
          Boolean((event.nativeEvent as InputEvent).isComposing);
        if (nativeComposing) {
          setDraft(raw);
          return;
        }
        const clean = raw.replace(/[\r\n]+/g, " ");
        setDraft(clean);
        if (clean !== lastCommittedRef.current) {
          lastCommittedRef.current = clean;
          onCommit(clean);
        }
      }}
      onKeyDown={(event) => {
        if (composingRef.current || event.nativeEvent.isComposing) return;
        onKeyDown(event);
      }}
      onPaste={(event) => {
        if (composingRef.current) return;
        const pasted = event.clipboardData.getData("text/plain");
        if (!/[\r\n]/.test(pasted)) return;
        event.preventDefault();
        const input = event.currentTarget;
        const start = input.selectionStart ?? draft.length;
        const end = input.selectionEnd ?? draft.length;
        const merged = draft.slice(0, start) + pasted + draft.slice(end);
        const lines = merged.replace(/\r/g, "").split("\n");
        onPasteMultiLine(lines);
      }}
    />
  );
}

function TodoPaper({
  text,
  flags,
  onUpdateFlags,
  replace,
  remove,
  undo,
  redo,
}: BlockProps) {
  const parsed = parseTodos(text);
  const prevItemsRef = useRef<{ id: string; text: string; task: boolean }[]>([]);
  const inputsById = useRef<Map<string, HTMLTextAreaElement>>(new Map());
  const [linkTarget, setLinkTarget] = useState<LinkTarget | null>(null);
  const linkCloseTimer = useRef<number | null>(null);

  const collapsed = flags.has("collapsed");
  const hideCompleted = flags.has("hide-done");

  // Reconcile stable row IDs across edits/reorders so focus & IME state never jump
  const rowItems: TodoRowItem[] = useMemo(() => {
    const prev = prevItemsRef.current;
    const used = new Set<string>();
    const next = parsed.map((row, idx) => {
      let id = "";
      const sameSlot = prev[idx];
      if (sameSlot && !used.has(sameSlot.id) && sameSlot.task === row.task) {
        if (sameSlot.text === row.text || parsed.length === prev.length) {
          id = sameSlot.id;
        }
      }
      if (!id) {
        const found = prev.find(
          (p) => !used.has(p.id) && p.task === row.task && p.text === row.text,
        );
        id = found ? found.id : uid();
      }
      used.add(id);
      return { ...row, id, rawIndex: idx };
    });
    prevItemsRef.current = next.map((r) => ({ id: r.id, text: r.text, task: r.task }));
    return next;
  }, [text]);

  const tasks = rowItems.filter((r) => r.task);
  const doneCount = tasks.filter((r) => r.done).length;
  const visibleItems = hideCompleted
    ? rowItems.filter((r) => !(r.task && r.done))
    : rowItems;

  const toggleFlag = (flag: string, enabled: boolean) => {
    const next = new Set(flags);
    if (enabled) next.add(flag);
    else next.delete(flag);
    onUpdateFlags(next);
  };

  const commitRows = (
    next: { id: string; text: string; done: boolean; task: boolean }[],
    separate = false,
  ) => {
    prevItemsRef.current = next.map((r) => ({ id: r.id, text: r.text, task: r.task }));
    replace(serializeTodos(next), separate);
  };

  const focusId = (id: string | undefined) => {
    if (!id) return;
    requestAnimationFrame(() => {
      const el = inputsById.current.get(id);
      if (el) {
        el.focus();
      }
    });
  };

  const addAfter = (rawIndex = rowItems.length - 1) => {
    const newId = uid();
    const next = [...rowItems];
    next.splice(rawIndex + 1, 0, {
      id: newId,
      rawIndex: rawIndex + 1,
      task: true,
      done: false,
      text: "",
    });
    commitRows(next, true);
    focusId(newId);
  };

  const editRow = (id: string, value: string) => {
    commitRows(rowItems.map((r) => (r.id === id ? { ...r, text: value } : r)));
  };

  const eraseRow = (id: string) => {
    const visIdx = visibleItems.findIndex((r) => r.id === id);
    const fallbackTarget =
      visibleItems[Math.max(0, visIdx - 1)]?.id ?? visibleItems[visIdx + 1]?.id;
    commitRows(
      rowItems.filter((r) => r.id !== id),
      true,
    );
    if (fallbackTarget && fallbackTarget !== id) focusId(fallbackTarget);
  };

  const reorderVisible = (orderedVisibleIds: string[]) => {
    if (!hideCompleted) {
      const byId = new Map(rowItems.map((r) => [r.id, r]));
      const reordered = orderedVisibleIds
        .map((id) => byId.get(id)!)
        .filter(Boolean);
      if (reordered.length === rowItems.length) {
        commitRows(reordered, true);
      }
      return;
    }
    // Reorder only the visible subset in-place while preserving hidden completed positions
    const visibleSet = new Set(orderedVisibleIds);
    const byId = new Map(rowItems.map((r) => [r.id, r]));
    let cursor = 0;
    const merged = rowItems.map((r) =>
      visibleSet.has(r.id) ? byId.get(orderedVisibleIds[cursor++])! : r,
    );
    commitRows(merged, true);
  };

  const handleKeys = (
    event: KeyboardEvent<HTMLTextAreaElement>,
    item: TodoRowItem,
  ) => {
    if (event.nativeEvent.isComposing) return;
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "z") {
      event.preventDefault();
      event.stopPropagation();
      if (event.shiftKey) redo();
      else undo();
      return;
    }
    if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "y") {
      event.preventDefault();
      event.stopPropagation();
      redo();
      return;
    }
    // Alt + ArrowUp/Down reorders the active todo row while keeping caret focused
    if (event.altKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      event.stopPropagation();
      const visIds = visibleItems.map((r) => r.id);
      const curIdx = visIds.indexOf(item.id);
      const otherId = visIds[curIdx + (event.key === "ArrowUp" ? -1 : 1)];
      if (otherId) {
        reorderVisible(moveItem(visIds, item.id, otherId));
        focusId(item.id);
      }
      return;
    }
    if (event.key === "Enter" && !event.shiftKey) {
      event.preventDefault();
      addAfter(item.rawIndex);
      return;
    }
    if (event.key === "Backspace" && !item.text) {
      event.preventDefault();
      eraseRow(item.id);
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const taskVis = visibleItems.filter((r) => r.task);
      const curTaskIdx = taskVis.findIndex((r) => r.id === item.id);
      const nextTask = taskVis[curTaskIdx + (event.key === "ArrowDown" ? 1 : -1)];
      if (nextTask) {
        event.preventDefault();
        focusId(nextTask.id);
      }
    }
  };

  const openLinkCard = (url: string, buttonEl: HTMLElement) => {
    if (linkCloseTimer.current !== null) {
      window.clearTimeout(linkCloseTimer.current);
      linkCloseTimer.current = null;
    }
    const r = buttonEl.getBoundingClientRect();
    setLinkTarget({
      url,
      rect: { left: r.left, top: r.top, bottom: r.bottom, width: r.width },
    });
  };

  const scheduleCloseLink = () => {
    if (linkCloseTimer.current !== null) window.clearTimeout(linkCloseTimer.current);
    linkCloseTimer.current = window.setTimeout(() => {
      setLinkTarget(null);
      linkCloseTimer.current = null;
    }, 220);
  };

  return (
    <section
      className={`todo-paper ${collapsed ? "is-collapsed" : ""}`.trim()}
      aria-label="待办纸"
    >
      <header className="paper-head">
        <button
          type="button"
          className="paper-collapse-btn"
          aria-label={collapsed ? "展开待办纸" : "折叠待办纸"}
          aria-expanded={!collapsed}
          title={collapsed ? "展开待办纸" : "折叠待办纸"}
          onClick={() => toggleFlag("collapsed", !collapsed)}
        >
          <span className={`chevron-rot ${collapsed ? "" : "is-open"}`}>
            <Icon name="chevron" size={13} />
          </span>
        </button>
        <span className="paper-glyph">✓</span>
        <strong>待办纸</strong>
        <span className="paper-count tabular-nums">
          {doneCount} / {tasks.length}
        </span>

        <div className="paper-actions">
          {!collapsed && doneCount > 0 && (
            <button
              type="button"
              className="paper-fold-done"
              onClick={() => toggleFlag("hide-done", !hideCompleted)}
            >
              {hideCompleted ? `展开已完成 (${doneCount})` : "收起已完成"}
            </button>
          )}
          <button
            type="button"
            disabled={!doneCount}
            onClick={() => {
              if (hideCompleted) toggleFlag("hide-done", false);
              commitRows(
                rowItems.filter((row) => !(row.task && row.done)),
                true,
              );
            }}
          >
            清除已完成
          </button>
          <button
            type="button"
            title="删除待办纸（可撤销）"
            aria-label="删除待办纸"
            onClick={remove}
          >
            ×
          </button>
        </div>
      </header>

      <div className="paper-progress">
        <i
          style={{
            width: tasks.length ? (doneCount / tasks.length) * 100 + "%" : "0%",
          }}
        />
      </div>

      {!collapsed && (
        <>
          <PointerSortable
            items={visibleItems}
            getKey={(r) => r.id}
            label={(r) => r.text || "空白待办"}
            className="paper-rows"
            layout="vertical"
            handleOnly={true}
            onReorder={reorderVisible}
            render={(row) => {
              const displayNumber = row.rawIndex + 1;
              if (!row.task) {
                return (
                  <div className="paper-annotation">
                    <span
                      data-drag-handle
                      className="todo-drag-handle"
                      title="按住拖动顺序"
                    >
                      ⋮⋮
                    </span>
                    <span>{row.text || "\u00a0"}</span>
                  </div>
                );
              }
              const inlineUrl = extractFirstUrl(row.text);

              return (
                <div className={"paper-row" + (row.done ? " completed" : "")}>
                  <span
                    data-drag-handle
                    className="todo-drag-handle"
                    aria-hidden="true"
                    title="拖动调整待办顺序（或按 Alt + ↑/↓）"
                  >
                    <svg width="10" height="14" viewBox="0 0 10 14" fill="currentColor">
                      <circle cx="3" cy="3" r="1.1" />
                      <circle cx="7" cy="3" r="1.1" />
                      <circle cx="3" cy="7" r="1.1" />
                      <circle cx="7" cy="7" r="1.1" />
                      <circle cx="3" cy="11" r="1.1" />
                      <circle cx="7" cy="11" r="1.1" />
                    </svg>
                  </span>

                  <input
                    type="checkbox"
                    aria-label={"完成待办 " + displayNumber}
                    checked={row.done}
                    onChange={() =>
                      commitRows(
                        rowItems.map((r) =>
                          r.id === row.id ? { ...r, done: !r.done } : r,
                        ),
                        true,
                      )
                    }
                  />

                  <ImeSafeTextarea
                    value={row.text}
                    ariaLabel={"待办内容 " + displayNumber}
                    placeholder="写下下一步…"
                    inputRef={(el) => {
                      if (el) inputsById.current.set(row.id, el);
                      else inputsById.current.delete(row.id);
                    }}
                    onCommit={(val) => editRow(row.id, val)}
                    onKeyDown={(ev) => handleKeys(ev, row)}
                    onPasteMultiLine={(lines) => {
                      const inserted = lines.map((line, i) => ({
                        id: i === 0 ? row.id : uid(),
                        rawIndex: row.rawIndex + i,
                        task: true,
                        done: i === 0 ? row.done : false,
                        text: line,
                      }));
                      const next = [...rowItems];
                      next.splice(row.rawIndex, 1, ...inserted);
                      commitRows(next, true);
                      focusId(inserted[inserted.length - 1]?.id);
                    }}
                  />

                  {inlineUrl && (
                    <button
                      type="button"
                      className="todo-link-chip"
                      aria-label={"查看链接 " + inlineUrl}
                      onMouseEnter={(e) => openLinkCard(inlineUrl, e.currentTarget)}
                      onMouseLeave={scheduleCloseLink}
                      onClick={(e) => {
                        if (e.ctrlKey || e.metaKey) {
                          void import("../storage").then(({ openExternalLink }) =>
                            openExternalLink(inlineUrl),
                          );
                          return;
                        }
                        openLinkCard(inlineUrl, e.currentTarget);
                      }}
                    >
                      <Icon name="link" size={11.5} />
                    </button>
                  )}

                  <button
                    type="button"
                    className="row-delete"
                    aria-label={"删除待办 " + displayNumber}
                    onClick={() => eraseRow(row.id)}
                  >
                    ×
                  </button>
                </div>
              );
            }}
          />

          {hideCompleted && doneCount > 0 && (
            <button
              type="button"
              className="paper-hidden-banner"
              onClick={() => toggleFlag("hide-done", false)}
            >
              已收起 {doneCount} 项已完成事项 · 点击展开
            </button>
          )}

          <button type="button" className="paper-add" onClick={() => addAfter()}>
            <span>＋</span> 添加待办 <kbd>Enter</kbd>
          </button>
        </>
      )}

      {linkTarget && (
        <LinkPopover
          target={linkTarget}
          onMouseEnter={() => {
            if (linkCloseTimer.current !== null) {
              window.clearTimeout(linkCloseTimer.current);
              linkCloseTimer.current = null;
            }
          }}
          onMouseLeave={scheduleCloseLink}
          onClose={() => setLinkTarget(null)}
        />
      )}
    </section>
  );
}

function FormulaPaper({ text, replace, remove, undo, redo }: BlockProps) {
  const html = useMemo(
    () =>
      katex.renderToString(text || "\\quad", {
        displayMode: true,
        throwOnError: false,
        trust: false,
        strict: "ignore",
      }),
    [text],
  );
  return (
    <section className="formula-paper" aria-label="公式块">
      <header className="paper-head">
        <span className="paper-glyph">ƒ</span>
        <strong>公式</strong>
        <button
          type="button"
          className="row-delete"
          aria-label="删除公式"
          onClick={remove}
        >
          ×
        </button>
      </header>
      <div className="formula-output" dangerouslySetInnerHTML={{ __html: html }} />
      <textarea
        aria-label="公式内容"
        value={text}
        onChange={(event) => replace(event.target.value)}
        spellCheck={false}
        rows={Math.min(6, Math.max(2, text.split("\n").length))}
        onKeyDown={(event) => {
          if (event.nativeEvent.isComposing) return;
          if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "z") {
            event.preventDefault();
            event.stopPropagation();
            if (event.shiftKey) redo();
            else undo();
          }
        }}
      />
    </section>
  );
}

function LaunchBlockAdapter(props: BlockProps) {
  return (
    <LaunchPaper
      text={props.text}
      flags={props.flags}
      onUpdateFlags={props.onUpdateFlags}
      replace={props.replace}
      remove={props.remove}
    />
  );
}

// Block extensions share the same clean Markdown fence storage contract & `/` slash menu.
export const blockPlugins: BlockPlugin[] = [
  {
    id: "todo",
    label: "待办纸",
    description: "记录、勾选、拖动排序与折叠下一步",
    symbol: "☑",
    initial: "- [ ] ",
    View: TodoPaper,
  },
  {
    id: "math",
    label: "公式",
    description: "输入 LaTeX，即时显示数学公式",
    symbol: "ƒx",
    initial: "E = mc^2",
    View: FormulaPaper,
  },
  {
    id: "launch",
    label: "启动台",
    description: "文件夹、应用、文档、网页与命令一键启动",
    symbol: "⚡",
    initial: "",
    View: LaunchBlockAdapter,
  },
];

export function blockContent(id: string): JSONContent[] {
  const plugin = blockPlugins.find((item) => item.id === id)!;
  return [
    {
      type: "codeBlock",
      attrs: { language: id },
      content: plugin.initial ? [{ type: "text", text: plugin.initial }] : [],
    },
    { type: "paragraph" },
  ];
}

function parseLanguageTokens(raw: string | undefined | null): {
  baseId: string;
  flags: Set<string>;
} {
  const parts = (raw || "").trim().split(/\s+/).filter(Boolean);
  return {
    baseId: parts[0] || "",
    flags: new Set(parts.slice(1)),
  };
}

function BlockView(props: NodeViewProps) {
  const { node, editor, getPos, updateAttributes, deleteNode } = props;
  const rawLang = (node.attrs.language as string | undefined) || "";
  const { baseId, flags } = parseLanguageTokens(rawLang);
  const plugin = blockPlugins.find((item) => item.id === baseId);
  const [copiedCode, setCopiedCode] = useState(false);

  const replace = (text: string, separate = false) => {
    const pos = getPos();
    if (pos === undefined) return;
    const current = editor.state.doc.nodeAt(pos);
    if (!current) return;
    let tr = editor.state.tr;
    if (separate) tr = closeHistory(tr);
    tr = tr.replaceWith(
      pos + 1,
      pos + 1 + current.content.size,
      text ? editor.schema.text(text) : [],
    );
    editor.view.dispatch(tr);
    if (separate) editor.view.dispatch(closeHistory(editor.state.tr));
  };

  const handleUpdateFlags = (nextFlags: Set<string>) => {
    const serialized = [baseId, ...Array.from(nextFlags)].filter(Boolean).join(" ");
    updateAttributes({ language: serialized });
  };

  const knownCodeLang = CODE_LANGUAGES.some((opt) => opt.value === baseId);

  return (
    <NodeViewWrapper
      className={"block-node" + (props.selected ? " selected-block" : "")}
    >
      {plugin ? (
        <>
          <div contentEditable={false} data-interactive-block="true">
            <plugin.View
              text={node.textContent}
              flags={flags}
              onUpdateFlags={handleUpdateFlags}
              replace={replace}
              remove={() => {
                editor.view.dispatch(closeHistory(editor.state.tr));
                deleteNode();
              }}
              undo={() => editor.commands.undo()}
              redo={() => editor.commands.redo()}
            />
          </div>
          <NodeViewContent style={{ display: "none" }} />
        </>
      ) : (
        <div className="ordinary-code">
          <div
            contentEditable={false}
            data-interactive-block="true"
            className="ordinary-code-head"
          >
            <select
              aria-label="代码语言"
              className="code-language-select"
              value={baseId}
              onChange={(e) => updateAttributes({ language: e.target.value })}
            >
              {!knownCodeLang && baseId !== "" && (
                <option value={baseId}>{baseId}</option>
              )}
              {CODE_LANGUAGES.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
            <button
              type="button"
              className={`code-copy-btn aurora-sheath-hover${copiedCode ? " is-copied" : ""}`}
              aria-label="复制代码块"
              title="复制代码内容"
              onClick={async () => {
                try {
                  await navigator.clipboard.writeText(node.textContent);
                  setCopiedCode(true);
                  window.setTimeout(() => setCopiedCode(false), 1500);
                } catch {
                  /* noop */
                }
              }}
            >
              <Icon name={copiedCode ? "check" : "copy"} size={12} />
              <span>{copiedCode ? "已复制" : "复制"}</span>
            </button>
          </div>
          <pre>
            <NodeViewContent />
          </pre>
        </div>
      )}
    </NodeViewWrapper>
  );
}

const CODE_HIGHLIGHT_KEY = new PluginKey("desktodoMutedMistHighlight");

function buildCodeDecorations(doc: ProseMirrorNode): DecorationSet {
  const decos: Decoration[] = [];
  const pluginIds = new Set(blockPlugins.map((p) => p.id));

  doc.descendants((node, pos) => {
    if (node.type.name !== "codeBlock") return true;
    const { baseId } = parseLanguageTokens(node.attrs.language as string | undefined);
    if (pluginIds.has(baseId)) return false;
    const text = node.textContent;
    if (!text) return false;
    const spans = tokenizeCode(text, baseId);
    const basePos = pos + 1;
    const maxPos = basePos + node.content.size;
    for (const span of spans) {
      const from = basePos + span.from;
      const to = Math.min(maxPos, basePos + span.to);
      if (to > from) {
        decos.push(Decoration.inline(from, to, { class: span.cls }));
      }
    }
    return false;
  });

  return DecorationSet.create(doc, decos);
}

export const InteractiveCodeBlock = CodeBlock.extend({
  addAttributes() {
    return {
      ...this.parent?.(),
      fenceStyle: {
        default: "fence",
      },
    };
  },
  addNodeView() {
    return ReactNodeViewRenderer(BlockView, {
      stopEvent: ({ event }) => {
        const target = event.target as HTMLElement | null;
        if (!target) return false;
        return Boolean(
          target.closest("[data-interactive-block]") &&
            !target.closest("[data-node-view-content]"),
        );
      },
    });
  },
  addProseMirrorPlugins() {
    return [
      ...(this.parent?.() ?? []),
      new Plugin({
        key: CODE_HIGHLIGHT_KEY,
        state: {
          init: (_, { doc }) => buildCodeDecorations(doc),
          apply: (tr, old) => (tr.docChanged ? buildCodeDecorations(tr.doc) : old),
        },
        props: {
          decorations(state) {
            return CODE_HIGHLIGHT_KEY.getState(state);
          },
        },
      }),
    ];
  },
  renderMarkdown(node) {
    const text = (node.content || []).map((child) => child.text || "").join("");
    const rawLang = (node.attrs?.language as string | undefined) || "";
    const { baseId } = parseLanguageTokens(rawLang);
    if (baseId === "math" && node.attrs?.fenceStyle === "dollar") {
      return `$$\n${text}\n$$`;
    }
    // A longer fence protects literal triple-backticks inside code or a todo/launch label.
    const longest = Math.max(
      2,
      ...(text.match(/`+/g) || []).map((run) => run.length),
    );
    const fence = "`".repeat(longest + 1);
    return fence + rawLang + "\n" + text + "\n" + fence;
  },
});
