import { createResource, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import {
  getAppInfo,
  getAuthStatus,
  logout,
  onQuarkLoginSuccess,
  type AuthStatusPayload,
  type VaultProfile,
} from "./api";
import DiagnosticsView from "./components/DiagnosticsView";
import LibraryView from "./components/LibraryView";
import LoginDialog from "./components/LoginDialog";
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

const ROADMAP = [
  { id: "M0", title: "工程脚手架与交叉编译", status: "已完成" },
  { id: "M1", title: "rclone crypt 兼容加密引擎", status: "已完成" },
  { id: "M2", title: "扫码登录与解密目录浏览", status: "已完成" },
  { id: "M3", title: "零临时盘流式加密上传", status: "已完成" },
  { id: "M4", title: "回环解密网关与密文缓存", status: "当前里程碑" },
  { id: "M5", title: "动态 LGPL libmpv 播放器", status: "待开发" },
  { id: "M6", title: "恢复包导出与便携打包", status: "待开发" },
];

export default function App() {
  const [activeTab, setActiveTab] = createSignal<TabId>("library");
  const [theme, setTheme] = createSignal<ThemeMode>("dark");
  const [probe] = createResource(getAppInfo);
  const [auth, setAuth] = createSignal<AuthStatusPayload>(INITIAL_AUTH);
  const [showLogin, setShowLogin] = createSignal(false);
  const [showVaultSetup, setShowVaultSetup] = createSignal(false);
  const [uploadTargetFid, setUploadTargetFid] = createSignal("");
  const [uploadTargetLabel, setUploadTargetLabel] = createSignal("VaultEnc");

  const refreshAuth = async () => {
    try {
      const status = await getAuthStatus();
      setAuth(status);
    } catch {
      setAuth(INITIAL_AUTH);
    }
  };

  onMount(() => {
    void refreshAuth();
    let unlisten: (() => void) | null = null;
    void onQuarkLoginSuccess(() => {
      setShowLogin(false);
      void refreshAuth();
    }).then((fn) => {
      unlisten = fn;
    });
    onCleanup(() => {
      unlisten?.();
    });
  });

  const toggleTheme = () => {
    const next: ThemeMode = theme() === "dark" ? "light" : "dark";
    setTheme(next);
    document.documentElement.dataset.theme = next;
  };

  const handleLogout = async () => {
    try {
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

  return (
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
            关于
          </button>
        </nav>

        <button type="button" class="theme-toggle" onClick={toggleTheme}>
          {theme() === "dark" ? "浅色主题" : "深色主题"}
        </button>
      </header>

      <main class="content">
        <Show when={activeTab() === "library"}>
          <section class="hero">
            <span class="badge">M2 登录与解密目录</span>
            <h1>个人隐私影音加密备份</h1>
            <p>
              本地流式加密（rclone crypt 兼容），回环解密播放与密文 LRU 缓存。扫码或网页登录夸克网盘后，可创建并浏览云端加密目录。
            </p>
          </section>

          <LibraryView
            ipcConnected={probe()?.ipcConnected ?? false}
            auth={auth()}
            onOpenLogin={() => setShowLogin(true)}
            onOpenVaultSetup={() => setShowVaultSetup(true)}
            onLogout={() => void handleLogout()}
            onUploadToFolder={(fid, label) => {
              setUploadTargetFid(fid);
              setUploadTargetLabel(label);
              setActiveTab("transfers");
            }}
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
            <span class="badge">M3 流式加密传输</span>
            <h1>流式加密传输队列</h1>
            <p>
              支持拖拽上传、持久化初始 Nonce、分片 ETag 断点续传与指数退避重试。上传完成后绝不自动删除本地源文件。
            </p>
          </section>

          <TransfersView
            ipcConnected={probe()?.ipcConnected ?? false}
            auth={auth()}
            targetFid={uploadTargetFid() || auth().vaultProfile?.vaultRootFid || ""}
            targetLabel={uploadTargetLabel() || auth().vaultProfile?.vaultRootName || "VaultEnc"}
          />
        </Show>

        <Show when={activeTab() === "diagnostics"}>
          <section class="hero">
            <span class="badge">M4 回环解密网关</span>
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
            <h1>关于 Quarkoad</h1>
          </section>

          <div class="disclaimer" role="note">
            Quarkoad 为非官方第三方开源加密工具，与夸克网盘及阿里巴巴集团无任何隶属、授权或合作关系。
          </div>

          <section class="card">
            <span class="card-label">运行时诊断</span>
            <div class="diag-row">
              <span>版本：{probe()?.info.version ?? "0.1.0"}</span>
              <span>平台：{probe()?.info.os ?? "-"} / {probe()?.info.arch ?? "-"}</span>
              <span>加密块：{probe()?.info.cryptChunkBytes ?? 65536} B</span>
              <span>本地库：{probe()?.info.storeReady ? "就绪" : "未连接"}</span>
            </div>
          </section>

          <section class="card">
            <span class="card-label">第三方许可与动态链接说明</span>
            <ul class="notice-list">
              <li>
                本项目采用 MIT / Apache-2.0 双许可开源，严禁并已通过 CI 门禁阻断 GPL / AGPL / SSPL / BUSL 传染性 Rust 依赖。
              </li>
              <li>
                播放内核 libmpv-2.dll（LGPL-2.1+，取自 zhongfly/mpv-winbuild 非 v3 构建）将在 M5 通过 libloading 运行时动态加载，不静态链接，用户可自行替换。
              </li>
              <li>
                加密规范参考 rclone/rclone（MIT）与 rfjakob/eme（MIT）；接口流程参考 lich0821/QuarkPan（MIT）与 ihmily/QuarkPanTool（Apache-2.0）；界面框架与 FFI 结构参考 abcdlsj/zoet（MIT）。
              </li>
              <li>
                设计 Token 来自 ui-vault 白名单条目：sty-dark-glass-tech（Apache-2.0）与 sty-lenso-glass（MIT）。
              </li>
            </ul>
          </section>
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

      <footer class="footer-capsule">
        <div class="glass-capsule">
          <span>Quarkoad v0.1.0</span>
          <span>•</span>
          <span>零明文落盘设计</span>
          <span>•</span>
          <span>MIT OR Apache-2.0</span>
        </div>
      </footer>
    </div>
  );
}
