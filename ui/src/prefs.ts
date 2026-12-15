import { useCallback, useEffect, useState } from "react";

export type LuminousBackdrop = "starfield" | "aurora" | "plain";
export type LuminousMotion = "subtle" | "vivid" | "off";
export type LuminousProseFont = "sans" | "serif" | "noto_all";
export type LuminousProseSize = number; // 12..24 px
export type LuminousCodeSize = number; // 11..20 px
export type LuminousCanvasMode = "starveil" | "sheet";
export type LuminousAccent = "indigo" | "sky" | "jade";

export interface LuminousPrefs {
  backdrop: LuminousBackdrop;
  motion: LuminousMotion;
  proseFont: LuminousProseFont;
  proseSize: number;
  proseLineHeight: number;
  proseTracking: number;
  codeSize: number;
  canvasMode: LuminousCanvasMode;
}

const STORAGE_KEY = "desktoolkit.luminous.prefs.v1";
const EVENT_NAME = "desktoolkit:luminous-prefs";

export const DEFAULT_TYPOGRAPHY_PREFS = {
  proseFont: "sans" as LuminousProseFont,
  proseSize: 15,
  proseLineHeight: 1.76,
  proseTracking: 0,
  codeSize: 13,
} as const;

const DEFAULTS: LuminousPrefs = {
  backdrop: "starfield",
  motion: "subtle",
  ...DEFAULT_TYPOGRAPHY_PREFS,
  canvasMode: "starveil",
};

export function isDefaultTypographyPrefs(prefs: LuminousPrefs): boolean {
  return (
    prefs.proseFont === DEFAULT_TYPOGRAPHY_PREFS.proseFont &&
    prefs.proseSize === DEFAULT_TYPOGRAPHY_PREFS.proseSize &&
    Math.abs(prefs.proseLineHeight - DEFAULT_TYPOGRAPHY_PREFS.proseLineHeight) < 0.005 &&
    Math.abs(prefs.proseTracking - DEFAULT_TYPOGRAPHY_PREFS.proseTracking) < 0.001 &&
    prefs.codeSize === DEFAULT_TYPOGRAPHY_PREFS.codeSize
  );
}

function clampProseSize(v: unknown): number {
  if (typeof v !== "number" || !Number.isFinite(v)) return DEFAULTS.proseSize;
  return Math.min(24, Math.max(12, Math.round(v)));
}

function clampCodeSize(v: unknown): number {
  if (typeof v !== "number" || !Number.isFinite(v)) return DEFAULTS.codeSize;
  return Math.min(20, Math.max(11, Math.round(v)));
}

function clampLineHeight(v: unknown, legacyLeading?: unknown): number {
  if (typeof v === "number" && Number.isFinite(v)) {
    return Math.round(Math.min(2.2, Math.max(1.45, v)) * 100) / 100;
  }
  if (legacyLeading === "compact") return 1.56;
  if (legacyLeading === "airy") return 1.94;
  return DEFAULTS.proseLineHeight;
}

function clampTracking(v: unknown): number {
  if (typeof v !== "number" || !Number.isFinite(v)) return DEFAULTS.proseTracking;
  const clamped = Math.min(0.1, Math.max(-0.02, v));
  return Math.round(clamped * 1000) / 1000;
}

export function readLuminousPrefs(): LuminousPrefs {
  if (typeof window === "undefined") return DEFAULTS;
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULTS;
    const parsed = JSON.parse(raw) as Partial<LuminousPrefs> & { proseLeading?: unknown };
    return {
      backdrop:
        parsed.backdrop === "aurora" || parsed.backdrop === "plain" || parsed.backdrop === "starfield"
          ? parsed.backdrop
          : DEFAULTS.backdrop,
      motion:
        parsed.motion === "vivid" || parsed.motion === "off" || parsed.motion === "subtle"
          ? parsed.motion
          : DEFAULTS.motion,
      proseFont:
        parsed.proseFont === "serif" || parsed.proseFont === "noto_all"
          ? parsed.proseFont
          : "sans",
      proseSize: clampProseSize(parsed.proseSize),
      proseLineHeight: clampLineHeight(parsed.proseLineHeight, parsed.proseLeading),
      proseTracking: clampTracking(parsed.proseTracking),
      codeSize: clampCodeSize(parsed.codeSize),
      canvasMode: parsed.canvasMode === "sheet" ? "sheet" : "starveil",
    };
  } catch {
    return DEFAULTS;
  }
}

export function applyLuminousPrefs(prefs: LuminousPrefs, accent?: LuminousAccent): void {
  if (typeof document === "undefined") return;
  const root = document.documentElement;
  root.classList.add("dark");
  root.dataset.backdrop = prefs.backdrop;
  root.dataset.backdropMotion = prefs.motion;
  root.dataset.proseFont = prefs.proseFont === "sans" ? "sans" : "serif";
  root.dataset.uiFont = prefs.proseFont === "noto_all" ? "noto_serif" : "sans";
  root.dataset.canvasMode = prefs.canvasMode;
  root.style.setProperty("--lm-prose-size", `${clampProseSize(prefs.proseSize)}px`);
  root.style.setProperty("--lm-prose-leading", clampLineHeight(prefs.proseLineHeight).toFixed(2));
  root.style.setProperty("--lm-prose-tracking", `${clampTracking(prefs.proseTracking)}em`);
  root.style.setProperty("--lm-code-size", `${clampCodeSize(prefs.codeSize)}px`);
  if (accent) {
    root.dataset.appAccent = accent;
  }
}

export function initLuminousTheme(accent: LuminousAccent = "indigo"): LuminousPrefs {
  const prefs = readLuminousPrefs();
  applyLuminousPrefs(prefs, accent);
  return prefs;
}

export function writeLuminousPrefs(patch: Partial<LuminousPrefs>): LuminousPrefs {
  const next = { ...readLuminousPrefs(), ...patch };
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    /* Ignore quota errors in restricted sandboxes */
  }
  applyLuminousPrefs(next);
  window.dispatchEvent(new CustomEvent<LuminousPrefs>(EVENT_NAME, { detail: next }));
  return next;
}

export function useLuminousPrefs(): [LuminousPrefs, (patch: Partial<LuminousPrefs>) => void] {
  const [prefs, setPrefs] = useState<LuminousPrefs>(() => readLuminousPrefs());

  useEffect(() => {
    applyLuminousPrefs(prefs);
    const onSync = (event: Event) => {
      const custom = event as CustomEvent<LuminousPrefs>;
      setPrefs(custom.detail ?? readLuminousPrefs());
    };
    window.addEventListener(EVENT_NAME, onSync);
    return () => window.removeEventListener(EVENT_NAME, onSync);
  }, []);

  const update = useCallback((patch: Partial<LuminousPrefs>) => {
    setPrefs(writeLuminousPrefs(patch));
  }, []);

  return [prefs, update];
}
