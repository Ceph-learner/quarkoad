import { createEffect, createSignal, onCleanup, Show } from "solid-js";
import { openWebviewLogin, pollQrLogin, startQrLogin } from "../api";

type LoginMethod = "qr" | "webview";

interface LoginDialogProps {
  open: boolean;
  onClose: () => void;
  onSuccess: () => void;
}

export default function LoginDialog(props: LoginDialogProps) {
  const [method, setMethod] = createSignal<LoginMethod>("qr");
  const [qrSvg, setQrSvg] = createSignal<string>("");
  const [statusText, setStatusText] = createSignal<string>("正在生成二维码...");
  const [expired, setExpired] = createSignal<boolean>(false);
  const [busy, setBusy] = createSignal<boolean>(false);
  const [error, setError] = createSignal<string>("");

  let pollTimer: number | undefined;
  let activeToken = "";

  const stopPolling = () => {
    if (pollTimer !== undefined) {
      window.clearTimeout(pollTimer);
      pollTimer = undefined;
    }
  };

  const scheduleNextPoll = (tokenAtStart: string) => {
    stopPolling();
    pollTimer = window.setTimeout(async () => {
      if (!props.open || tokenAtStart !== activeToken) {
        stopPolling();
        return;
      }
      try {
        const res = await pollQrLogin(tokenAtStart);
        if (!props.open || tokenAtStart !== activeToken) {
          return;
        }
        if (res.status === "confirmed") {
          stopPolling();
          activeToken = "";
          setStatusText("登录成功，正在同步账户...");
          props.onSuccess();
        } else if (res.status === "expired") {
          stopPolling();
          activeToken = "";
          setExpired(true);
          setStatusText("二维码已过期，请点击刷新");
        } else {
          scheduleNextPoll(tokenAtStart);
        }
      } catch (err) {
        if (tokenAtStart === activeToken && props.open) {
          stopPolling();
          setError(String(err));
        }
      }
    }, 1500);
  };

  const beginQr = async () => {
    stopPolling();
    activeToken = "";
    setError("");
    setExpired(false);
    setBusy(true);
    setQrSvg("");
    setStatusText("正在获取夸克扫码二维码...");

    try {
      const session = await startQrLogin();
      if (!props.open || method() !== "qr") {
        return;
      }
      const tokenAtStart = session.token;
      activeToken = tokenAtStart;
      setQrSvg(session.qrSvg);
      setStatusText("请使用夸克 App 扫描下方二维码登录");
      scheduleNextPoll(tokenAtStart);
    } catch (err) {
      setError(String(err));
      setStatusText("二维码获取失败");
    } finally {
      setBusy(false);
    }
  };

  const launchWebview = async () => {
    setError("");
    setBusy(true);
    try {
      await openWebviewLogin();
      setStatusText("已打开网页登录窗口，完成登录后将自动捕获并关闭窗口");
    } catch (err) {
      setError(String(err));
    } finally {
      setBusy(false);
    }
  };

  createEffect(() => {
    if (props.open && method() === "qr") {
      void beginQr();
    } else {
      stopPolling();
    }
  });

  onCleanup(stopPolling);

  const qrDataUrl = () =>
    qrSvg() ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(qrSvg())}` : "";

  return (
    <Show when={props.open}>
      <div class="dialog-backdrop" role="dialog" aria-modal="true" aria-labelledby="login-title">
        <div class="dialog-panel">
          <div class="dialog-header">
            <h2 id="login-title">登录夸克网盘</h2>
            <button type="button" class="btn-ghost" onClick={props.onClose}>
              关闭
            </button>
          </div>

          <div class="segmented dialog-tabs">
            <button
              type="button"
              class={method() === "qr" ? "active" : ""}
              onClick={() => setMethod("qr")}
            >
              扫码登录
            </button>
            <button
              type="button"
              class={method() === "webview" ? "active" : ""}
              onClick={() => setMethod("webview")}
            >
              网页兼容登录
            </button>
          </div>

          <Show when={method() === "qr"}>
            <div class="qr-stage">
              <Show
                when={qrDataUrl()}
                fallback={<div class="qr-placeholder">{busy() ? "加载中..." : "暂无二维码"}</div>}
              >
                <img class="qr-image" src={qrDataUrl()} alt="夸克网盘登录二维码" />
              </Show>
              <p class="dialog-hint">{statusText()}</p>
              <button
                type="button"
                class="btn-secondary"
                disabled={busy()}
                onClick={() => void beginQr()}
              >
                {expired() ? "刷新二维码" : "重新生成二维码"}
              </button>
            </div>
          </Show>

          <Show when={method() === "webview"}>
            <div class="webview-stage">
              <p class="dialog-hint">
                无需手动 F12 抓包：点击下方按钮将打开独立受控网页窗口，完成登录后自动保存会话至系统凭据管理器（DPAPI）并关闭窗口。
              </p>
              <button
                type="button"
                class="btn-primary"
                disabled={busy()}
                onClick={() => void launchWebview()}
              >
                打开网页登录窗口
              </button>
              <Show when={statusText()}>
                <p class="dialog-hint">{statusText()}</p>
              </Show>
            </div>
          </Show>

          <Show when={error()}>
            <div class="banner-error" role="alert">
              {error()}
            </div>
          </Show>
        </div>
      </div>
    </Show>
  );
}
