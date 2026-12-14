import { useCallback, useEffect, useState } from "react";

export type LuminousBackdrop = "starfield" | "aurora" | "plain";
export type LuminousMotion = "subtle" | "vivid" | "off";
export type LuminousProseFont = "sans" | "serif";
export type LuminousAccent = "indigo" | "sky" | "jade";

export interface LuminousPrefs {
  backdrop: LuminousBackdrop;
  motion: LuminousMotion;
  proseFont: LuminousProseFont;
}

const STORAGE_KEY = "desktoolkit.luminous.prefs.v1";
const EVENT_NAME = "desktoolkit:luminous-prefs";

const DEFAULTS: LuminousPrefs = {
  backdrop: "starfield",
  motion: "subtle",
  proseFont: "sans",
};

export function readLuminousPrefs(): LuminousPrefs {
  if (typeof window === "undefined") return DEFAULTS;
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULTS;
    const parsed = JSON.parse(raw) as Partial<LuminousPrefs>;
    return {
      backdrop:
        parsed.backdrop === "aurora" || parsed.backdrop === "plain" || parsed.backdrop === "starfield"
          ? parsed.backdrop
          : DEFAULTS.backdrop,
      motion:
        parsed.motion === "vivid" || parsed.motion === "off" || parsed.motion === "subtle"
          ? parsed.motion
          : DEFAULTS.motion,
      proseFont: parsed.proseFont === "serif" ? "serif" : "sans",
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
  root.dataset.proseFont = prefs.proseFont;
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
