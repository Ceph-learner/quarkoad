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

export async function onQuarkLoginSuccess(handler: () => void): Promise<UnlistenFn | null> {
  try {
    return await listen("quark-login-success", handler);
  } catch {
    return null;
  }
}

export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1);
  const val = bytes / 1024 ** exp;
  return `${val >= 100 || exp === 0 ? val.toFixed(0) : val.toFixed(1)} ${units[exp]}`;
}
