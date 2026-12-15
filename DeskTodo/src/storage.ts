import { invoke, isTauri } from "@tauri-apps/api/core";
import { CACHE_KEY, LEGACY_KEY, parseWorkspace, type Workspace } from "./model";

export const desktop = isTauri();
export interface StorageState {
  dataDir: string | null;
  suggestedDir: string;
  closeToTray?: boolean;
}
export interface Loaded { dataDir: string; workspace: Workspace }
export interface ViewState { clusterId: string; noteId: string; scrollTop: number; source: boolean }
export type LaunchKind = "folder" | "app" | "file" | "web" | "command";
export type ShellKind = "cmd" | "powershell";
export interface LaunchItemPayload {
  kind: LaunchKind;
  name: string;
  path: string;
  args: string;
  shell: ShellKind;
  loadProfile: boolean;
  keepOpen: boolean;
}

const VIEW_STATE_KEY = "desktodo-view-v1";
const BROWSER_TRAY_KEY = "desktodo.closeToTray.v1";
const BROWSER_PATH = "浏览器本地存储";

export async function getStorageState(): Promise<StorageState> {
  if (desktop) return invoke("get_state");
  return {
    dataDir: localStorage.getItem("desktodo-browser-ready") ? BROWSER_PATH : null,
    suggestedDir: BROWSER_PATH,
    closeToTray: localStorage.getItem(BROWSER_TRAY_KEY) === "true",
  };
}
export async function setCloseToTrayPref(enabled: boolean): Promise<boolean> {
  if (desktop) return invoke("set_close_to_tray", { enabled });
  try {
    localStorage.setItem(BROWSER_TRAY_KEY, enabled ? "true" : "false");
  } catch {
    /* ignore */
  }
  return enabled;
}
export async function hideMainWindowToTray(): Promise<void> {
  if (desktop) await invoke("hide_to_tray");
}
export async function exitDesktopApp(): Promise<void> {
  if (desktop) await invoke("exit_app");
}
export function legacyWorkspace(): Workspace | null {
  // Keep both old keys intact after migration.
  const raw = localStorage.getItem(CACHE_KEY) || localStorage.getItem(LEGACY_KEY);
  return raw ? parseWorkspace(raw) : null;
}
export async function readWorkspace(): Promise<Loaded> {
  if (desktop) return invoke("load_workspace");
  const raw = localStorage.getItem(CACHE_KEY);
  if (!raw) throw new Error("本地数据不存在，请重新选择数据目录。");
  return { dataDir: BROWSER_PATH, workspace: parseWorkspace(raw) };
}
export async function changeDirectory(path: string, seed: Workspace): Promise<Loaded> {
  if (desktop) return invoke("set_data_dir", { path, seed });
  localStorage.setItem(CACHE_KEY, JSON.stringify(seed));
  localStorage.setItem("desktodo-browser-ready", "yes");
  return { dataDir: BROWSER_PATH, workspace: seed };
}
export async function persist(path: string, workspace: Workspace) {
  if (desktop) await invoke("save_workspace", { path, workspace });
  else localStorage.setItem(CACHE_KEY, JSON.stringify(workspace));
}
export function persistSync(workspace: Workspace) {
  try { if (!desktop) localStorage.setItem(CACHE_KEY, JSON.stringify(workspace)); } catch { /* The unload path must not block the browser from closing. */ }
}
export function readViewState(dataDir: string): ViewState | null {
  try {
    const all = JSON.parse(localStorage.getItem(VIEW_STATE_KEY) || "{}") as Record<string, Partial<ViewState>>;
    const value = all[dataDir];
    if (!value || typeof value.clusterId !== "string" || typeof value.noteId !== "string" || !Number.isFinite(value.scrollTop)) return null;
    const scrollTop = value.scrollTop as number;
    return { clusterId: value.clusterId, noteId: value.noteId, scrollTop: Math.max(0, scrollTop), source: value.source === true };
  } catch { return null; }
}
export function writeViewState(dataDir: string, value: ViewState) {
  try {
    const all = JSON.parse(localStorage.getItem(VIEW_STATE_KEY) || "{}") as Record<string, ViewState>;
    all[dataDir] = { ...value, scrollTop: Math.max(0, value.scrollTop) };
    localStorage.setItem(VIEW_STATE_KEY, JSON.stringify(all));
  } catch { /* A session snapshot must never block note editing. */ }
}
export async function browseDirectory(): Promise<string | null> {
  if (!desktop) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const chosen = await open({ directory: true, multiple: false, title: "选择 DeskTodo 数据目录" });
  return typeof chosen === "string" ? chosen : null;
}
export async function browseLaunchTarget(kind: "folder" | "app" | "file"): Promise<string | null> {
  if (!desktop) return null;
  const { open } = await import("@tauri-apps/plugin-dialog");
  const chosen = await open({
    directory: kind === "folder",
    multiple: false,
    title: kind === "folder" ? "选择文件夹" : kind === "app" ? "选择应用程序或快捷方式" : "选择文档或脚本文件",
  });
  return typeof chosen === "string" ? chosen : null;
}
export async function detectPathKind(path: string): Promise<"folder" | "app" | "file"> {
  if (desktop) {
    try {
      const detected = await invoke<string>("path_kind", { path });
      if (detected === "folder" || detected === "app" || detected === "file") return detected;
    } catch {
      /* Fallback to extension heuristic */
    }
  }
  const clean = path.trim().replace(/[\\/]+$/, "");
  if (/\.(exe|lnk|bat|cmd|appref-ms)$/i.test(clean)) return "app";
  if (/\.[a-z0-9]{1,8}$/i.test(clean.split(/[\\/]/).pop() || "")) return "file";
  return "folder";
}
export async function launchResource(item: LaunchItemPayload): Promise<void> {
  if (desktop) {
    await invoke("launch_item", { item });
    return;
  }
  (window as unknown as { __lastLaunchedItem?: LaunchItemPayload }).__lastLaunchedItem = item;
  if (item.kind === "web" && /^https?:\/\//i.test(item.path)) {
    window.open(item.path, "_blank", "noopener,noreferrer");
  }
}
export async function openExternalLink(url: string): Promise<void> {
  const clean = url.trim();
  if (!/^(https?:|mailto:)/i.test(clean)) return;
  if (desktop) {
    await invoke("open_external_url", { url: clean });
  } else {
    (window as unknown as { __lastOpenedUrl?: string }).__lastOpenedUrl = clean;
    window.open(clean, "_blank", "noopener,noreferrer");
  }
}
export async function openDirectory() {
  if (desktop) await invoke("open_data_dir");
}
export async function openNoteFile(noteId: string) {
  if (desktop) await invoke("open_note_file", { noteId });
}
export async function preserveAndReload(path: string, workspace: Workspace): Promise<Loaded> {
  return invoke("preserve_and_reload", { path, workspace });
}

// Serialize writes and coalesce pending typing; never issue a late write after a directory switch.
export class SaveQueue {
  private tail: Promise<void> = Promise.resolve();
  private revision = 0;
  save(path: string, workspace: Workspace): Promise<void> {
    const ticket = ++this.revision;
    const task = this.tail.catch(() => undefined).then(async () => {
      if (ticket === this.revision) await persist(path, workspace);
    });
    this.tail = task;
    return task;
  }
  async flush() { await this.tail; }
  reset() { this.revision++; this.tail = Promise.resolve(); }
}
