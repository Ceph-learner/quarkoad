import {
  createEffect,
  createResource,
  createSignal,
  onCleanup,
  onMount,
  Show,
} from "solid-js";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  enqueueUploads,
  formatBytes,
  getAppInfo,
  getAuthStatus,
  getPlayerStatus,
  launchExternalPlayer,
  listUploadTasks,
  logout,
  onBossModeChanged,
  onQuarkLoginSuccess,
  onStartupReady,
  onTransferUpdated,
  playerCommand,
  setAntiCapture,
  setBossMode,
  startPlayback,
  type AuthStatusPayload,
  type DecryptedEntry,
  type PlaybackState,
  type PlayerRuntimeInfo,
  type VaultProfile,
  type VerifyMode,
} from "./api";
import AboutSettingsView from "./components/AboutSettingsView";
import DiagnosticsView from "./components/DiagnosticsView";
import LibraryView, { type BreadcrumbNode } from "./components/LibraryView";
import LoginDialog from "./components/LoginDialog";
import MissingLibmpvDialog from "./components/MissingLibmpvDialog";
import PlayerOverlay from "./components/PlayerOverlay";
import RecoveryExportDialog from "./components/RecoveryExportDialog";
import Titlebar from "./components/Titlebar";
import TransfersView from "./components/TransfersView";
import VaultSetupDialog from "./components/VaultSetupDialog";

type TabId = "library" | "transfers" | "diagnostics" | "about";
type ThemeMode = "dark" | "light";

const INITIAL_AUTH: AuthStatusPayload = {
  loggedIn: false,
  account: null,
  member: null,
  vaultUnlocked: false,
  vaultProfile: null,
};

const EMPTY_PLAYBACK: PlaybackState = {
  active: false,
  fid: null,
  title: null,
  position: 0,
  duration: 0,
  paused: false,
  buffering: false,
  speed: 1.0,
  volume: 100.0,
  muted: false,
  abLoopA: null,
  abLoopB: null,
  audioTracks: [],
  subtitleTracks: [],
  eofReached: false,
  error: null,
};

export default function App() {
  const [activeTab, setActiveTab] = createSignal<TabId>("library");
  const [theme, setTheme] = createSignal<ThemeMode>("dark");
  const [probe, { refetch: refetchAppInfo }] = createResource(getAppInfo);
  const [auth, setAuth] = createSignal<AuthStatusPayload>(INITIAL_AUTH);
  const [showLogin, setShowLogin] = createSignal(false);
  const [showVaultSetup, setShowVaultSetup] = createSignal(false);
  const [showRecovery, setShowRecovery] = createSignal(false);
  const [showLibmpvSettings, setShowLibmpvSettings] = createSignal(false);
  const [crumbs, setCrumbs] = createSignal<BreadcrumbNode[]>([]);
  const [verifyMode, setVerifyMode] = createSignal<VerifyMode>("sampleHeaderAndTail");
  const [isDragging, setIsDragging] = createSignal(false);
  const [transfersRefreshNonce, setTransfersRefreshNonce] = createSignal(0);
  const [activeUploadCount, setActiveUploadCount] = createSignal(0);

  const [playingEntry, setPlayingEntry] = createSignal<DecryptedEntry | null>(null);
  const [playback, setPlayback] = createSignal<PlaybackState>(EMPTY_PLAYBACK);
  const [missingEntry, setMissingEntry] = createSignal<DecryptedEntry | null>(null);
  const [bossLocked, setBossLocked] = createSignal(false);
  const [playerInfo, setPlayerInfo] = createSignal<PlayerRuntimeInfo | null>(null);
  const [antiCapture, setAntiCaptureState] = createSignal(false);
  const [antiCaptureSupported, setAntiCaptureSupported] = createSignal(false);
  const [toast, setToast] = createSignal<{ text: string; isError: boolean } | null>(null);
  let toastTimer: number | undefined;

  const notify = (text: string, isError = false) => {
    setToast({ text, isError });
    if (toastTimer !== undefined) window.clearTimeout(toastTimer);
    toastTimer = window.setTimeout(() => setToast(null), isError ? 5000 : 3000);
  };

  const activeUploadFid = () => {
    const list = crumbs();
    if (list.length > 0) return list[list.length - 1].fid;
    return auth().vaultProfile?.vaultRootFid || "";
  };

  const activeUploadLabel = () => {
    const list = crumbs();
    if (list.length > 0) return list.map((n) => n.label).join(" / ");
    return auth().vaultProfile?.vaultRootName || "VaultEnc";
  };

  createEffect(() => {
    const current = auth();
    const profile = current.vaultProfile;
    if (!current.loggedIn || !current.vaultUnlocked || !profile) {
      setCrumbs([]);
      return;
    }
    setCrumbs((prev) => {
      if (prev.length === 0 || prev[0].fid !== profile.vaultRootFid) {
        return [{ fid: profile.vaultRootFid, label: profile.vaultRootName }];
      }
      return prev;
    });
  });

  const refreshAuth = async () => {
    try {
      const status = await getAuthStatus();
      setAuth(status);
    } catch {
      setAuth(INITIAL_AUTH);
    }
  };

  const refreshPlayerStatus = async () => {
    try {
      const info = await getPlayerStatus();
      setPlayerInfo(info);
      setAntiCaptureState(info.antiCaptureEnabled);
      setAntiCaptureSupported(info.antiCaptureSupported);
    } catch {
      // Browser preview fallback
    }
  };

  const refreshUploadBadge = async () => {
    try {
      const list = await listUploadTasks();
      setActiveUploadCount(
        list.filter((t) => t.state === "running" || t.state === "queued" || t.state === "hashing")
          .length,
      );
    } catch {
      // Ignore in preview
    }
  };

  const triggerBossMode = async (active: boolean) => {
    setBossLocked(active);
    try {
      await setBossMode(active);
    } catch {
      // Keep local lock screen active even if IPC fails
    }
  };

  onMount(() => {
    void refreshAuth();
    void refreshPlayerStatus();
    void refreshUploadBadge();

    let disposed = false;
    let unlistenLogin: (() => void) | null = null;
    let unlistenStartup: (() => void) | null = null;
    let unlistenTransfer: (() => void) | null = null;
    let unlistenBoss: (() => void) | null = null;

    void onQuarkLoginSuccess(() => {
      setShowLogin(false);
      void refreshAuth();
    }).then((fn) => {
      if (disposed) fn?.();
      else unlistenLogin = fn;
    });

    void onStartupReady(() => {
      void refreshAuth();
      void refreshUploadBadge();
    }).then((fn) => {
      if (disposed) fn?.();
      else unlistenStartup = fn;
    });

    void onTransferUpdated(() => {
      void refreshUploadBadge();
    }).then((fn) => {
      if (disposed) fn?.();
      else unlistenTransfer = fn;
    });

    void onBossModeChanged((active) => {
      setBossLocked(active);
    }).then((fn) => {
      if (disposed) fn?.();
      else unlistenBoss = fn;
    });

    const onGlobalKey = (e: KeyboardEvent) => {
      if (e.key === "F9" || (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "b")) {
        e.preventDefault();
        void triggerBossMode(!bossLocked());
      }
    };
    window.addEventListener("keydown", onGlobalKey);

    onCleanup(() => {
      disposed = true;
      unlistenLogin?.();
      unlistenStartup?.();
      unlistenTransfer?.();
      unlistenBoss?.();
      if (toastTimer !== undefined) window.clearTimeout(toastTimer);
      window.removeEventListener("keydown", onGlobalKey);
    });
  });

  const toggleTheme = () => {
    const next: ThemeMode = theme() === "dark" ? "light" : "dark";
    setTheme(next);
    document.documentElement.dataset.theme = next;
  };

  const handleToggleAntiCapture = async () => {
    try {
      const info = await setAntiCapture(!antiCapture());
      setPlayerInfo(info);
      setAntiCaptureState(info.antiCaptureEnabled);
      setAntiCaptureSupported(info.antiCaptureSupported);
      notify(info.antiCaptureEnabled ? "已开启 Windows 防截屏" : "已关闭防截屏");
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleEnqueuePaths = async (paths: string[]): Promise<boolean> => {
    if (paths.length === 0) return false;
    const currentAuth = auth();
    if (!currentAuth.loggedIn || !currentAuth.vaultUnlocked) {
      notify("请先登录夸克网盘并解锁加密保险库后再上传", true);
      setActiveTab("transfers");
      return false;
    }
    setActiveTab("transfers");
    try {
      const targetFid = activeUploadFid();
      const targetName = activeUploadLabel();
      const created = await enqueueUploads(paths, targetFid, verifyMode());
      setTransfersRefreshNonce((n) => n + 1);
      void refreshUploadBadge();
      notify(`已加入 ${created.length} 个加密上传任务至「${targetName}」`);
      return true;
    } catch (err) {
      notify(String(err), true);
      return false;
    }
  };

  createEffect(() => {
    if (!probe()?.ipcConnected) return;
    let disposed = false;
    let unlistenDrag: (() => void) | null = null;
    try {
      void getCurrentWebview()
        .onDragDropEvent((event) => {
          if (event.payload.type === "over" || event.payload.type === "enter") {
            setIsDragging(true);
          } else if (event.payload.type === "drop") {
            setIsDragging(false);
            void handleEnqueuePaths(event.payload.paths);
          } else {
            setIsDragging(false);
          }
        })
        .then((fn) => {
          if (disposed) fn();
          else unlistenDrag = fn;
        })
        .catch(() => undefined);
    } catch {
      // Browser preview fallback
    }
    onCleanup(() => {
      disposed = true;
      unlistenDrag?.();
    });
  });

  const handleLogout = async () => {
    try {
      await playerCommand({ type: "stop" }).catch(() => undefined);
      setPlayingEntry(null);
      await logout();
      await refreshAuth();
    } catch {
      // Ignore logout errors cleanly
    }
  };

  const handleUnlocked = (profile: VaultProfile) => {
    setShowVaultSetup(false);
    setAuth((prev) => ({
      ...prev,
      vaultUnlocked: true,
      vaultProfile: profile,
    }));
    void refreshAuth();
  };

  const handlePlayEntry = async (entry: DecryptedEntry) => {
    try {
      setPlayback({
        ...EMPTY_PLAYBACK,
        active: true,
        fid: entry.fid,
        title: entry.displayName,
        buffering: true,
      });
      await startPlayback(entry.fid, entry.displayName, entry.ciphertextSize, (st) => {
        setPlayback(st);
      });
      setPlayingEntry(entry);
    } catch (err) {
      const msg = String(err);
      if (msg.includes("MISSING_LIBMPV:")) {
        setMissingEntry(entry);
      } else {
        notify(msg, true);
      }
    }
  };

  const handleExternalPlay = async (entry: DecryptedEntry) => {
    try {
      await launchExternalPlayer(entry.fid, entry.displayName, entry.ciphertextSize);
      notify(`已唤起外部播放器播放「${entry.displayName}」`);
    } catch (err) {
      notify(String(err), true);
    }
  };

  const handleClosePlayer = () => {
    setPlayingEntry(null);
    void playerCommand({ type: "stop" }).catch(() => undefined);
  };

  const quotaPct = () => {
    const mem = auth().member;
    if (!mem || mem.totalCapacity <= 0) return 0;
    return Math.min(100, Math.round((mem.useCapacity / mem.totalCapacity) * 100));
  };

  return (
    <Show
      when={!playingEntry() || bossLocked()}
      fallback={
        <PlayerOverlay
          title={playingEntry()!.displayName}
          state={playback()}
          antiCaptureEnabled={antiCapture()}
          onClose={handleClosePlayer}
          onExternalPlay={() => void handleExternalPlay(playingEntry()!)}
          onBossKey={() => void triggerBossMode(true)}
        />
      }
    >
      <div class="desktop-frame">
        <Titlebar
          ipcConnected={probe()?.ipcConnected ?? false}
          theme={theme()}
          antiCaptureEnabled={antiCapture()}
          antiCaptureSupported={antiCaptureSupported()}
          onToggleAntiCapture={() => void handleToggleAntiCapture()}
          onBossKey={() => void triggerBossMode(true)}
          onToggleTheme={toggleTheme}
        />

        <div class="desktop-body">
          <aside class="sidebar" aria-label="主导航">
            <div class="sidebar-group">
              <span class="sidebar-section-label">工作区</span>
              <button
                type="button"
                class={activeTab() === "library" ? "nav-item nav-item-active" : "nav-item"}
                onClick={() => setActiveTab("library")}
              >
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path
                    d="M2 4.5A1.2 1.2 0 0 1 3.2 3.3H6l1.3 1.4h5.5A1.2 1.2 0 0 1 14 5.9v5.8a1.2 1.2 0 0 1-1.2 1.2H3.2A1.2 1.2 0 0 1 2 11.7V4.5Z"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.4"
                    stroke-linejoin="round"
                  />
                </svg>
                <span>媒体库</span>
              </button>

              <button
                type="button"
                class={activeTab() === "transfers" ? "nav-item nav-item-active" : "nav-item"}
                onClick={() => setActiveTab("transfers")}
              >
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path
                    d="M8 10.5V2.5M5 5.5L8 2.5L11 5.5M2.5 11.5v1.3A1.2 1.2 0 0 0 3.7 14h8.6a1.2 1.2 0 0 0 1.2-1.2v-1.3"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.4"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
                <span>传输队列</span>
                <Show when={activeUploadCount() > 0}>
                  <span class="nav-count">{activeUploadCount()}</span>
                </Show>
              </button>

              <button
                type="button"
                class={activeTab() === "diagnostics" ? "nav-item nav-item-active" : "nav-item"}
                onClick={() => setActiveTab("diagnostics")}
              >
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <path
                    d="M2 10.5h2.5L6.5 4l3 8 2-4.5H14"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.4"
                    stroke-linecap="round"
                    stroke-linejoin="round"
                  />
                </svg>
                <span>缓存与诊断</span>
              </button>

              <button
                type="button"
                class={activeTab() === "about" ? "nav-item nav-item-active" : "nav-item"}
                onClick={() => setActiveTab("about")}
              >
                <svg viewBox="0 0 16 16" aria-hidden="true">
                  <circle cx="8" cy="8" r="2.1" fill="none" stroke="currentColor" stroke-width="1.4" />
                  <path
                    d="M8 2v1.6M8 12.4V14M2 8h1.6M12.4 8H14M3.7 3.7l1.2 1.2M11.1 11.1l1.2 1.2M12.3 3.7l-1.2 1.2M4.9 11.1l-1.2 1.2"
                    stroke="currentColor"
                    stroke-width="1.3"
                    stroke-linecap="round"
                  />
                </svg>
                <span>设置与关于</span>
              </button>
            </div>

            <Show when={auth().loggedIn && auth().vaultUnlocked && auth().vaultProfile}>
              <div class="sidebar-group">
                <span class="sidebar-section-label">保险库</span>
                <button
                  type="button"
                  class="nav-item nav-item-sub"
                  onClick={() => {
                    const p = auth().vaultProfile;
                    if (p) {
                      setCrumbs([{ fid: p.vaultRootFid, label: p.vaultRootName }]);
                      setActiveTab("library");
                    }
                  }}
                >
                  <svg viewBox="0 0 16 16" aria-hidden="true">
                    <path
                      d="M8 2L13 4V7.8C13 11 10.9 13.4 8 14.3C5.1 13.4 3 11 3 7.8V4L8 2Z"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.4"
                      stroke-linejoin="round"
                    />
                  </svg>
                  <span class="truncate">{auth().vaultProfile!.vaultRootName}</span>
                </button>
                <Show when={crumbs().length > 1}>
                  <span class="sidebar-active-path" title={activeUploadLabel()}>
                    当前：{crumbs()[crumbs().length - 1].label}
                  </span>
                </Show>
              </div>
            </Show>

            <div class="sidebar-account">
              <Show
                when={auth().loggedIn}
                fallback={
                  <div class="account-compact">
                    <span class="account-compact-title">尚未登录夸克</span>
                    <button
                      type="button"
                      class="btn-primary btn-sm"
                      disabled={!probe()?.ipcConnected}
                      onClick={() => setShowLogin(true)}
                    >
                      扫码 / 网页登录
                    </button>
                  </div>
                }
              >
                <div class="account-compact">
                  <div class="account-compact-head">
                    <span class="account-tier">
                      {auth().member?.isSvip
                        ? "SVIP"
                        : auth().member?.isVip
                          ? "VIP"
                          : "夸克"}
                    </span>
                    <span class="account-nick truncate">
                      {auth().account?.nickname ?? "已登录"}
                    </span>
                  </div>

                  <Show when={auth().member && auth().member!.totalCapacity > 0}>
                    <div class="quota-mini">
                      <div class="quota-track quota-track-sm">
                        <div class="quota-fill" style={{ width: `${quotaPct()}%` }} />
                      </div>
                      <span class="quota-mini-text mono-num">
                        {formatBytes(auth().member!.useCapacity)} /{" "}
                        {formatBytes(auth().member!.totalCapacity)}
                      </span>
                    </div>
                  </Show>

                  <div class="account-mini-btns">
                    <button
                      type="button"
                      class="mini-link-btn"
                      onClick={() => setShowVaultSetup(true)}
                    >
                      {auth().vaultUnlocked ? "保险库" : "解锁"}
                    </button>
                    <Show when={auth().vaultUnlocked}>
                      <button
                        type="button"
                        class="mini-link-btn"
                        onClick={() => setShowRecovery(true)}
                      >
                        恢复包
                      </button>
                    </Show>
                    <button
                      type="button"
                      class="mini-link-btn"
                      onClick={() => void handleLogout()}
                    >
                      退出
                    </button>
                  </div>
                </div>
              </Show>
            </div>
          </aside>

          <main class="workspace-pane">
            <Show when={activeTab() === "library"}>
              <LibraryView
                ipcConnected={probe()?.ipcConnected ?? false}
                auth={auth()}
                crumbs={crumbs()}
                playingActive={Boolean(playingEntry())}
                onCrumbsChange={setCrumbs}
                onOpenLogin={() => setShowLogin(true)}
                onOpenVaultSetup={() => setShowVaultSetup(true)}
                onUploadToFolder={() => setActiveTab("transfers")}
                onPlayEntry={(entry) => void handlePlayEntry(entry)}
                onExternalPlayEntry={(entry) => void handleExternalPlay(entry)}
                onNotify={notify}
              />
            </Show>

            <Show when={activeTab() === "transfers"}>
              <div class="pane-scroll">
                <div class="pane-heading">
                  <h2>传输队列</h2>
                  <span>目标目录：{activeUploadLabel()}</span>
                </div>
                <TransfersView
                  ipcConnected={probe()?.ipcConnected ?? false}
                  auth={auth()}
                  targetFid={activeUploadFid()}
                  targetLabel={activeUploadLabel()}
                  verifyMode={verifyMode()}
                  onVerifyModeChange={setVerifyMode}
                  isDragging={isDragging()}
                  refreshNonce={transfersRefreshNonce()}
                  onEnqueuePaths={handleEnqueuePaths}
                />
              </div>
            </Show>

            <Show when={activeTab() === "diagnostics"}>
              <div class="pane-scroll">
                <div class="pane-heading">
                  <h2>缓存与诊断</h2>
                  <span>回环 127.0.0.1 解密流与密文 LRU 缓存</span>
                </div>
                <DiagnosticsView ipcConnected={probe()?.ipcConnected ?? false} />
              </div>
            </Show>

            <Show when={activeTab() === "about"}>
              <div class="pane-scroll">
                <div class="pane-heading">
                  <h2>设置与关于</h2>
                  <span>Quarkoad v{probe()?.info.version ?? "0.2.0"}</span>
                </div>
                <AboutSettingsView
                  ipcConnected={probe()?.ipcConnected ?? false}
                  appInfo={probe()?.info}
                  playerInfo={playerInfo()}
                  vaultUnlocked={auth().vaultUnlocked}
                  antiCaptureEnabled={antiCapture()}
                  antiCaptureSupported={antiCaptureSupported()}
                  onToggleAntiCapture={() => void handleToggleAntiCapture()}
                  onOpenLibmpvDialog={() => setShowLibmpvSettings(true)}
                  onOpenRecoveryExport={() => setShowRecovery(true)}
                  onPlayerInfoUpdated={(info) => {
                    setPlayerInfo(info);
                    void refetchAppInfo();
                  }}
                />
              </div>
            </Show>
          </main>
        </div>

        <Show when={isDragging()}>
          <div class="drop-overlay">
            <div class="drop-overlay-pill">
              松开鼠标，加密上传至「{activeUploadLabel()}」
            </div>
          </div>
        </Show>

        <Show when={toast()}>
          {(t) => (
            <div
              class={t().isError ? "toast toast-error" : "toast"}
              role={t().isError ? "alert" : "status"}
            >
              {t().text}
            </div>
          )}
        </Show>

        <LoginDialog
          open={showLogin()}
          onClose={() => setShowLogin(false)}
          onSuccess={() => {
            setShowLogin(false);
            void refreshAuth();
          }}
        />

        <VaultSetupDialog
          open={showVaultSetup()}
          existingProfile={auth().vaultProfile}
          onClose={() => setShowVaultSetup(false)}
          onUnlocked={handleUnlocked}
        />

        <RecoveryExportDialog
          open={showRecovery()}
          onClose={() => setShowRecovery(false)}
        />

        <MissingLibmpvDialog
          open={Boolean(missingEntry()) || showLibmpvSettings()}
          onClose={() => {
            setMissingEntry(null);
            setShowLibmpvSettings(false);
          }}
          onReady={() => {
            const target = missingEntry();
            setMissingEntry(null);
            setShowLibmpvSettings(false);
            void refreshPlayerStatus();
            void refetchAppInfo();
            if (target) void handlePlayEntry(target);
          }}
          onUseExternal={() => {
            const target = missingEntry();
            setMissingEntry(null);
            setShowLibmpvSettings(false);
            if (target) void handleExternalPlay(target);
          }}
        />
      </div>

      <Show when={bossLocked()}>
        <div class="boss-lock-screen" role="dialog" aria-modal="true" aria-label="老板键已锁定">
          <div class="card boss-lock-card">
            <span class="badge">老板键（F9 / Ctrl+Shift+B）</span>
            <h2>已暂停静音并隐藏播放画面</h2>
            <p class="dialog-hint">
              点击下方按钮或再次按下 F9 即可恢复界面（播放将保持暂停，不会突然出声）。
            </p>
            <button
              type="button"
              class="btn-primary"
              onClick={() => void triggerBossMode(false)}
            >
              解除锁定
            </button>
          </div>
        </div>
      </Show>
    </Show>
  );
}
