import { useEffect, useMemo, useRef, useState, type RefObject } from "react";
import Icon from "../Icons";
import { extractMarkdownSections, type MarkdownSection } from "./markdownSections";

export default function FloatingOutline({
  markdown,
  sourceMode,
  scrollRef,
  pinned,
  onTogglePin,
  onNotify,
}: {
  markdown: string;
  sourceMode: boolean;
  scrollRef: RefObject<HTMLDivElement | null>;
  pinned: boolean;
  onTogglePin: () => void;
  onNotify: (msg: string) => void;
}) {
  const sections = useMemo(() => extractMarkdownSections(markdown), [markdown]);
  const [hovered, setHovered] = useState(false);
  const [activeId, setActiveId] = useState<string>("sec-0");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const closeTimer = useRef<number | null>(null);

  const minLevel = useMemo(
    () => (sections.length ? Math.min(...sections.map((s) => s.level)) : 1),
    [sections],
  );

  // Scroll-Spy tracking active section
  useEffect(() => {
    const container = scrollRef.current;
    if (!container || !sections.length) return;

    const updateActive = () => {
      if (sourceMode) {
        const textarea = container.querySelector("textarea.markdown-source");
        if (!textarea) return;
        const ratio =
          textarea.scrollHeight > textarea.clientHeight
            ? textarea.scrollTop / (textarea.scrollHeight - textarea.clientHeight)
            : 0;
        const approxOffset = ratio * markdown.length;
        let current = sections[0].id;
        for (const sec of sections) {
          if (sec.startOffset <= approxOffset + 80) current = sec.id;
          else break;
        }
        setActiveId(current);
        return;
      }

      const headings = Array.from(
        container.querySelectorAll<HTMLElement>(
          ".note-document h1, .note-document h2, .note-document h3, .note-document h4, .note-document h5, .note-document h6",
        ),
      );
      if (!headings.length) return;
      const containerTop = container.getBoundingClientRect().top;
      let chosenIdx = 0;
      for (let i = 0; i < headings.length && i < sections.length; i++) {
        const top = headings[i].getBoundingClientRect().top - containerTop;
        if (top <= 88) chosenIdx = i;
        else break;
      }
      setActiveId(sections[chosenIdx]?.id ?? sections[0].id);
    };

    updateActive();
    container.addEventListener("scroll", updateActive, { passive: true });
    return () => container.removeEventListener("scroll", updateActive);
  }, [markdown, scrollRef, sections, sourceMode]);

  useEffect(() => () => {
    if (closeTimer.current !== null) window.clearTimeout(closeTimer.current);
  }, []);

  if (!sections.length) return null;

  const openHover = () => {
    if (closeTimer.current !== null) {
      window.clearTimeout(closeTimer.current);
      closeTimer.current = null;
    }
    setHovered(true);
  };

  const leaveHover = () => {
    if (closeTimer.current !== null) window.clearTimeout(closeTimer.current);
    closeTimer.current = window.setTimeout(() => {
      setHovered(false);
      closeTimer.current = null;
    }, 210);
  };

  const jumpToSection = (sec: MarkdownSection) => {
    const container = scrollRef.current;
    if (!container) return;
    setActiveId(sec.id);

    if (sourceMode) {
      const textarea = container.querySelector<HTMLTextAreaElement>("textarea.markdown-source");
      if (textarea) {
        textarea.focus();
        textarea.setSelectionRange(sec.startOffset, sec.startOffset);
        const totalLines = Math.max(1, markdown.split("\n").length);
        const targetTop = Math.max(0, ((sec.startLine - 1) / totalLines) * textarea.scrollHeight - 36);
        textarea.scrollTo({ top: targetTop, behavior: "smooth" });
      }
      return;
    }

    const headings = Array.from(
      container.querySelectorAll<HTMLElement>(
        ".note-document h1, .note-document h2, .note-document h3, .note-document h4, .note-document h5, .note-document h6",
      ),
    );
    const targetEl = headings[sec.index];
    if (targetEl) {
      const containerRect = container.getBoundingClientRect();
      const targetRect = targetEl.getBoundingClientRect();
      const nextTop = container.scrollTop + (targetRect.top - containerRect.top) - 24;
      container.scrollTo({ top: Math.max(0, nextTop), behavior: "smooth" });
    }
  };

  const copySection = async (sec: MarkdownSection) => {
    try {
      await navigator.clipboard.writeText(sec.sectionMarkdown);
      setCopiedId(sec.id);
      onNotify(`已复制章节「${sec.title}」`);
      window.setTimeout(() => setCopiedId((prev) => (prev === sec.id ? null : prev)), 1400);
    } catch {
      onNotify("复制章节失败");
    }
  };

  const expanded = pinned || hovered;

  return (
    <aside
      aria-label="悬浮文档大纲"
      className={`floating-outline-host ${expanded ? "is-expanded" : "is-rail"}`}
      onMouseEnter={openHover}
      onMouseLeave={leaveHover}
    >
      {/* Ultra-light resting tick-mark scale on the right margin */}
      <div className="outline-tick-rail" aria-hidden={expanded}>
        {sections.slice(0, 18).map((sec) => {
          const depth = Math.min(3, sec.level - minLevel);
          const active = sec.id === activeId;
          return (
            <button
              key={sec.id}
              type="button"
              tabIndex={-1}
              title={sec.title}
              className={`outline-tick depth-${depth} ${active ? "active" : ""}`}
              onClick={() => jumpToSection(sec)}
            />
          );
        })}
      </div>

      {expanded && (
        <div className="outline-card glass-elev luminous-float-box" role="navigation" aria-label="章节大纲列表">
          <header className="outline-card-head">
            <span className="outline-card-title">
              <Icon name="outline" size={13} />
              <strong>大纲</strong>
              <small className="tabular-nums">{sections.length}</small>
            </span>
            <button
              type="button"
              className={`lm-icon-btn outline-pin-btn ${pinned ? "is-active aurora-sheath-calm" : ""}`}
              aria-label={pinned ? "取消固定大纲" : "固定大纲"}
              title={pinned ? "取消固定（移出自动收起）" : "固定展开悬浮大纲"}
              onClick={onTogglePin}
            >
              <Icon name="pin" size={12.5} />
            </button>
          </header>
          <ul className="outline-list">
            {sections.map((sec) => {
              const depth = Math.min(4, Math.max(0, sec.level - minLevel));
              const active = sec.id === activeId;
              const copied = copiedId === sec.id;
              return (
                <li
                  key={sec.id}
                  className={`outline-row ${active ? "is-active" : ""}`}
                  style={{ paddingLeft: `${8 + depth * 11}px` }}
                >
                  <button
                    type="button"
                    className="outline-jump"
                    title={`跳转到：${sec.title}`}
                    onClick={() => jumpToSection(sec)}
                  >
                    <span className="outline-level-tag">H{sec.level}</span>
                    <span className="outline-text">{sec.title}</span>
                  </button>
                  <button
                    type="button"
                    className={`outline-copy-btn ${copied ? "is-copied" : ""}`}
                    aria-label={`复制章节 ${sec.title}`}
                    title="按标题段复制 Markdown"
                    onClick={(e) => {
                      e.stopPropagation();
                      void copySection(sec);
                    }}
                  >
                    <Icon name={copied ? "check" : "copy"} size={12} />
                  </button>
                </li>
              );
            })}
          </ul>
        </div>
      )}
    </aside>
  );
}
