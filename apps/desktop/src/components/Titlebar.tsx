import { createSignal, onCleanup, onMount, Show } from "solid-js";
import { getCurrentWindow } from "@tauri-apps/api/window";

interface TitlebarProps {
  ipcConnected: boolean;
  theme: "dark" | "light";
  antiCaptureEnabled: boolean;
  antiCaptureSupported: boolean;
  onToggleAntiCapture: () => void;
  onBossKey: () => void;
  onToggleTheme: () => void;
}

export default function Titlebar(props: TitlebarProps) {
  const [maximized, setMaximized] = createSignal(false);

  const safeWin = () => {
    try {
      return props.ipcConnected ? getCurrentWindow() : null;
    } catch {
      return null;
    }
  };

  onMount(() => {
    const win = safeWin();
    if (!win) return;
    let disposed = false;
    let unlisten: (() => void) | null = null;
    void win
      .isMaximized()
      .then((m) => {
        if (!disposed) setMaximized(m);
      })
      .catch(() => undefined);
    void win
      .onResized(() => {
        void win
          .isMaximized()
          .then((m) => {
            if (!disposed) setMaximized(m);
          })
          .catch(() => undefined);
      })
      .then((fn) => {
        if (disposed) {
          fn();
        } else {
          unlisten = fn;
        }
      })
      .catch(() => undefined);

    onCleanup(() => {
      disposed = true;
      unlisten?.();
    });
  });

  const handleMinimize = () => {
    void safeWin()?.minimize().catch(() => undefined);
  };

  const handleToggleMaximize = () => {
    const win = safeWin();
    if (!win) return;
    void win
      .toggleMaximize()
      .then(() => win.isMaximized())
      .then((m) => setMaximized(m))
      .catch(() => undefined);
  };

  const handleClose = () => {
    void safeWin()?.close().catch(() => undefined);
  };

  return (
    <header class="titlebar">
      <div class="titlebar-left" data-tauri-drag-region>
        <svg class="brand-mark" viewBox="0 0 256 256" aria-hidden="true">
          <rect
            x="16"
            y="16"
            width="224"
            height="224"
            rx="56"
            fill="var(--color-bg-elevated)"
            stroke="var(--color-border-strong)"
            stroke-width="10"
          />
          <path
            d="M128 50 L192 75 L192 129 C192 169 165 198 128 210 C91 198 64 169 64 129 L64 75 Z"
            fill="none"
            stroke="var(--color-accent)"
            stroke-width="18"
            stroke-linejoin="round"
          />
          <polygon points="110,98 164,129 110,160" fill="var(--color-accent)" />
        </svg>
        <span class="titlebar-title" data-tauri-drag-region>
          Quarkoad
        </span>
      </div>

      <div
        class="titlebar-drag-spacer"
        data-tauri-drag-region
        onDblClick={handleToggleMaximize}
      />

      <div class="titlebar-actions">
        <Show when={props.ipcConnected && props.antiCaptureSupported}>
          <button
            type="button"
            class={props.antiCaptureEnabled ? "tb-pill tb-pill-active" : "tb-pill"}
            title="切换 Windows 防截屏"
            onClick={props.onToggleAntiCapture}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path
                d="M8 1.5L13 3.5V7.5C13 10.9 10.9 13.4 8 14.5C5.1 13.4 3 10.9 3 7.5V3.5L8 1.5Z"
                fill="none"
                stroke="currentColor"
                stroke-width="1.4"
                stroke-linejoin="round"
              />
            </svg>
            <span>{props.antiCaptureEnabled ? "防截屏开" : "防截屏"}</span>
          </button>
        </Show>

        <button
          type="button"
          class="tb-pill"
          title="老板键：立即暂停静音并隐藏画面（F9 / Ctrl+Shift+B）"
          onClick={props.onBossKey}
        >
          <span>老板键</span>
        </button>

        <button
          type="button"
          class="tb-icon-btn"
          title={props.theme === "dark" ? "切换浅色主题" : "切换深色主题"}
          aria-label={props.theme === "dark" ? "切换浅色主题" : "切换深色主题"}
          onClick={props.onToggleTheme}
        >
          <Show
            when={props.theme === "dark"}
            fallback={
              <svg viewBox="0 0 16 16" aria-hidden="true">
                <path
                  d="M12.5 9.8A5.2 5.2 0 0 1 6.2 3.5a5.5 5.5 0 1 0 6.3 6.3Z"
                  fill="none"
                  stroke="currentColor"
                  stroke-width="1.4"
                  stroke-linejoin="round"
                />
              </svg>
            }
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <circle cx="8" cy="8" r="3" fill="none" stroke="currentColor" stroke-width="1.4" />
              <path
                d="M8 1.5V3M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M12.6 3.4l-1.1 1.1M4.5 11.5l-1.1 1.1"
                stroke="currentColor"
                stroke-width="1.3"
                stroke-linecap="round"
              />
            </svg>
          </Show>
        </button>

        <Show when={props.ipcConnected}>
          <div class="win-controls">
            <button
              type="button"
              class="win-btn"
              title="最小化"
              aria-label="最小化"
              onClick={handleMinimize}
            >
              <svg viewBox="0 0 12 12" aria-hidden="true">
                <path d="M2 6h8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
              </svg>
            </button>
            <button
              type="button"
              class="win-btn"
              title={maximized() ? "还原" : "最大化"}
              aria-label={maximized() ? "还原" : "最大化"}
              onClick={handleToggleMaximize}
            >
              <Show
                when={maximized()}
                fallback={
                  <svg viewBox="0 0 12 12" aria-hidden="true">
                    <rect
                      x="2"
                      y="2"
                      width="8"
                      height="8"
                      rx="1"
                      fill="none"
                      stroke="currentColor"
                      stroke-width="1.2"
                    />
                  </svg>
                }
              >
                <svg viewBox="0 0 12 12" aria-hidden="true">
                  <rect
                    x="1.8"
                    y="3.6"
                    width="6.6"
                    height="6.6"
                    rx="0.8"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.1"
                  />
                  <path
                    d="M3.8 3.6V2.2a.7.7 0 0 1 .7-.7h5a.7.7 0 0 1 .7.7v5a.7.7 0 0 1-.7.7H8.4"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.1"
                  />
                </svg>
              </Show>
            </button>
            <button
              type="button"
              class="win-btn win-btn-close"
              title="关闭窗口"
              aria-label="关闭窗口"
              onClick={handleClose}
            >
              <svg viewBox="0 0 12 12" aria-hidden="true">
                <path
                  d="M2.5 2.5l7 7M9.5 2.5l-7 7"
                  stroke="currentColor"
                  stroke-width="1.3"
                  stroke-linecap="round"
                />
              </svg>
            </button>
          </div>
        </Show>
      </div>
    </header>
  );
}
