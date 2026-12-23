import { createEffect, createSignal, For, onMount, Show } from "solid-js";
import {
  getWindowSettings,
  setCloseToTray,
  setExternalPlayerPath,
  type AppInfo,
  type PlayerRuntimeInfo,
} from "../api";

interface AboutSettingsViewProps {
  ipcConnected: boolean;
  appInfo?: AppInfo;
  playerInfo: PlayerRuntimeInfo | null;
  vaultUnlocked: boolean;
  antiCaptureEnabled: boolean;
  antiCaptureSupported: boolean;
  onToggleAntiCapture: () => void;
  onOpenLibmpvDialog: () => void;
  onOpenRecoveryExport: () => void;
  onPlayerInfoUpdated: (info: PlayerRuntimeInfo) => void;
}

export default function AboutSettingsView(props: AboutSettingsViewProps) {
  const [extPath, setExtPath] = createSignal("");
  const [closeToTray, setCloseToTrayState] = createSignal(true);
  const [statusMsg, setStatusMsg] = createSignal("");
  const [error, setError] = createSignal("");

  createEffect(() => {
    setExtPath(props.playerInfo?.externalPlayerPath ?? "");
  });

  onMount(() => {
    if (!props.ipcConnected) return;
    void getWindowSettings()
      .then((s) => setCloseToTrayState(s.closeToTray))
      .catch(() => undefined);
  });

  const handleToggleCloseToTray = async (next: boolean) => {
    setStatusMsg("");
    setError("");
    try {
      const saved = await setCloseToTray(next);
      setCloseToTrayState(saved);
      setStatusMsg(saved ? "关闭窗口时将自动最小化到系统托盘" : "关闭窗口时将直接退出软件");
    } catch (err) {
      setError(String(err));
    }
  };

  const handleSaveExternal = async (e: Event) => {
    e.preventDefault();
    setStatusMsg("");
    setError("");
    try {
      const updated = await setExternalPlayerPath(extPath());
      props.onPlayerInfoUpdated(updated);
      setStatusMsg("外部播放器路径已保存");
    } catch (err) {
      setError(String(err));
    }
  };

  return (
    <section class="library-wrap">
      <div class="disclaimer" role="note">
        Quarkoad 为非官方第三方开源加密工具，与夸克网盘及阿里巴巴集团无任何隶属、授权或合作关系。
      </div>

      <Show when={error()}>
        <div class="banner-error" role="alert">
          {error()}
        </div>
      </Show>

      <Show when={statusMsg()}>
        <div class="disclaimer" role="status">
          {statusMsg()}
        </div>
      </Show>

      <section class="card">
        <span class="card-label">窗口与系统托盘</span>
        <div class="toolbar-actions">
          <div class="segmented" role="group" aria-label="关闭按钮行为">
            <button
              type="button"
              class={closeToTray() ? "active" : ""}
              disabled={!props.ipcConnected}
              onClick={() => void handleToggleCloseToTray(true)}
            >
              最小化到系统托盘（推荐）
            </button>
            <button
              type="button"
              class={!closeToTray() ? "active" : ""}
              disabled={!props.ipcConnected}
              onClick={() => void handleToggleCloseToTray(false)}
            >
              直接退出软件
            </button>
          </div>
        </div>
        <p class="dialog-hint">
          收入托盘后可左键单击或双击右下角图标恢复窗口；右键托盘菜单支持老板键隐藏或彻底退出。
        </p>
      </section>

      <section class="card">
        <span class="card-label">播放内核与隐私设置</span>
        <div class="diag-row">
          <span>
            libmpv 状态：
            {props.playerInfo?.status === "ready"
              ? "已就绪"
              : props.ipcConnected
                ? "未检测到 DLL"
                : "浏览器预览"}
          </span>
          <Show when={props.playerInfo?.apiVersion}>
            <span>API：{props.playerInfo!.apiVersion}</span>
          </Show>
          <span>老板键：F9 / Ctrl+Shift+B</span>
        </div>

        <Show when={props.playerInfo?.libraryPath}>
          <span class="entry-meta">当前 DLL：{props.playerInfo!.libraryPath}</span>
        </Show>

        <Show when={(props.playerInfo?.searchPaths.length ?? 0) > 0}>
          <div class="entry-meta">
            搜索顺序：
            <For each={props.playerInfo!.searchPaths}>
              {(p, idx) => (
                <span>
                  {idx() > 0 ? " → " : ""}
                  {p}
                </span>
              )}
            </For>
          </div>
        </Show>

        <div class="toolbar-actions">
          <button
            type="button"
            class="btn-primary"
            disabled={!props.ipcConnected}
            onClick={props.onOpenLibmpvDialog}
          >
            下载 / 更换 libmpv-2.dll
          </button>
          <Show when={props.ipcConnected && props.antiCaptureSupported}>
            <button
              type="button"
              class={props.antiCaptureEnabled ? "btn-secondary" : "btn-ghost"}
              onClick={props.onToggleAntiCapture}
            >
              Windows 防截屏：{props.antiCaptureEnabled ? "已开启" : "已关闭"}
            </button>
          </Show>
        </div>

        <form class="field" onSubmit={handleSaveExternal}>
          <span>外部播放器自定义路径（留空自动查找 PotPlayer / MPV / VLC）</span>
          <div class="input-row">
            <input
              type="text"
              value={extPath()}
              onInput={(e) => setExtPath(e.currentTarget.value)}
              placeholder="例如 C:\Program Files\DAUM\PotPlayer\PotPlayerMini64.exe"
            />
            <button
              type="submit"
              class="btn-secondary"
              disabled={!props.ipcConnected}
            >
              保存路径
            </button>
          </div>
        </form>
      </section>

      <section class="card">
        <span class="card-label">应急恢复导出（兼容官方 rclone）</span>
        <p class="dialog-hint">
          即使未来不再使用 Quarkoad，只需保留导出的 rclone.conf（内含混淆后的主密码与盐），即可通过任意版本官方 rclone 无损解密网盘中的全部文件。
        </p>
        <div class="toolbar-actions">
          <button
            type="button"
            class="btn-primary"
            disabled={!props.ipcConnected || !props.vaultUnlocked}
            onClick={props.onOpenRecoveryExport}
          >
            {props.vaultUnlocked ? "导出应急恢复包" : "请先解锁保险库后导出"}
          </button>
        </div>
      </section>

      <section class="card">
        <span class="card-label">运行时诊断</span>
        <div class="diag-row">
          <span>版本：{props.appInfo?.version ?? "0.2.0"}</span>
          <span>
            平台：{props.appInfo?.os ?? "-"} / {props.appInfo?.arch ?? "-"}
          </span>
          <span>加密块：{props.appInfo?.cryptChunkBytes ?? 65536} B</span>
          <span>本地库：{props.appInfo?.storeReady ? "SQLite WAL 就绪" : "未连接"}</span>
          <span>播放内核：{props.appInfo?.playerBackend ?? "-"}</span>
        </div>
      </section>
    </section>
  );
}
