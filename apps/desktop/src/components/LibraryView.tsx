import { createEffect, createSignal, For, Show } from "solid-js";
import {
  createVaultFolder,
  formatBytes,
  getStreamUrl,
  listVaultDir,
  runStreamSpeedTest,
  type AuthStatusPayload,
  type DecryptedEntry,
} from "../api";

interface BreadcrumbNode {
  fid: string;
  label: string;
}

interface LibraryViewProps {
  ipcConnected: boolean;
  auth: AuthStatusPayload;
  onOpenLogin: () => void;
  onOpenVaultSetup: () => void;
  onOpenRecoveryExport: () => void;
  onLogout: () => void;
  onUploadToFolder: (fid: string, label: string) => void;
  onPlayEntry: (entry: DecryptedEntry) => void;
  onExternalPlayEntry: (entry: DecryptedEntry) => void;
}

export default function LibraryView(props: LibraryViewProps) {
  const [crumbs, setCrumbs] = createSignal<BreadcrumbNode[]>([]);
  const [entries, setEntries] = createSignal<DecryptedEntry[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal("");
  const [notice, setNotice] = createSignal("");
  const [busyFid, setBusyFid] = createSignal("");
  const [newFolderName, setNewFolderName] = createSignal("");
  const [showNewFolder, setShowNewFolder] = createSignal(false);

  const currentFid = () => {
    const list = crumbs();
    return list.length > 0 ? list[list.length - 1].fid : "";
  };

  const loadFolder = async (fid: string) => {
    if (!fid || !props.auth.loggedIn || !props.auth.vaultUnlocked) return;
    setLoading(true);
    setError("");
    try {
      const list = await listVaultDir(fid);
      setEntries(list);
    } catch (err) {
      setError(String(err));
    } finally {
      setLoading(false);
    }
  };

  createEffect(() => {
    const profile = props.auth.vaultProfile;
    if (!props.auth.loggedIn || !props.auth.vaultUnlocked || !profile) {
      setCrumbs([]);
      setEntries([]);
      return;
    }
    setCrumbs((prev) => {
      if (prev.length === 0 || prev[0].fid !== profile.vaultRootFid) {
        return [{ fid: profile.vaultRootFid, label: profile.vaultRootName }];
      }
      return prev;
    });
  });

  createEffect(() => {
    const fid = currentFid();
    if (props.auth.loggedIn && props.auth.vaultUnlocked && fid) {
      void loadFolder(fid);
    }
  });

  const enterFolder = (entry: DecryptedEntry) => {
    if (!entry.isDir) return;
    setCrumbs((prev) => [...prev, { fid: entry.fid, label: entry.displayName }]);
  };

  const jumpToCrumb = (idx: number) => {
    setCrumbs((prev) => prev.slice(0, idx + 1));
  };

  const handleCreateFolder = async (e: Event) => {
    e.preventDefault();
    const name = newFolderName().trim();
    if (!name || !currentFid()) return;
    try {
      await createVaultFolder(currentFid(), name);
      setNewFolderName("");
      setShowNewFolder(false);
      await loadFolder(currentFid());
    } catch (err) {
      setError(String(err));
    }
  };

  const handleCopyStream = async (e: Event, entry: DecryptedEntry) => {
    e.stopPropagation();
    setError("");
    setNotice("");
    try {
      const url = await getStreamUrl(entry.fid, entry.displayName, entry.ciphertextSize);
      if (navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(url);
        setNotice(`已复制「${entry.displayName}」的本机回环解密流地址（仅供本次启动使用）`);
      } else {
        setNotice(`回环流地址已生成：${url}`);
      }
    } catch (err) {
      setError(String(err));
    }
  };

  const handleSpeedTest = async (e: Event, entry: DecryptedEntry) => {
    e.stopPropagation();
    setError("");
    setNotice("");
    setBusyFid(entry.fid);
    try {
      await getStreamUrl(entry.fid, entry.displayName, entry.ciphertextSize);
      const res = await runStreamSpeedTest(entry.fid);
      setNotice(
        `「${entry.displayName}」解密测速：${res.mbPerSec.toFixed(2)} MB/s（读取 ${formatBytes(res.bytesRead)}，耗时 ${res.elapsedMs} ms）`,
      );
    } catch (err) {
      setError(String(err));
    } finally {
      setBusyFid("");
    }
  };

  const quotaPct = () => {
    const mem = props.auth.member;
    if (!mem || mem.totalCapacity <= 0) return 0;
    return Math.min(100, Math.round((mem.useCapacity / mem.totalCapacity) * 100));
  };

  return (
    <section class="library-wrap">
      <div class="card account-bar">
        <div class="account-meta">
          <Show
            when={props.auth.loggedIn}
            fallback={
              <>
                <span class="card-label">账号状态</span>
                <span class="card-value">尚未登录夸克网盘</span>
              </>
            }
          >
            <span class="card-label">
              {props.auth.member?.isSvip ? "SVIP 超级会员" : props.auth.member?.isVip ? "VIP 会员" : "夸克账号"}
            </span>
            <span class="card-value">{props.auth.account?.nickname ?? "已登录"}</span>
          </Show>
        </div>

        <Show when={props.auth.member && props.auth.member.totalCapacity > 0}>
          <div class="quota-box">
            <div class="quota-text">
              <span>已用 {formatBytes(props.auth.member!.useCapacity)}</span>
              <span>总量 {formatBytes(props.auth.member!.totalCapacity)} ({quotaPct()}%)</span>
            </div>
            <div class="quota-track">
              <div class="quota-fill" style={{ width: `${quotaPct()}%` }} />
            </div>
          </div>
        </Show>

        <div class="account-actions">
          <Show when={props.ipcConnected && props.auth.loggedIn}>
            <button type="button" class="btn-secondary" onClick={props.onOpenVaultSetup}>
              {props.auth.vaultUnlocked ? "保险库设置" : "解锁保险库"}
            </button>
            <Show when={props.auth.vaultUnlocked}>
              <button type="button" class="btn-secondary" onClick={props.onOpenRecoveryExport}>
                导出恢复包
              </button>
            </Show>
            <button type="button" class="btn-ghost" onClick={props.onLogout}>
              退出登录
            </button>
          </Show>
          <Show when={props.ipcConnected && !props.auth.loggedIn}>
            <button type="button" class="btn-primary" onClick={props.onOpenLogin}>
              扫码 / 网页登录
            </button>
          </Show>
        </div>
      </div>

      <Show when={!props.ipcConnected}>
        <div class="disclaimer">
          当前为浏览器预览模式：请在 Windows 桌面端运行 Quarkoad 以连接夸克扫码登录与本地 DPAPI 凭据存储。
        </div>
      </Show>

      <Show when={props.ipcConnected && props.auth.loggedIn && !props.auth.vaultUnlocked}>
        <div class="card empty-state">
          <h3>尚未解锁加密保险库</h3>
          <p>请设置主密码与随机盐，程序将自动在夸克网盘创建或绑定加密目录。</p>
          <button type="button" class="btn-primary" onClick={props.onOpenVaultSetup}>
            设置 / 解锁保险库
          </button>
        </div>
      </Show>

      <Show when={props.auth.loggedIn && props.auth.vaultUnlocked}>
        <div class="toolbar">
          <nav class="breadcrumbs" aria-label="目录路径">
            <For each={crumbs()}>
              {(node, idx) => (
                <>
                  <Show when={idx() > 0}>
                    <span class="crumb-sep">/</span>
                  </Show>
                  <button
                    type="button"
                    class="crumb-btn"
                    onClick={() => jumpToCrumb(idx())}
                  >
                    {node.label}
                  </button>
                </>
              )}
            </For>
          </nav>

          <div class="toolbar-actions">
            <button
              type="button"
              class="btn-primary"
              onClick={() => {
                const list = crumbs();
                const cur = list[list.length - 1];
                if (cur) props.onUploadToFolder(cur.fid, cur.label);
              }}
            >
              上传到当前目录
            </button>
            <button
              type="button"
              class="btn-secondary"
              onClick={() => setShowNewFolder((v) => !v)}
            >
              新建加密文件夹
            </button>
            <button
              type="button"
              class="btn-ghost"
              onClick={() => void loadFolder(currentFid())}
            >
              刷新
            </button>
          </div>
        </div>

        <Show when={showNewFolder()}>
          <form class="inline-form" onSubmit={handleCreateFolder}>
            <input
              type="text"
              value={newFolderName()}
              onInput={(e) => setNewFolderName(e.currentTarget.value)}
              placeholder="输入文件夹明文名称（云端自动乱码加密）"
            />
            <button type="submit" class="btn-primary">
              创建
            </button>
          </form>
        </Show>

        <Show when={error()}>
          <div class="banner-error" role="alert">
            {error()}
          </div>
        </Show>

        <Show when={notice()}>
          <div class="disclaimer" role="status">
            {notice()}
          </div>
        </Show>

        <Show
          when={!loading()}
          fallback={<div class="card empty-state">正在读取并本地解密目录...</div>}
        >
          <Show
            when={entries().length > 0}
            fallback={
              <div class="card empty-state">
                <h3>当前加密目录为空</h3>
                <p>您可以先新建加密文件夹，流式加密上传与播放将在 M3–M5 里程碑接入。</p>
              </div>
            }
          >
            <div class="card-grid">
              <For each={entries()}>
                {(entry) => (
                  <article
                    class={entry.isDir ? "card entry-card entry-dir" : "card entry-card"}
                    onClick={() => enterFolder(entry)}
                  >
                    <span class="card-label">
                      {entry.isDir ? "文件夹" : entry.encryptedValid ? "加密文件" : "未加密文件"}
                    </span>
                    <span class="entry-name">{entry.displayName}</span>
                    <span class="entry-meta">
                      {entry.isDir ? "点击进入" : formatBytes(entry.plaintextSize)}
                    </span>
                    <Show when={!entry.isDir && entry.encryptedValid && props.ipcConnected}>
                      <div class="entry-actions">
                        <button
                          type="button"
                          class="btn-primary"
                          onClick={(e) => {
                            e.stopPropagation();
                            props.onPlayEntry(entry);
                          }}
                        >
                          播放
                        </button>
                        <button
                          type="button"
                          class="btn-secondary"
                          onClick={(e) => {
                            e.stopPropagation();
                            props.onExternalPlayEntry(entry);
                          }}
                        >
                          外部播放
                        </button>
                        <button
                          type="button"
                          class="btn-secondary"
                          disabled={busyFid() === entry.fid}
                          onClick={(e) => void handleSpeedTest(e, entry)}
                        >
                          {busyFid() === entry.fid ? "测速中..." : "测速"}
                        </button>
                        <button
                          type="button"
                          class="btn-ghost"
                          onClick={(e) => void handleCopyStream(e, entry)}
                        >
                          复制流地址
                        </button>
                      </div>
                    </Show>
                  </article>
                )}
              </For>
            </div>
          </Show>
        </Show>
      </Show>
    </section>
  );
}
