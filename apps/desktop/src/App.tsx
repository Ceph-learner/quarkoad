import { createEffect, createResource, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  enqueueUploads,
  getAppInfo,
  getAuthStatus,
  getPlayerStatus,
  launchExternalPlayer,
  logout,
  onQuarkLoginSuccess,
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

const ROADMAP = [
  { id: "M0", title: "工程脚手架与交叉编译", status: "已完成" },
  { id: "M1", title: "rclone crypt 兼容加密引擎", status: "已完成" },
  { id: "M2", title: "扫码登录与解密目录浏览", status: "已完成" },
  { id: "M3", title: "零临时盘流式加密上传", status: "已完成" },
  { id: "M4", title: "回环解密网关与密文缓存", status: "已完成" },
  { id: "M5", title: "动态 LGPL libmpv 播放器", status: "已完成" },
  { id: "M6", title: "恢复包导出与便携打包", status: "已完成" },
];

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

  const [playingEntry, setPlayingEntry] = createSignal<DecryptedEntry | null>(null);
  const [playback, setPlayback] = createSignal<PlaybackState>(EMPTY_PLAYBACK);
  const [missingEntry, setMissingEntry] = createSignal<DecryptedEntry | null>(null);
  const [bossLocked, setBossLocked] = createSignal(false);
  const [playerInfo, setPlayerInfo] = createSignal<PlayerRuntimeInfo | null>(null);
  const [antiCapture, setAntiCaptureState] = createSignal(false);
  const [antiCaptureSupported, setAntiCaptureSupported] = createSignal(false);
  const [globalError, setGlobalError] = createSignal("");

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
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void onQuarkLoginSuccess(() => {
      setShowLogin(false);
      void refreshAuth();
    }).then((fn) => {
      if (disposed) {
        fn?.();
      } else {
        unlisten = fn;
      }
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
      unlisten?.();
      window.removeEventListener("keydown", onGlobalKey);
    });
  });

  const toggleTheme = () => {
    const next: ThemeMode = theme() === "dark" ? "light" : "dark";
    setTheme(next);
    document.documentElement.dataset.theme = next;
  };

  const handleToggleAntiCapture = async () => {
    setGlobalError("");
    try {
      const info = await setAntiCapture(!antiCapture());
      setPlayerInfo(info);
      setAntiCaptureState(info.antiCaptureEnabled);
      setAntiCaptureSupported(info.antiCaptureSupported);
    } catch (err) {
      setGlobalError(String(err));
    }
  };

  const handleEnqueuePaths = async (paths: string[]): Promise<boolean> => {
    if (paths.length === 0) return false;
    const currentAuth = auth();
    if (!currentAuth.loggedIn || !currentAuth.vaultUnlocked) {
      setGlobalError("请先登录夸克网盘并解锁加密保险库后再上传");
      setActiveTab("transfers");
      return false;
    }
    setGlobalError("");
    setActiveTab("transfers");
    try {
      const targetFid = activeUploadFid();
      await enqueueUploads(paths, targetFid, verifyMode());
      setTransfersRefreshNonce((n) => n + 1);
      return true;
    } catch (err) {
      setGlobalError(String(err));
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
          if (disposed) {
            fn();
          } else {
            unlistenDrag = fn;
          }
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
    setGlobalError("");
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
        setGlobalError(msg);
      }
    }
  };

  const handleExternalPlay = async (entry: DecryptedEntry) => {
    setGlobalError("");
    try {
      await launchExternalPlayer(entry.fid, entry.displayName, entry.ciphertextSize);
    } catch (err) {
      setGlobalError(String(err));
    }
  };

  const handleClosePlayer = () => {
    setPlayingEntry(null);
    void playerCommand({ type: "stop" }).catch(() => undefined);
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
      <div class="app-shell">
        <header class="topbar">
          <div class="brand">
            <svg class="brand-mark" viewBox="0 0 256 256" aria-hidden="true">
              <rect
                x="12"
                y="12"
                width="232"
                height="232"
                rx="52"
                fill="var(--color-bg-elevated)"
                stroke="var(--color-border-strong)"
                stroke-width="8"
              />
              <path
                d="M128 48 L194 74 L194 130 C194 170 166 200 128 212 C90 200 62 170 62 130 L62 74 Z"
                fill="none"
                stroke="var(--color-accent)"
                stroke-width="16"
                stroke-linejoin="round"
              />
              <polygon points="108,96 164,128 108,160" fill="var(--color-accent)" />
            </svg>
            <span>Quarkoad</span>
          </div>

          <nav class="segmented" aria-label="主导航">
            <button
              type="button"
              class={activeTab() === "library" ? "active" : ""}
              onClick={() => setActiveTab("library")}
            >
              媒体库
            </button>
            <button
              type="button"
              class={activeTab() === "transfers" ? "active" : ""}
              onClick={() => setActiveTab("transfers")}
            >
              传输队列
            </button>
            <button
              type="button"
              class={activeTab() === "diagnostics" ? "active" : ""}
              onClick={() => setActiveTab("diagnostics")}
            >
              缓存与诊断
            </button>
            <button
              type="button"
              class={activeTab() === "about" ? "active" : ""}
              onClick={() => setActiveTab("about")}
            >
              设置与关于
            </button>
          </nav>

          <div class="toolbar-actions">
            <Show when={probe()?.ipcConnected && antiCaptureSupported()}>
              <button
                type="button"
                class={antiCapture() ? "btn-secondary" : "btn-ghost"}
                onClick={() => void handleToggleAntiCapture()}
              >
                {antiCapture() ? "防截屏：开" : "防截屏：关"}
              </button>
            </Show>
            <button
              type="button"
              class="btn-ghost"
              onClick={() => void triggerBossMode(true)}
            >
              老板键
            </button>
            <button type="button" class="theme-toggle" onClick={toggleTheme}>
              {theme() === "dark" ? "浅色主题" : "深色主题"}
            </button>
          </div>
        </header>

        <main class="content">
          <Show when={isDragging() && activeTab() !== "transfers"}>
            <div class="disclaimer" role="status">
              松开鼠标即可上传到当前目录：「{activeUploadLabel()}」（自动跳转到传输队列）
            </div>
          </Show>

          <Show when={globalError()}>
            <div class="banner-error" role="alert">
              {globalError()}
            </div>
          </Show>

          <Show when={activeTab() === "library"}>
            <section class="hero">
              <span class="badge">v0.1.2</span>
              <h1>个人隐私影音加密备份</h1>
              <p>
                本地流式加密（rclone crypt 兼容），回环解密播放与密文 LRU 缓存。点击加密视频即可通过动态加载的 LGPL libmpv-2.dll 硬解播放，或一键唤起外部播放器。
              </p>
            </section>

            <LibraryView
              ipcConnected={probe()?.ipcConnected ?? false}
              auth={auth()}
              crumbs={crumbs()}
              onCrumbsChange={setCrumbs}
              onOpenLogin={() => setShowLogin(true)}
              onOpenVaultSetup={() => setShowVaultSetup(true)}
              onOpenRecoveryExport={() => setShowRecovery(true)}
              onLogout={() => void handleLogout()}
              onUploadToFolder={() => {
                setActiveTab("transfers");
              }}
              onPlayEntry={(entry) => void handlePlayEntry(entry)}
              onExternalPlayEntry={(entry) => void handleExternalPlay(entry)}
            />

            <section class="card-grid" aria-label="里程碑进度">
              <For each={ROADMAP}>
                {(item) => (
                  <article class="card">
                    <span class="card-label">{item.id}</span>
                    <span class="card-value">{item.title}</span>
                    <span class="badge">{item.status}</span>
                  </article>
                )}
              </For>
            </section>
          </Show>

          <Show when={activeTab() === "transfers"}>
            <section class="hero">
              <span class="badge">流式加密传输</span>
              <h1>流式加密传输队列</h1>
              <p>
                支持拖拽上传、持久化初始 Nonce、分片 ETag 断点续传与指数退避重试。上传完成后绝不自动删除本地源文件。
              </p>
            </section>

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
          </Show>

          <Show when={activeTab() === "diagnostics"}>
            <section class="hero">
              <span class="badge">回环解密网关</span>
              <h1>缓存与流式解密诊断</h1>
              <p>
                仅监听 127.0.0.1 随机端口与一次性 256-bit 令牌；双层缓存严格只存放密文块，杜绝明文视频落盘。
              </p>
            </section>

            <DiagnosticsView ipcConnected={probe()?.ipcConnected ?? false} />
          </Show>

          <Show when={activeTab() === "about"}>
            <section class="hero">
              <span class="badge">MIT OR Apache-2.0</span>
              <h1>设置与关于 Quarkoad</h1>
            </section>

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
          </Show>
        </main>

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

        <footer class="footer-capsule">
          <div class="glass-capsule">
            <span>Quarkoad v0.1.2</span>
            <span>•</span>
            <span>零明文落盘设计</span>
            <span>•</span>
            <span>MIT OR Apache-2.0</span>
          </div>
        </footer>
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
