import { createEffect, createSignal, onCleanup, onMount, Show } from "solid-js";
import {
  clearL2Cache,
  formatBytes,
  getProxyDiagnostics,
  updateCacheSettings,
  type ProxyDiagnostics,
} from "../api";

interface DiagnosticsViewProps {
  ipcConnected: boolean;
}

function hitRate(hits: number, misses: number): string {
  const total = hits + misses;
  if (total === 0) return "0%";
  return `${Math.round((hits / total) * 100)}%`;
}

function usagePct(used: number, max: number): number {
  if (max <= 0) return 0;
  return Math.min(100, Math.round((used / max) * 100));
}

export default function DiagnosticsView(props: DiagnosticsViewProps) {
  const [diag, setDiag] = createSignal<ProxyDiagnostics | null>(null);
  const [l1Mb, setL1Mb] = createSignal(64);
  const [l2Mb, setL2Mb] = createSignal(512);
  const [clearOnExit, setClearOnExit] = createSignal(false);
  const [statusMsg, setStatusMsg] = createSignal("");
  const [error, setError] = createSignal("");

  const refresh = async (syncInputs = false) => {
    if (!props.ipcConnected) return;
    try {
      const next = await getProxyDiagnostics();
      setDiag(next);
      if (syncInputs) {
        setL1Mb(Math.max(8, Math.round(next.l1MaxBytes / (1024 * 1024))));
        setL2Mb(Math.round(next.l2MaxBytes / (1024 * 1024)));
        setClearOnExit(next.l2ClearOnExit);
      }
    } catch (err) {
      setError(String(err));
    }
  };

  createEffect(() => {
    if (props.ipcConnected) {
      void refresh(true);
    }
  });

  onMount(() => {
    const timer = window.setInterval(() => {
      void refresh(false);
    }, 2000);
    onCleanup(() => {
      window.clearInterval(timer);
    });
  });

  const handleSave = async (e: Event) => {
    e.preventDefault();
    setError("");
    setStatusMsg("");
    try {
      const next = await updateCacheSettings(l1Mb(), l2Mb(), clearOnExit());
      setDiag(next);
      setStatusMsg("缓存配额设置已生效");
    } catch (err) {
      setError(String(err));
    }
  };

  const handleClearL2 = async () => {
    setError("");
    setStatusMsg("");
    try {
      const next = await clearL2Cache();
      setDiag(next);
      setStatusMsg("L2 密文磁盘缓存已清空");
    } catch (err) {
      setError(String(err));
    }
  };

  return (
    <section class="library-wrap">
      <Show when={!props.ipcConnected}>
        <div class="disclaimer">
          当前为浏览器预览模式：请在桌面端运行 Quarkoad 以查看本地回环解密网关与双层密文缓存诊断。
        </div>
      </Show>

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

      <div class="card-grid">
        <article class="card">
          <span class="card-label">回环网关监听</span>
          <span class="card-value">
            {diag() ? `127.0.0.1:${diag()!.port}` : "未连接"}
          </span>
          <span class="entry-meta">
            活跃流：{diag()?.activeStreams ?? 0} · 请求总数：{diag()?.requestsTotal ?? 0}
          </span>
        </article>

        <article class="card">
          <span class="card-label">拖动抢占取消</span>
          <span class="card-value">{diag()?.prefetchCancelled ?? 0} 次</span>
          <span class="entry-meta">CancellationToken 即时取消旧预读任务</span>
        </article>

        <article class="card">
          <span class="card-label">流量统计</span>
          <span class="card-value">{formatBytes(diag()?.decryptedBytes ?? 0)}</span>
          <span class="entry-meta">
            上游拉取：{formatBytes(diag()?.upstreamBytes ?? 0)}
          </span>
        </article>
      </div>

      <div class="card-grid">
        <article class="card">
          <span class="card-label">L1 内存密文缓存</span>
          <div class="quota-text">
            <span>{formatBytes(diag()?.l1UsedBytes ?? 0)}</span>
            <span>上限 {formatBytes(diag()?.l1MaxBytes ?? 0)}</span>
          </div>
          <div class="quota-track">
            <div
              class="quota-fill"
              style={{
                width: `${usagePct(diag()?.l1UsedBytes ?? 0, diag()?.l1MaxBytes ?? 0)}%`,
              }}
            />
          </div>
          <span class="entry-meta">
            命中率：{hitRate(diag()?.l1Hits ?? 0, diag()?.l1Misses ?? 0)}（命中 {diag()?.l1Hits ?? 0} / 未中 {diag()?.l1Misses ?? 0}）
          </span>
        </article>

        <article class="card">
          <span class="card-label">L2 磁盘密文 LRU 缓存</span>
          <div class="quota-text">
            <span>{formatBytes(diag()?.l2UsedBytes ?? 0)}</span>
            <span>上限 {formatBytes(diag()?.l2MaxBytes ?? 0)}</span>
          </div>
          <div class="quota-track">
            <div
              class="quota-fill"
              style={{
                width: `${usagePct(diag()?.l2UsedBytes ?? 0, diag()?.l2MaxBytes ?? 0)}%`,
              }}
            />
          </div>
          <span class="entry-meta">
            命中率：{hitRate(diag()?.l2Hits ?? 0, diag()?.l2Misses ?? 0)}（命中 {diag()?.l2Hits ?? 0} / 未中 {diag()?.l2Misses ?? 0}）
          </span>
        </article>
      </div>

      <section class="card">
        <span class="card-label">安全与缓存策略</span>
        <p class="dialog-hint">
          安全不变式：L1 内存与 L2 磁盘缓存均只保存未解密的密文块与 32B 头部，明文仅在写入播放器 HTTP 流时短暂存在于内存，磁盘绝不残留任何明文视频数据。
        </p>

        <form class="diag-form" onSubmit={handleSave}>
          <div class="diag-inputs">
            <label class="field">
              <span>L1 内存上限（MiB，8–512）</span>
              <input
                type="number"
                min="8"
                max="512"
                value={l1Mb()}
                onInput={(e) => setL1Mb(Number(e.currentTarget.value) || 64)}
              />
            </label>
            <label class="field">
              <span>L2 磁盘上限（MiB，0–8192，0 表示禁用）</span>
              <input
                type="number"
                min="0"
                max="8192"
                value={l2Mb()}
                onInput={(e) => setL2Mb(Number(e.currentTarget.value) || 0)}
              />
            </label>
          </div>

          <label class="field-inline">
            <input
              type="checkbox"
              checked={clearOnExit()}
              onChange={(e) => setClearOnExit(e.currentTarget.checked)}
            />
            <span>退出软件时自动清空 L2 磁盘密文缓存</span>
          </label>

          <div class="toolbar-actions">
            <button type="submit" class="btn-primary" disabled={!props.ipcConnected}>
              保存缓存设置
            </button>
            <button
              type="button"
              class="btn-secondary"
              disabled={!props.ipcConnected}
              onClick={() => void handleClearL2()}
            >
              立即清空 L2 缓存
            </button>
            <button
              type="button"
              class="btn-ghost"
              disabled={!props.ipcConnected}
              onClick={() => void refresh(false)}
            >
              刷新诊断
            </button>
          </div>
        </form>

        <Show when={diag()?.l2Dir}>
          <span class="entry-meta">L2 密文目录：{diag()!.l2Dir}</span>
        </Show>
      </section>
    </section>
  );
}
