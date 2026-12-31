import katex from "katex";

export interface SafeSvgNode {
  tag: string;
  attrs: Record<string, string>;
  children: SafeSvgNode[];
  text?: string;
}

const ALLOWED_SVG_TAGS: Record<string, string> = {
  svg: "svg",
  g: "g",
  rect: "rect",
  circle: "circle",
  ellipse: "ellipse",
  line: "line",
  polyline: "polyline",
  polygon: "polygon",
  path: "path",
  text: "text",
  tspan: "tspan",
  defs: "defs",
  marker: "marker",
  lineargradient: "linearGradient",
  radialgradient: "radialGradient",
  stop: "stop",
};

const BLOCKED_SUBTREE_TAGS = new Set([
  "script",
  "foreignobject",
  "iframe",
  "object",
  "embed",
  "style",
  "image",
  "use",
  "a",
  "animate",
  "animatetransform",
  "animatemotion",
  "set",
]);

const ALLOWED_SVG_ATTRS: Record<string, string> = {
  viewbox: "viewBox",
  width: "width",
  height: "height",
  x: "x",
  y: "y",
  x1: "x1",
  y1: "y1",
  x2: "x2",
  y2: "y2",
  cx: "cx",
  cy: "cy",
  r: "r",
  rx: "rx",
  ry: "ry",
  d: "d",
  points: "points",
  fill: "fill",
  "fill-opacity": "fillOpacity",
  "fill-rule": "fillRule",
  stroke: "stroke",
  "stroke-width": "strokeWidth",
  "stroke-dasharray": "strokeDasharray",
  "stroke-dashoffset": "strokeDashoffset",
  "stroke-linecap": "strokeLinecap",
  "stroke-linejoin": "strokeLinejoin",
  "stroke-opacity": "strokeOpacity",
  opacity: "opacity",
  transform: "transform",
  "text-anchor": "textAnchor",
  "dominant-baseline": "dominantBaseline",
  "alignment-baseline": "alignmentBaseline",
  "font-size": "fontSize",
  "font-weight": "fontWeight",
  "font-family": "fontFamily",
  "font-style": "fontStyle",
  dx: "dx",
  dy: "dy",
  id: "id",
  markerwidth: "markerWidth",
  markerheight: "markerHeight",
  refx: "refX",
  refy: "refY",
  orient: "orient",
  markerunits: "markerUnits",
  "marker-end": "markerEnd",
  "marker-start": "markerStart",
  "marker-mid": "markerMid",
  offset: "offset",
  "stop-color": "stopColor",
  "stop-opacity": "stopOpacity",
  gradientunits: "gradientUnits",
  gradienttransform: "gradientTransform",
};

function isSafeSvgAttrValue(attrKey: string, val: string): boolean {
  const trimmed = val.trim();
  if (trimmed.length > 4096) return false;
  const low = trimmed.toLowerCase();
  if (
    low.includes("javascript:") ||
    low.includes("vbscript:") ||
    low.includes("data:") ||
    low.includes("http://") ||
    low.includes("https://") ||
    low.includes("expression(")
  ) {
    return false;
  }
  // `url(...)` is only permitted for local `#fragment` marker/gradient IDs
  if (low.includes("url(")) {
    return /^url\(\s*#[A-Za-z0-9_.-]+\s*\)$/i.test(trimmed);
  }
  if (attrKey === "id") {
    return /^[A-Za-z0-9_.-]{1,64}$/.test(trimmed);
  }
  return true;
}

function decodeXmlEntities(s: string): string {
  return s
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&apos;/g, "'")
    .replace(/&amp;/g, "&");
}

function parseTagAttrs(rawAttrs: string): Record<string, string> {
  const out: Record<string, string> = {};
  const attrRe = /([A-Za-z_:][A-Za-z0-9_.:-]*)\s*=\s*(?:"([^"]*)"|'([^']*)')/g;
  let m: RegExpExecArray | null;
  while ((m = attrRe.exec(rawAttrs)) !== null) {
    const rawName = m[1].toLowerCase();
    if (rawName.startsWith("on")) continue;
    const mapped = ALLOWED_SVG_ATTRS[rawName];
    if (!mapped) continue;
    const rawVal = decodeXmlEntities(m[2] ?? m[3] ?? "").trim();
    if (!isSafeSvgAttrValue(rawName, rawVal)) continue;
    out[mapped] = rawVal;
  }
  return out;
}

/**
 * Parse and sanitize an inline `<svg>...</svg>` diagram into a pure whitelisted AST
 * suitable for constructing React SVG elements without `dangerouslySetInnerHTML`.
 */
export function parseSafeSvgAst(rawInput: string): SafeSvgNode | null {
  const cleaned = rawInput
    .replace(/<!--[\s\S]*?-->/g, "")
    .trim();
  const startIdx = cleaned.toLowerCase().indexOf("<svg");
  if (startIdx < 0) return null;
  const src = cleaned.slice(startIdx);

  const tokenRe = /<\/?([A-Za-z][A-Za-z0-9:_-]*)([^>]*?)(\/?)>|([^<]+)/g;
  const stack: SafeSvgNode[] = [];
  let root: SafeSvgNode | null = null;
  let blockedDepth = 0;
  let blockedTag = "";
  let nodeCount = 0;

  let m: RegExpExecArray | null;
  while ((m = tokenRe.exec(src)) !== null) {
    if (m[4] !== undefined) {
      if (blockedDepth > 0 || stack.length === 0) continue;
      const parent = stack[stack.length - 1];
      if (parent.tag === "text" || parent.tag === "tspan") {
        const txt = decodeXmlEntities(m[4]);
        if (txt.trim().length > 0) {
          parent.text = (parent.text ?? "") + txt;
        }
      }
      continue;
    }

    const full = m[0];
    const isClosing = full.startsWith("</");
    const rawTag = m[1].toLowerCase();
    const rawAttrs = m[2] || "";
    const isSelfClosing = m[3] === "/";

    if (blockedDepth > 0) {
      if (!isClosing && !isSelfClosing && rawTag === blockedTag) {
        blockedDepth += 1;
      } else if (isClosing && rawTag === blockedTag) {
        blockedDepth -= 1;
      }
      continue;
    }

    if (BLOCKED_SUBTREE_TAGS.has(rawTag)) {
      if (!isClosing && !isSelfClosing) {
        blockedDepth = 1;
        blockedTag = rawTag;
      }
      continue;
    }

    const canonicalTag = ALLOWED_SVG_TAGS[rawTag];
    if (!canonicalTag) {
      continue;
    }

    if (isClosing) {
      for (let idx = stack.length - 1; idx >= 0; idx--) {
        if (stack[idx].tag === canonicalTag) {
          stack.length = idx;
          break;
        }
      }
      if (stack.length === 0 && root) {
        break;
      }
      continue;
    }

    nodeCount += 1;
    if (nodeCount > 400) break;

    const attrs = parseTagAttrs(rawAttrs);
    if (canonicalTag === "svg") {
      if (!attrs.viewBox) {
        const w = Number.parseFloat(attrs.width || "420") || 420;
        const h = Number.parseFloat(attrs.height || "180") || 180;
        attrs.viewBox = `0 0 ${Math.max(40, Math.round(w))} ${Math.max(30, Math.round(h))}`;
      }
      delete attrs.width;
      delete attrs.height;
    }

    const node: SafeSvgNode = {
      tag: canonicalTag,
      attrs,
      children: [],
    };

    if (!root) {
      if (canonicalTag !== "svg") return null;
      root = node;
    } else if (stack.length > 0) {
      stack[stack.length - 1].children.push(node);
    }

    if (!isSelfClosing) {
      stack.push(node);
    }
  }

  return root;
}

/**
 * Render LaTeX formula string (`$...$` or `$$...$$`) offline via bundled KaTeX with `trust: false`.
 */
export function renderLatexToSafeHtml(tex: string, displayMode: boolean): string {
  const source = tex.trim();
  if (!source) return "";
  try {
    return katex.renderToString(source, {
      displayMode,
      throwOnError: false,
      strict: "ignore",
      trust: false,
      output: "htmlAndMathml",
    });
  } catch {
    return source
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;");
  }
}

export type InlineMathSegment =
  | { kind: "text"; value: string }
  | { kind: "math"; tex: string };

/**
 * Split a single paragraph/line into plain text and currency-safe `$ ... $` inline math segments.
 * - Escaped `\$` becomes literal `$` in text segments;
 * - Currency ranges like `$0.07/min to $0.05/min` or `$100 / $500` are preserved as literal text.
 */
export function splitCurrencySafeInlineMath(input: string): InlineMathSegment[] {
  if (!input.includes("$")) {
    return [{ kind: "text", value: input }];
  }
  const out: InlineMathSegment[] = [];
  let buf = "";
  let i = 0;

  const flushText = () => {
    if (buf.length > 0) {
      out.push({ kind: "text", value: buf });
      buf = "";
    }
  };

  while (i < input.length) {
    const ch = input[i];
    if (ch === "\\" && input[i + 1] === "$") {
      buf += "$";
      i += 2;
      continue;
    }
    if (ch === "$") {
      // Do not open inline math on `$$` or when followed by whitespace/end
      const next = input[i + 1] ?? "";
      const prev = i > 0 ? input[i - 1] : "";
      if (
        next === "$" ||
        !next ||
        /\s/.test(next) ||
        /[0-9A-Za-z]/.test(prev)
      ) {
        buf += "$";
        i += 1;
        continue;
      }

      // Scan for the VERY FIRST unescaped `$` on the same line:
      // An inline math span can never contain an unescaped `$`, so if the next `$` is not a valid
      // closing delimiter (e.g. preceded by whitespace as in `$0.07/min to $0.05/min`), this `$`
      // is literal currency text rather than a math opener!
      let closeIdx = -1;
      let j = i + 1;
      while (j < input.length) {
        if (input[j] === "\n") break;
        if (input[j] === "\\" && j + 1 < input.length) {
          j += 2;
          continue;
        }
        if (input[j] === "$") {
          const beforeClose = input[j - 1] ?? "";
          const afterClose = input[j + 1] ?? "";
          if (
            !/\s/.test(beforeClose) &&
            afterClose !== "$" &&
            !/[0-9A-Za-z]/.test(afterClose)
          ) {
            closeIdx = j;
          }
          break;
        }
        j += 1;
      }

      if (closeIdx > i + 1) {
        const candidate = input.slice(i + 1, closeIdx);
        // Guard against pure numeric currency tokens like `$100$` or `$0.05/min and `
        const looksLikePlainCurrency =
          /^[0-9][0-9.,/\sA-Za-z-]*$/.test(candidate) &&
          !/[\\^_=+<>]/.test(candidate);
        if (!looksLikePlainCurrency) {
          flushText();
          out.push({ kind: "math", tex: candidate });
          i = closeIdx + 1;
          continue;
        }
      }
    }

    buf += ch;
    i += 1;
  }

  flushText();
  return out;
}
