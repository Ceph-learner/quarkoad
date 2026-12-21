import { createEffect, createSignal, Show } from "solid-js";
import { generateRandomSalt, setupOrUnlockVault, type VaultProfile } from "../api";

interface VaultSetupDialogProps {
  open: boolean;
  existingProfile?: VaultProfile | null;
  onClose: () => void;
  onUnlocked: (profile: VaultProfile) => void;
}

export default function VaultSetupDialog(props: VaultSetupDialogProps) {
  const [password, setPassword] = createSignal("");
  const [useRandomSalt, setUseRandomSalt] = createSignal(true);
  const [salt, setSalt] = createSignal("");
  const [encoding, setEncoding] = createSignal<"base32" | "base64">("base32");
  const [rootName, setRootName] = createSignal("VaultEnc");
  const [busy, setBusy] = createSignal(false);
  const [error, setError] = createSignal("");

  createEffect(() => {
    if (props.open) {
      setError("");
      if (props.existingProfile) {
        setRootName(props.existingProfile.vaultRootName);
        setEncoding(props.existingProfile.filenameEncoding === "base64" ? "base64" : "base32");
        setUseRandomSalt(props.existingProfile.hasCustomSalt);
      } else if (!salt()) {
        void generateRandomSalt()
          .then((s) => setSalt(s))
          .catch(() => undefined);
      }
    }
  });

  const handleRegenerateSalt = async () => {
    try {
      setSalt(await generateRandomSalt());
    } catch (err) {
      setError(String(err));
    }
  };

  const handleSubmit = async (e: Event) => {
    e.preventDefault();
    setError("");
    if (!password()) {
      setError("加密主密码不能为空");
      return;
    }
    setBusy(true);
    try {
      const profile = await setupOrUnlockVault({
        password: password(),
        salt: useRandomSalt() ? salt() : null,
        encoding: encoding(),
        vaultRootName: rootName() || "VaultEnc",
      });
      setPassword("");
      props.onUnlocked(profile);
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Show when={props.open}>
      <div class="dialog-backdrop" role="dialog" aria-modal="true" aria-labelledby="vault-title">
        <form class="dialog-panel" onSubmit={handleSubmit}>
          <div class="dialog-header">
            <h2 id="vault-title">
              {props.existingProfile ? "解锁加密保险库" : "初始化加密保险库"}
            </h2>
            <button type="button" class="btn-ghost" onClick={props.onClose}>
              关闭
            </button>
          </div>

          <p class="dialog-hint">
            主密码与随机盐仅保存在本机系统凭据管理器（Windows DPAPI）中，不会写入数据库或上传至云端。
          </p>

          <label class="field">
            <span>主密码（必填，兼容 rclone crypt）</span>
            <input
              type="password"
              value={password()}
              onInput={(e) => setPassword(e.currentTarget.value)}
              placeholder="请输入强密码"
              required
            />
          </label>

          <label class="field-inline">
            <input
              type="checkbox"
              checked={useRandomSalt()}
              onChange={(e) => setUseRandomSalt(e.currentTarget.checked)}
            />
            <span>启用随机盐（推荐，防彩虹表）</span>
          </label>

          <Show when={useRandomSalt()}>
            <label class="field">
              <span>盐值（password2）</span>
              <div class="input-row">
                <input
                  type="text"
                  value={salt()}
                  onInput={(e) => setSalt(e.currentTarget.value)}
                  placeholder="64 位随机十六进制字符"
                />
                <button
                  type="button"
                  class="btn-secondary"
                  onClick={() => void handleRegenerateSalt()}
                >
                  随机生成
                </button>
              </div>
            </label>
          </Show>

          <label class="field">
            <span>网盘加密根目录名</span>
            <input
              type="text"
              value={rootName()}
              onInput={(e) => setRootName(e.currentTarget.value)}
            />
          </label>

          <div class="field">
            <span>文件名编码（高级）</span>
            <div class="segmented">
              <button
                type="button"
                class={encoding() === "base32" ? "active" : ""}
                onClick={() => setEncoding("base32")}
              >
                base32hex（默认兼容）
              </button>
              <button
                type="button"
                class={encoding() === "base64" ? "active" : ""}
                onClick={() => setEncoding("base64")}
              >
                base64url
              </button>
            </div>
          </div>

          <Show when={error()}>
            <div class="banner-error" role="alert">
              {error()}
            </div>
          </Show>

          <div class="dialog-actions">
            <button type="submit" class="btn-primary" disabled={busy()}>
              {busy() ? "正在处理..." : "保存并进入媒体库"}
            </button>
          </div>
        </form>
      </div>
    </Show>
  );
}
