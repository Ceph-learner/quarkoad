import { createSignal, For, onCleanup, onMount, Show } from "solid-js";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  formatTime,
  playerCommand,
  type PlaybackState,
  type PlayerControlCommand,
} from "../api";

interface PlayerOverlayProps {
  title: string;
  state: PlaybackState;
  antiCaptureEnabled: boolean;
  onClose: () => void;
  onExternalPlay: () => void;
  onBossKey: () => void;
}

const SPEED_OPTIONS = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];

export default function PlayerOverlay(props: PlayerOverlayProps) {
  const [hudVisible, setHudVisible] = createSignal(true);
  const [boostActive, setBoostActive] = createSignal(false);
  const [scrubValue, setScrubValue] = createSignal<number | null>(null);
  const [error, setError] = createSignal("");

  let idleTimer: number | undefined;
  let rightHoldTimer: number | undefined;
  let rightPressed = false;
  let preBoostSpeed = 1.0;

  const send = (cmd: PlayerControlCommand) => {
    void playerCommand(cmd).catch((err) => setError(String(err)));
  };

  const wakeHud = () => {
    setHudVisible(true);
    if (idleTimer !== undefined) window.clearTimeout(idleTimer);
    idleTimer = window.setTimeout(() => {
      if (!props.state.paused && scrubValue() === null) {
        setHudVisible(false);
      }
    }, 3000);
  };

  const stepSpeed = (delta: number) => {
    const cur = props.state.speed;
    let bestIdx = 0;
    let bestDiff = Infinity;
    SPEED_OPTIONS.forEach((s, i) => {
      const d = Math.abs(s - cur);
      if (d < bestDiff) {
        bestDiff = d;
        bestIdx = i;
      }
    });
    const nextIdx = Math.max(0, Math.min(SPEED_OPTIONS.length - 1, bestIdx + delta));
    send({ type: "setSpeed", speed: SPEED_OPTIONS[nextIdx] });
  };

  const handleKeyDown = (e: KeyboardEvent) => {
    if (e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) {
      return;
    }
    wakeHud();
    if (e.key === " " || e.code === "Space") {
      e.preventDefault();
      send({ type: "togglePause" });
    } else if (e.key === "ArrowLeft") {
      e.preventDefault();
      send({ type: "seekRelative", delta: -5 });
    } else if (e.key === "ArrowRight") {
      e.preventDefault();
      if (!e.repeat && !rightPressed) {
        rightPressed = true;
        preBoostSpeed = props.state.speed || 1.0;
        rightHoldTimer = window.setTimeout(() => {
          setBoostActive(true);
          send({ type: "setSpeed", speed: 2.0 });
        }, 300);
      }
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      send({ type: "setVolume", volume: Math.min(150, props.state.volume + 5) });
    } else if (e.key === "ArrowDown") {
      e.preventDefault();
      send({ type: "setVolume", volume: Math.max(0, props.state.volume - 5) });
    } else if (e.key === "m" || e.key === "M") {
      send({ type: "setMuted", muted: !props.state.muted });
    } else if (e.key === "[") {
      stepSpeed(-1);
    } else if (e.key === "]") {
      stepSpeed(1);
    } else if (e.key === "a" || e.key === "A") {
      send({ type: "setAbLoopA", seconds: props.state.position });
    } else if (e.key === "b" || e.key === "B") {
      send({ type: "setAbLoopB", seconds: props.state.position });
    } else if (e.key === "c" || e.key === "C") {
      send({ type: "setAbLoopA", seconds: null });
      send({ type: "setAbLoopB", seconds: null });
    } else if (e.key === "Escape") {
      props.onClose();
    }
  };

  const handleKeyUp = (e: KeyboardEvent) => {
    if (e.key !== "ArrowRight" || !rightPressed) return;
    rightPressed = false;
    if (rightHoldTimer !== undefined) {
      window.clearTimeout(rightHoldTimer);
      rightHoldTimer = undefined;
    }
    if (boostActive()) {
      setBoostActive(false);
      send({ type: "setSpeed", speed: preBoostSpeed });
    } else {
      send({ type: "seekRelative", delta: 5 });
    }
  };

  onMount(() => {
    document.documentElement.classList.add("player-transparent");
    document.body.classList.add("player-transparent");
    window.addEventListener("keydown", handleKeyDown);
    window.addEventListener("keyup", handleKeyUp);
    wakeHud();

    onCleanup(() => {
      document.documentElement.classList.remove("player-transparent");
      document.body.classList.remove("player-transparent");
      window.removeEventListener("keydown", handleKeyDown);
      window.removeEventListener("keyup", handleKeyUp);
      if (idleTimer !== undefined) window.clearTimeout(idleTimer);
      if (rightHoldTimer !== undefined) window.clearTimeout(rightHoldTimer);
    });
  });

  const displayPos = () => scrubValue() ?? props.state.position;

  const winCall = (action: "min" | "max" | "close") => {
    try {
      const win = getCurrentWindow();
      if (action === "min") void win.minimize().catch(() => undefined);
      else if (action === "max") void win.toggleMaximize().catch(() => undefined);
      else void win.close().catch(() => undefined);
    } catch {
      // Browser preview fallback
    }
  };

  return (
    <div
      class="player-stage"
      onMouseMove={wakeHud}
      onClick={(e) => {
        if (e.target === e.currentTarget) {
          send({ type: "togglePause" });
          wakeHud();
        }
      }}
    >
      <header class={hudVisible() ? "player-hud-bar" : "player-hud-bar hud-hidden"}>
        <div class="player-title-wrap">
          <button type="button" class="btn-secondary btn-sm" onClick={props.onClose}>
            返回媒体库
          </button>
          <span class="player-title" data-tauri-drag-region>
            {props.title}
          </span>
          <Show when={props.antiCaptureEnabled}>
            <span class="badge">防截屏已开启</span>
          </Show>
        </div>

        <div class="titlebar-drag-spacer" data-tauri-drag-region />

        <div class="toolbar-actions">
          <button type="button" class="btn-secondary btn-sm" onClick={props.onExternalPlay}>
            外部播放
          </button>
          <button type="button" class="btn-secondary btn-sm" onClick={props.onBossKey}>
            老板键 (F9)
          </button>
          <div class="win-controls">
            <button
              type="button"
              class="win-btn"
              title="最小化"
              aria-label="最小化"
              onClick={() => winCall("min")}
            >
              <svg viewBox="0 0 12 12" aria-hidden="true">
                <path d="M2 6h8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" />
              </svg>
            </button>
            <button
              type="button"
              class="win-btn"
              title="最大化 / 还原"
              aria-label="最大化或还原"
              onClick={() => winCall("max")}
            >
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
            </button>
            <button
              type="button"
              class="win-btn win-btn-close"
              title="关闭窗口"
              aria-label="关闭窗口"
              onClick={() => winCall("close")}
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
        </div>
      </header>

      <Show when={boostActive()}>
        <div class="player-boost-pill badge">2.0x 临时倍速中（松开 → 恢复）</div>
      </Show>

      <Show when={props.state.buffering}>
        <div class="player-buffer-pill badge">正在流式解密缓冲...</div>
      </Show>

      <Show when={error()}>
        <div class="player-error banner-error" role="alert">
          {error()}
        </div>
      </Show>

      <footer class={hudVisible() ? "player-hud-capsule" : "player-hud-capsule hud-hidden"}>
        <div class="player-scrub-row">
          <span class="entry-meta">{formatTime(displayPos())}</span>
          <input
            type="range"
            class="player-scrub"
            min={0}
            max={Math.max(props.state.duration, 1)}
            step={0.1}
            value={displayPos()}
            onInput={(e) => {
              setScrubValue(Number(e.currentTarget.value));
              wakeHud();
            }}
            onChange={(e) => {
              const target = Number(e.currentTarget.value);
              setScrubValue(null);
              send({ type: "seekAbsolute", seconds: target });
            }}
          />
          <span class="entry-meta">{formatTime(props.state.duration)}</span>
        </div>

        <div class="player-controls-row">
          <div class="toolbar-actions">
            <button
              type="button"
              class="btn-primary"
              onClick={() => send({ type: "togglePause" })}
            >
              {props.state.paused ? "播放" : "暂停"}
            </button>
            <button
              type="button"
              class="btn-ghost"
              onClick={() => send({ type: "seekRelative", delta: -10 })}
            >
              -10s
            </button>
            <button
              type="button"
              class="btn-ghost"
              onClick={() => send({ type: "seekRelative", delta: 10 })}
            >
              +10s
            </button>
          </div>

          <div class="toolbar-actions player-controls-right">
            <select
              class="player-select"
              aria-label="播放倍速"
              value={props.state.speed}
              onChange={(e) => send({ type: "setSpeed", speed: Number(e.currentTarget.value) })}
            >
              <For each={SPEED_OPTIONS}>
                {(s) => <option value={s}>{s}x</option>}
              </For>
            </select>

            <Show when={props.state.audioTracks.length > 0}>
              <select
                class="player-select"
                aria-label="音轨"
                value={props.state.audioTracks.find((t) => t.selected)?.id ?? 0}
                onChange={(e) =>
                  send({ type: "setAudioTrack", id: Number(e.currentTarget.value) })
                }
              >
                <option value={0}>静音轨</option>
                <For each={props.state.audioTracks}>
                  {(t) => (
                    <option value={t.id}>
                      音轨 {t.id}: {t.title || t.lang || t.codec || "默认"}
                    </option>
                  )}
                </For>
              </select>
            </Show>

            <Show when={props.state.subtitleTracks.length > 0}>
              <select
                class="player-select"
                aria-label="字幕"
                value={props.state.subtitleTracks.find((t) => t.selected)?.id ?? 0}
                onChange={(e) =>
                  send({ type: "setSubtitleTrack", id: Number(e.currentTarget.value) })
                }
              >
                <option value={0}>无字幕</option>
                <For each={props.state.subtitleTracks}>
                  {(t) => (
                    <option value={t.id}>
                      字幕 {t.id}: {t.title || t.lang || t.codec || "默认"}
                    </option>
                  )}
                </For>
              </select>
            </Show>

            <button
              type="button"
              class={props.state.abLoopA != null ? "btn-secondary" : "btn-ghost"}
              onClick={() =>
                send({
                  type: "setAbLoopA",
                  seconds: props.state.abLoopA != null ? null : props.state.position,
                })
              }
            >
              A{props.state.abLoopA != null ? ` ${formatTime(props.state.abLoopA)}` : ""}
            </button>
            <button
              type="button"
              class={props.state.abLoopB != null ? "btn-secondary" : "btn-ghost"}
              onClick={() =>
                send({
                  type: "setAbLoopB",
                  seconds: props.state.abLoopB != null ? null : props.state.position,
                })
              }
            >
              B{props.state.abLoopB != null ? ` ${formatTime(props.state.abLoopB)}` : ""}
            </button>

            <button
              type="button"
              class="btn-ghost"
              onClick={() => send({ type: "setMuted", muted: !props.state.muted })}
            >
              {props.state.muted ? "已静音" : `音量 ${Math.round(props.state.volume)}`}
            </button>
          </div>
        </div>
      </footer>
    </div>
  );
}
