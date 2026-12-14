import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import type { Editor } from "@tiptap/core";
import { AuroraButton, StageBackdropFx, StageCrest, TopBar } from "@desktoolkit/ui";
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
  getStorageState,
  legacyWorkspace,
  openNoteFile,
  persistSync,
  preserveAndReload,
  readViewState,
  readWorkspace,
  SaveQueue,
  writeViewState,
  type Loaded,
  type ViewState,
} from "./storage";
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

  const [search, setSearch] = useState("");
  const [searchScope, setSearchScope] = useState<SearchScope>("folder");
  const [globalDropdownOpen, setGlobalDropdownOpen] = useState(false);
  const [activeHitIdx, setActiveHitIdx] = useState(0);
  const searchBoxRef = useRef<HTMLDivElement>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);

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
    setGlobalDropdownOpen(false);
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
    // Title-prioritized ordering within the current folder when searching
    return searchHits.map((h) => h.note);
  }, [cluster, search, searchScope, searchHits]);

  const noteHasHeadings = useMemo(
    () => (note ? extractMarkdownSections(note.content).length > 0 : false),
    [note?.content],
  );

  const switchNote = (id: string) => {
    restoreScrollTop.current = 0;
    setNoteId(id);
    setSource(false);
  };

  const jumpToSearchHit = (targetClusterId: string, targetNoteId: string) => {
    restoreScrollTop.current = 0;
    setClusterId(targetClusterId);
    setNoteId(targetNoteId);
    setSource(false);
    setGlobalDropdownOpen(false);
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
    setGlobalDropdownOpen(false);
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

  // Dismiss global search dropdown on outside click
  useEffect(() => {
    if (!globalDropdownOpen) return;
    const onDown = (e: MouseEvent) => {
      if (searchBoxRef.current && !searchBoxRef.current.contains(e.target as Node)) {
        setGlobalDropdownOpen(false);
      }
    };
    document.addEventListener("mousedown", onDown);
    return () => document.removeEventListener("mousedown", onDown);
  }, [globalDropdownOpen]);

  // Global keyboard shortcuts (Ctrl+Shift+N, Ctrl+S, Ctrl+K, Ctrl+Shift+F)
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (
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
        setSearchScope("global");
        setGlobalDropdownOpen(true);
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        if (searchScope === "global") setGlobalDropdownOpen(true);
        searchInputRef.current?.focus();
        searchInputRef.current?.select();
      }
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [
    addNote,
    save,
    searchScope,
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

  // Flush pending saves cleanly before native window close (no background tray hosting)
  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let cancelled = false;
    if (desktop) {
      void import("@tauri-apps/api/window").then(async ({ getCurrentWindow }) => {
        const win = getCurrentWindow();
        const dispose = await win.onCloseRequested(async (event) => {
          saveViewState();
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
        else unlisten = dispose;
      });
    }
    return () => {
      cancelled = true;
      unlisten?.();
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

  const topbarIcon = <img src="/app-icon.svg" width="22" height="22" alt="" />;
  const saveTone =
    saveState === "saved"
      ? "ok"
      : saveState === "saving"
        ? "pending"
        : saveState === "pending"
          ? "warn"
          : "error";

  if (starting) {
    return (
      <div className="app-shell luminous-stage">
        <StageBackdropFx />
        <TopBar icon={topbarIcon} title="DeskTodo" subtitle="随手记，慢慢做。" showProseFontOption />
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
        <TopBar icon={topbarIcon} title="DeskTodo" subtitle="随手记，慢慢做。" showProseFontOption />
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
        <TopBar icon={topbarIcon} title="DeskTodo" subtitle="随手记，慢慢做。" showProseFontOption />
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

      <TopBar
        icon={topbarIcon}
        title="DeskTodo"
        subtitle="随手记，慢慢做。"
        showProseFontOption
        actions={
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
        }
      />
      <StageCrest active={saveState === "saving" || reloading} />

      <div className="app-body lm-awaken">
        <aside className="sidebar chrome-sidebar">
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
                    "folder" + (c.id === clusterId ? " active aurora-sheath-calm" : "")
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
          <button className="storage-button" onClick={() => setStorageOpen(true)}>
            <Icon name="settings" size={15} />
            <span>
              数据目录
              <small>{desktop ? "保存在此设备" : "浏览器预览"}</small>
            </span>
          </button>
        </aside>

        <main className="workspace">
          <div className="workspace-head">
            <div className="breadcrumb">
              <Icon name="folder" size={15} />
              <span>{cluster.name}</span>
            </div>

            <div ref={searchBoxRef} className="search-wrap">
              <div className="search luminous-float-box">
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
                  onFocus={() => {
                    if (searchScope === "global") setGlobalDropdownOpen(true);
                  }}
                  onChange={(e) => {
                    setSearch(e.target.value);
                    setActiveHitIdx(0);
                    if (searchScope === "global") setGlobalDropdownOpen(true);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Escape") {
                      if (search) {
                        e.preventDefault();
                        setSearch("");
                      }
                      setGlobalDropdownOpen(false);
                      return;
                    }
                    if (searchScope === "global" && search.trim() && searchHits.length > 0) {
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
                    setGlobalDropdownOpen(nextScope === "global");
                    searchInputRef.current?.focus();
                  }}
                >
                  {searchScope === "global" ? "全局" : "此夹"}
                </button>
              </div>

              {searchScope === "global" && globalDropdownOpen && search.trim() && (
                <div
                  className="global-search-dropdown glass-elev luminous-float-box"
                  role="listbox"
                  aria-label="全局搜索结果"
                >
                  <div className="global-search-head">
                    <span>全局搜索 · 标题优先</span>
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
            </div>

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
          </div>

          <div className="tabs-row">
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
        <Modal title="数据目录" onClose={() => setStorageOpen(false)}>
          <DirectoryForm
            current={dataDir}
            suggested={suggested}
            migrating
            onApply={applyDirectory}
            onCancel={() => setStorageOpen(false)}
            onReload={() => reloadFiles()}
            canReload={saveState === "saved"}
          />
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
