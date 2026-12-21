import { createSignal, Show } from "solid-js";
import {
  generateRecoveryBundle,
  saveRecoveryBundleFiles,
  type RecoveryBundlePayload,
} from "../api";

interface RecoveryExportDialogProps {
  open: boolean;
  onClose: () => void;
}

export default function RecoveryExportDialog(props: RecoveryExportDialogProps) {
  const [remoteName, setRemoteName] = createSignal("quarkoad_vault");
  const [upstreamRemote, setUpstreamRemote] = createSignal("D:\\VaultEnc");
  const [targetDir, setTargetDir] = createSignal("");
  const [bundle, setBundle] = createSignal<RecoveryBundlePayload | null>(null);
  const [busy, setBusy] = createSignal(false);
  const [notice, setNotice] = createSignal("");
  const [error, setError] = createSignal("");

  const handleGenerate = async (e: Event) => {
    e.preventDefault();
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const result = await generateRecoveryBundle(remoteName(), upstreamRemote());
      setBundle(result);
      if (!targetDir() && result.defaultExportDir) {
        setTargetDir(result.defaultExportDir);
      }
      setNotice("已生成标准 rclone.conf 与中文离线恢复说明书，请妥善离线备份。");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleCopy = async (label: string, content: string) => {
    try {
      await navigator.clipboard.writeText(content);
      setNotice(`已复制 ${label} 到剪贴板`);
    } catch (err) {
      setError(`复制失败：${String(err)}`);
    }
  };

  const handleSaveFiles = async () => {
    const dir = targetDir().trim();
    if (!dir) {
      setError("请填写要保存恢复包的本地文件夹路径");
      return;
    }
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const written = await saveRecoveryBundleFiles(dir, remoteName(), upstreamRemote());
      setNotice(`已保存至：\n${written.join("\n")}`);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Show when={props.open}>
      <div
        class="dialog-backdrop"
        role="dialog"
        aria-modal="true"
        aria-labelledby="recovery-title"
      >
        <div class="dialog-panel dialog-wide">
          <div class="dialog-header">
            <h2 id="recovery-title">导出离线应急恢复包</h2>
            <button type="button" class="btn-ghost" onClick={props.onClose}>
              关闭
            </button>
          </div>

          <div class="disclaimer" role="note">
            安全提示：导出的 rclone.conf 包含混淆后的主密码与盐（可被 rclone reveal 还原），请仅保存于离线 U 盘或密码库，切勿上传公开仓库或发送他人。
          </div>

          <form class="diag-form" onSubmit={handleGenerate}>
            <div class="diag-inputs">
              <label class="field">
                <span>rclone 节点名称</span>
                <input
                  type="text"
                  value={remoteName()}
                  onInput={(e) => setRemoteName(e.currentTarget.value)}
                  placeholder="quarkoad_vault"
                />
              </label>
              <label class="field">
                <span>本地密文目录示例路径</span>
                <input
                  type="text"
                  value={upstreamRemote()}
                  onInput={(e) => setUpstreamRemote(e.currentTarget.value)}
                  placeholder="D:\VaultEnc"
                />
              </label>
            </div>
            <div class="toolbar-actions">
              <button type="submit" class="btn-primary" disabled={busy()}>
                {busy() ? "生成中..." : "生成应急恢复包"}
              </button>
            </div>
          </form>

          <Show when={error()}>
            <div class="banner-error" role="alert">
              {error()}
            </div>
          </Show>

          <Show when={notice()}>
            <div class="disclaimer recovery-notice" role="status">
              {notice()}
            </div>
          </Show>

          <Show when={bundle()}>
            {(b) => (
              <div class="recovery-sections">
                <div class="code-card">
                  <div class="code-card-head">
                    <span class="card-label">
                      rclone.conf（{b().filenameEncoding}）
                    </span>
                    <button
                      type="button"
                      class="btn-secondary"
                      onClick={() => void handleCopy("rclone.conf", b().rcloneConf)}
                    >
                      复制配置
                    </button>
                  </div>
                  <pre class="code-block">{b().rcloneConf}</pre>
                </div>

                <div class="code-card">
                  <div class="code-card-head">
                    <span class="card-label">中文离线恢复说明书</span>
                    <button
                      type="button"
                      class="btn-secondary"
                      onClick={() => void handleCopy("离线恢复说明书", b().guideZh)}
                    >
                      复制说明
                    </button>
                  </div>
                  <pre class="code-block">{b().guideZh}</pre>
                </div>

                <label class="field">
                  <span>保存到本地文件夹</span>
                  <div class="input-row">
                    <input
                      type="text"
                      value={targetDir()}
                      onInput={(e) => setTargetDir(e.currentTarget.value)}
                      placeholder="例如 D:\Backups\QuarkoadRecovery"
                    />
                    <button
                      type="button"
                      class="btn-primary"
                      disabled={busy()}
                      onClick={() => void handleSaveFiles()}
                    >
                      保存到目录
                    </button>
                  </div>
                </label>
              </div>
            )}
          </Show>
        </div>
      </div>
    </Show>
  );
}
