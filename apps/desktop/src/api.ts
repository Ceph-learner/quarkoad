import { Channel, invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

export interface AppInfo {
  name: string;
  version: string;
  os: string;
  arch: string;
  cryptChunkBytes: number;
  storeReady: boolean;
  playerBackend: string;
}

export interface AccountInfo {
  nickname: string;
  avatarUri?: string | null;
}

export interface MemberInfo {
  memberType: string;
  isVip: boolean;
  isSvip: boolean;
  useCapacity: number;
  totalCapacity: number;
  expAt?: number | null;
}

export interface VaultProfile {
  vaultRootFid: string;
  vaultRootName: string;
  filenameEncoding: string;
  hasCustomSalt: boolean;
  updatedAt: number;
}

export interface AuthStatusPayload {
  loggedIn: boolean;
  account?: AccountInfo | null;
  member?: MemberInfo | null;
  vaultUnlocked: boolean;
  vaultProfile?: VaultProfile | null;
}

export interface QrStartPayload {
  token: string;
  qrSvg: string;
}

export interface QrPollPayload {
  status: "waiting" | "confirmed" | "expired";
  account?: AccountInfo | null;
}

export interface DecryptedEntry {
  fid: string;
  pdirFid: string;
  encryptedName: string;
  displayName: string;
  isDir: boolean;
  encryptedValid: boolean;
  ciphertextSize: number;
  plaintextSize: number;
  updatedAt: number;
  nameIssue?: string | null;
}

const FALLBACK_INFO: AppInfo = {
  name: "Quarkoad",
  version: "0.2.0",
  os: "browser-preview",
  arch: "unknown",
  cryptChunkBytes: 65536,
  storeReady: false,
  playerBackend: "not_initialized",
};

export async function getAppInfo(): Promise<{ info: AppInfo; ipcConnected: boolean }> {
  try {
    const info = await invoke<AppInfo>("get_app_info");
    return { info, ipcConnected: true };
  } catch {
    return { info: FALLBACK_INFO, ipcConnected: false };
  }
}

export function getAuthStatus(): Promise<AuthStatusPayload> {
  return invoke<AuthStatusPayload>("get_auth_status");
}

export function startQrLogin(): Promise<QrStartPayload> {
  return invoke<QrStartPayload>("start_qr_login");
}

export function pollQrLogin(token: string): Promise<QrPollPayload> {
  return invoke<QrPollPayload>("poll_qr_login", { token });
}

export function openWebviewLogin(): Promise<void> {
  return invoke<void>("open_webview_login");
}

export function logout(): Promise<void> {
  return invoke<void>("logout");
}

export function generateRandomSalt(): Promise<string> {
  return invoke<string>("generate_random_salt");
}

export function setupOrUnlockVault(params: {
  password: string;
  salt: string | null;
  encoding: "base32" | "base64";
  vaultRootName: string;
}): Promise<VaultProfile> {
  return invoke<VaultProfile>("setup_or_unlock_vault", {
    password: params.password,
    salt: params.salt,
    encoding: params.encoding,
    vaultRootName: params.vaultRootName,
  });
}

export function listVaultDir(pdirFid: string): Promise<DecryptedEntry[]> {
  return invoke<DecryptedEntry[]>("list_vault_dir", { pdirFid });
}

export function createVaultFolder(pdirFid: string, plainName: string): Promise<string> {
  return invoke<string>("create_vault_folder", { pdirFid, plainName });
}

export function renameVaultEntry(fid: string, newPlainName: string): Promise<string> {
  return invoke<string>("rename_vault_entry", { fid, newPlainName });
}

export type VerifyMode = "none" | "sampleHeaderAndTail" | "full";

export interface TransferTaskView {
  id: string;
  localPath: string;
  remoteParentFid: string;
  displayName: string;
  plaintextSize: number;
  ciphertextSize: number;
  uploadedBytes: number;
  state: string;
  progressPercent: number;
  speedBytesPerSec: number;
  errorMessage?: string | null;
  updatedAt: number;
}

export function listUploadTasks(): Promise<TransferTaskView[]> {
  return invoke<TransferTaskView[]>("list_upload_tasks");
}

export function enqueueUploads(
  paths: string[],
  remoteParentFid: string,
  verifyMode: VerifyMode,
): Promise<TransferTaskView[]> {
  return invoke<TransferTaskView[]>("enqueue_uploads", {
    paths,
    remoteParentFid,
    verifyMode,
  });
}

export function pauseUploadTask(taskId: string): Promise<void> {
  return invoke<void>("pause_upload_task", { taskId });
}

export function resumeUploadTask(taskId: string, verifyMode: VerifyMode): Promise<void> {
  return invoke<void>("resume_upload_task", { taskId, verifyMode });
}

export function resumeAllUploads(verifyMode: VerifyMode): Promise<number> {
  return invoke<number>("resume_all_uploads", { verifyMode });
}

export function removeUploadTask(taskId: string): Promise<void> {
  return invoke<void>("remove_upload_task", { taskId });
}

export function clearCompletedUploads(): Promise<void> {
  return invoke<void>("clear_completed_uploads");
}

export async function onTransferUpdated(
  handler: (task: TransferTaskView) => void,
): Promise<UnlistenFn | null> {
  try {
    return await listen<TransferTaskView>("transfer-updated", (event) => handler(event.payload));
  } catch {
    return null;
  }
}

export async function onQuarkLoginSuccess(handler: () => void): Promise<UnlistenFn | null> {
  try {
    return await listen("quark-login-success", handler);
  } catch {
    return null;
  }
}

export interface ProxyDiagnostics {
  port: number;
  l1UsedBytes: number;
  l1MaxBytes: number;
  l1Hits: number;
  l1Misses: number;
  l2UsedBytes: number;
  l2MaxBytes: number;
  l2Hits: number;
  l2Misses: number;
  l2ClearOnExit: boolean;
  l2Dir?: string | null;
  upstreamBytes: number;
  decryptedBytes: number;
  activeStreams: number;
  prefetchCancelled: number;
  requestsTotal: number;
}

export interface SpeedTestResult {
  fid: string;
  bytesRead: number;
  elapsedMs: number;
  bytesPerSec: number;
  mbPerSec: number;
}

export function getStreamUrl(
  fid: string,
  displayName: string,
  ciphertextSize: number,
): Promise<string> {
  return invoke<string>("get_stream_url", { fid, displayName, ciphertextSize });
}

export function getProxyDiagnostics(): Promise<ProxyDiagnostics> {
  return invoke<ProxyDiagnostics>("get_proxy_diagnostics");
}

export function updateCacheSettings(
  l1MaxMb: number,
  l2MaxMb: number,
  l2ClearOnExit: boolean,
): Promise<ProxyDiagnostics> {
  return invoke<ProxyDiagnostics>("update_cache_settings", {
    l1MaxMb,
    l2MaxMb,
    l2ClearOnExit,
  });
}

export function clearL2Cache(): Promise<ProxyDiagnostics> {
  return invoke<ProxyDiagnostics>("clear_l2_cache");
}

export function runStreamSpeedTest(fid: string, sampleBytes?: number): Promise<SpeedTestResult> {
  return invoke<SpeedTestResult>("run_stream_speed_test", {
    fid,
    sampleBytes: sampleBytes ?? null,
  });
}

export interface TrackInfo {
  id: number;
  trackType: string;
  title?: string | null;
  lang?: string | null;
  codec?: string | null;
  selected: boolean;
}

export interface PlaybackState {
  active: boolean;
  fid?: string | null;
  title?: string | null;
  position: number;
  duration: number;
  paused: boolean;
  buffering: boolean;
  speed: number;
  volume: number;
  muted: boolean;
  abLoopA?: number | null;
  abLoopB?: number | null;
  audioTracks: TrackInfo[];
  subtitleTracks: TrackInfo[];
  eofReached: boolean;
  error?: string | null;
}

export interface PlayerRuntimeInfo {
  status: string;
  libraryPath?: string | null;
  apiVersion?: string | null;
  searchPaths: string[];
  antiCaptureEnabled: boolean;
  antiCaptureSupported: boolean;
  externalPlayerPath?: string | null;
}

export type PlayerControlCommand =
  | { type: "togglePause" }
  | { type: "setPaused"; paused: boolean }
  | { type: "seekAbsolute"; seconds: number }
  | { type: "seekRelative"; delta: number }
  | { type: "setSpeed"; speed: number }
  | { type: "setVolume"; volume: number }
  | { type: "setMuted"; muted: boolean }
  | { type: "setAudioTrack"; id: number }
  | { type: "setSubtitleTrack"; id: number }
  | { type: "setAbLoopA"; seconds: number | null }
  | { type: "setAbLoopB"; seconds: number | null }
  | { type: "stop" };

export function getPlayerStatus(): Promise<PlayerRuntimeInfo> {
  return invoke<PlayerRuntimeInfo>("get_player_status");
}

export function setLibmpvPath(path: string): Promise<PlayerRuntimeInfo> {
  return invoke<PlayerRuntimeInfo>("set_libmpv_path", { path });
}

export function downloadLibmpvLgpl(): Promise<PlayerRuntimeInfo> {
  return invoke<PlayerRuntimeInfo>("download_libmpv_lgpl");
}

export function startPlayback(
  fid: string,
  displayName: string,
  ciphertextSize: number,
  onState: (state: PlaybackState) => void,
): Promise<void> {
  const channel = new Channel<PlaybackState>();
  channel.onmessage = onState;
  return invoke<void>("start_playback", {
    fid,
    displayName,
    ciphertextSize,
    onState: channel,
  });
}

export function playerCommand(cmd: PlayerControlCommand): Promise<void> {
  return invoke<void>("player_command", { cmd });
}

export function setBossMode(active: boolean): Promise<void> {
  return invoke<void>("set_boss_mode", { active });
}

export function launchExternalPlayer(
  fid: string,
  displayName: string,
  ciphertextSize: number,
  customPath?: string,
): Promise<string> {
  return invoke<string>("launch_external_player", {
    fid,
    displayName,
    ciphertextSize,
    customPath: customPath ?? null,
  });
}

export function setAntiCapture(enabled: boolean): Promise<PlayerRuntimeInfo> {
  return invoke<PlayerRuntimeInfo>("set_anti_capture", { enabled });
}

export function setExternalPlayerPath(path: string): Promise<PlayerRuntimeInfo> {
  return invoke<PlayerRuntimeInfo>("set_external_player_path", { path });
}

export interface RecoveryBundlePayload {
  rcloneConf: string;
  guideZh: string;
  remoteName: string;
  filenameEncoding: string;
  defaultExportDir?: string | null;
}

export function generateRecoveryBundle(
  remoteName?: string,
  upstreamRemote?: string,
): Promise<RecoveryBundlePayload> {
  return invoke<RecoveryBundlePayload>("generate_recovery_bundle", {
    remoteName: remoteName ?? null,
    upstreamRemote: upstreamRemote ?? null,
  });
}

export function saveRecoveryBundleFiles(
  targetDir: string,
  remoteName?: string,
  upstreamRemote?: string,
): Promise<string[]> {
  return invoke<string[]>("save_recovery_bundle_files", {
    targetDir,
    remoteName: remoteName ?? null,
    upstreamRemote: upstreamRemote ?? null,
  });
}

export interface WindowSettingsPayload {
  closeToTray: boolean;
}

export function getWindowSettings(): Promise<WindowSettingsPayload> {
  return invoke<WindowSettingsPayload>("get_window_settings");
}

export function setCloseToTray(enabled: boolean): Promise<boolean> {
  return invoke<boolean>("set_close_to_tray", { enabled });
}

export interface PlaybackProgress {
  fid: string;
  positionSecs: number;
  durationSecs: number;
  updatedAt: number;
}

export function getPlaybackProgress(fid: string): Promise<PlaybackProgress | null> {
  return invoke<PlaybackProgress | null>("get_playback_progress", { fid });
}

export function saveVaultThumbnail(
  fid: string,
  mime: string,
  dataBase64: string,
): Promise<void> {
  return invoke<void>("save_vault_thumbnail", { fid, mime, dataBase64 });
}

export function getVaultThumbnails(fids: string[]): Promise<Record<string, string>> {
  return invoke<Record<string, string>>("get_vault_thumbnails", { fids });
}

export async function onStartupReady(handler: () => void): Promise<UnlistenFn | null> {
  try {
    return await listen("startup-ready", handler);
  } catch {
    return null;
  }
}

export async function onThumbnailUpdated(
  handler: (payload: { fid: string; dataUrl: string }) => void,
): Promise<UnlistenFn | null> {
  try {
    return await listen<{ fid: string; dataUrl: string }>("thumbnail-updated", (event) =>
      handler(event.payload),
    );
  } catch {
    return null;
  }
}

export async function onBossModeChanged(
  handler: (active: boolean) => void,
): Promise<UnlistenFn | null> {
  try {
    return await listen<boolean>("boss-mode-changed", (event) =>
      handler(Boolean(event.payload)),
    );
  } catch {
    return null;
  }
}

const VIDEO_EXTS = new Set(["mp4", "m4v", "mkv", "webm", "mov", "avi", "flv", "ts", "m2ts", "wmv"]);

export function getFileExt(name: string): string {
  const dot = name.lastIndexOf(".");
  if (dot <= 0 || dot === name.length - 1) return "";
  return name.slice(dot + 1).toLowerCase();
}

export function isVideoEntry(entry: DecryptedEntry): boolean {
  if (entry.isDir) return false;
  if (!entry.encryptedValid) return true;
  const ext = getFileExt(entry.displayName);
  return ext === "" || VIDEO_EXTS.has(ext);
}

export function formatDateTime(ts: number): string {
  if (!Number.isFinite(ts) || ts <= 0) return "-";
  const ms = ts > 1e12 ? ts : ts * 1000;
  const d = new Date(ms);
  if (Number.isNaN(d.getTime())) return "-";
  const y = d.getFullYear();
  const m = String(d.getMonth() + 1).padStart(2, "0");
  const day = String(d.getDate()).padStart(2, "0");
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  return `${y}-${m}-${day} ${hh}:${mm}`;
}

export function formatTime(seconds: number): string {
  if (!Number.isFinite(seconds) || seconds < 0) return "00:00";
  const whole = Math.floor(seconds);
  const h = Math.floor(whole / 3600);
  const m = Math.floor((whole % 3600) / 60);
  const s = whole % 60;
  const mm = String(m).padStart(2, "0");
  const ss = String(s).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / 1024 ** exp;
  return `${val >= 100 || exp === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[exp]}`;
}
