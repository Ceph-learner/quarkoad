import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import type { DecryptedEntry } from "../api";

interface RenameDialogProps {
  entry: DecryptedEntry | null;
  busy: boolean;
  error: string;
  onCancel: () => void;
  onConfirm: (entry: DecryptedEntry, nextName: string) => void;
}

export default function RenameDialog(props: RenameDialogProps) {
  const [text, setText] = createSignal("");
  let inputRef: HTMLInputElement | undefined;

  createEffect(() => {
    const entry = props.entry;
    if (!entry) return;
    setText(entry.encryptedValid ? entry.displayName : "");
    window.setTimeout(() => {
      inputRef?.focus();
      if (entry.encryptedValid) {
        const dot = entry.displayName.lastIndexOf(".");
        if (!entry.isDir && dot > 0) {
          inputRef?.setSelectionRange(0, dot);
        } else {
          inputRef?.select();
        }
      }
    }, 10);
  });

  createEffect(() => {
    if (!props.entry) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !props.busy) {
        e.preventDefault();
        props.onCancel();
      }
    };
    window.addEventListener("keydown", onKey);
    onCleanup(() => window.removeEventListener("keydown", onKey));
  });

  const handleSubmit = (e: Event) => {
    e.preventDefault();
    const target = props.entry;
    const next = text().trim();
    if (!target || !next || props.busy) return;
    props.onConfirm(target, next);
  };

  return (
    <Show when={props.entry}>
      {(entry) => (
        <div
          class="dialog-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label="重命名加密条目"
          onClick={(e) => {
            if (e.target === e.currentTarget && !props.busy) props.onCancel();
          }}
        >
          <form class="dialog-panel" onSubmit={handleSubmit}>
            <div class="dialog-header">
              <h2>{entry().isDir ? "重命名文件夹" : "重命名文件"}</h2>
              <button
                type="button"
                class="btn-ghost"
                disabled={props.busy}
                onClick={props.onCancel}
              >
                关闭
              </button>
            </div>

            <Show when={!entry().encryptedValid}>
              <div class="disclaimer">
                {entry().nameIssue || "当前云端文件名无法解密（可能因旧版过长被夸克截断），输入新名称即可立即加密修复，无需重新上传。"}
              </div>
            </Show>

            <label class="field">
              <span>新的明文名称（云端自动加密保存，超长时安全缩略）</span>
              <input
                ref={inputRef}
                type="text"
                value={text()}
                disabled={props.busy}
                onInput={(e) => setText(e.currentTarget.value)}
                placeholder={entry().isDir ? "例如：旅行合集" : "例如：我的视频.mp4"}
              />
            </label>

            <Show when={props.error}>
              <div class="banner-error" role="alert">
                {props.error}
              </div>
            </Show>

            <div class="dialog-actions dialog-actions-end">
              <button
                type="button"
                class="btn-secondary"
                disabled={props.busy}
                onClick={props.onCancel}
              >
                取消
              </button>
              <button
                type="submit"
                class="btn-primary"
                disabled={props.busy || text().trim().length === 0}
              >
                {props.busy ? "保存中..." : "保存并加密重命名"}
              </button>
            </div>
          </form>
        </div>
      )}
    </Show>
  );
}
