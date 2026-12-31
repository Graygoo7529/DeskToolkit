import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { EditorContent, useEditor } from "@tiptap/react";
import { Extension, type Editor } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { Markdown } from "@tiptap/markdown";
import { TableKit } from "@tiptap/extension-table";
import { TaskList, TaskItem } from "@tiptap/extension-list";
import Image from "@tiptap/extension-image";
import Icon from "../Icons";
import { blockContent, blockPlugins, InteractiveCodeBlock } from "./blocks";
import LinkPopover, { type LinkTarget } from "./LinkPopover";
import { extractMarkdownSections } from "./markdownSections";
import { openExternalLink } from "../storage";
import "katex/dist/katex.min.css";

const DollarMath = Extension.create({
  name: "dollarMath",
  markdownTokenizer: {
    name: "dollarMath",
    level: "block",
    start: (src: string) => src.indexOf("$$"),
    tokenize(src: string) {
      const match = /^\$\$\s*\r?\n([\s\S]*?)\r?\n\$\$[ \t]*(?:\r?\n|$)/.exec(src);
      return match ? { type: "dollarMath", raw: match[0], text: match[1] } : undefined;
    },
  },
  parseMarkdown: (token, helpers) =>
    helpers.createNode(
      "codeBlock",
      { language: "math", fenceStyle: "dollar" },
      token.text ? [helpers.createTextNode(token.text)] : [],
    ),
});

type Slash = { from: number; to: number; left: number; top: number };
type HoverHeading = {
  index: number;
  level: number;
  title: string;
  top: number;
  right: number;
};

type Props = {
  content: string;
  onChange: (content: string) => void;
  onReady?: (editor: Editor | null) => void;
  onNotify?: (msg: string) => void;
};

export default function NoteEditor({ content, onChange, onReady, onNotify }: Props) {
  const change = useRef(onChange);
  change.current = onChange;
  const ready = useRef(onReady);
  ready.current = onReady;
  const notify = useRef(onNotify);
  notify.current = onNotify;

  const [slash, setSlash] = useState<Slash | null>(null);
  const slashRef = useRef<Slash | null>(null);
  const [chosen, setChosen] = useState(0);
  const choice = useRef(0);
  const select = (index: number) => {
    choice.current = index;
    setChosen(index);
  };
  const close = useCallback(() => {
    if (slashRef.current !== null) {
      slashRef.current = null;
      setSlash(null);
    }
  }, []);

  const [linkTarget, setLinkTarget] = useState<LinkTarget | null>(null);
  const linkOpenTimer = useRef<number | null>(null);
  const linkCloseTimer = useRef<number | null>(null);

  const [hoverHeading, setHoverHeading] = useState<HoverHeading | null>(null);
  const [copiedHeadingIdx, setCopiedHeadingIdx] = useState<number | null>(null);
  const headingHideTimer = useRef<number | null>(null);

  const hostRef = useRef<HTMLDivElement>(null);
  const editorRef = useRef<Editor | null>(null);
  const deferredSyncRef = useRef(false);

  const clearLinkTimers = () => {
    if (linkOpenTimer.current !== null) {
      window.clearTimeout(linkOpenTimer.current);
      linkOpenTimer.current = null;
    }
    if (linkCloseTimer.current !== null) {
      window.clearTimeout(linkCloseTimer.current);
      linkCloseTimer.current = null;
    }
  };

  const scheduleLinkClose = useCallback(() => {
    if (linkOpenTimer.current !== null) {
      window.clearTimeout(linkOpenTimer.current);
      linkOpenTimer.current = null;
    }
    if (linkCloseTimer.current !== null) window.clearTimeout(linkCloseTimer.current);
    linkCloseTimer.current = window.setTimeout(() => {
      setLinkTarget(null);
      linkCloseTimer.current = null;
    }, 240);
  }, []);

  const showLinkForAnchor = useCallback((anchor: HTMLAnchorElement, immediate = false) => {
    const url = anchor.getAttribute("href") || "";
    if (!/^(https?:|mailto:)/i.test(url)) return;
    if (linkCloseTimer.current !== null) {
      window.clearTimeout(linkCloseTimer.current);
      linkCloseTimer.current = null;
    }
    const openNow = () => {
      if (!anchor.isConnected) return;
      const r = anchor.getBoundingClientRect();
      setLinkTarget({
        url,
        label: anchor.textContent || url,
        rect: { left: r.left, top: r.top, bottom: r.bottom, width: r.width },
      });
    };
    if (immediate) {
      if (linkOpenTimer.current !== null) {
        window.clearTimeout(linkOpenTimer.current);
        linkOpenTimer.current = null;
      }
      openNow();
    } else {
      if (linkOpenTimer.current !== null) window.clearTimeout(linkOpenTimer.current);
      linkOpenTimer.current = window.setTimeout(openNow, 250);
    }
  }, []);

  const insert = (id: string) => {
    const ed = editorRef.current;
    const target = slashRef.current;
    if (!ed || !target) return;
    close();
    ed.chain()
      .focus()
      .insertContentAt({ from: target.from, to: target.to }, blockContent(id))
      .run();
  };

  const editor = useEditor({
    extensions: [
      StarterKit.configure({
        codeBlock: false,
        link: { openOnClick: false, autolink: true },
      }),
      InteractiveCodeBlock,
      TableKit,
      TaskList,
      TaskItem.configure({ nested: true }),
      Image.configure({ allowBase64: true }),
      DollarMath,
      Markdown.configure({ markedOptions: { gfm: true, breaks: true } }),
    ],
    content,
    contentType: "markdown",
    editorProps: {
      attributes: {
        class: "note-document",
        role: "textbox",
        "aria-label": "便签正文",
        "aria-multiline": "true",
        spellcheck: "false",
      },
      handleTextInput(view, from, to, text) {
        close();
        setLinkTarget(null);
        const parent = view.state.doc.resolve(from);
        // Only an actual slash typed in an empty paragraph opens this menu.
        if (
          !view.composing &&
          text === "/" &&
          from === to &&
          parent.parent.type.name === "paragraph" &&
          !parent.parent.textContent.trim()
        ) {
          requestAnimationFrame(() => {
            const activeEl = view.dom.ownerDocument.activeElement;
            const editorFocused =
              view.hasFocus() ||
              activeEl === view.dom ||
              Boolean(activeEl && view.dom.contains(activeEl));
            if (
              !editorFocused ||
              view.state.selection.from !== from + 1 ||
              view.state.doc.textBetween(from, from + 1) !== "/"
            ) {
              return;
            }
            const rect = view.coordsAtPos(from + 1);
            const target = {
              from,
              to: from + 1,
              left: Math.max(12, Math.min(rect.left, window.innerWidth - 300)),
              top: Math.min(rect.bottom + 8, window.innerHeight - 210),
            };
            slashRef.current = target;
            setSlash(target);
            select(0);
          });
        }
        return false;
      },
      handleKeyDown(view, event) {
        if (view.composing || event.isComposing || !slashRef.current) return false;
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          select(
            (choice.current +
              (event.key === "ArrowDown" ? 1 : blockPlugins.length - 1)) %
              blockPlugins.length,
          );
          return true;
        }
        if (event.key === "Enter" || event.key === "Tab") {
          event.preventDefault();
          insert(blockPlugins[choice.current].id);
          return true;
        }
        close();
        return false;
      },
      handlePaste(_view, event) {
        close();
        const text = event.clipboardData?.getData("text/plain");
        const ed = editorRef.current;
        if (
          text &&
          ed &&
          !ed.isActive("codeBlock") &&
          !event.clipboardData?.getData("text/html") &&
          /(?:\n|^#{1,6} |^\s*[-*] |\*\*|```)/.test(text)
        ) {
          ed.commands.insertContent(text, { contentType: "markdown" });
          return true;
        }
        return false;
      },
      handleClick(_view, _pos, event) {
        close();
        const link = (event.target as HTMLElement).closest("a") as HTMLAnchorElement | null;
        if (link) {
          const url = link.getAttribute("href") || "";
          if (/^(https?:|mailto:)/i.test(url)) {
            event.preventDefault();
            if (event.ctrlKey || event.metaKey) {
              void openExternalLink(url).catch((err) =>
                notify.current?.(String(err)),
              );
              return true;
            }
            showLinkForAnchor(link, true);
          }
        } else {
          setLinkTarget(null);
        }
        return false;
      },
      handleDOMEvents: {
        compositionend: () => {
          if (deferredSyncRef.current && editorRef.current) {
            deferredSyncRef.current = false;
            const ed = editorRef.current;
            requestAnimationFrame(() => {
              if (!ed.isDestroyed) {
                change.current(ed.getMarkdown());
              }
            });
          }
          return false;
        },
      },
    },
    onUpdate: ({ editor: ed }) => {
      // Avoid expensive full-document Markdown serialization mid-IME-composition
      if (ed.view.composing) {
        deferredSyncRef.current = true;
        return;
      }
      deferredSyncRef.current = false;
      change.current(ed.getMarkdown());
    },
    onSelectionUpdate: ({ editor: ed }) => {
      if (slashRef.current && ed.state.selection.from !== slashRef.current.to) {
        close();
      }
    },
    onBlur: close,
  });

  editorRef.current = editor;
  useEffect(() => {
    ready.current?.(editor);
    return () => ready.current?.(null);
  }, [editor]);

  // Dismiss menus & floating badges on outside pointerdown, scroll, or resize
  useEffect(() => {
    const dismiss = (event: Event) => {
      if (!(event.target instanceof Element)) {
        close();
        return;
      }
      if (!event.target.closest(".slash-menu")) close();
      if (!event.target.closest(".link-popover") && !event.target.closest(".note-document a")) {
        setLinkTarget(null);
      }
    };
    const onScroll = () => {
      close();
      setLinkTarget(null);
      setHoverHeading(null);
    };
    document.addEventListener("pointerdown", dismiss);
    document.addEventListener("scroll", onScroll, true);
    window.addEventListener("resize", onScroll);
    return () => {
      clearLinkTimers();
      document.removeEventListener("pointerdown", dismiss);
      document.removeEventListener("scroll", onScroll, true);
      window.removeEventListener("resize", onScroll);
    };
  }, [close]);

  // Delegated hover tracking for links & section headings inside `.note-document`
  const handleMouseMove = (event: React.MouseEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement | null;
    if (!target) return;

    const anchor = target.closest(".note-document a") as HTMLAnchorElement | null;
    if (anchor) {
      showLinkForAnchor(anchor, false);
    } else if (linkOpenTimer.current !== null) {
      window.clearTimeout(linkOpenTimer.current);
      linkOpenTimer.current = null;
    }

    const heading = target.closest(
      ".note-document h1, .note-document h2, .note-document h3, .note-document h4, .note-document h5, .note-document h6",
    ) as HTMLElement | null;

    if (heading && hostRef.current) {
      if (headingHideTimer.current !== null) {
        window.clearTimeout(headingHideTimer.current);
        headingHideTimer.current = null;
      }
      const allHeadings = Array.from(
        hostRef.current.querySelectorAll<HTMLElement>(
          ".note-document h1, .note-document h2, .note-document h3, .note-document h4, .note-document h5, .note-document h6",
        ),
      );
      const index = allHeadings.indexOf(heading);
      if (index >= 0) {
        const level = Number(heading.tagName.slice(1)) || 1;
        const hRect = heading.getBoundingClientRect();
        const hostRect = hostRef.current.getBoundingClientRect();
        setHoverHeading({
          index,
          level,
          title: (heading.textContent || "").trim(),
          top: hRect.top - hostRect.top + hRect.height / 2,
          right: Math.max(12, hostRect.right - hRect.right + 4),
        });
      }
    } else if (hoverHeading && !target.closest(".heading-copy-pill")) {
      if (headingHideTimer.current === null) {
        headingHideTimer.current = window.setTimeout(() => {
          setHoverHeading(null);
          headingHideTimer.current = null;
        }, 220);
      }
    }
  };

  const handleMouseOut = (event: React.MouseEvent<HTMLDivElement>) => {
    const target = event.target as HTMLElement | null;
    if (target?.closest(".note-document a")) {
      scheduleLinkClose();
    }
  };

  const copyHoveredSection = async (h: HoverHeading) => {
    const ed = editorRef.current;
    if (!ed) return;
    const sections = extractMarkdownSections(ed.getMarkdown());
    const sec = sections[h.index];
    const textToCopy = sec ? sec.sectionMarkdown : `${"#".repeat(h.level)} ${h.title}`;
    try {
      await navigator.clipboard.writeText(textToCopy);
      setCopiedHeadingIdx(h.index);
      notify.current?.(`已复制章节「${sec?.title || h.title}」`);
      window.setTimeout(() => setCopiedHeadingIdx(null), 1400);
    } catch {
      notify.current?.("复制章节失败");
    }
  };

  return (
    <div
      ref={hostRef}
      className="note-editor-host"
      onMouseMove={handleMouseMove}
      onMouseOut={handleMouseOut}
    >
      <EditorContent editor={editor} />

      {hoverHeading && (
        <button
          type="button"
          className={`heading-copy-pill aurora-sheath-hover ${copiedHeadingIdx === hoverHeading.index ? "is-copied" : ""}`}
          style={{
            top: hoverHeading.top,
            right: hoverHeading.right,
          }}
          aria-label={`复制章节 ${hoverHeading.title}`}
          title="复制该标题段完整 Markdown（含下属内容与子章节）"
          onMouseEnter={() => {
            if (headingHideTimer.current !== null) {
              window.clearTimeout(headingHideTimer.current);
              headingHideTimer.current = null;
            }
          }}
          onMouseLeave={() => setHoverHeading(null)}
          onClick={(e) => {
            e.preventDefault();
            e.stopPropagation();
            void copyHoveredSection(hoverHeading);
          }}
        >
          <span className="heading-pill-lvl">H{hoverHeading.level}</span>
          <Icon name={copiedHeadingIdx === hoverHeading.index ? "check" : "copy"} size={12} />
          <span>{copiedHeadingIdx === hoverHeading.index ? "已复制" : "复制本段"}</span>
        </button>
      )}

      {slash &&
        createPortal(
          <div
            role="menu"
            aria-label="插入内容"
            className="slash-menu glass-elev luminous-float-box"
            style={{ left: slash.left, top: slash.top }}
            onMouseDown={(event) => event.preventDefault()}
          >
            <div className="slash-label">
              <span>插入模块</span>
              <kbd>Esc</kbd>
            </div>
            {blockPlugins.map((plugin, index) => (
              <button
                type="button"
                role="menuitem"
                className={index === chosen ? "active aurora-sheath-calm" : ""}
                key={plugin.id}
                onMouseEnter={() => select(index)}
                onClick={() => insert(plugin.id)}
              >
                <span className="slash-symbol">{plugin.symbol}</span>
                <span>
                  <strong>{plugin.label}</strong>
                  <small>{plugin.description}</small>
                </span>
              </button>
            ))}
          </div>,
          document.body,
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
          onMouseLeave={scheduleLinkClose}
          onClose={() => setLinkTarget(null)}
        />
      )}
    </div>
  );
}
