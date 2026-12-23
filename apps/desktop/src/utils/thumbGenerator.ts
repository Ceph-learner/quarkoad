import { getStreamUrl, saveVaultThumbnail, type DecryptedEntry } from "../api";

const MAX_WIDTH = 320;
const MAX_HEIGHT = 180;
const TIMEOUT_MS = 8000;

export function captureVideoThumbnail(entry: DecryptedEntry, signal: AbortSignal): Promise<string | null> {
  return new Promise((resolve) => {
    if (signal.aborted) {
      resolve(null);
      return;
    }

    let settled = false;
    let video: HTMLVideoElement | null = null;
    let timer: number | undefined;

    const finish = (result: string | null) => {
      if (settled) return;
      settled = true;
      if (timer !== undefined) window.clearTimeout(timer);
      signal.removeEventListener("abort", onAbort);
      if (video) {
        video.onloadedmetadata = null;
        video.onloadeddata = null;
        video.onseeked = null;
        video.onerror = null;
        video.pause();
        video.removeAttribute("src");
        video.load();
        video = null;
      }
      resolve(result);
    };

    const onAbort = () => finish(null);
    signal.addEventListener("abort", onAbort, { once: true });

    timer = window.setTimeout(() => finish(null), TIMEOUT_MS);

    void getStreamUrl(entry.fid, entry.displayName, entry.ciphertextSize)
      .then((url) => {
        if (settled || signal.aborted) return;
        const el = document.createElement("video");
        video = el;
        el.muted = true;
        el.playsInline = true;
        el.preload = "metadata";
        el.crossOrigin = "anonymous";

        const captureFrame = () => {
          if (settled || signal.aborted) return;
          const vw = el.videoWidth;
          const vh = el.videoHeight;
          if (!vw || !vh) {
            finish(null);
            return;
          }
          const scale = Math.min(MAX_WIDTH / vw, MAX_HEIGHT / vh, 1);
          const cw = Math.max(1, Math.round(vw * scale));
          const ch = Math.max(1, Math.round(vh * scale));
          const canvas = document.createElement("canvas");
          canvas.width = cw;
          canvas.height = ch;
          const ctx = canvas.getContext("2d");
          if (!ctx) {
            finish(null);
            return;
          }
          try {
            ctx.drawImage(el, 0, 0, cw, ch);
            let dataUrl = canvas.toDataURL("image/webp", 0.72);
            let mime = "image/webp";
            if (!dataUrl.startsWith("data:image/webp;base64,")) {
              dataUrl = canvas.toDataURL("image/jpeg", 0.78);
              mime = "image/jpeg";
            }
            const comma = dataUrl.indexOf(",");
            if (comma < 0) {
              finish(null);
              return;
            }
            const b64 = dataUrl.slice(comma + 1);
            void saveVaultThumbnail(entry.fid, mime, b64).catch(() => undefined);
            finish(dataUrl);
          } catch {
            finish(null);
          }
        };

        el.onerror = () => finish(null);
        el.onloadedmetadata = () => {
          if (settled || signal.aborted) return;
          const dur = Number.isFinite(el.duration) && el.duration > 0 ? el.duration : 0;
          const seekTo = dur > 0.3 ? Math.min(4, Math.max(0.15, dur * 0.12)) : 0;
          if (seekTo > 0) {
            el.onseeked = captureFrame;
            try {
              el.currentTime = seekTo;
            } catch {
              finish(null);
            }
          } else if (el.readyState >= 2) {
            captureFrame();
          } else {
            el.onloadeddata = captureFrame;
          }
        };

        el.src = url;
      })
      .catch(() => finish(null));
  });
}
