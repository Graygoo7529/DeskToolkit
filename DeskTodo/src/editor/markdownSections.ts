import type { Note, Workspace } from "../model";

export interface MarkdownSection {
  id: string;
  index: number;
  level: number;
  title: string;
  rawHeading: string;
  startLine: number;
  startOffset: number;
  endOffset: number;
  sectionMarkdown: string;
}

function cleanHeadingTitle(raw: string): string {
  return raw
    .replace(/!\[([^\]]*)\]\([^)]*\)/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
    .replace(/(`+)([^`]*)\1/g, "$2")
    .replace(/(\*\*|__)(.*?)\1/g, "$2")
    .replace(/(\*|_)(.*?)\1/g, "$2")
    .replace(/~~(.*?)~~/g, "$1")
    .trim();
}

/**
 * Parses CommonMark ATX headings (`#` .. `######`), skipping fenced code blocks.
 * Each section spans from its heading line down to the next heading of equal or
 * higher rank (`next.level <= current.level`) or end-of-document.
 */
export function extractMarkdownSections(markdown: string): MarkdownSection[] {
  if (!markdown) return [];
  const rawEntries: {
    level: number;
    title: string;
    rawHeading: string;
    startLine: number;
    startOffset: number;
  }[] = [];

  let fenceChar = "";
  let fenceLen = 0;
  let offset = 0;
  const lines = markdown.split("\n");

  for (let lineIdx = 0; lineIdx < lines.length; lineIdx++) {
    const lineWithCr = lines[lineIdx];
    const line = lineWithCr.endsWith("\r") ? lineWithCr.slice(0, -1) : lineWithCr;
    const fenceMatch = /^\s*(`{3,}|~{3,})/.exec(line);
    if (fenceMatch) {
      const run = fenceMatch[1];
      const ch = run[0];
      if (!fenceChar) {
        fenceChar = ch;
        fenceLen = run.length;
      } else if (ch === fenceChar && run.length >= fenceLen && /^\s*[`~]+\s*$/.test(line)) {
        fenceChar = "";
        fenceLen = 0;
      }
    } else if (!fenceChar) {
      const headingMatch = /^(#{1,6})[ \t]+(.+?)(?:[ \t]+#+)?[ \t]*$/.exec(line);
      if (headingMatch) {
        const level = headingMatch[1].length;
        const rawText = headingMatch[2];
        const title = cleanHeadingTitle(rawText) || rawText.trim();
        rawEntries.push({
          level,
          title,
          rawHeading: line,
          startLine: lineIdx + 1,
          startOffset: offset,
        });
      }
    }
    offset += lineWithCr.length + 1;
  }

  return rawEntries.map((entry, idx) => {
    let endOffset = markdown.length;
    for (let nextIdx = idx + 1; nextIdx < rawEntries.length; nextIdx++) {
      if (rawEntries[nextIdx].level <= entry.level) {
        endOffset = rawEntries[nextIdx].startOffset;
        break;
      }
    }
    return {
      id: `sec-${idx}`,
      index: idx,
      level: entry.level,
      title: entry.title,
      rawHeading: entry.rawHeading,
      startLine: entry.startLine,
      startOffset: entry.startOffset,
      endOffset,
      sectionMarkdown: markdown.slice(entry.startOffset, endOffset).trimEnd(),
    };
  });
}

export type SearchScope = "folder" | "global";

export interface NoteSearchHit {
  clusterId: string;
  clusterName: string;
  clusterColor: string;
  note: Note;
  score: number;
  titleMatched: boolean;
  snippet: string;
}

function buildSnippet(content: string, termLower: string): string {
  const clean = content
    .replace(/```[a-zA-Z0-9_-]*[^\n]*\n?/g, "")
    .replace(/```/g, "")
    .replace(/\r/g, "");
  const lines = clean.split("\n").map((l) => l.trim()).filter(Boolean);
  for (const line of lines) {
    const idx = line.toLowerCase().indexOf(termLower);
    if (idx >= 0) {
      const stripped = line.replace(/^#{1,6}\s+/, "").replace(/^[-*+]\s+\[[ xX]\]\s*/, "☑ ");
      if (stripped.length <= 74) return stripped;
      const start = Math.max(0, idx - 22);
      const slice = stripped.slice(start, start + 72);
      return (start > 0 ? "…" : "") + slice + (start + 72 < stripped.length ? "…" : "");
    }
  }
  return lines[0]?.slice(0, 70) || "空白便签";
}

/**
 * Title-prioritized search across either the active folder or the entire workspace.
 * Tier 1: Title exact/prefix match -> Tier 2: Title substring match ->
 * Tier 3: Section heading / todo task match -> Tier 4: Full-text match.
 */
export function searchWorkspaceNotes(
  workspace: Workspace | null,
  currentClusterId: string,
  rawQuery: string,
  scope: SearchScope,
): NoteSearchHit[] {
  if (!workspace) return [];
  const q = rawQuery.trim().toLowerCase();
  if (!q) return [];

  const terms = q.split(/\s+/).filter(Boolean);
  const clusters =
    scope === "folder"
      ? workspace.clusters.filter((c) => c.id === currentClusterId)
      : workspace.clusters;

  const hits: NoteSearchHit[] = [];

  for (const cluster of clusters) {
    for (const note of cluster.notes) {
      const titleLower = (note.title || "未命名便签").toLowerCase();
      const bodyLower = note.content.toLowerCase();
      const combined = `${titleLower}\n${bodyLower}`;

      if (!terms.every((t) => combined.includes(t))) {
        continue;
      }

      let score = 0;
      const titleAll = terms.every((t) => titleLower.includes(t));
      const titleAny = terms.some((t) => titleLower.includes(t));

      if (titleLower === q) score += 1400;
      else if (titleLower.startsWith(q)) score += 1150;
      else if (titleAll) score += 900;
      else if (titleAny) score += 550;

      // Boost matches inside Markdown headings or todo lines
      const lines = note.content.split("\n");
      for (const line of lines) {
        const l = line.toLowerCase();
        if (terms.some((t) => l.includes(t))) {
          if (/^\s*#{1,6}\s+/.test(line)) {
            score += 240;
            break;
          }
          if (/^\s*[-*+]\s+\[[ xX]\]/.test(line)) {
            score += 160;
            break;
          }
        }
      }

      // Frequency & current-folder affinity tie-breaker
      const firstTerm = terms[0];
      let occurrences = 0;
      let pos = 0;
      while ((pos = bodyLower.indexOf(firstTerm, pos)) !== -1 && occurrences < 8) {
        occurrences++;
        pos += firstTerm.length;
      }
      score += 100 + occurrences * 12;
      if (cluster.id === currentClusterId) score += 25;

      hits.push({
        clusterId: cluster.id,
        clusterName: cluster.name,
        clusterColor: cluster.color,
        note,
        score,
        titleMatched: titleAny,
        snippet: buildSnippet(note.content, firstTerm),
      });
    }
  }

  return hits.sort((a, b) => b.score - a.score || b.note.updatedAt - a.note.updatedAt);
}
