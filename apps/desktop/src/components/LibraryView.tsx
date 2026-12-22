import { createEffect, createSignal, For, Show } from "solid-js";
import {
  createVaultFolder,
  formatBytes,
  getStreamUrl,
  listVaultDir,
  renameVaultEntry,
  runStreamSpeedTest,
  type AuthStatusPayload,
  type DecryptedEntry,
} from "../api";

export interface BreadcrumbNode {
  fid: string;
  label: string;
}

interface LibraryViewProps {
  ipcConnected: boolean;
  auth: AuthStatusPayload;
  crumbs: BreadcrumbNode[];
  onCrumbsChange: (next: BreadcrumbNode[]) => void;
  onOpenLogin: () => void;
  onOpenVaultSetup: () => void;
  onOpenRecoveryExport: () => void;
  onLogout: () => void;
  onUploadToFolder: (fid: string, label: string) => void;
  onPlayEntry: (entry: DecryptedEntry) => void;
  onExternalPlayEntry: (entry: DecryptedEntry) => void;
}

export default function LibraryView(props: LibraryViewProps) {
  const [entries, setEntries] = createSignal<DecryptedEntry[]>([]);
  const [loading, setLoading] = createSignal(false);
  const [error, setError] = createSignal("");
  const [notice, setNotice] = createSignal("");
  const [busyFid, setBusyFid] = createSignal("");
  const [newFolderName, setNewFolderName] = createSignal("");
  const [showNewFolder, setShowNewFolder] = createSignal(false);
  const [renamingEntry, setRenamingEntry] = createSignal<DecryptedEntry | null>(null);
  const [renameText, setRenameText] = createSignal("");

  const currentFid = () => {
    const list = props.crumbs;
    return list.length > 0 ? list[list.length - 1].fid : "";
  };

  const currentLabel = () => {
    const list = props.crumbs;
    return list.map((n) => n.label).join(" / ");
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
    if (!props.auth.loggedIn || !props.auth.vaultUnlocked || !props.auth.vaultProfile) {
      setEntries([]);
      setRenamingEntry(null);
      return;
    }
    const fid = currentFid();
    if (fid) {
      void loadFolder(fid);
    }
  });

  const enterFolder = (entry: DecryptedEntry) => {
    if (!entry.isDir) return;
    setRenamingEntry(null);
    props.onCrumbsChange([...props.crumbs, { fid: entry.fid, label: entry.displayName }]);
  };

  const jumpToCrumb = (idx: number) => {
    setRenamingEntry(null);
    props.onCrumbsChange(props.crumbs.slice(0, idx + 1));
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

  const startRename = (e: Event, entry: DecryptedEntry) => {
    e.stopPropagation();
    setError("");
    setNotice("");
    setRenamingEntry(entry);
    setRenameText(entry.encryptedValid ? entry.displayName : "");
  };

  const handleRenameSubmit = async (e: Event) => {
    e.preventDefault();
    const target = renamingEntry();
    const nextName = renameText().trim();
    if (!target || !nextName) return;
    setBusyFid(target.fid);
    setError("");
    try {
      const savedName = await renameVaultEntry(target.fid, nextName);
      setRenamingEntry(null);
      setRenameText("");
      setNotice(`已重命名为「${savedName}」`);
      await loadFolder(currentFid());
    } catch (err) {
      setError(String(err));
    } finally {
      setBusyFid("");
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
              {props.auth.member?.isSvip
                ? "SVIP 超级会员"
                : props.auth.member?.isVip
                  ? "VIP 会员"
                  : "夸克账号"}
            </span>
            <span class="card-value">{props.auth.account?.nickname ?? "已登录"}</span>
          </Show>
        </div>

        <Show when={props.auth.member && props.auth.member.totalCapacity > 0}>
          <div class="quota-box">
            <div class="quota-text">
              <span>已用 {formatBytes(props.auth.member!.useCapacity)}</span>
              <span>
                总量 {formatBytes(props.auth.member!.totalCapacity)} ({quotaPct()}%)
              </span>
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
            <For each={props.crumbs}>
              {(node, idx) => (
                <>
                  <Show when={idx() > 0}>
                    <span class="crumb-sep">/</span>
                  </Show>
                  <button type="button" class="crumb-btn" onClick={() => jumpToCrumb(idx())}>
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
                const fid = currentFid();
                if (fid) props.onUploadToFolder(fid, currentLabel());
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
            <button type="button" class="btn-ghost" onClick={() => void loadFolder(currentFid())}>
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
              placeholder="输入文件夹明文名称（云端自动乱码加密，过长会自动安全缩略）"
            />
            <button type="submit" class="btn-primary">
              创建
            </button>
          </form>
        </Show>

        <Show when={renamingEntry()}>
          {(target) => (
            <form class="inline-form" onSubmit={handleRenameSubmit}>
              <input
                type="text"
                value={renameText()}
                onInput={(e) => setRenameText(e.currentTarget.value)}
                placeholder={`输入新的明文名称（如 电影.mp4），将加密重命名`}
              />
              <button type="submit" class="btn-primary" disabled={busyFid() === target().fid}>
                保存名称
              </button>
              <button
                type="button"
                class="btn-ghost"
                onClick={() => {
                  setRenamingEntry(null);
                  setRenameText("");
                }}
              >
                取消
              </button>
            </form>
          )}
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
                <p>可以直接把视频文件或整个文件夹拖进窗口上传到「{currentLabel()}」。</p>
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
                      {entry.isDir
                        ? "文件夹"
                        : entry.encryptedValid
                          ? "加密文件"
                          : "文件名异常（仍可尝试播放或重命名）"}
                    </span>
                    <span class="entry-name">{entry.displayName}</span>
                    <span class="entry-meta">
                      {entry.isDir ? "点击进入" : formatBytes(entry.plaintextSize)}
                    </span>
                    <Show when={props.ipcConnected}>
                      <div class="entry-actions">
                        <Show when={!entry.isDir}>
                          <button
                            type="button"
                            class="btn-primary"
                            onClick={(e) => {
                              e.stopPropagation();
                              props.onPlayEntry(entry);
                            }}
                          >
                            {entry.encryptedValid ? "播放" : "尝试播放"}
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
                        </Show>
                        <button
                          type="button"
                          class="btn-ghost"
                          onClick={(e) => startRename(e, entry)}
                        >
                          重命名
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
