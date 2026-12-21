import { createEffect, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import {
  clearCompletedUploads,
  formatBytes,
  listUploadTasks,
  onTransferUpdated,
  pauseUploadTask,
  removeUploadTask,
  resumeAllUploads,
  resumeUploadTask,
  type AuthStatusPayload,
  type TransferTaskView,
  type VerifyMode,
} from "../api";

interface TransfersViewProps {
  ipcConnected: boolean;
  auth: AuthStatusPayload;
  targetFid: string;
  targetLabel: string;
  verifyMode: VerifyMode;
  onVerifyModeChange: (mode: VerifyMode) => void;
  isDragging: boolean;
  refreshNonce: number;
  onEnqueuePaths: (paths: string[]) => Promise<boolean>;
}

const STATE_LABELS: Record<string, string> = {
  queued: "排队中",
  hashing: "准备加密校验中",
  running: "加密上传中",
  paused: "已暂停",
  completed: "已完成",
  failed: "失败",
};

export default function TransfersView(props: TransfersViewProps) {
  const [tasks, setTasks] = createSignal<TransferTaskView[]>([]);
  const [manualPath, setManualPath] = createSignal("");
  const [error, setError] = createSignal("");

  const refresh = async () => {
    if (!props.ipcConnected) return;
    try {
      setTasks(await listUploadTasks());
    } catch (err) {
      setError(String(err));
    }
  };

  const hasResumable = () => tasks().some((t) => t.state === "paused" || t.state === "failed");

  createEffect(() => {
    // Re-run whenever IPC connects or a global drop finishes.
    const nonce = props.refreshNonce;
    if (props.ipcConnected && nonce >= 0) {
      void refresh();
    }
  });

  onMount(() => {
    void refresh();

    let disposed = false;
    let unlistenProgress: (() => void) | null = null;
    void onTransferUpdated((updated) => {
      setTasks((prev) => {
        const idx = prev.findIndex((t) => t.id === updated.id);
        if (idx === -1) return [updated, ...prev];
        const next = prev.slice();
        next[idx] = updated;
        return next;
      });
    }).then((fn) => {
      if (disposed) {
        fn?.();
      } else {
        unlistenProgress = fn;
      }
    });

    onCleanup(() => {
      disposed = true;
      unlistenProgress?.();
    });
  });

  const handleManualSubmit = async (e: Event) => {
    e.preventDefault();
    const path = manualPath().trim();
    if (!path) return;
    setError("");
    const ok = await props.onEnqueuePaths([path]);
    if (ok) {
      setManualPath("");
    }
  };

  return (
    <section class="library-wrap">
      <div class={props.isDragging ? "card dropzone dropzone-active" : "card dropzone"}>
        <span class="card-label">上传目标目录：{props.targetLabel || "VaultEnc"}</span>
        <h3>将视频文件或整个文件夹拖到窗口即可实时流式加密上传</h3>
        <p class="dialog-hint">
          支持单文件、多文件和递归文件夹（自动保留并加密子目录结构）。零等大临时文件占用硬盘，支持断点续传；上传完成后绝不自动删除本地源文件。
        </p>

        <form class="inline-form dropzone-form" onSubmit={handleManualSubmit}>
          <input
            type="text"
            value={manualPath()}
            onInput={(e) => setManualPath(e.currentTarget.value)}
            placeholder={'也可粘贴文件或文件夹路径（支持带双引号，如 "D:\\Videos\\合集"）'}
          />
          <button type="submit" class="btn-primary" disabled={!props.ipcConnected}>
            加入加密上传
          </button>
        </form>

        <div class="toolbar">
          <div class="segmented" role="group" aria-label="上传后校验策略">
            <button
              type="button"
              class={props.verifyMode === "sampleHeaderAndTail" ? "active" : ""}
              onClick={() => props.onVerifyModeChange("sampleHeaderAndTail")}
            >
              首尾抽样校验（推荐）
            </button>
            <button
              type="button"
              class={props.verifyMode === "full" ? "active" : ""}
              onClick={() => props.onVerifyModeChange("full")}
            >
              全量校验
            </button>
            <button
              type="button"
              class={props.verifyMode === "none" ? "active" : ""}
              onClick={() => props.onVerifyModeChange("none")}
            >
              不校验
            </button>
          </div>

          <div class="toolbar-actions">
            <Show when={hasResumable()}>
              <button
                type="button"
                class="btn-primary"
                onClick={() =>
                  void resumeAllUploads(props.verifyMode)
                    .then(() => refresh())
                    .catch((err) => setError(String(err)))
                }
              >
                全部继续
              </button>
            </Show>
            <button type="button" class="btn-secondary" onClick={() => void refresh()}>
              刷新队列
            </button>
            <button
              type="button"
              class="btn-ghost"
              onClick={() => {
                void clearCompletedUploads()
                  .then(() => refresh())
                  .catch((err) => setError(String(err)));
              }}
            >
              清理已完成
            </button>
          </div>
        </div>
      </div>

      <Show when={error()}>
        <div class="banner-error" role="alert">
          {error()}
        </div>
      </Show>

      <Show
        when={tasks().length > 0}
        fallback={
          <div class="card empty-state">
            <h3>暂无传输任务</h3>
            <p>将视频文件或文件夹拖入窗口任意位置，或粘贴路径加入加密上传队列。</p>
          </div>
        }
      >
        <div class="queue-list">
          <For each={tasks()}>
            {(task) => (
              <article class="card queue-row">
                <div class="queue-row-top">
                  <div class="queue-title">
                    <span class="entry-name">{task.displayName}</span>
                    <span class="badge">{STATE_LABELS[task.state] ?? task.state}</span>
                  </div>
                  <div class="toolbar-actions">
                    <Show
                      when={
                        task.state === "running" ||
                        task.state === "queued" ||
                        task.state === "hashing"
                      }
                    >
                      <button
                        type="button"
                        class="btn-secondary"
                        onClick={() =>
                          void pauseUploadTask(task.id)
                            .then(() => refresh())
                            .catch((err) => setError(String(err)))
                        }
                      >
                        暂停
                      </button>
                    </Show>
                    <Show when={task.state === "paused" || task.state === "failed"}>
                      <button
                        type="button"
                        class="btn-primary"
                        onClick={() =>
                          void resumeUploadTask(task.id, props.verifyMode)
                            .then(() => refresh())
                            .catch((err) => setError(String(err)))
                        }
                      >
                        继续上传
                      </button>
                    </Show>
                    <button
                      type="button"
                      class="btn-ghost"
                      onClick={() =>
                        void removeUploadTask(task.id)
                          .then(() => refresh())
                          .catch((err) => setError(String(err)))
                      }
                    >
                      移除
                    </button>
                  </div>
                </div>

                <div class="quota-track">
                  <div class="quota-fill" style={{ width: `${task.progressPercent}%` }} />
                </div>

                <div class="quota-text">
                  <span>
                    {formatBytes(task.uploadedBytes)} / {formatBytes(task.ciphertextSize)}
                    （明文 {formatBytes(task.plaintextSize)}）
                  </span>
                  <span>
                    {task.progressPercent.toFixed(1)}%
                    {task.speedBytesPerSec > 0 ? ` · ${formatBytes(task.speedBytesPerSec)}/s` : ""}
                  </span>
                </div>

                <Show when={task.errorMessage}>
                  <div class="banner-error">{task.errorMessage}</div>
                </Show>
              </article>
            )}
          </For>
        </div>
      </Show>
    </section>
  );
}
