import {
  createEffect,
  createMemo,
  createSignal,
  For,
  onCleanup,
  onMount,
  Show,
  untrack,
} from "solid-js";
import {
  createVaultFolder,
  formatBytes,
  formatDateTime,
  getFileExt,
  getPlaybackProgress,
  getStreamUrl,
  getVaultThumbnails,
  isVideoEntry,
  listVaultDir,
  onThumbnailUpdated,
  renameVaultEntry,
  runStreamSpeedTest,
  type AuthStatusPayload,
  type DecryptedEntry,
} from "../api";
import { captureVideoThumbnail } from "../utils/thumbGenerator";
import RenameDialog from "./RenameDialog";

export interface BreadcrumbNode {
  fid: string;
  label: string;
}

type ViewMode = "grid" | "list";
type SortField = "name" | "size" | "time";

interface ContextMenuState {
  entry: DecryptedEntry;
  x: number;
  y: number;
}

interface LibraryViewProps {
  ipcConnected: boolean;
  auth: AuthStatusPayload;
  crumbs: BreadcrumbNode[];
  playingActive: boolean;
  onCrumbsChange: (next: BreadcrumbNode[]) => void;
  onOpenLogin: () => void;
  onOpenVaultSetup: () => void;
  onUploadToFolder: (fid: string, label: string) => void;
  onPlayEntry: (entry: DecryptedEntry) => void;
  onExternalPlayEntry: (entry: DecryptedEntry) => void;
  onNotify: (msg: string, isError?: boolean) => void;
}

const VIEW_MODE_KEY = "quarkoad.viewMode";

function loadSavedViewMode(): ViewMode {
  try {
    return window.localStorage.getItem(VIEW_MODE_KEY) === "list" ? "list" : "grid";
  } catch {
    return "grid";
  }
}

export default function LibraryView(props: LibraryViewProps) {
  const [entries, setEntries] = createSignal<DecryptedEntry[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal("");
  const [search, setSearch] = createSignal("");
  const [sortField, setSortField] = createSignal<SortField>("name");
  const [sortAsc, setSortAsc] = createSignal(true);
  const [viewMode, setViewMode] = createSignal<ViewMode>(loadSavedViewMode());
  const [selectedFid, setSelectedFid] = createSignal("");
  const [history, setHistory] = createSignal<BreadcrumbNode[][]>([]);
  const [historyIdx, setHistoryIdx] = createSignal(-1);
  const [showNewFolder, setShowNewFolder] = createSignal(false);
  const [newFolderName, setNewFolderName] = createSignal("");
  const [renameTarget, setRenameTarget] = createSignal<DecryptedEntry | null>(null);
  const [renameBusy, setRenameBusy] = createSignal(false);
  const [renameError, setRenameError] = createSignal("");
  const [contextMenu, setContextMenu] = createSignal<ContextMenuState | null>(null);
  const [thumbs, setThumbs] = createSignal<Record<string, string>>({});
  const [progressMap, setProgressMap] = createSignal<Record<string, number>>({});
  const [busyFid, setBusyFid] = createSignal("");

  let thumbAbort: AbortController | null = null;
  let newFolderInput: HTMLInputElement | undefined;
  let suppressHistoryPush = false;

  const currentFid = () => {
    const list = props.crumbs;
    return list.length > 0 ? list[list.length - 1].fid : "";
  };

  const currentLabel = () => props.crumbs.map((n) => n.label).join(" / ");

  const stopThumbQueue = () => {
    if (thumbAbort) {
      thumbAbort.abort();
      thumbAbort = null;
    }
  };

  const persistViewMode = (mode: ViewMode) => {
    setViewMode(mode);
    try {
      window.localStorage.setItem(VIEW_MODE_KEY, mode);
    } catch {
      // Ignore storage failures
    }
  };

  const queueMissingThumbs = (items: DecryptedEntry[], cached: Record<string, string>) => {
    stopThumbQueue();
    if (!props.ipcConnected || props.playingActive) return;
    const missing = items.filter((e) => !e.isDir && isVideoEntry(e) && !cached[e.fid]);
    if (missing.length === 0) return;

    const ac = new AbortController();
    thumbAbort = ac;
    void (async () => {
      for (const item of missing) {
        if (ac.signal.aborted || props.playingActive) break;
        const dataUrl = await captureVideoThumbnail(item, ac.signal);
        if (dataUrl && !ac.signal.aborted) {
          setThumbs((prev) => ({ ...prev, [item.fid]: dataUrl }));
        }
      }
    })();
  };

  const loadFolder = async (fid: string) => {
    if (!fid || !props.auth.loggedIn || !props.auth.vaultUnlocked) return;
    stopThumbQueue();
    setLoading(true);
    setError("");
    try {
      const list = await listVaultDir(fid);
      setEntries(list);
      setSelectedFid("");

      const fileFids = list.filter((e) => !e.isDir).map((e) => e.fid);
      if (props.ipcConnected && fileFids.length > 0) {
        const cached = await getVaultThumbnails(fileFids).catch(() => ({}));
        setThumbs(cached);
        queueMissingThumbs(list, cached);

        void Promise.all(
          fileFids.slice(0, 60).map(async (id) => {
            const p = await getPlaybackProgress(id).catch(() => null);
            if (p && p.durationSecs > 10 && p.positionSecs > 2) {
              return [id, Math.min(100, Math.round((p.positionSecs / p.durationSecs) * 100))] as const;
            }
            return null;
          }),
        ).then((pairs) => {
          const map: Record<string, number> = {};
          for (const pair of pairs) {
            if (pair) map[pair[0]] = pair[1];
          }
          setProgressMap(map);
        });
      } else {
        setThumbs({});
        setProgressMap({});
      }
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  };

  createEffect(() => {
    if (!props.auth.loggedIn || !props.auth.vaultUnlocked || !props.auth.vaultProfile) {
      stopThumbQueue();
      setEntries([]);
      setThumbs({});
      setProgressMap({});
      setRenameTarget(null);
      return;
    }
    const crumbs = props.crumbs;
    const fid = crumbs.length > 0 ? crumbs[crumbs.length - 1].fid : "";
    if (!fid) return;

    if (!suppressHistoryPush) {
      untrack(() => {
        const h = history();
        const idx = historyIdx();
        const top = idx >= 0 ? h[idx] : undefined;
        const topFid = top && top.length > 0 ? top[top.length - 1].fid : "";
        if (topFid !== fid) {
          const next = h.slice(0, idx + 1);
          next.push(crumbs.slice());
          setHistory(next);
          setHistoryIdx(next.length - 1);
        }
      });
    }
    suppressHistoryPush = false;
    void loadFolder(fid);
  });

  createEffect(() => {
    if (props.playingActive) {
      stopThumbQueue();
    }
  });

  onMount(() => {
    let disposed = false;
    let unlistenThumb: (() => void) | null = null;
    void onThumbnailUpdated((payload) => {
      if (!disposed && payload?.fid && payload?.dataUrl) {
        setThumbs((prev) => ({ ...prev, [payload.fid]: payload.dataUrl }));
      }
    }).then((fn) => {
      if (disposed) {
        fn?.();
      } else {
        unlistenThumb = fn;
      }
    });

    const onWindowClick = () => setContextMenu(null);
    const onKeyDown = (e: KeyboardEvent) => {
      if (renameTarget() || props.playingActive) return;
      if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) {
        if (e.key === "Escape") {
          setShowNewFolder(false);
          setContextMenu(null);
        }
        return;
      }
      if (e.key === "Escape") {
        setContextMenu(null);
      } else if (e.key === "F5") {
        e.preventDefault();
        void loadFolder(currentFid());
      } else if (e.key === "Backspace" || (e.altKey && e.key === "ArrowLeft")) {
        if (props.crumbs.length > 1) {
          e.preventDefault();
          goUp();
        }
      } else if (e.key === "F2") {
        const target = entries().find((item) => item.fid === selectedFid());
        if (target) {
          e.preventDefault();
          openRename(target);
        }
      } else if (e.key === "Enter") {
        const target = entries().find((item) => item.fid === selectedFid());
        if (target) {
          e.preventDefault();
          if (target.isDir) enterFolder(target);
          else props.onPlayEntry(target);
        }
      }
    };

    window.addEventListener("click", onWindowClick);
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => {
      disposed = true;
      unlistenThumb?.();
      stopThumbQueue();
      window.removeEventListener("click", onWindowClick);
      window.removeEventListener("keydown", onKeyDown);
    });
  });

  const visibleEntries = createMemo(() => {
    const q = search().trim().toLowerCase();
    const field = sortField();
    const dir = sortAsc() ? 1 : -1;

    const filtered = q
      ? entries().filter((e) => e.displayName.toLowerCase().includes(q))
      : entries().slice();

    filtered.sort((a, b) => {
      if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
      let cmp = 0;
      if (field === "name") {
        cmp = a.displayName.localeCompare(b.displayName, "zh-CN");
      } else if (field === "size") {
        cmp = a.plaintextSize - b.plaintextSize;
      } else {
        cmp = a.updatedAt - b.updatedAt;
      }
      return cmp * dir;
    });
    return filtered;
  });

  const counts = createMemo(() => {
    const list = visibleEntries();
    let dirs = 0;
    let files = 0;
    for (const item of list) {
      if (item.isDir) dirs += 1;
      else files += 1;
    }
    return { dirs, files };
  });

  const canGoBack = () => historyIdx() > 0;
  const canGoForward = () => historyIdx() >= 0 && historyIdx() < history().length - 1;

  const goBack = () => {
    if (!canGoBack()) return;
    const nextIdx = historyIdx() - 1;
    suppressHistoryPush = true;
    setHistoryIdx(nextIdx);
    props.onCrumbsChange(history()[nextIdx].slice());
  };

  const goForward = () => {
    if (!canGoForward()) return;
    const nextIdx = historyIdx() + 1;
    suppressHistoryPush = true;
    setHistoryIdx(nextIdx);
    props.onCrumbsChange(history()[nextIdx].slice());
  };

  const goUp = () => {
    if (props.crumbs.length <= 1) return;
    props.onCrumbsChange(props.crumbs.slice(0, props.crumbs.length - 1));
  };

  const enterFolder = (entry: DecryptedEntry) => {
    if (!entry.isDir) return;
    setContextMenu(null);
    props.onCrumbsChange([...props.crumbs, { fid: entry.fid, label: entry.displayName }]);
  };

  const jumpToCrumb = (idx: number) => {
    setContextMenu(null);
    props.onCrumbsChange(props.crumbs.slice(0, idx + 1));
  };

  const openContextMenu = (e: MouseEvent, entry: DecryptedEntry) => {
    e.preventDefault();
    e.stopPropagation();
    setSelectedFid(entry.fid);
    const menuW = 196;
    const menuH = entry.isDir ? 88 : 256;
    const x = Math.min(e.clientX, Math.max(8, window.innerWidth - menuW - 8));
    const y = Math.min(e.clientY, Math.max(48, window.innerHeight - menuH - 8));
    setContextMenu({ entry, x, y });
  };

  const openRename = (entry: DecryptedEntry) => {
    setContextMenu(null);
    setRenameError("");
    setRenameTarget(entry);
  };

  const handleRenameConfirm = async (entry: DecryptedEntry, nextName: string) => {
    setRenameBusy(true);
    setRenameError("");
    try {
      const saved = await renameVaultEntry(entry.fid, nextName);
      setRenameTarget(null);
      props.onNotify(`已重命名为「${saved}」`);
      await loadFolder(currentFid());
    } catch (err) {
      setRenameError(String(err));
    } finally {
      setRenameBusy(false);
    }
  };

  const handleCreateFolder = async (e: Event) => {
    e.preventDefault();
    const name = newFolderName().trim();
    if (!name || !currentFid()) return;
    try {
      await createVaultFolder(currentFid(), name);
      setNewFolderName("");
      setShowNewFolder(false);
      props.onNotify(`已创建加密文件夹「${name}」`);
      await loadFolder(currentFid());
    } catch (err) {
      setError(String(err));
    }
  };

  const handleCopyStream = async (entry: DecryptedEntry) => {
    setContextMenu(null);
    try {
      const url = await getStreamUrl(entry.fid, entry.displayName, entry.ciphertextSize);
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(url);
        props.onNotify(`已复制「${entry.displayName}」本机回环流地址`);
      } else {
        props.onNotify(`流地址：${url}`);
      }
    } catch (err) {
      props.onNotify(String(err), true);
    }
  };

  const handleSpeedTest = async (entry: DecryptedEntry) => {
    setContextMenu(null);
    setBusyFid(entry.fid);
    try {
      await getStreamUrl(entry.fid, entry.displayName, entry.ciphertextSize);
      const res = await runStreamSpeedTest(entry.fid);
      props.onNotify(
        `「${entry.displayName}」解密测速：${res.mbPerSec.toFixed(2)} MB/s（${formatBytes(res.bytesRead)} / ${res.elapsedMs} ms）`,
      );
    } catch (err) {
      props.onNotify(String(err), true);
    } finally {
      setBusyFid("");
    }
  };

  const handleRegenThumb = async (entry: DecryptedEntry) => {
    setContextMenu(null);
    if (!props.ipcConnected || entry.isDir) return;
    props.onNotify(`正在生成「${entry.displayName}」缩略图...`);
    const ac = new AbortController();
    const url = await captureVideoThumbnail(entry, ac.signal);
    if (url) {
      setThumbs((prev) => ({ ...prev, [entry.fid]: url }));
      props.onNotify(`已更新「${entry.displayName}」缩略图`);
    } else {
      props.onNotify(`暂未能提取「${entry.displayName}」画面帧（播放一次会自动抓取）`, true);
    }
  };

  return (
    <div class="explorer-shell">
      <Show when={!props.ipcConnected}>
        <div class="explorer-scroll">
          <div class="empty-card">
            <h3>浏览器预览模式</h3>
            <p>请在 Windows 桌面端运行 Quarkoad 以连接夸克网盘、DPAPI 凭据库与本地解密播放器。</p>
          </div>
        </div>
      </Show>

      <Show when={props.ipcConnected && !props.auth.loggedIn}>
        <div class="explorer-scroll">
          <div class="empty-card">
            <svg class="empty-hero-icon" viewBox="0 0 48 48" aria-hidden="true">
              <path
                d="M24 6L38 11.5V22.5C38 32 32 39 24 42C16 39 10 32 10 22.5V11.5L24 6Z"
                fill="none"
                stroke="var(--color-accent)"
                stroke-width="2.5"
                stroke-linejoin="round"
              />
              <polygon points="20,18 31,24 20,30" fill="var(--color-accent)" />
            </svg>
            <h3>登录夸克网盘开始使用</h3>
            <p>本地实时流式加密，云端仅保存乱码文件名与密文块，看视频零明文落盘。</p>
            <button type="button" class="btn-primary" onClick={props.onOpenLogin}>
              扫码 / 网页登录
            </button>
          </div>
        </div>
      </Show>

      <Show when={props.ipcConnected && props.auth.loggedIn && !props.auth.vaultUnlocked}>
        <div class="explorer-scroll">
          <div class="empty-card">
            <h3>尚未解锁加密保险库</h3>
            <p>输入你的主密码并保持默认随机盐，程序会自动创建或绑定云端加密目录。</p>
            <button type="button" class="btn-primary" onClick={props.onOpenVaultSetup}>
              设置 / 解锁保险库
            </button>
          </div>
        </div>
      </Show>

      <Show when={props.auth.loggedIn && props.auth.vaultUnlocked}>
        <div class="explorer-ribbon">
          <div class="nav-arrows">
            <button
              type="button"
              class="icon-btn"
              title="后退"
              aria-label="后退"
              disabled={!canGoBack()}
              onClick={goBack}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path
                  d="M10 3.5L5.5 8L10 12.5"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.5"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>
            <button
              type="button"
              class="icon-btn"
              title="前进"
              aria-label="前进"
              disabled={!canGoForward()}
              onClick={goForward}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path
                  d="M6 3.5L10.5 8L6 12.5"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.5"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>
            <button
              type="button"
              class="icon-btn"
              title="上一级 (Backspace)"
              aria-label="上一级"
              disabled={props.crumbs.length <= 1}
              onClick={goUp}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path
                  d="M8 12.5V3.5M4.5 7L8 3.5L11.5 7"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.5"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>
          </div>

          <nav class="address-bar" aria-label="目录路径">
            <For each={props.crumbs}>
              {(node, idx) => (
                <>
                  <Show when={idx() > 0}>
                    <span class="crumb-sep">/</span>
                  </Show>
                  <button
                    type="button"
                    class={idx() === props.crumbs.length - 1 ? "crumb-btn crumb-current" : "crumb-btn"}
                    onClick={() => jumpToCrumb(idx())}
                  >
                    {node.label}
                  </button>
                </>
              )}
            </For>
          </nav>

          <div class="ribbon-right">
            <input
              type="search"
              class="search-input"
              value={search()}
              onInput={(e) => setSearch(e.currentTarget.value)}
              placeholder="筛选当前目录..."
              aria-label="筛选当前目录"
            />

            <select
              class="compact-select"
              aria-label="排序方式"
              value={sortField()}
              onChange={(e) => setSortField(e.currentTarget.value as SortField)}
            >
              <option value="name">按名称</option>
              <option value="size">按大小</option>
              <option value="time">按时间</option>
            </select>

            <button
              type="button"
              class="icon-btn"
              title={sortAsc() ? "当前升序（点击切换降序）" : "当前降序（点击切换升序）"}
              aria-label="切换升降序"
              onClick={() => setSortAsc((v) => !v)}
            >
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path
                  d={sortAsc() ? "M8 12.5V3.5M5 6.5L8 3.5L11 6.5" : "M8 3.5V12.5M5 9.5L8 12.5L11 9.5"}
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.5"
                  stroke-linecap="round"
                  stroke-linejoin="round"
                />
              </svg>
            </button>

            <div class="view-toggle" role="group" aria-label="视图切换">
              <button
                type="button"
                class={viewMode() === "grid" ? "active" : ""}
                title="缩略图网格"
                aria-label="缩略图网格"
                onClick={() => persistViewMode("grid")}
              >
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <rect x="2" y="2" width="5" height="5" rx="1" fill="currentColor" />
                  <rect x="9" y="2" width="5" height="5" rx="1" fill="currentColor" />
                  <rect x="2" y="9" width="5" height="5" rx="1" fill="currentColor" />
                  <rect x="9" y="9" width="5" height="5" rx="1" fill="currentColor" />
                </svg>
              </button>
              <button
                type="button"
                class={viewMode() === "list" ? "active" : ""}
                title="详细信息列表"
                aria-label="详细信息列表"
                onClick={() => persistViewMode("list")}
              >
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path
                    d="M2.5 4h11M2.5 8h11M2.5 12h11"
                    stroke="currentColor"
                    stroke-width="1.6"
                    stroke-linecap="round"
                  />
                </svg>
              </button>
            </div>
          </div>
        </div>

        <div class="explorer-actionbar">
          <div class="toolbar-actions">
            <button
              type="button"
              class="btn-primary btn-sm"
              onClick={() => {
                const fid = currentFid();
                if (fid) props.onUploadToFolder(fid, currentLabel());
              }}
            >
              上传到此目录
            </button>
            <button
              type="button"
              class="btn-secondary btn-sm"
              onClick={() => {
                setShowNewFolder((v) => !v);
                window.setTimeout(() => newFolderInput?.focus(), 10);
              }}
            >
              + 新建文件夹
            </button>
            <button
              type="button"
              class="btn-ghost btn-sm"
              onClick={() => void loadFolder(currentFid())}
            >
              刷新
            </button>
          </div>

          <Show when={showNewFolder()}>
            <form class="inline-form compact-new-folder" onSubmit={handleCreateFolder}>
              <input
                ref={newFolderInput}
                type="text"
                value={newFolderName()}
                onInput={(e) => setNewFolderName(e.currentTarget.value)}
                placeholder="输入新文件夹名称..."
              />
              <button type="submit" class="btn-primary btn-sm">
                创建
              </button>
              <button
                type="button"
                class="btn-ghost btn-sm"
                onClick={() => {
                  setShowNewFolder(false);
                  setNewFolderName("");
                }}
              >
                取消
              </button>
            </form>
          </Show>
        </div>

        <Show when={error()}>
          <div class="pane-banner">
            <div class="banner-error" role="alert">
              {error()}
            </div>
          </div>
        </Show>

        <div class="explorer-scroll">
          <Show
            when={!loading()}
            fallback={<div class="empty-card">正在读取并本地解密目录...</div>}
          >
            <Show
              when={visibleEntries().length > 0}
              fallback={
                <div class="empty-card">
                  <h3>{search().trim() ? "没有匹配的文件" : "当前加密文件夹为空"}</h3>
                  <p>
                    {search().trim()
                      ? "试试清空右上角筛选词。"
                      : `把本地视频或整个文件夹直接拖到窗口，就会加密上传到「${currentLabel()}」。`}
                  </p>
                </div>
              }
            >
              <Show
                when={viewMode() === "grid"}
                fallback={
                  <div class="explorer-list" role="grid" aria-label="文件列表">
                    <div class="list-header" role="row">
                      <span class="col-thumb" />
                      <span class="col-name">名称</span>
                      <span class="col-status">状态</span>
                      <span class="col-size">大小</span>
                      <span class="col-time">修改时间</span>
                      <span class="col-ops">操作</span>
                    </div>
                    <For each={visibleEntries()}>
                      {(entry) => {
                        const ext = getFileExt(entry.displayName);
                        const thumbUrl = () => thumbs()[entry.fid];
                        const pct = () => progressMap()[entry.fid] ?? 0;
                        return (
                          <div
                            class={
                              selectedFid() === entry.fid
                                ? "list-row list-row-selected"
                                : "list-row"
                            }
                            role="row"
                            onClick={() => setSelectedFid(entry.fid)}
                            onDblClick={() =>
                              entry.isDir ? enterFolder(entry) : props.onPlayEntry(entry)
                            }
                            onContextMenu={(e) => openContextMenu(e, entry)}
                          >
                            <div class="col-thumb">
                              <Show
                                when={entry.isDir}
                                fallback={
                                  <Show
                                    when={thumbUrl()}
                                    fallback={
                                      <div class="mini-thumb mini-thumb-video">
                                        <span>{ext ? ext.toUpperCase() : "VID"}</span>
                                      </div>
                                    }
                                  >
                                    <img
                                      class="mini-thumb"
                                      src={thumbUrl()}
                                      alt=""
                                      loading="lazy"
                                    />
                                  </Show>
                                }
                              >
                                <div class="mini-thumb mini-thumb-dir">
                                  <svg viewBox="0 0 24 24" aria-hidden="true">
                                    <path
                                      d="M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2h8.5A1.5 1.5 0 0 1 21 8.5v9A1.5 1.5 0 0 1 19.5 19h-15A1.5 1.5 0 0 1 3 17.5v-11Z"
                                      fill="currentColor"
                                    />
                                  </svg>
                                </div>
                              </Show>
                            </div>

                            <div class="col-name">
                              <span class="row-title" title={entry.displayName}>
                                {entry.displayName}
                              </span>
                              <Show when={pct() > 0 && !entry.isDir}>
                                <div class="row-progress">
                                  <div class="row-progress-fill" style={{ width: `${pct()}%` }} />
                                </div>
                              </Show>
                            </div>

                            <div class="col-status">
                              <Show
                                when={entry.isDir}
                                fallback={
                                  <span
                                    class={entry.encryptedValid ? "status-tag" : "status-tag status-warn"}
                                    title={entry.nameIssue || undefined}
                                  >
                                    {entry.encryptedValid ? "已加密" : "文件名异常"}
                                  </span>
                                }
                              >
                                <span class="status-tag">文件夹</span>
                              </Show>
                            </div>

                            <div class="col-size mono-num">
                              {entry.isDir ? "-" : formatBytes(entry.plaintextSize)}
                            </div>

                            <div class="col-time mono-num">
                              {formatDateTime(entry.updatedAt)}
                            </div>

                            <div class="col-ops">
                              <Show when={!entry.isDir}>
                                <button
                                  type="button"
                                  class="row-btn row-btn-primary"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    props.onPlayEntry(entry);
                                  }}
                                >
                                  {entry.encryptedValid ? "播放" : "尝试播放"}
                                </button>
                                <button
                                  type="button"
                                  class="row-btn"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    props.onExternalPlayEntry(entry);
                                  }}
                                >
                                  外部
                                </button>
                              </Show>
                              <button
                                type="button"
                                class="row-btn"
                                onClick={(e) => {
                                  e.stopPropagation();
                                  openRename(entry);
                                }}
                              >
                                重命名
                              </button>
                              <button
                                type="button"
                                class="row-btn row-btn-more"
                                aria-label="更多操作"
                                onClick={(e) => openContextMenu(e, entry)}
                              >
                                ⋯
                              </button>
                            </div>
                          </div>
                        );
                      }}
                    </For>
                  </div>
                }
              >
                <div class="media-grid">
                  <For each={visibleEntries()}>
                    {(entry) => {
                      const ext = getFileExt(entry.displayName);
                      const thumbUrl = () => thumbs()[entry.fid];
                      const pct = () => progressMap()[entry.fid] ?? 0;
                      return (
                        <article
                          class={
                            selectedFid() === entry.fid
                              ? "file-tile file-tile-selected"
                              : "file-tile"
                          }
                          onClick={() => setSelectedFid(entry.fid)}
                          onDblClick={() =>
                            entry.isDir ? enterFolder(entry) : props.onPlayEntry(entry)
                          }
                          onContextMenu={(e) => openContextMenu(e, entry)}
                        >
                          <div class="tile-preview">
                            <Show
                              when={entry.isDir}
                              fallback={
                                <>
                                  <Show
                                    when={thumbUrl()}
                                    fallback={
                                      <div class="tile-art tile-art-video">
                                        <svg viewBox="0 0 24 24" aria-hidden="true">
                                          <rect
                                            x="2.5"
                                            y="5"
                                            width="19"
                                            height="14"
                                            rx="2.5"
                                            fill="none"
                                            stroke="currentColor"
                                            stroke-width="1.5"
                                          />
                                          <polygon points="10,9 15.5,12 10,15" fill="currentColor" />
                                        </svg>
                                      </div>
                                    }
                                  >
                                    <img
                                      class="tile-thumb-img"
                                      src={thumbUrl()}
                                      alt=""
                                      loading="lazy"
                                    />
                                  </Show>
                                  <Show when={ext}>
                                    <span class="tile-ext-badge">{ext.toUpperCase()}</span>
                                  </Show>
                                  <Show when={!entry.encryptedValid}>
                                    <span
                                      class="tile-warn-badge"
                                      title={entry.nameIssue || "文件名异常"}
                                    >
                                      异常
                                    </span>
                                  </Show>
                                  <button
                                    type="button"
                                    class="tile-play-hover"
                                    title={entry.encryptedValid ? "播放" : "尝试播放"}
                                    onClick={(e) => {
                                      e.stopPropagation();
                                      props.onPlayEntry(entry);
                                    }}
                                  >
                                    <svg viewBox="0 0 24 24" aria-hidden="true">
                                      <polygon points="8,6 19,12 8,18" fill="currentColor" />
                                    </svg>
                                  </button>
                                  <Show when={pct() > 0}>
                                    <div class="tile-resume-track">
                                      <div
                                        class="tile-resume-fill"
                                        style={{ width: `${pct()}%` }}
                                      />
                                    </div>
                                  </Show>
                                </>
                              }
                            >
                              <div class="tile-art tile-art-dir">
                                <svg viewBox="0 0 24 24" aria-hidden="true">
                                  <path
                                    d="M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2h8.5A1.5 1.5 0 0 1 21 8.5v9A1.5 1.5 0 0 1 19.5 19h-15A1.5 1.5 0 0 1 3 17.5v-11Z"
                                    fill="currentColor"
                                  />
                                </svg>
                              </div>
                            </Show>
                          </div>

                          <div class="tile-meta">
                            <div class="tile-title-row">
                              <span class="tile-title" title={entry.displayName}>
                                {entry.displayName}
                              </span>
                              <button
                                type="button"
                                class="tile-more-btn"
                                aria-label="更多操作"
                                onClick={(e) => openContextMenu(e, entry)}
                              >
                                ⋯
                              </button>
                            </div>
                            <div class="tile-sub">
                              <span class="mono-num">
                                {entry.isDir ? "加密文件夹" : formatBytes(entry.plaintextSize)}
                              </span>
                              <Show when={busyFid() === entry.fid}>
                                <span>测速中...</span>
                              </Show>
                              <Show when={!entry.isDir && busyFid() !== entry.fid}>
                                <button
                                  type="button"
                                  class="tile-quick-rename"
                                  onClick={(e) => {
                                    e.stopPropagation();
                                    openRename(entry);
                                  }}
                                >
                                  重命名
                                </button>
                              </Show>
                            </div>
                          </div>
                        </article>
                      );
                    }}
                  </For>
                </div>
              </Show>
            </Show>
          </Show>
        </div>

        <footer class="explorer-statusbar">
          <span>
            共 {counts().dirs} 个文件夹，{counts().files} 个文件
          </span>
          <span class="statusbar-hint">
            双击打开/播放 · 右键更多操作 · F2 重命名 · 拖拽文件至此加密上传
          </span>
        </footer>
      </Show>

      <Show when={contextMenu()}>
        {(ctx) => (
          <div
            class="context-menu"
            style={{ left: `${ctx().x}px`, top: `${ctx().y}px` }}
            role="menu"
            onClick={(e) => e.stopPropagation()}
          >
            <Show when={ctx().entry.isDir}>
              <button
                type="button"
                role="menuitem"
                onClick={() => enterFolder(ctx().entry)}
              >
                打开文件夹
              </button>
            </Show>
            <Show when={!ctx().entry.isDir}>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  const target = ctx().entry;
                  setContextMenu(null);
                  props.onPlayEntry(target);
                }}
              >
                {ctx().entry.encryptedValid ? "内置播放" : "尝试播放"}
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => {
                  const target = ctx().entry;
                  setContextMenu(null);
                  props.onExternalPlayEntry(target);
                }}
              >
                外部播放器播放
              </button>
              <div class="context-sep" />
            </Show>
            <button
              type="button"
              role="menuitem"
              onClick={() => openRename(ctx().entry)}
            >
              重命名 (F2)
            </button>
            <Show when={!ctx().entry.isDir}>
              <button
                type="button"
                role="menuitem"
                onClick={() => void handleSpeedTest(ctx().entry)}
              >
                流式测速
              </button>
              <button
                type="button"
                role="menuitem"
                onClick={() => void handleCopyStream(ctx().entry)}
              >
                复制流地址
              </button>
              <Show when={props.ipcConnected && isVideoEntry(ctx().entry)}>
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => void handleRegenThumb(ctx().entry)}
                >
                  生成 / 刷新缩略图
                </button>
              </Show>
            </Show>
          </div>
        )}
      </Show>

      <RenameDialog
        entry={renameTarget()}
        busy={renameBusy()}
        error={renameError()}
        onCancel={() => {
          setRenameTarget(null);
          setRenameError("");
        }}
        onConfirm={(entry, nextName) => void handleRenameConfirm(entry, nextName)}
      />
    </div>
  );
}
