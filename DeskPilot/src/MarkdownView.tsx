import React, { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import "katex/dist/katex.min.css";
import {
  parseSafeSvgAst,
  renderLatexToSafeHtml,
  splitCurrencySafeInlineMath,
} from "./chalkboardFormat";
import type { SafeSvgNode } from "./chalkboardFormat";
import { IconCheck, IconCopy } from "./Icons";

interface MarkdownViewProps {
  content: string;
  className?: string;
}

type BlockNode =
  | { kind: "heading"; level: 1 | 2 | 3 | 4; text: string }
  | { kind: "code"; lang: string; code: string }
  | { kind: "math_block"; tex: string }
  | { kind: "svg_sketch"; raw: string; ast: SafeSvgNode }
  | { kind: "blockquote"; lines: string[] }
  | { kind: "ul"; items: { checked: boolean | null; text: string }[] }
  | { kind: "ol"; items: string[] }
  | {
      kind: "table";
      headers: string[];
      aligns: ("left" | "center" | "right")[];
      rows: string[][];
    }
  | { kind: "hr" }
  | { kind: "paragraph"; text: string };

function splitTableRow(raw: string): string[] {
  let s = raw.trim();
  if (s.startsWith("|")) s = s.slice(1);
  if (s.endsWith("|")) s = s.slice(0, -1);
  return s.split("|").map((c) => c.trim());
}

function isTableSeparator(line: string): boolean {
  const trimmed = line.trim();
  if (!trimmed.includes("|") && !trimmed.includes("-")) return false;
  const cells = splitTableRow(trimmed);
  return (
    cells.length >= 2 &&
    cells.every((c) => /^:?-{2,}:?$/.test(c.trim()))
  );
}

function parseBlocks(markdown: string): BlockNode[] {
  const lines = markdown.replace(/\r\n/g, "\n").split("\n");
  const blocks: BlockNode[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (!trimmed) {
      i += 1;
      continue;
    }

    // Block math (`$$ ... $$` single-line or multi-line)
    if (trimmed.startsWith("$$")) {
      if (trimmed.length > 4 && trimmed.endsWith("$$")) {
        blocks.push({
          kind: "math_block",
          tex: trimmed.slice(2, -2).trim(),
        });
        i += 1;
        continue;
      }
      const texLines: string[] = [];
      const firstRest = trimmed.slice(2).trim();
      if (firstRest) texLines.push(firstRest);
      i += 1;
      while (i < lines.length) {
        const curTrim = lines[i].trim();
        if (curTrim.endsWith("$$")) {
          const tail = curTrim.slice(0, -2).trim();
          if (tail) texLines.push(tail);
          i += 1;
          break;
        }
        texLines.push(lines[i]);
        i += 1;
      }
      blocks.push({ kind: "math_block", tex: texLines.join("\n").trim() });
      continue;
    }

    // Fenced code / math / svg chalkboard block
    const fenceMatch = trimmed.match(/^(```|~~~)\s*([A-Za-z0-9_+-]*)/);
    if (fenceMatch) {
      const fence = fenceMatch[1];
      const lang = (fenceMatch[2] || "").trim();
      const langLow = lang.toLowerCase();
      const codeLines: string[] = [];
      i += 1;
      while (i < lines.length && !lines[i].trim().startsWith(fence)) {
        codeLines.push(lines[i]);
        i += 1;
      }
      if (i < lines.length) i += 1;
      const body = codeLines.join("\n");
      if (langLow === "math" || langLow === "latex" || langLow === "tex") {
        blocks.push({ kind: "math_block", tex: body.trim() });
        continue;
      }
      if (langLow === "svg" || langLow === "chalk" || langLow === "board-svg") {
        const ast = parseSafeSvgAst(body);
        if (ast) {
          blocks.push({ kind: "svg_sketch", raw: body, ast });
          continue;
        }
      }
      blocks.push({ kind: "code", lang, code: body });
      continue;
    }

    // Direct inline `<svg ...>...</svg>` block
    if (trimmed.toLowerCase().startsWith("<svg")) {
      const svgLines: string[] = [line];
      let foundEnd = trimmed.toLowerCase().includes("</svg>");
      i += 1;
      while (!foundEnd && i < lines.length) {
        svgLines.push(lines[i]);
        if (lines[i].toLowerCase().includes("</svg>")) {
          foundEnd = true;
        }
        i += 1;
      }
      const rawSvg = svgLines.join("\n");
      const ast = parseSafeSvgAst(rawSvg);
      if (ast) {
        blocks.push({ kind: "svg_sketch", raw: rawSvg, ast });
        continue;
      }
    }

    // Horizontal rule
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) {
      blocks.push({ kind: "hr" });
      i += 1;
      continue;
    }

    // Heading
    const hMatch = trimmed.match(/^(#{1,4})\s+(.+)$/);
    if (hMatch) {
      const level = Math.min(4, Math.max(1, hMatch[1].length)) as 1 | 2 | 3 | 4;
      blocks.push({ kind: "heading", level, text: hMatch[2].trim() });
      i += 1;
      continue;
    }

    // GFM Table
    if (
      trimmed.includes("|") &&
      i + 1 < lines.length &&
      isTableSeparator(lines[i + 1])
    ) {
      const headers = splitTableRow(trimmed);
      const sepCells = splitTableRow(lines[i + 1]);
      const aligns = headers.map((_, idx) => {
        const s = (sepCells[idx] || "").trim();
        if (s.startsWith(":") && s.endsWith(":")) return "center";
        if (s.endsWith(":")) return "right";
        return "left";
      });
      i += 2;
      const rows: string[][] = [];
      while (
        i < lines.length &&
        lines[i].trim().includes("|") &&
        lines[i].trim() !== ""
      ) {
        rows.push(splitTableRow(lines[i]));
        i += 1;
      }
      blocks.push({ kind: "table", headers, aligns, rows });
      continue;
    }

    // Blockquote
    if (trimmed.startsWith(">")) {
      const qLines: string[] = [];
      while (i < lines.length && lines[i].trim().startsWith(">")) {
        qLines.push(lines[i].trim().replace(/^>\s?/, ""));
        i += 1;
      }
      blocks.push({ kind: "blockquote", lines: qLines });
      continue;
    }

    // Unordered / Task list
    if (/^[-*+]\s+/.test(trimmed)) {
      const items: { checked: boolean | null; text: string }[] = [];
      while (i < lines.length && /^\s*[-*+]\s+/.test(lines[i])) {
        const itemText = lines[i].replace(/^\s*[-*+]\s+/, "");
        const taskMatch = itemText.match(/^\[([ xX])\]\s+(.*)$/);
        if (taskMatch) {
          items.push({
            checked: taskMatch[1].toLowerCase() === "x",
            text: taskMatch[2],
          });
        } else {
          items.push({ checked: null, text: itemText });
        }
        i += 1;
      }
      blocks.push({ kind: "ul", items });
      continue;
    }

    // Ordered list
    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push(lines[i].replace(/^\s*\d+\.\s+/, ""));
        i += 1;
      }
      blocks.push({ kind: "ol", items });
      continue;
    }

    // Paragraph (join contiguous plain lines)
    const pLines: string[] = [line];
    i += 1;
    while (i < lines.length) {
      const nxt = lines[i].trim();
      if (
        !nxt ||
        nxt.startsWith("$$") ||
        nxt.startsWith("```") ||
        nxt.startsWith("~~~") ||
        nxt.toLowerCase().startsWith("<svg") ||
        nxt.startsWith(">") ||
        /^(#{1,4})\s+/.test(nxt) ||
        /^[-*+]\s+/.test(nxt) ||
        /^\d+\.\s+/.test(nxt) ||
        /^(-{3,}|\*{3,}|_{3,})$/.test(nxt) ||
        (nxt.includes("|") &&
          i + 1 < lines.length &&
          isTableSeparator(lines[i + 1]))
      ) {
        break;
      }
      pLines.push(lines[i]);
      i += 1;
    }
    blocks.push({ kind: "paragraph", text: pLines.join("\n") });
  }

  return blocks;
}

function handleOpenExternalInTab(url: string) {
  invoke("browser_open_tab", { url, activate: true }).catch(() => {
    window.open(url, "_blank", "noopener,noreferrer");
  });
}

function renderPlainInlineTokens(text: string, keyPrefix: string): React.ReactNode[] {
  const nodes: React.ReactNode[] = [];
  const tokenRegex =
    /(\[([^\]]+)\]\((https?:\/\/[^\s)]+)\))|(\*\*\*([^*]+)\*\*\*)|(\*\*([^*]+)\*\*)|(\*([^*]+)\*)|(~~([^~]+)~~)|(https?:\/\/[^\s<>()]+[^\s<>().,;:!?"'`\]])/g;

  let lastIndex = 0;
  let match: RegExpExecArray | null;
  let seq = 0;

  while ((match = tokenRegex.exec(text)) !== null) {
    if (match.index > lastIndex) {
      nodes.push(text.slice(lastIndex, match.index));
    }
    const key = `${keyPrefix}-${seq++}`;

    if (match[1]) {
      const label = match[2];
      const href = match[3];
      nodes.push(
        <a
          key={key}
          href={href}
          className="md-link"
          title={`在内置浏览器新标签页打开：${href}`}
          onClick={(e) => {
            e.preventDefault();
            handleOpenExternalInTab(href);
          }}
        >
          {renderInline(label, `${key}-l`)}
        </a>,
      );
    } else if (match[4]) {
      nodes.push(
        <strong key={key}>
          <em>{match[5]}</em>
        </strong>,
      );
    } else if (match[6]) {
      nodes.push(<strong key={key}>{match[7]}</strong>);
    } else if (match[8]) {
      nodes.push(<em key={key}>{match[9]}</em>);
    } else if (match[10]) {
      nodes.push(<del key={key}>{match[11]}</del>);
    } else if (match[12]) {
      const url = match[12];
      nodes.push(
        <a
          key={key}
          href={url}
          className="md-link"
          title={`在内置浏览器新标签页打开：${url}`}
          onClick={(e) => {
            e.preventDefault();
            handleOpenExternalInTab(url);
          }}
        >
          {url}
        </a>,
      );
    }

    lastIndex = match.index + match[0].length;
  }

  if (lastIndex < text.length) {
    nodes.push(text.slice(lastIndex));
  }

  return nodes;
}

function renderInline(text: string, keyPrefix: string): React.ReactNode[] {
  // 1. Protect inline backtick code spans first so `$PATH` inside `` `$PATH` `` is never parsed as math!
  const codeParts = text.split(/(`[^`]+`)/g);
  const out: React.ReactNode[] = [];
  let seq = 0;

  for (const part of codeParts) {
    if (!part) continue;
    if (part.startsWith("`") && part.endsWith("`") && part.length >= 2) {
      out.push(
        <code key={`${keyPrefix}-c-${seq++}`} className="md-inline-code">
          {part.slice(1, -1)}
        </code>,
      );
      continue;
    }

    // 2. Split currency-safe `$ ... $` inline LaTeX math
    const mathSegs = splitCurrencySafeInlineMath(part);
    for (const seg of mathSegs) {
      const segKey = `${keyPrefix}-m-${seq++}`;
      if (seg.kind === "math") {
        out.push(
          <span
            key={segKey}
            className="md-math-inline"
            dangerouslySetInnerHTML={{
              __html: renderLatexToSafeHtml(seg.tex, false),
            }}
          />,
        );
      } else {
        out.push(...renderPlainInlineTokens(seg.value, segKey));
      }
    }
  }

  return out;
}

function renderSafeSvgElement(node: SafeSvgNode, key: string): React.ReactNode {
  const props: Record<string, unknown> = { ...node.attrs, key };
  if (node.tag === "svg") {
    props.className = "md-chalk-svg";
  }
  const childElements = node.children.map((child, idx) =>
    renderSafeSvgElement(child, `${key}-${idx}`),
  );
  return React.createElement(
    node.tag,
    props,
    ...childElements,
    node.text ?? null,
  );
}

function MathBlockCard({ tex }: { tex: string }) {
  const [copied, setCopied] = useState(false);

  function onCopy() {
    navigator.clipboard?.writeText(`$$\n${tex}\n$$`).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1400);
    });
  }

  return (
    <div className="md-math-block">
      <button
        type="button"
        className="md-math-copy"
        title="复制 LaTeX 公式源码"
        onClick={onCopy}
      >
        {copied ? <IconCheck size={10} /> : <IconCopy size={10} />}
      </button>
      <div
        className="md-math-scroll"
        dangerouslySetInnerHTML={{
          __html: renderLatexToSafeHtml(tex, true),
        }}
      />
    </div>
  );
}

function CodeBlockCard({ lang, code }: { lang: string; code: string }) {
  const [copied, setCopied] = useState(false);

  function onCopy() {
    navigator.clipboard?.writeText(code).then(() => {
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    });
  }

  return (
    <div className="md-code-card">
      <div className="md-code-head">
        <span className="md-code-lang">{lang || "text"}</span>
        <button type="button" className="md-copy-btn" onClick={onCopy}>
          {copied ? <IconCheck size={11} /> : <IconCopy size={11} />}
          <span>{copied ? "已复制" : "复制"}</span>
        </button>
      </div>
      <pre className="md-code-pre">
        <code>{code}</code>
      </pre>
    </div>
  );
}

export default function MarkdownView({
  content,
  className = "",
}: MarkdownViewProps) {
  const blocks = parseBlocks(content);

  return (
    <div className={`md-prose ${className}`}>
      {blocks.map((b, idx) => {
        const key = `b-${idx}`;
        switch (b.kind) {
          case "heading": {
            const inner = renderInline(b.text, key);
            if (b.level === 1) return <h1 key={key}>{inner}</h1>;
            if (b.level === 2) return <h2 key={key}>{inner}</h2>;
            if (b.level === 3) return <h3 key={key}>{inner}</h3>;
            return <h4 key={key}>{inner}</h4>;
          }
          case "code":
            return <CodeBlockCard key={key} lang={b.lang} code={b.code} />;
          case "math_block":
            return <MathBlockCard key={key} tex={b.tex} />;
          case "svg_sketch":
            return (
              <div key={key} className="md-svg-card">
                {renderSafeSvgElement(b.ast, `${key}-svg`)}
              </div>
            );
          case "hr":
            return <hr key={key} className="md-hr" />;
          case "blockquote":
            return (
              <blockquote key={key} className="md-quote">
                {b.lines.map((ln, lIdx) => (
                  <p key={`${key}-${lIdx}`}>
                    {renderInline(ln, `${key}-${lIdx}`)}
                  </p>
                ))}
              </blockquote>
            );
          case "ul":
            return (
              <ul key={key} className="md-ul">
                {b.items.map((it, iIdx) => (
                  <li
                    key={`${key}-${iIdx}`}
                    className={it.checked !== null ? "is-task" : ""}
                  >
                    {it.checked !== null && (
                      <span
                        className={`md-task-box ${
                          it.checked ? "is-checked" : ""
                        }`}
                      >
                        {it.checked ? "✓" : ""}
                      </span>
                    )}
                    <span>{renderInline(it.text, `${key}-${iIdx}`)}</span>
                  </li>
                ))}
              </ul>
            );
          case "ol":
            return (
              <ol key={key} className="md-ol">
                {b.items.map((it, iIdx) => (
                  <li key={`${key}-${iIdx}`}>
                    {renderInline(it, `${key}-${iIdx}`)}
                  </li>
                ))}
              </ol>
            );
          case "table":
            return (
              <div key={key} className="md-table-wrap">
                <table className="md-table">
                  <thead>
                    <tr>
                      {b.headers.map((h, hIdx) => (
                        <th
                          key={`${key}-h-${hIdx}`}
                          style={{ textAlign: b.aligns[hIdx] }}
                        >
                          {renderInline(h, `${key}-h-${hIdx}`)}
                        </th>
                      ))}
                    </tr>
                  </thead>
                  <tbody>
                    {b.rows.map((row, rIdx) => (
                      <tr key={`${key}-r-${rIdx}`}>
                        {b.headers.map((_, cIdx) => (
                          <td
                            key={`${key}-c-${rIdx}-${cIdx}`}
                            style={{ textAlign: b.aligns[cIdx] }}
                          >
                            {renderInline(
                              row[cIdx] || "",
                              `${key}-c-${rIdx}-${cIdx}`,
                            )}
                          </td>
                        ))}
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            );
          case "paragraph":
            return (
              <p key={key} className="md-p">
                {b.text.split("\n").map((ln, lIdx) => (
                  <React.Fragment key={`${key}-ln-${lIdx}`}>
                    {lIdx > 0 && <br />}
                    {renderInline(ln, `${key}-ln-${lIdx}`)}
                  </React.Fragment>
                ))}
              </p>
            );
        }
      })}
    </div>
  );
}
