import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { createPortal } from "react-dom";
import type { Editor } from "@tiptap/core";
import {
  AuroraButton,
  HorizontalScrollStrip,
  LuminousSwitch,
  StageBackdropFx,
  StageCrest,
  TopBar,
} from "@desktoolkit/ui";
import {
  colors,
  createWorkspace,
  errorText,
  newNote,
  uid,
  type Note,
  type Workspace,
} from "./model";
import {
  changeDirectory,
  desktop,
  exitDesktopApp,
  getStorageState,
  hideMainWindowToTray,
  legacyWorkspace,
  openNoteFile,
  persistSync,
  preserveAndReload,
  readViewState,
  readWorkspace,
  SaveQueue,
  setCloseToTrayPref,
  writeViewState,
  type Loaded,
  type ViewState,
} from "./storage";
import {
  DEFAULT_SHORTCUTS,
  formatShortcutLabel,
  isDefaultShortcuts,
  matchesShortcut,
  readDeskTodoLocalPrefs,
  recordShortcutFromEvent,
  writeDeskTodoLocalPrefs,
  type DeskTodoLocalPrefs,
  type ShortcutConfig,
} from "./shortcuts";
import DirectoryForm from "./DirectoryForm";
import Modal from "./Modal";
import Icon from "./Icons";
import NoteEditor from "./editor/NoteEditor";
import FloatingOutline from "./editor/FloatingOutline";
import {
  extractMarkdownSections,
  searchWorkspaceNotes,
  type SearchScope,
} from "./editor/markdownSections";
import SortableList from "./SortableList";
import FolderMenu from "./FolderMenu";
import NebulaSplash from "./NebulaSplash";

const AUTOSAVE_DELAY = 5000;

export default function App() {
  const [workspace, setWorkspace] = useState<Workspace | null>(null);
  const [workspaceEpoch, setWorkspaceEpoch] = useState(0);
  const workspaceRef = useRef<Workspace | null>(null);
  const pathRef = useRef("");
  const queue = useRef(new SaveQueue());
  const [dataDir, setDataDir] = useState("");
  const [suggested, setSuggested] = useState("");
  const [starting, setStarting] = useState(true);
  const [setup, setSetup] = useState(false);
  const [startupError, setStartupError] = useState("");
  const [oldWorkspace, setOldWorkspace] = useState<Workspace | null>(null);
  const [clusterId, setClusterId] = useState("");
  const [noteId, setNoteId] = useState("");

  const [closeToTray, setCloseToTray] = useState(false);
  const closeToTrayRef = useRef(false);
  const [localPrefs, setLocalPrefs] = useState<DeskTodoLocalPrefs>(() =>
    readDeskTodoLocalPrefs(),
  );
  const [recordingKey, setRecordingKey] = useState<keyof ShortcutConfig | null>(null);

  const [search, setSearch] = useState("");
  const [searchScope, setSearchScope] = useState<SearchScope>("global");
  const [searchPopoverOpen, setSearchPopoverOpen] = useState(false);
  const [searchPopPos, setSearchPopPos] = useState({ top: 58, right: 90 });
  const [activeHitIdx, setActiveHitIdx] = useState(0);
  const searchTriggerRef = useRef<HTMLButtonElement>(null);
  const searchPopRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);

  const [tabsOverflowing, setTabsOverflowing] = useState(false);
  const [tabListOpen, setTabListOpen] = useState(false);
  const [tabListPos, setTabListPos] = useState({ top: 96, right: 24 });
  const tabListTriggerRef = useRef<HTMLButtonElement>(null);
  const tabListPopRef = useRef<HTMLDivElement>(null);

  const [source, setSource] = useState(false);
  const [outlinePinned, setOutlinePinned] = useState(false);
  const [storageOpen, setStorageOpen] = useState(false);
  const [reloading, setReloading] = useState(false);
  const [folderDialog, setFolderDialog] = useState<"new" | "rename" | null>(null);
  const [folderName, setFolderName] = useState("");
  const [deleting, setDeleting] = useState(false);
  const [deletingFolderId, setDeletingFolderId] = useState("");
  const [toast, setToast] = useState("");
  const [saveState, setSaveState] = useState<"saved" | "pending" | "saving" | "error">("saved");
  const [saveError, setSaveError] = useState("");

  const saveVersion = useRef(0);
  const dirtyVersion = useRef(0);
  const pendingSave = useRef(false);
  const autosaveTimer = useRef<number | null>(null);
  const title = useRef<HTMLInputElement>(null);
  const editor = useRef<Editor | null>(null);
  const closeNeeded = useRef(false);
  const scroll = useRef<HTMLDivElement>(null);
  const viewState = useRef<ViewState>({
    clusterId: "",
    noteId: "",
    scrollTop: 0,
    source: false,
  });
  const restoreScrollTop = useRef(0);
  const viewSaveTimer = useRef<number | null>(null);
  const [historyCap, setHistoryCap] = useState({ undo: false, redo: false });

  closeToTrayRef.current = closeToTray;

  const updateLocalPrefs = useCallback((patch: Partial<DeskTodoLocalPrefs>) => {
    setLocalPrefs(writeDeskTodoLocalPrefs(patch));
  }, []);

  const handleToggleCloseToTray = useCallback(async (enabled: boolean) => {
    try {
      const next = await setCloseToTrayPref(enabled);
      closeToTrayRef.current = next;
      setCloseToTray(next);
      setToast(next ? "已开启关闭后后台托盘托管" : "已关闭后台托盘托管");
    } catch (e) {
      setToast("后台托管设置失败：" + errorText(e));
    }
  }, []);

  const saveViewState = useCallback(() => {
    if (!pathRef.current || !viewState.current.clusterId || !viewState.current.noteId) return;
    writeViewState(pathRef.current, {
      ...viewState.current,
      scrollTop: scroll.current?.scrollTop ?? viewState.current.scrollTop,
    });
  }, []);

  const scheduleViewStateSave = useCallback(() => {
    if (viewSaveTimer.current !== null) window.clearTimeout(viewSaveTimer.current);
    viewSaveTimer.current = window.setTimeout(() => {
      viewSaveTimer.current = null;
      saveViewState();
    }, 180);
  }, [saveViewState]);

  const load = useCallback((loaded: Loaded) => {
    if (autosaveTimer.current !== null) {
      window.clearTimeout(autosaveTimer.current);
      autosaveTimer.current = null;
    }
    if (viewSaveTimer.current !== null) {
      window.clearTimeout(viewSaveTimer.current);
      viewSaveTimer.current = null;
    }
    pendingSave.current = false;
    const remembered = readViewState(loaded.dataDir);
    const firstCluster = loaded.workspace.clusters[0];
    const selectedCluster =
      loaded.workspace.clusters.find((c) => c.id === remembered?.clusterId) || firstCluster;
    const selectedNoteId = selectedCluster.notes.some((n) => n.id === remembered?.noteId)
      ? remembered!.noteId
      : selectedCluster.notes[0]?.id || "";
    const restoresCurrentNote =
      !!remembered &&
      selectedCluster.id === remembered.clusterId &&
      selectedNoteId === remembered.noteId;
    restoreScrollTop.current = restoresCurrentNote ? remembered!.scrollTop : 0;
    viewState.current = {
      clusterId: selectedCluster.id,
      noteId: selectedNoteId,
      scrollTop: restoreScrollTop.current,
      source: restoresCurrentNote && remembered!.source,
    };
    workspaceRef.current = loaded.workspace;
    pathRef.current = loaded.dataDir;
    setWorkspace(loaded.workspace);
    setDataDir(loaded.dataDir);
    setWorkspaceEpoch((epoch) => epoch + 1);
    setSource(viewState.current.source);
    setSearch("");
    setSearchPopoverOpen(false);
    setClusterId(selectedCluster.id);
    setNoteId(selectedNoteId);
    setSetup(false);
    setSaveState("saved");
    setSaveError("");
    setStartupError("");
    closeNeeded.current = false;
  }, []);

  const start = useCallback(async () => {
    setStarting(true);
    setStartupError("");
    try {
      const state = await getStorageState();
      setSuggested(state.suggestedDir);
      const trayEnabled = Boolean(state.closeToTray);
      closeToTrayRef.current = trayEnabled;
      setCloseToTray(trayEnabled);
      if (state.dataDir) load(await readWorkspace());
      else {
        setOldWorkspace(legacyWorkspace());
        setSetup(true);
      }
    } catch (e) {
      setStartupError(errorText(e));
    } finally {
      setStarting(false);
    }
  }, [load]);

  useEffect(() => {
    void start();
  }, [start]);

  useEffect(() => {
    if (!workspace || !noteId || !pathRef.current) return;
    const frame = window.requestAnimationFrame(() => {
      if (scroll.current) scroll.current.scrollTop = restoreScrollTop.current;
      restoreScrollTop.current = 0;
    });
    return () => window.cancelAnimationFrame(frame);
  }, [workspaceEpoch, noteId]);

  useEffect(() => {
    if (!pathRef.current || !noteId) return;
    const frame = window.requestAnimationFrame(saveViewState);
    return () => window.cancelAnimationFrame(frame);
  }, [clusterId, noteId, source, dataDir, saveViewState]);

  const save = useCallback((next: Workspace) => {
    if (autosaveTimer.current !== null) {
      window.clearTimeout(autosaveTimer.current);
      autosaveTimer.current = null;
    }
    pendingSave.current = false;
    const version = ++saveVersion.current;
    const dirtyAtSave = dirtyVersion.current;
    setSaveState("saving");
    setSaveError("");
    closeNeeded.current = true;
    void queue.current
      .save(pathRef.current, next)
      .then(() => {
        if (
          version === saveVersion.current &&
          dirtyAtSave === dirtyVersion.current &&
          !pendingSave.current
        ) {
          setSaveState("saved");
          closeNeeded.current = false;
        }
      })
      .catch((e) => {
        if (
          version === saveVersion.current &&
          dirtyAtSave === dirtyVersion.current &&
          !pendingSave.current
        ) {
          setSaveState("error");
          setSaveError(errorText(e));
        }
      });
  }, []);

  const scheduleSave = useCallback(() => {
    dirtyVersion.current++;
    pendingSave.current = true;
    setSaveState("pending");
    setSaveError("");
    closeNeeded.current = true;
    if (autosaveTimer.current !== null) window.clearTimeout(autosaveTimer.current);
    autosaveTimer.current = window.setTimeout(() => {
      autosaveTimer.current = null;
      if (workspaceRef.current) save(workspaceRef.current);
    }, AUTOSAVE_DELAY);
  }, [save]);

  const flushPending = useCallback(async () => {
    if (autosaveTimer.current !== null) {
      window.clearTimeout(autosaveTimer.current);
      autosaveTimer.current = null;
    }
    if (pendingSave.current && workspaceRef.current) save(workspaceRef.current);
    await queue.current.flush();
  }, [save]);

  const commit = useCallback(
    (next: Workspace) => {
      workspaceRef.current = next;
      setWorkspace(next);
      scheduleSave();
    },
    [scheduleSave],
  );

  const updateNote = useCallback(
    (changes: Partial<Note>) => {
      const previous = workspaceRef.current;
      if (!previous) return;
      commit({
        clusters: previous.clusters.map((c) =>
          c.id === clusterId
            ? {
                ...c,
                notes: c.notes.map((n) =>
                  n.id === noteId ? { ...n, ...changes, updatedAt: Date.now() } : n,
                ),
              }
            : c,
        ),
      });
    },
    [clusterId, noteId, commit],
  );

  const updateContent = useCallback(
    (content: string) => updateNote({ content }),
    [updateNote],
  );

  const cluster = workspace?.clusters.find((c) => c.id === clusterId);
  const note = cluster?.notes.find((n) => n.id === noteId);
  const folderToDelete = workspace?.clusters.find((c) => c.id === deletingFolderId);
  viewState.current.clusterId = clusterId;
  viewState.current.noteId = noteId;
  viewState.current.source = source;

  const searchHits = useMemo(
    () => searchWorkspaceNotes(workspace, clusterId, search, searchScope),
    [workspace, clusterId, search, searchScope],
  );

  const visibleNotes = useMemo(() => {
    if (!cluster) return [];
    if (!search.trim() || searchScope === "global") return cluster.notes;
    return searchHits.map((h) => h.note);
  }, [cluster, search, searchScope, searchHits]);

  const noteHasHeadings = useMemo(
    () => (note ? extractMarkdownSections(note.content).length > 0 : false),
    [note?.content],
  );

  const noteTodoSummary = useMemo(() => {
    if (!note?.content) return { done: 0, total: 0 };
    let done = 0;
    let total = 0;
    let fence: string | null = null;
    let inTodoBlock = false;
    for (const line of note.content.split(/\r?\n/)) {
      const openOrClose = /^(`{3,})(.*)$/.exec(line.trim());
      if (openOrClose) {
        if (!fence) {
          fence = openOrClose[1];
          const lang = openOrClose[2].trim().split(/\s+/)[0]?.toLowerCase() || "";
          inTodoBlock = lang === "todo";
          continue;
        }
        if (openOrClose[1].length >= fence.length && !openOrClose[2].trim()) {
          fence = null;
          inTodoBlock = false;
          continue;
        }
      }
      if (fence && !inTodoBlock) continue;
      const m = /^\s*[-*+]\s+\[([ xX])\](?:\s|$)/.exec(line);
      if (m) {
        total++;
        if (m[1].toLowerCase() === "x") done++;
      }
    }
    return { done, total };
  }, [note?.content]);

  const switchNote = useCallback((id: string) => {
    restoreScrollTop.current = 0;
    setNoteId(id);
    setSource(false);
  }, []);

  const cycleNoteTab = useCallback(
    (step: -1 | 1) => {
      if (visibleNotes.length <= 1) return;
      const idx = visibleNotes.findIndex((n) => n.id === noteId);
      const base = idx >= 0 ? idx : 0;
      const next = visibleNotes[(base + step + visibleNotes.length) % visibleNotes.length];
      if (next) switchNote(next.id);
    },
    [visibleNotes, noteId, switchNote],
  );

  const openSearchPopover = useCallback((forceScope?: SearchScope) => {
    if (forceScope) setSearchScope(forceScope);
    if (searchTriggerRef.current) {
      const rect = searchTriggerRef.current.getBoundingClientRect();
      setSearchPopPos({
        top: Math.round(rect.bottom + 7),
        right: Math.max(14, Math.round(window.innerWidth - rect.right - 20)),
      });
    }
    setSearchPopoverOpen(true);
    window.requestAnimationFrame(() => {
      searchInputRef.current?.focus();
      searchInputRef.current?.select();
    });
  }, []);

  const toggleSearchPopover = useCallback(() => {
    if (searchPopoverOpen) {
      setSearchPopoverOpen(false);
    } else {
      openSearchPopover();
    }
  }, [openSearchPopover, searchPopoverOpen]);

  const jumpToSearchHit = (targetClusterId: string, targetNoteId: string) => {
    restoreScrollTop.current = 0;
    setClusterId(targetClusterId);
    setNoteId(targetNoteId);
    setSource(false);
    setSearchPopoverOpen(false);
  };

  const addNote = useCallback(() => {
    const current = workspaceRef.current;
    if (!current || !clusterId) return;
    const n = newNote();
    commit({
      clusters: current.clusters.map((c) =>
        c.id === clusterId ? { ...c, notes: [...c.notes, n] } : c,
      ),
    });
    setSearch("");
    setSearchPopoverOpen(false);
    setSource(false);
    setNoteId(n.id);
    requestAnimationFrame(() => title.current?.select());
  }, [clusterId, commit]);

  const applyDirectory = async (path: string) => {
    saveViewState();
    await flushPending();
    const seed = workspaceRef.current || oldWorkspace || createWorkspace();
    const loaded = await changeDirectory(path, seed);
    load(loaded);
    setStorageOpen(false);
  };

  const reloadFiles = async (preserve = false) => {
    setReloading(true);
    try {
      saveViewState();
      if (preserve) await flushPending().catch(() => undefined);
      else await flushPending();
      const loaded =
        preserve && workspaceRef.current
          ? await preserveAndReload(pathRef.current, workspaceRef.current)
          : await readWorkspace();
      queue.current.reset();
      load(loaded);
      const selected = loaded.workspace.clusters.find((c) => c.id === clusterId);
      if (selected) {
        setClusterId(selected.id);
        setNoteId(
          selected.notes.some((n) => n.id === noteId)
            ? noteId
            : selected.notes[0]?.id || "",
        );
      }
      setStorageOpen(false);
      setToast(
        preserve
          ? "当前版本已另存到数据目录的 .desktodo/drafts，已载入磁盘内容"
          : "已重新载入 Markdown 文件",
      );
    } catch (e) {
      setToast("重新载入失败：" + errorText(e));
    } finally {
      setReloading(false);
    }
  };

  const openFile = async () => {
    if (!note) return;
    try {
      saveViewState();
      await flushPending();
      await openNoteFile(note.id);
    } catch (e) {
      setToast("打开文件失败：" + errorText(e));
    }
  };

  const copy = async () => {
    if (!note) return;
    try {
      await navigator.clipboard.writeText(note.content);
      setToast("便签内容已复制");
    } catch (e) {
      setToast("复制失败：" + errorText(e));
    }
  };

  const submitFolder = () => {
    if (!workspace || !folderName.trim()) return;
    if (folderDialog === "rename") {
      commit({
        clusters: workspace.clusters.map((c) =>
          c.id === clusterId ? { ...c, name: folderName.trim() } : c,
        ),
      });
    } else {
      const c = {
        id: uid(),
        name: folderName.trim(),
        color: colors[workspace.clusters.length % colors.length],
        icon: "folder",
        notes: [newNote()],
      };
      commit({ clusters: [...workspace.clusters, c] });
      setClusterId(c.id);
      setNoteId(c.notes[0].id);
      setSearch("");
      setSource(false);
    }
    setFolderDialog(null);
  };

  const reorderClusters = useCallback(
    (ids: string[]) => {
      const current = workspaceRef.current;
      if (!current || ids.length !== current.clusters.length) return;
      const byId = new Map(current.clusters.map((folder) => [folder.id, folder]));
      const clusters = ids
        .map((id) => byId.get(id))
        .filter((folder): folder is Workspace["clusters"][number] => !!folder);
      if (clusters.length === current.clusters.length) commit({ clusters });
    },
    [commit],
  );

  const reorderNotes = useCallback(
    (ids: string[]) => {
      const current = workspaceRef.current;
      const selected = current?.clusters.find((folder) => folder.id === clusterId);
      if (!current || !selected || ids.length !== selected.notes.length) return;
      const byId = new Map(selected.notes.map((item) => [item.id, item]));
      const notes = ids
        .map((id) => byId.get(id))
        .filter((item): item is Note => !!item);
      if (notes.length !== selected.notes.length) return;
      commit({
        clusters: current.clusters.map((folder) =>
          folder.id === selected.id ? { ...folder, notes } : folder,
        ),
      });
    },
    [clusterId, commit],
  );

  const deleteNote = () => {
    if (!workspace || !cluster || !note) return;
    const notes = cluster.notes.filter((n) => n.id !== note.id);
    commit({
      clusters: workspace.clusters.map((c) =>
        c.id === clusterId ? { ...c, notes } : c,
      ),
    });
    setNoteId(notes[0]?.id || "");
    setDeleting(false);
    setSource(false);
  };

  const deleteFolder = () => {
    const current = workspaceRef.current;
    const target = current?.clusters.find((folder) => folder.id === deletingFolderId);
    if (!current || !target || current.clusters.length <= 1) return;
    const index = current.clusters.findIndex((folder) => folder.id === target.id);
    const clusters = current.clusters.filter((folder) => folder.id !== target.id);
    const next = clusters[Math.min(index, clusters.length - 1)];
    const updated = { clusters };
    commit(updated);
    save(updated);
    setDeletingFolderId("");
    if (target.id === clusterId) {
      setClusterId(next.id);
      switchNote(next.notes[0]?.id || "");
      setSearch("");
    }
  };

  useEffect(() => {
    if (!toast) return;
    const timer = window.setTimeout(() => setToast(""), 2800);
    return () => window.clearTimeout(timer);
  }, [toast]);

  // Dismiss TopBar floating search popover on outside click
  useEffect(() => {
    if (!searchPopoverOpen) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (!target) return;
      if (
        searchPopRef.current?.contains(target) ||
        searchTriggerRef.current?.contains(target)
      ) {
        return;
      }
      setSearchPopoverOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [searchPopoverOpen]);

  // Dismiss overflow tab quick-picker on outside click / Escape
  useEffect(() => {
    if (!tabListOpen) return;
    const onDown = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (!target) return;
      if (
        tabListPopRef.current?.contains(target) ||
        tabListTriggerRef.current?.contains(target)
      ) {
        return;
      }
      setTabListOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setTabListOpen(false);
    };
    document.addEventListener("mousedown", onDown);
    window.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("mousedown", onDown);
      window.removeEventListener("keydown", onKey);
    };
  }, [tabListOpen]);

  // Shortcut key-capture listener when user clicks a shortcut pill in Appearance preferences
  useEffect(() => {
    if (!recordingKey) return;
    const onCapture = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape" && !e.shiftKey && !e.ctrlKey && !e.altKey && !e.metaKey) {
        setRecordingKey(null);
        return;
      }
      const recorded = recordShortcutFromEvent(e);
      if (!recorded) return;
      updateLocalPrefs({
        shortcuts: {
          ...localPrefs.shortcuts,
          [recordingKey]: recorded,
        },
      });
      setRecordingKey(null);
    };
    window.addEventListener("keydown", onCapture, true);
    return () => window.removeEventListener("keydown", onCapture, true);
  }, [recordingKey, localPrefs.shortcuts, updateLocalPrefs]);

  // Global keyboard shortcuts (customizable Shift+Escape / Ctrl+Tab / Ctrl+K + Ctrl+Shift+N / Ctrl+S / Ctrl+Shift+F)
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (
        recordingKey ||
        e.isComposing ||
        setup ||
        storageOpen ||
        folderDialog ||
        deleting ||
        deletingFolderId ||
        reloading
      ) {
        return;
      }
      if (matchesShortcut(e, localPrefs.shortcuts.prevTab)) {
        e.preventDefault();
        cycleNoteTab(-1);
        return;
      }
      if (matchesShortcut(e, localPrefs.shortcuts.nextTab)) {
        e.preventDefault();
        cycleNoteTab(1);
        return;
      }
      if (matchesShortcut(e, localPrefs.shortcuts.openSearch)) {
        e.preventDefault();
        openSearchPopover();
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === "n") {
        e.preventDefault();
        addNote();
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "s") {
        e.preventDefault();
        if (workspaceRef.current) save(workspaceRef.current);
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key.toLowerCase() === "f") {
        e.preventDefault();
        openSearchPopover("global");
        return;
      }
      if ((e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && e.key === "\\") {
        e.preventDefault();
        updateLocalPrefs({ sidebarCollapsed: !localPrefs.sidebarCollapsed });
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [
    recordingKey,
    localPrefs.shortcuts,
    localPrefs.sidebarCollapsed,
    updateLocalPrefs,
    cycleNoteTab,
    openSearchPopover,
    addNote,
    save,
    setup,
    storageOpen,
    folderDialog,
    deleting,
    deletingFolderId,
    reloading,
  ]);

  // Route Tauri native file drag-drop events into `/launch` blocks by screen coordinates
  useEffect(() => {
    if (!desktop) return;
    let unlisten: (() => void) | undefined;
    let cancelled = false;

    const resolveTargetLaunchBlock = (pos?: { x: number; y: number }): string | null => {
      const blocks = Array.from(
        document.querySelectorAll<HTMLElement>("[data-launch-block-id]"),
      );
      if (!blocks.length) return null;
      if (pos) {
        const dpr = window.devicePixelRatio || 1;
        for (const scale of [1, dpr]) {
          const lx = pos.x / scale;
          const ly = pos.y / scale;
          const hit = document
            .elementFromPoint(lx, ly)
            ?.closest<HTMLElement>("[data-launch-block-id]");
          if (hit?.dataset.launchBlockId) return hit.dataset.launchBlockId;
        }
      }
      return blocks.length === 1 ? blocks[0].dataset.launchBlockId ?? null : null;
    };

    void import("@tauri-apps/api/webviewWindow").then(async ({ getCurrentWebviewWindow }) => {
      const win = getCurrentWebviewWindow();
      const dispose = await win.onDragDropEvent((event) => {
        const payload = event.payload as {
          type: string;
          paths?: string[];
          position?: { x: number; y: number };
        };
        if (payload.type === "enter" || payload.type === "over") {
          const targetBlockId = resolveTargetLaunchBlock(payload.position);
          window.dispatchEvent(
            new CustomEvent("desktodo:launch-hover", { detail: { targetBlockId } }),
          );
        } else if (payload.type === "leave") {
          window.dispatchEvent(
            new CustomEvent("desktodo:launch-hover", { detail: { targetBlockId: null } }),
          );
        } else if (payload.type === "drop") {
          const targetBlockId = resolveTargetLaunchBlock(payload.position);
          window.dispatchEvent(
            new CustomEvent("desktodo:launch-hover", { detail: { targetBlockId: null } }),
          );
          if (targetBlockId && payload.paths?.length) {
            window.dispatchEvent(
              new CustomEvent("desktodo:launch-drop", {
                detail: { targetBlockId, paths: payload.paths },
              }),
            );
          }
        }
      });
      if (cancelled) dispose();
      else unlisten = dispose;
    });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  // Flush pending saves cleanly before native window close or hide-to-tray, plus tray quit flush
  useEffect(() => {
    let unlistenClose: (() => void) | undefined;
    let unlistenQuit: (() => void) | undefined;
    let cancelled = false;
    if (desktop) {
      void import("@tauri-apps/api/window").then(async ({ getCurrentWindow }) => {
        const win = getCurrentWindow();
        const dispose = await win.onCloseRequested(async (event) => {
          saveViewState();
          if (closeToTrayRef.current) {
            event.preventDefault();
            if (closeNeeded.current) {
              void flushPending().catch(() => undefined);
            }
            await hideMainWindowToTray().catch(() => undefined);
            return;
          }
          if (!closeNeeded.current) return;
          event.preventDefault();
          try {
            await flushPending();
            closeNeeded.current = false;
            await win.destroy();
          } catch (e) {
            setSaveState("error");
            setSaveError("关闭前保存失败：" + errorText(e));
          }
        });
        if (cancelled) dispose();
        else unlistenClose = dispose;
      });

      void import("@tauri-apps/api/event").then(async ({ listen }) => {
        const dispose = await listen("desktodo://quit-requested", async () => {
          saveViewState();
          if (closeNeeded.current) {
            await flushPending().catch(() => undefined);
          }
          await exitDesktopApp();
        });
        if (cancelled) dispose();
        else unlistenQuit = dispose;
      });
    }
    return () => {
      cancelled = true;
      unlistenClose?.();
      unlistenQuit?.();
    };
  }, [flushPending, saveViewState]);

  useEffect(() => {
    const warn = (event: BeforeUnloadEvent) => {
      saveViewState();
      if (!closeNeeded.current) return;
      if (!desktop && workspaceRef.current) {
        if (autosaveTimer.current !== null) {
          window.clearTimeout(autosaveTimer.current);
          autosaveTimer.current = null;
        }
        pendingSave.current = false;
        persistSync(workspaceRef.current);
        closeNeeded.current = false;
        return;
      }
      event.preventDefault();
      event.returnValue = "";
    };
    window.addEventListener("beforeunload", warn);
    return () => window.removeEventListener("beforeunload", warn);
  }, [saveViewState]);

  const attachEditor = useCallback((instance: Editor | null) => {
    editor.current = instance;
    if (instance) {
      const syncCaps = () => {
        const nextUndo = instance.can().undo();
        const nextRedo = instance.can().redo();
        setHistoryCap((prev) =>
          prev.undo === nextUndo && prev.redo === nextRedo
            ? prev
            : { undo: nextUndo, redo: nextRedo },
        );
      };
      syncCaps();
      instance.on("transaction", syncCaps);
    } else {
      setHistoryCap({ undo: false, redo: false });
    }
  }, []);

  const topbarIcon = <img src="/app-icon.svg" width="24" height="24" alt="" />;
  const saveTone =
    saveState === "saved"
      ? "ok"
      : saveState === "saving"
        ? "pending"
        : saveState === "pending"
          ? "warn"
          : "error";

  const appearanceExtras = (
    <>
      <div className="pref-section">
        <div className="lm-appearance-row">
          <span className="lm-appearance-label">快捷键（点击键帽录制）</span>
          {!isDefaultShortcuts(localPrefs.shortcuts) && (
            <button
              type="button"
              className="pref-reset-btn"
              onClick={() => updateLocalPrefs({ shortcuts: DEFAULT_SHORTCUTS })}
            >
              恢复默认
            </button>
          )}
        </div>
        <div className="shortcut-config-list">
          {(
            [
              ["prevTab", "向前切换便签"],
              ["nextTab", "向后切换便签"],
              ["openSearch", "唤出顶栏搜索"],
            ] as const
          ).map(([key, label]) => {
            const isRec = recordingKey === key;
            return (
              <div key={key} className="shortcut-config-row">
                <span>{label}</span>
                <button
                  type="button"
                  data-shortcut-recording={isRec ? "true" : undefined}
                  aria-label={`配置${label}快捷键`}
                  className={`shortcut-keycap ${isRec ? "is-recording aurora-sheath" : "aurora-sheath-hover"}`}
                  onClick={() => setRecordingKey(isRec ? null : key)}
                >
                  {isRec ? "请按键…" : formatShortcutLabel(localPrefs.shortcuts[key])}
                </button>
              </div>
            );
          })}
        </div>
      </div>

      <div className="pref-section pref-switches">
        <div className="pref-switch-row">
          <div>
            <strong>星云启动动画</strong>
            <small>启动时呈现轻量深空星环绽放过渡</small>
          </div>
          <LuminousSwitch
            label="星云启动动画"
            checked={localPrefs.launchSplash}
            onChange={(launchSplash) => updateLocalPrefs({ launchSplash })}
          />
        </div>
        <div className="pref-switch-row">
          <div>
            <strong>关闭后后台托管</strong>
            <small>点击右上角关闭时驻留系统托盘秒开唤出</small>
          </div>
          <LuminousSwitch
            label="关闭后后台托管"
            checked={closeToTray}
            onChange={(enabled) => void handleToggleCloseToTray(enabled)}
          />
        </div>
      </div>
    </>
  );

  if (starting) {
    return (
      <div className="app-shell luminous-stage">
        <StageBackdropFx />
        <NebulaSplash ready={false} enabled={localPrefs.launchSplash} />
        <TopBar
          icon={topbarIcon}
          title="DeskTodo"
          subtitle="随手记，慢慢做。"
          showTypographyOptions
          appearanceExtras={appearanceExtras}
          closeTitle={closeToTray ? "隐藏到系统托盘（已开启后台托管）" : "关闭"}
        />
        <StageCrest active />
        <div className="center-screen">
          <img src="/app-icon.svg" width="52" alt="" />
          <p>正在打开便签…</p>
        </div>
      </div>
    );
  }

  if (startupError) {
    return (
      <div className="app-shell luminous-stage">
        <StageBackdropFx />
        <NebulaSplash ready enabled={localPrefs.launchSplash} />
        <TopBar
          icon={topbarIcon}
          title="DeskTodo"
          subtitle="随手记，慢慢做。"
          showTypographyOptions
          appearanceExtras={appearanceExtras}
          closeTitle={closeToTray ? "隐藏到系统托盘（已开启后台托管）" : "关闭"}
        />
        <StageCrest />
        <div className="center-screen">
          <div className="setup-card glass-elev luminous-float-box">
            <h1>暂时无法读取便签</h1>
            <p className="form-error" role="alert">
              {startupError}
            </p>
            <p className="hint">原数据已保留。请检查目录是否可用，或从数据目录中的备份恢复。</p>
            <div className="modal-actions">
              {desktop && (
                <button className="button" onClick={() => setStorageOpen(true)}>
                  选择其他数据目录
                </button>
              )}
              <AuroraButton className="button primary" onClick={() => void start()}>
                重试
              </AuroraButton>
            </div>
          </div>
          {storageOpen && (
            <Modal title="选择其他数据目录" onClose={() => setStorageOpen(false)}>
              <DirectoryForm
                suggested={suggested}
                migrating={false}
                onApply={applyDirectory}
                onCancel={() => setStorageOpen(false)}
              />
            </Modal>
          )}
        </div>
      </div>
    );
  }

  if (setup) {
    return (
      <div className="app-shell luminous-stage">
        <StageBackdropFx />
        <NebulaSplash ready enabled={localPrefs.launchSplash} />
        <TopBar
          icon={topbarIcon}
          title="DeskTodo"
          subtitle="随手记，慢慢做。"
          showTypographyOptions
          appearanceExtras={appearanceExtras}
          closeTitle={closeToTray ? "隐藏到系统托盘（已开启后台托管）" : "关闭"}
        />
        <StageCrest />
        <div className="center-screen lm-awaken">
          <div className="setup-card glass-elev luminous-float-box">
            <img className="setup-icon" src="/app-icon.svg" width="64" height="64" alt="DeskTodo" />
            <p className="eyebrow">DESKTODO</p>
            <h1>给想法一个落脚点</h1>
            <p className="setup-copy">
              一张便签，一点思路。
              {oldWorkspace
                ? "检测到旧版便签，选择目录即可迁入。"
                : "先为你的便签选择一个本地目录。"}
            </p>
            <DirectoryForm
              suggested={suggested}
              migrating={!!oldWorkspace}
              onApply={applyDirectory}
            />
          </div>
        </div>
      </div>
    );
  }

  if (!workspace || !cluster) return null;

  return (
    <div className="app-shell luminous-stage">
      <StageBackdropFx />
      <NebulaSplash ready enabled={localPrefs.launchSplash} />

      <TopBar
        icon={topbarIcon}
        title="DeskTodo"
        subtitle="随手记，慢慢做。"
        brandExtra={
          <button
            type="button"
            className={`lm-icon-btn topbar-sidebar-toggle${
              localPrefs.sidebarCollapsed ? " is-active aurora-sheath-calm" : ""
            }`}
            aria-label={localPrefs.sidebarCollapsed ? "展开侧栏" : "收起侧栏"}
            aria-pressed={localPrefs.sidebarCollapsed}
            title={
              localPrefs.sidebarCollapsed
                ? "展开 Note 夹侧栏 · Ctrl+\\"
                : "收起侧栏进入专注阅读 · Ctrl+\\"
            }
            onClick={() =>
              updateLocalPrefs({ sidebarCollapsed: !localPrefs.sidebarCollapsed })
            }
          >
            <Icon name="sidebar" size={14.5} />
          </button>
        }
        showTypographyOptions
        appearanceExtras={appearanceExtras}
        closeTitle={closeToTray ? "隐藏到系统托盘（已开启后台托管）" : "关闭"}
        actions={
          <>
            {searchScope === "folder" && search.trim() && !searchPopoverOpen && (
              <button
                type="button"
                className="topbar-filter-chip aurora-sheath-calm"
                title="点击清除当前夹搜索过滤"
                onClick={() => setSearch("")}
              >
                <span>{search}</span>
                <i aria-hidden="true">×</i>
              </button>
            )}
            <button
              ref={searchTriggerRef}
              type="button"
              className={`lm-icon-btn topbar-search-trigger ${
                searchPopoverOpen || (searchScope === "folder" && !!search.trim())
                  ? "is-active aurora-sheath-calm"
                  : ""
              }`.trim()}
              aria-label="搜索便签"
              aria-expanded={searchPopoverOpen}
              title={`搜索便签 · ${formatShortcutLabel(localPrefs.shortcuts.openSearch)}`}
              onClick={toggleSearchPopover}
            >
              <Icon name="search" size={15} />
            </button>
            <FolderMenu
              key={cluster.id}
              name={cluster.name}
              canDelete={workspace.clusters.length > 1}
              onRename={() => {
                setFolderName(cluster.name);
                setFolderDialog("rename");
              }}
              onDelete={() => setDeletingFolderId(cluster.id)}
            />
            <div
              className="save-status lm-status-pill"
              role="status"
              data-state={saveState}
              data-tone={saveTone}
            >
              <i className="lm-status-dot" />
              {saveState === "saved"
                ? "已保存"
                : saveState === "pending"
                  ? "5 秒后自动保存"
                  : saveState === "saving"
                    ? "正在保存…"
                    : "未能保存"}
            </div>
          </>
        }
      />
      <StageCrest active={saveState === "saving" || reloading} />

      {searchPopoverOpen &&
        createPortal(
          <div
            ref={searchPopRef}
            style={{ top: searchPopPos.top, right: searchPopPos.right }}
            className="topbar-search-popover glass-elev luminous-float-box"
            role="dialog"
            aria-label="搜索便签浮层"
          >
            <div className="search is-in-popover">
              <Icon name="search" size={14} />
              <input
                ref={searchInputRef}
                aria-label="搜索当前 note 夹"
                placeholder={
                  searchScope === "global"
                    ? "全局搜索标题与全文…"
                    : "搜索此夹（标题优先）…"
                }
                value={search}
                onChange={(e) => {
                  setSearch(e.target.value);
                  setActiveHitIdx(0);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Escape") {
                    e.preventDefault();
                    if (search) {
                      setSearch("");
                    } else {
                      setSearchPopoverOpen(false);
                    }
                    return;
                  }
                  if (search.trim() && searchHits.length > 0) {
                    if (e.key === "ArrowDown") {
                      e.preventDefault();
                      setActiveHitIdx((idx) => (idx + 1) % searchHits.length);
                    } else if (e.key === "ArrowUp") {
                      e.preventDefault();
                      setActiveHitIdx(
                        (idx) => (idx + searchHits.length - 1) % searchHits.length,
                      );
                    } else if (e.key === "Enter") {
                      e.preventDefault();
                      const hit = searchHits[activeHitIdx] ?? searchHits[0];
                      if (hit) jumpToSearchHit(hit.clusterId, hit.note.id);
                    }
                  }
                }}
              />
              {search && (
                <button
                  type="button"
                  className="search-clear-btn"
                  aria-label="清空搜索"
                  onClick={() => {
                    setSearch("");
                    searchInputRef.current?.focus();
                  }}
                >
                  ×
                </button>
              )}
              <button
                type="button"
                className={`search-scope-btn ${searchScope === "global" ? "is-global aurora-sheath-calm" : ""}`}
                aria-label={searchScope === "global" ? "切换为搜索此夹" : "切换为全局搜索"}
                aria-pressed={searchScope === "global"}
                title={
                  searchScope === "global"
                    ? "当前为跨夹全局搜索（点击切回仅搜索此夹）"
                    : "当前为搜索此夹（点击切换全局搜索 · Ctrl+Shift+F）"
                }
                onClick={() => {
                  const nextScope: SearchScope =
                    searchScope === "folder" ? "global" : "folder";
                  setSearchScope(nextScope);
                  setActiveHitIdx(0);
                  searchInputRef.current?.focus();
                }}
              >
                {searchScope === "global" ? "全局" : "此夹"}
              </button>
            </div>

            {search.trim() && (
              <div
                className="global-search-dropdown is-inline"
                role="listbox"
                aria-label={searchScope === "global" ? "全局搜索结果" : "当前夹搜索结果"}
              >
                <div className="global-search-head">
                  <span>
                    {searchScope === "global" ? "全局搜索 · 标题优先" : `${cluster.name} · 标题优先`}
                  </span>
                  <small className="tabular-nums">{searchHits.length} 条结果</small>
                </div>
                {searchHits.length === 0 ? (
                  <div className="global-search-empty">没有找到匹配的便签</div>
                ) : (
                  <div className="global-search-list">
                    {searchHits.slice(0, 24).map((hit, idx) => (
                      <button
                        key={hit.note.id}
                        type="button"
                        role="option"
                        aria-selected={idx === activeHitIdx}
                        className={`global-search-item ${idx === activeHitIdx ? "is-active aurora-sheath-calm" : ""}`}
                        onMouseEnter={() => setActiveHitIdx(idx)}
                        onClick={() => jumpToSearchHit(hit.clusterId, hit.note.id)}
                      >
                        <div className="global-hit-top">
                          <span className="global-hit-title">
                            {hit.note.title || "未命名便签"}
                          </span>
                          {hit.titleMatched && (
                            <em className="global-hit-badge">标题命中</em>
                          )}
                          <span
                            className="global-hit-folder"
                            style={{ "--folder-color": hit.clusterColor } as CSSProperties}
                          >
                            <i />
                            {hit.clusterName}
                          </span>
                        </div>
                        <p className="global-hit-snippet">{hit.snippet}</p>
                      </button>
                    ))}
                  </div>
                )}
              </div>
            )}
          </div>,
          document.body,
        )}

      <div className="app-body lm-awaken">
        <aside
          className={
            "sidebar chrome-sidebar" +
            (localPrefs.sidebarCollapsed ? " is-collapsed" : "")
          }
          aria-hidden={localPrefs.sidebarCollapsed || undefined}
        >
          <div className="sidebar-label">
            <span>NOTE 夹</span>
            <button
              className="icon-button"
              aria-label="新建 note 夹"
              title="新建 note 夹"
              onClick={() => {
                setFolderName("");
                setFolderDialog("new");
              }}
            >
              <Icon name="plus" size={15} />
            </button>
          </div>
          <nav className="folder-list-nav" aria-label="Note 夹">
            <SortableList
              className="folder-list"
              items={workspace.clusters}
              label={(c) => c.name}
              onReorder={reorderClusters}
              render={(c) => (
                <button
                  data-drag-surface
                  className={
                    "folder" +
                    (c.id === clusterId ? " active aurora-sheath-calm" : " aurora-sheath-hover")
                  }
                  style={{ "--folder-color": c.color } as CSSProperties}
                  onClick={() => {
                    setClusterId(c.id);
                    switchNote(c.notes[0]?.id || "");
                    if (searchScope === "folder") setSearch("");
                  }}
                >
                  <Icon name="folder" size={16} />
                  <span>{c.name}</span>
                  <small className="tabular-nums">{c.notes.length}</small>
                </button>
              )}
            />
          </nav>
          <button className="storage-button aurora-sheath-hover" onClick={() => setStorageOpen(true)}>
            <Icon name="settings" size={15} />
            <span>
              数据目录
              <small>
                {desktop
                  ? closeToTray
                    ? "本地保存 · 后台托管中"
                    : "保存在此设备"
                  : "浏览器预览"}
              </small>
            </span>
          </button>
        </aside>

        <main className="workspace">
          <div className="tabs-row">
            <HorizontalScrollStrip
              activeKey={noteId}
              itemCount={visibleNotes.length}
              onOverflowChange={setTabsOverflowing}
              className="note-tabs-strip"
            >
              <nav className="note-tabs" aria-label="夹内便签切换">
                {visibleNotes.length > 0 && (
                  <SortableList
                    className="note-tabs-sortable"
                    layout="horizontal"
                    items={visibleNotes}
                    disabled={searchScope === "folder" && !!search.trim()}
                    label={(n) => n.title || "未命名便签"}
                    onReorder={reorderNotes}
                    render={(n) => (
                      <button
                        data-drag-surface
                        className={n.id === noteId ? "selected aurora-sheath-calm" : ""}
                        aria-current={n.id === noteId ? "page" : undefined}
                        title={n.title}
                        onClick={() => switchNote(n.id)}
                      >
                        {n.title || "未命名便签"}
                      </button>
                    )}
                  />
                )}
                {searchScope === "folder" && search && !visibleNotes.length && (
                  <span className="no-results">没有匹配的便签</span>
                )}
              </nav>
            </HorizontalScrollStrip>

            {(tabsOverflowing || visibleNotes.length > 6) && (
              <button
                ref={tabListTriggerRef}
                type="button"
                className={`icon-button tab-overflow-btn ${tabListOpen ? "active aurora-sheath-calm" : "aurora-sheath-hover"}`}
                aria-label="展开全部便签列表"
                aria-expanded={tabListOpen}
                title="便签速览跳转（滚轮也可在标签栏丝滑水平滑动）"
                onClick={() => {
                  if (!tabListOpen && tabListTriggerRef.current) {
                    const rect = tabListTriggerRef.current.getBoundingClientRect();
                    setTabListPos({
                      top: Math.round(rect.bottom + 6),
                      right: Math.max(14, Math.round(window.innerWidth - rect.right)),
                    });
                  }
                  setTabListOpen((v) => !v);
                }}
              >
                <span className="tabular-nums">{visibleNotes.length}</span>
                <svg width="11" height="11" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.75" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
                  <path d="M4 6l4 4 4-4" />
                </svg>
              </button>
            )}

            <AuroraButton
              flowing={false}
              className="icon-button new-note"
              title="新建便签 · Ctrl+Shift+N"
              aria-label="新建便签"
              onClick={addNote}
            >
              <Icon name="plus" size={16} />
            </AuroraButton>
          </div>

          {tabListOpen &&
            createPortal(
              <div
                ref={tabListPopRef}
                style={{ top: tabListPos.top, right: tabListPos.right }}
                className="tab-overflow-popover glass-elev luminous-float-box"
                role="menu"
                aria-label="当前夹便签速览"
              >
                <div className="tab-overflow-head">
                  <span>{cluster.name}</span>
                  <small className="tabular-nums">{visibleNotes.length} 张便签</small>
                </div>
                <div className="tab-overflow-list">
                  {visibleNotes.map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      role="menuitem"
                      className={item.id === noteId ? "is-active aurora-sheath-calm" : ""}
                      onClick={() => {
                        switchNote(item.id);
                        setTabListOpen(false);
                      }}
                    >
                      <span>{item.title || "未命名便签"}</span>
                    </button>
                  ))}
                </div>
              </div>,
              document.body,
            )}

          {saveError && (
            <div className="save-error" role="alert">
              <span>{saveError}</span>
              <button onClick={() => workspaceRef.current && save(workspaceRef.current)}>
                重试保存
              </button>
              {desktop && (
                <button onClick={() => void reloadFiles(true)}>保留副本并重新载入</button>
              )}
            </div>
          )}

          {note ? (
            <section className="note-sheet">
              <header className="note-toolbar">
                <input
                  ref={title}
                  className="note-title"
                  aria-label="便签标题"
                  placeholder="未命名便签"
                  value={note.title}
                  onChange={(e) => updateNote({ title: e.target.value })}
                />
                <div className="note-actions">
                  <button
                    className="icon-button"
                    aria-label="撤销"
                    title="撤销 · Ctrl+Z"
                    disabled={source || !historyCap.undo}
                    onClick={() => editor.current?.chain().focus().undo().run()}
                  >
                    <Icon name="undo" size={15.5} />
                  </button>
                  <button
                    className="icon-button"
                    aria-label="重做"
                    title="重做 · Ctrl+Shift+Z"
                    disabled={source || !historyCap.redo}
                    onClick={() => editor.current?.chain().focus().redo().run()}
                  >
                    <Icon name="redo" size={15.5} />
                  </button>
                  <span className="divider" />
                  {noteHasHeadings && (
                    <button
                      className={"icon-button" + (outlinePinned ? " active aurora-sheath-calm" : "")}
                      aria-label={outlinePinned ? "收起悬浮大纲" : "固定悬浮大纲"}
                      title={outlinePinned ? "取消固定悬浮大纲" : "固定展开悬浮大纲"}
                      onClick={() => setOutlinePinned((v) => !v)}
                    >
                      <Icon name="outline" size={15.5} />
                    </button>
                  )}
                  <button
                    className={"icon-button" + (source ? " active aurora-sheath-calm" : "")}
                    aria-label={source ? "返回即时编辑" : "查看 Markdown"}
                    title={source ? "返回即时编辑" : "Markdown 源码"}
                    onClick={() => setSource((v) => !v)}
                  >
                    <Icon name={source ? "edit" : "code"} size={15.5} />
                  </button>
                  <button
                    className="icon-button"
                    aria-label="复制便签内容"
                    title="复制 Markdown 内容"
                    onClick={() => void copy()}
                  >
                    <Icon name="copy" size={15.5} />
                  </button>
                  {desktop && (
                    <button
                      className="icon-button"
                      aria-label="打开 Markdown 文件"
                      title="用默认应用打开 Markdown 文件"
                      onClick={() => void openFile()}
                    >
                      <Icon name="external" size={15} />
                    </button>
                  )}
                  <button
                    className="icon-button danger"
                    aria-label="删除便签"
                    title="删除便签"
                    onClick={() => setDeleting(true)}
                  >
                    <Icon name="trash" size={15.5} />
                  </button>
                </div>
              </header>

              <div className="document-stage">
                <div
                  ref={scroll}
                  className="document-scroll luminous-reading-veil"
                  onScroll={scheduleViewStateSave}
                  key={workspaceEpoch + ":" + note.id}
                >
                  {source ? (
                    <textarea
                      className="markdown-source"
                      aria-label="Markdown 源码"
                      value={note.content}
                      spellCheck={false}
                      onChange={(e) => updateContent(e.target.value)}
                    />
                  ) : (
                    <NoteEditor
                      key={note.id}
                      content={note.content}
                      onChange={updateContent}
                      onReady={attachEditor}
                      onNotify={setToast}
                    />
                  )}
                </div>

                <FloatingOutline
                  markdown={note.content}
                  sourceMode={source}
                  scrollRef={scroll}
                  pinned={outlinePinned}
                  onTogglePin={() => setOutlinePinned((v) => !v)}
                  onNotify={setToast}
                />
              </div>

              <footer className="note-footer tabular-nums">
                <span>
                  {source ? "Markdown" : "即时编辑"}
                  <i />
                  {note.content.length} 字符
                  {noteTodoSummary.total > 0 && (
                    <>
                      <i />
                      <em
                        className={`footer-todo-summary${
                          noteTodoSummary.done === noteTodoSummary.total
                            ? " is-all-done"
                            : ""
                        }`}
                      >
                        待办 {noteTodoSummary.done}/{noteTodoSummary.total}
                      </em>
                    </>
                  )}
                </span>
                <span>
                  编辑于{" "}
                  {new Date(note.updatedAt).toLocaleTimeString("zh-CN", {
                    hour: "2-digit",
                    minute: "2-digit",
                  })}
                </span>
              </footer>
            </section>
          ) : (
            <section className="empty-note">
              <div className="empty-pedestal">
                <Icon name="edit" size={24} />
              </div>
              <h2>给这个夹写第一张便签</h2>
              <AuroraButton className="button primary" onClick={addNote}>
                新建便签
              </AuroraButton>
            </section>
          )}
        </main>
      </div>

      {storageOpen && (
        <Modal title="数据目录与运行设置" onClose={() => setStorageOpen(false)}>
          <DirectoryForm
            current={dataDir}
            suggested={suggested}
            migrating
            onApply={applyDirectory}
            onCancel={() => setStorageOpen(false)}
            onReload={() => reloadFiles()}
            canReload={saveState === "saved"}
          />
          <div className="storage-tray-box">
            <div>
              <strong>关闭窗口时最小化到系统托盘（后台托管）</strong>
              <small>开启后点击右上角关闭按钮将隐藏到系统托盘，单击托盘图标即可瞬时唤出。</small>
            </div>
            <LuminousSwitch
              label="数据目录弹窗后台托管开关"
              checked={closeToTray}
              onChange={(enabled) => void handleToggleCloseToTray(enabled)}
            />
          </div>
        </Modal>
      )}

      {folderDialog && (
        <Modal
          title={folderDialog === "new" ? "新建 note 夹" : "重命名 note 夹"}
          onClose={() => setFolderDialog(null)}
        >
          <form
            onSubmit={(e) => {
              e.preventDefault();
              submitFolder();
            }}
          >
            <label className="field">
              <span>名称</span>
              <input
                aria-label="Note 夹名称"
                value={folderName}
                onChange={(e) => setFolderName(e.target.value)}
                maxLength={80}
              />
            </label>
            <div className="modal-actions">
              <button
                type="button"
                className="button"
                onClick={() => setFolderDialog(null)}
              >
                取消
              </button>
              <AuroraButton className="button primary" disabled={!folderName.trim()}>
                保存
              </AuroraButton>
            </div>
          </form>
        </Modal>
      )}

      {deleting && (
        <Modal title="删除便签" onClose={() => setDeleting(false)}>
          <p className="hint">将删除「{note?.title || "未命名便签"}」及其内容。</p>
          <div className="modal-actions">
            <button className="button" onClick={() => setDeleting(false)}>
              取消
            </button>
            <button className="button danger-solid" onClick={deleteNote}>
              确认删除
            </button>
          </div>
        </Modal>
      )}

      {folderToDelete && (
        <Modal title="永久删除 note 夹" onClose={() => setDeletingFolderId("")}>
          <p className="hint">
            将永久删除「{folderToDelete.name}」及其中 {folderToDelete.notes.length}{" "}
            张便签的 Markdown 文件，无法从 DeskTodo 恢复。
          </p>
          <p className="hint">夹内未由 DeskTodo 管理的附件会保留。</p>
          <div className="modal-actions">
            <button className="button" onClick={() => setDeletingFolderId("")}>
              取消
            </button>
            <button className="button danger-solid" onClick={deleteFolder}>
              确认永久删除
            </button>
          </div>
        </Modal>
      )}

      {toast && (
        <div className="toast glass-elev luminous-float-box" role="status">
          {toast}
        </div>
      )}

      {reloading && (
        <div className="overlay loading-overlay" role="status" aria-live="polite">
          <div className="reload-card glass-elev luminous-float-box">
            正在载入便签文件…
          </div>
        </div>
      )}
    </div>
  );
}
