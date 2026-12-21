import { createSignal, Show } from "solid-js";
import { downloadLibmpvLgpl, setLibmpvPath } from "../api";

interface MissingLibmpvDialogProps {
  open: boolean;
  onClose: () => void;
  onReady: () => void;
  onUseExternal: () => void;
}

export default function MissingLibmpvDialog(props: MissingLibmpvDialogProps) {
  const [customPath, setCustomPath] = createSignal("");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");
  const [status, setStatus] = createSignal("");

  const handleDownload = async () => {
    setBusy(true);
    setError("");
    setStatus("正在从 zhongfly/mpv-winbuild 下载 LGPL libmpv-2.dll（约 29 MB）...");
    try {
      const info = await downloadLibmpvLgpl();
      setStatus(`已就绪：${info.libraryPath ?? "libmpv-2.dll"}`);
      props.onReady();
    } catch (err) {
      setError(String(err));
      setStatus("");
    } finally {
      setBusy(false);
    }
  };

  const handleSavePath = async (e: Event) => {
    e.preventDefault();
    const path = customPath().trim();
    if (!path) return;
    setBusy(true);
    setError("");
    try {
      await setLibmpvPath(path);
      props.onReady();
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Show when={props.open}>
      <div class="dialog-backdrop" role="dialog" aria-modal="true" aria-labelledby="mpv-missing-title">
        <div class="dialog-panel">
          <div class="dialog-header">
            <h2 id="mpv-missing-title">未检测到播放内核 libmpv-2.dll</h2>
            <button type="button" class="btn-ghost" onClick={props.onClose}>
              关闭
            </button>
          </div>

          <p class="dialog-hint">
            为遵守 LGPL-2.1+ 协议并保持主安装包小巧，Quarkoad 通过动态加载运行 libmpv-2.dll（可随时自行替换）。您可以一键下载非 v3 的官方 LGPL 构建，手动指定 DLL 路径，或直接唤起外部播放器。
          </p>

          <Show when={status()}>
            <div class="disclaimer" role="status">
              {status()}
            </div>
          </Show>

          <Show when={error()}>
            <div class="banner-error" role="alert">
              {error()}
            </div>
          </Show>

          <div class="toolbar-actions">
            <button
              type="button"
              class="btn-primary"
              disabled={busy()}
              onClick={() => void handleDownload()}
            >
              {busy() ? "处理中..." : "一键下载 LGPL libmpv-2.dll"}
            </button>
            <button
              type="button"
              class="btn-secondary"
              disabled={busy()}
              onClick={props.onUseExternal}
            >
              直接用外部播放器播放
            </button>
          </div>

          <form class="field" onSubmit={handleSavePath}>
            <span>或手动指定本机 libmpv-2.dll 完整路径</span>
            <div class="input-row">
              <input
                type="text"
                value={customPath()}
                onInput={(e) => setCustomPath(e.currentTarget.value)}
                placeholder="例如 D:\Tools\libmpv-2.dll"
              />
              <button type="submit" class="btn-secondary" disabled={busy()}>
                使用
              </button>
            </div>
          </form>
        </div>
      </div>
    </Show>
  );
}
