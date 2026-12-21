import { invoke } from "@tauri-apps/api/core";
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
}

const FALLBACK_INFO: AppInfo = {
  name: "Quarkoad",
  version: "0.1.0",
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

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / 1024 ** exp;
  return `${val >= 100 || exp === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[exp]}`;
}
