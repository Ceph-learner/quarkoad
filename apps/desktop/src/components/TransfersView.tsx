import { createEffect, createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import {
  clearCompletedUploads,
  enqueueUploads,
  formatBytes,
  listUploadTasks,
  onTransferUpdated,
  pauseUploadTask,
  removeUploadTask,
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
}

const STATE_LABELS: Record<string, string> = {
  queued: "排队中",
  running: "加密上传中",
  paused: "已暂停",
  completed: "已完成",
  failed: "失败",
};

export default function TransfersView(props: TransfersViewProps) {
  const [tasks, setTasks] = createSignal<TransferTaskView[]>([]);
  const [verifyMode, setVerifyMode] = createSignal<VerifyMode>("sampleHeaderAndTail");
  const [manualPath, setManualPath] = createSignal("");
  const [isDragging, setIsDragging] = createSignal(false);
  const [error, setError] = createSignal("");

  const refresh = async () => {
    if (!props.ipcConnected) return;
    try {
      setTasks(await listUploadTasks());
    } catch (err) {
      setError(String(err));
    }
  };

  const enqueuePaths = async (paths: string[]) => {
    if (paths.length === 0) return;
    if (!props.auth.loggedIn || !props.auth.vaultUnlocked) {
      setError("请先登录夸克网盘并解锁加密保险库");
      return;
    }
    setError("");
    try {
      await enqueueUploads(paths, props.targetFid, verifyMode());
      await refresh();
    } catch (err) {
      setError(String(err));
    }
  };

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

  createEffect(() => {
    if (!props.ipcConnected) return;
    let disposed = false;
    let unlistenDrag: (() => void) | null = null;
    try {
      void getCurrentWebview()
        .onDragDropEvent((event) => {
          if (event.payload.type === "over" || event.payload.type === "enter") {
            setIsDragging(true);
          } else if (event.payload.type === "drop") {
            setIsDragging(false);
            void enqueuePaths(event.payload.paths);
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

  const handleManualSubmit = async (e: Event) => {
    e.preventDefault();
    const path = manualPath().trim();
    if (!path) return;
    await enqueuePaths([path]);
    setManualPath("");
  };

  return (
    <section class="library-wrap">
      <div class={isDragging() ? "card dropzone dropzone-active" : "card dropzone"}>
        <span class="card-label">上传目标目录：{props.targetLabel || "VaultEnc"}</span>
        <h3>将本地视频拖拽到窗口即可实时流式加密上传</h3>
        <p class="dialog-hint">
          零等大临时文件占用硬盘；每个分片使用持久化初始 Nonce 与 ETag 支持断点续传。上传完成后绝不自动删除本地源文件。
        </p>

        <form class="inline-form dropzone-form" onSubmit={handleManualSubmit}>
          <input
            type="text"
            value={manualPath()}
            onInput={(e) => setManualPath(e.currentTarget.value)}
            placeholder="也可输入本地视频绝对路径（如 D:\Videos\demo.mp4）"
          />
          <button type="submit" class="btn-primary" disabled={!props.ipcConnected}>
            加入加密上传
          </button>
        </form>

        <div class="toolbar">
          <div class="segmented" role="group" aria-label="上传后校验策略">
            <button
              type="button"
              class={verifyMode() === "sampleHeaderAndTail" ? "active" : ""}
              onClick={() => setVerifyMode("sampleHeaderAndTail")}
            >
              首尾抽样校验（推荐）
            </button>
            <button
              type="button"
              class={verifyMode() === "full" ? "active" : ""}
              onClick={() => setVerifyMode("full")}
            >
              全量校验
            </button>
            <button
              type="button"
              class={verifyMode() === "none" ? "active" : ""}
              onClick={() => setVerifyMode("none")}
            >
              不校验
            </button>
          </div>

          <div class="toolbar-actions">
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
            <p>将视频文件拖入本窗口，或输入本地路径加入加密上传队列。</p>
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
                    <Show when={task.state === "running" || task.state === "queued"}>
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
                          void resumeUploadTask(task.id, verifyMode())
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
