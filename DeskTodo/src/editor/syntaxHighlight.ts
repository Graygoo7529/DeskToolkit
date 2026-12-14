/**
 * Lightweight, zero-dependency Muted Mist syntax tokenizer for ProseMirror
 * code blocks in DeskTodo. Produces non-overlapping UTF-16 character spans.
 */

export const CODE_LANGUAGES = [
  { value: "", label: "code" },
  { value: "typescript", label: "TypeScript" },
  { value: "javascript", label: "JavaScript" },
  { value: "python", label: "Python" },
  { value: "rust", label: "Rust" },
  { value: "powershell", label: "PowerShell" },
  { value: "bash", label: "Shell" },
  { value: "json", label: "JSON" },
  { value: "toml", label: "TOML" },
  { value: "yaml", label: "YAML" },
  { value: "sql", label: "SQL" },
  { value: "go", label: "Go" },
  { value: "cpp", label: "C / C++" },
  { value: "html", label: "HTML" },
  { value: "css", label: "CSS" },
  { value: "markdown", label: "Markdown" },
] as const;

export interface HighlightSpan {
  from: number;
  to: number;
  cls: string;
}

const COMMON_KEYWORDS = new Set([
  "async", "await", "break", "case", "catch", "class", "const", "continue",
  "def", "default", "delete", "do", "elif", "else", "enum", "export", "extends",
  "false", "finally", "fn", "for", "from", "func", "function", "if", "impl",
  "import", "in", "interface", "is", "lambda", "let", "loop", "match", "mod",
  "mut", "new", "nil", "none", "None", "not", "null", "or", "package", "pass",
  "priv", "pub", "raise", "return", "select", "self", "Self", "static", "struct",
  "super", "switch", "then", "throw", "trait", "true", "True", "False", "try",
  "type", "typeof", "unsafe", "use", "var", "where", "while", "with", "yield",
  "SELECT", "FROM", "WHERE", "INSERT", "UPDATE", "DELETE", "JOIN", "LEFT",
  "RIGHT", "INNER", "GROUP", "BY", "ORDER", "LIMIT", "AS", "AND", "OR", "NOT",
]);

export function tokenizeCode(source: string, rawLang: string): HighlightSpan[] {
  const lang = rawLang.trim().toLowerCase();
  if (!source || source.length > 24000) return [];
  const hashComment = /^(py|python|rb|ruby|sh|bash|zsh|shell|powershell|ps1|toml|yaml|yml|r|dockerfile)$/.test(lang);
  const slashComment = !/^(json|html|xml|md|markdown|yaml|yml|toml)$/.test(lang);
  const spans: HighlightSpan[] = [];
  const n = source.length;
  let i = 0;

  while (i < n) {
    const ch = source[i];
    const next = source[i + 1];

    // Line comments: // or #
    if (slashComment && ch === "/" && next === "/") {
      const start = i;
      while (i < n && source[i] !== "\n") i++;
      spans.push({ from: start, to: i, cls: "lm-hl-comment" });
      continue;
    }
    if (slashComment && ch === "/" && next === "*") {
      const start = i;
      i += 2;
      while (i < n && !(source[i] === "*" && source[i + 1] === "/")) i++;
      i = Math.min(n, i + 2);
      spans.push({ from: start, to: i, cls: "lm-hl-comment" });
      continue;
    }
    if (hashComment && ch === "#") {
      const start = i;
      while (i < n && source[i] !== "\n") i++;
      spans.push({ from: start, to: i, cls: "lm-hl-comment" });
      continue;
    }

    // Strings: "...", '...', `...`
    if (ch === '"' || ch === "'" || ch === "`") {
      const quote = ch;
      const start = i;
      i++;
      while (i < n) {
        if (source[i] === "\\") {
          i += 2;
          continue;
        }
        if (source[i] === quote) {
          i++;
          break;
        }
        if (quote !== "`" && source[i] === "\n") break;
        i++;
      }
      // Check if JSON / object key followed by ':'
      let look = i;
      while (look < n && (source[look] === " " || source[look] === "\t")) look++;
      const isKey = quote === '"' && source[look] === ":";
      spans.push({ from: start, to: i, cls: isKey ? "lm-hl-attr" : "lm-hl-string" });
      continue;
    }

    // Numbers
    if (/[0-9]/.test(ch) && (i === 0 || !/[A-Za-z0-9_$]/.test(source[i - 1]))) {
      const start = i;
      if (ch === "0" && (next === "x" || next === "X" || next === "b" || next === "o")) {
        i += 2;
        while (i < n && /[0-9a-fA-F_]/.test(source[i])) i++;
      } else {
        while (i < n && /[0-9._eE+-]/.test(source[i])) i++;
      }
      spans.push({ from: start, to: i, cls: "lm-hl-number" });
      continue;
    }

    // Decorators / PowerShell variables / Macros
    if ((ch === "@" || ch === "$") && next && /[A-Za-z_]/.test(next)) {
      const start = i;
      i++;
      while (i < n && /[A-Za-z0-9_:-]/.test(source[i])) i++;
      spans.push({ from: start, to: i, cls: "lm-hl-meta" });
      continue;
    }

    // Identifiers & Keywords
    if (/[A-Za-z_]/.test(ch)) {
      const start = i;
      while (i < n && /[A-Za-z0-9_]/.test(source[i])) i++;
      const word = source.slice(start, i);
      if (COMMON_KEYWORDS.has(word)) {
        spans.push({ from: start, to: i, cls: "lm-hl-keyword" });
      } else if (source[i] === "(") {
        spans.push({ from: start, to: i, cls: "lm-hl-title" });
      } else if (/^[A-Z][A-Za-z0-9_]*$/.test(word)) {
        spans.push({ from: start, to: i, cls: "lm-hl-attr" });
      }
      continue;
    }

    i++;
  }

  return spans;
}
