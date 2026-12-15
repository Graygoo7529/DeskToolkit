export interface ShortcutConfig {
  prevTab: string;
  nextTab: string;
  openSearch: string;
}

export interface DeskTodoLocalPrefs {
  shortcuts: ShortcutConfig;
  launchSplash: boolean;
  sidebarCollapsed: boolean;
}

const STORAGE_KEY = "desktodo.shortcuts.v1";

export const DEFAULT_SHORTCUTS: ShortcutConfig = {
  prevTab: "Shift+Escape",
  nextTab: "Ctrl+Tab",
  openSearch: "Ctrl+K",
};

const DEFAULT_LOCAL_PREFS: DeskTodoLocalPrefs = {
  shortcuts: DEFAULT_SHORTCUTS,
  launchSplash: true,
  sidebarCollapsed: false,
};

export function readDeskTodoLocalPrefs(): DeskTodoLocalPrefs {
  if (typeof window === "undefined") return DEFAULT_LOCAL_PREFS;
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return DEFAULT_LOCAL_PREFS;
    const parsed = JSON.parse(raw) as Partial<DeskTodoLocalPrefs>;
    const sc = parsed.shortcuts ?? ({} as Partial<ShortcutConfig>);
    return {
      shortcuts: {
        prevTab:
          typeof sc.prevTab === "string" && sc.prevTab.trim()
            ? sc.prevTab
            : DEFAULT_SHORTCUTS.prevTab,
        nextTab:
          typeof sc.nextTab === "string" && sc.nextTab.trim()
            ? sc.nextTab
            : DEFAULT_SHORTCUTS.nextTab,
        openSearch:
          typeof sc.openSearch === "string" && sc.openSearch.trim()
            ? sc.openSearch
            : DEFAULT_SHORTCUTS.openSearch,
      },
      launchSplash: parsed.launchSplash !== false,
      sidebarCollapsed: Boolean(parsed.sidebarCollapsed),
    };
  } catch {
    return DEFAULT_LOCAL_PREFS;
  }
}

export function writeDeskTodoLocalPrefs(
  patch: Partial<DeskTodoLocalPrefs>,
): DeskTodoLocalPrefs {
  const prev = readDeskTodoLocalPrefs();
  const next: DeskTodoLocalPrefs = {
    shortcuts: patch.shortcuts ? { ...prev.shortcuts, ...patch.shortcuts } : prev.shortcuts,
    launchSplash:
      typeof patch.launchSplash === "boolean" ? patch.launchSplash : prev.launchSplash,
    sidebarCollapsed:
      typeof patch.sidebarCollapsed === "boolean"
        ? patch.sidebarCollapsed
        : prev.sidebarCollapsed,
  };
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(next));
  } catch {
    /* ignore */
  }
  return next;
}

const MODIFIER_KEYS = new Set(["Control", "Shift", "Alt", "Meta"]);

function normalizeKeyName(key: string): string {
  if (key === " ") return "Space";
  if (key.length === 1) return key.toUpperCase();
  return key;
}

export function recordShortcutFromEvent(event: KeyboardEvent): string | null {
  if (MODIFIER_KEYS.has(event.key)) return null;
  const parts: string[] = [];
  if (event.ctrlKey || event.metaKey) parts.push("Ctrl");
  if (event.altKey) parts.push("Alt");
  if (event.shiftKey) parts.push("Shift");
  const key = normalizeKeyName(event.key);
  // Require at least one modifier unless it's a function key (F1..F12)
  if (parts.length === 0 && !/^F\d{1,2}$/i.test(key)) return null;
  parts.push(key);
  return parts.join("+");
}

export function matchesShortcut(event: KeyboardEvent, combo: string): boolean {
  if (!combo) return false;
  const tokens = combo.split("+").filter(Boolean);
  if (!tokens.length) return false;
  const targetKey = tokens[tokens.length - 1].toLowerCase();
  const mods = new Set(tokens.slice(0, -1).map((m) => m.toLowerCase()));
  const wantCtrl = mods.has("ctrl") || mods.has("meta");
  const wantAlt = mods.has("alt");
  const wantShift = mods.has("shift");

  if ((event.ctrlKey || event.metaKey) !== wantCtrl) return false;
  if (event.altKey !== wantAlt) return false;
  if (event.shiftKey !== wantShift) return false;

  const actual = normalizeKeyName(event.key).toLowerCase();
  return actual === targetKey;
}

export function formatShortcutLabel(combo: string): string {
  return combo
    .split("+")
    .map((part) => {
      if (part === "Escape") return "Esc";
      if (part === "ArrowLeft") return "←";
      if (part === "ArrowRight") return "→";
      if (part === "ArrowUp") return "↑";
      if (part === "ArrowDown") return "↓";
      return part;
    })
    .join(" + ");
}

export function isDefaultShortcuts(sc: ShortcutConfig): boolean {
  return (
    sc.prevTab === DEFAULT_SHORTCUTS.prevTab &&
    sc.nextTab === DEFAULT_SHORTCUTS.nextTab &&
    sc.openSearch === DEFAULT_SHORTCUTS.openSearch
  );
}
