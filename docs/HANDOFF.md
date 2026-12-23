# Handoff Guide

## Current Status: v0.2.0 Released (Tagged `v0.2.0`)

### Changed in v0.2.0 (from Real Windows Feedback & Screenshots)
- Lowered `CLOUD_MAX_ENCODED_CHARS` from `240` to `160` (max `154` chars `base32hex`, `150` chars `base64url`) with illegal-char sanitization; added full-width `（N）` & `_YYYYMMDD_HHMMSS` suffix stripping, `name_issue` hints, and `&uc_param_str=` on `file/rename`.
- Added pure-Rust `Sha1CtxTracker` + `upload/pre`-first ordering + self-verifying 4-way concurrent OSS part uploads (`JoinSet` / `Semaphore(4)`) with pipelined sequential fallback and 3s rolling upload speed meter.
- Made startup non-blocking (`hydrate_background` off UI thread + `L2DiskCache::open_lazy` background directory scan) so the frameless window renders instantly.
- Added frameless 40px custom titlebar (`decorations: false`, `shadow: true`) + Tauri system tray (`close_to_tray` setting defaulting to tray).
- Rebuilt desktop UI in a clean Arke-inspired explorer layout (removed `M0–M6` roadmap, hero, footer capsule; fixed Windows sans/mono fonts; added Grid/List views, search, sort, Back/Forward/Up, right-click context menu, keyboard shortcuts, and centered `RenameDialog`).
- Added zero-plaintext encrypted local video thumbnail previews (`vault_thumbnails` capped at 500 rows, XSalsa20-Poly1305 `seal_blob`/`open_blob`, loopback CORS, lazy `<video>`/`<canvas>` generator, and `libmpv` `screenshot-raw video` capture).
- Shrunk release `quarkoad.exe` from `14.63 MiB` (`v0.1.2`) to **`11.33 MiB`** via `opt-level = "s"` + `opt-level = 3` crypto overrides (`-22.6%`).

### Real-Windows Items to Verify in v0.2.0
- Frameless titlebar drag/double-click maximize/snap/resize, DPI scaling, and system tray hide/restore/boss-key/quit.
- Rename modal on previously truncated gibberish files (and confirm `name_issue` hint + success/error message).
- Real Quark Drive upload throughput (compare 4-way concurrent vs previous `2.8 MB/s`) and confirm no `x-oss-hash-ctx` mismatch errors.
- Instant startup timing & lazy video thumbnail generation / `libmpv` playback frame capture.

### Previous: v0.1.2 Released (Tagged `v0.1.2`)

### Fixed in v0.1.2 (from Real Windows Screenshots & Feedback)
- Added `clamp_segment_for_cloud` (`240`-char encoded cap with extension + 8-hex-char FNV-1a hash) and Quark duplicate suffix `(N)` decoding to fix long/duplicate names turning into gibberish `未加密文件`.
- Lifted `crumbs` into `App.tsx` so drag-and-drop always uploads to the exact open subfolder instead of outer `VaultEnc`.
- Rewrote Windows `VideoHostWindow` as an unowned `WS_POPUP` backdrop window on a dedicated 60 Hz Win32 GUI thread positioned directly behind `main_hwnd` in DWM Z-order (plus `WDA_EXCLUDEFROMCAPTURE` sync, `MPV_FORMAT_INT64` `wid`, and `vo=gpu-next,gpu` fallback).
- Added inline `重命名` (`rename_vault_entry`) and allowed playing/external-playing entries whose filenames were truncated prior to `v0.1.2`.

### Previous: v0.1.1 Released (Tagged `v0.1.1`)

### Fixed in v0.1.1 (from Real Windows Feedback)
- Fixed drag-and-drop & resume crash (`tokio::spawn` inside sync Tauri commands → `tauri::async_runtime::spawn` + `async fn enqueue_uploads`).
- Fixed stuck queue on restart (`recover_interrupted_tasks` resets `queued`/`running`/`hashing` → `paused`), added `全部继续` button, and live Phase 1 `hashing` progress reporting.
- Added recursive folder drag-and-drop / path upload (cached `ensure_encrypted_dir`, quote stripping, ignores symlinks & OS junk files) across all tabs.
- Added `QuarkClient` timeouts, honored `upload_pre` `data.upload_url` host, and surfaced real OSS XML error messages on `403` instead of swallowing into `Unauthorized`.
- Added non-secret panic logger `<app_data_dir>/crash.log`.
- Removed verbose developer third-party notice bullet card from `AboutSettingsView.tsx` while keeping legal files in the repo and zip package.

### Previous: v0.1.0 Released (M0–M6 Complete, Tagged `v0.1.0`)

### Completed in M6
- Added compact release profile (`lto = "thin"`, `codegen-units = 1`, `strip = true`) in root `Cargo.toml` and Windows NSIS installer config (`installMode: "currentUser"`, `SimpChinese`/`English`) in `apps/desktop/src-tauri/tauri.conf.json`.
- Implemented emergency recovery export commands (`generate_recovery_bundle`, `save_recovery_bundle_files`) and `RecoveryExportDialog` (exporting standard `rclone.conf` + plain-Chinese offline recovery guide with one-click copy/save).
- Replaced inline About view with complete `AboutSettingsView` (`设置与关于` tab): prominent unofficial Quark/Alibaba disclaimer, `libmpv-2.dll` management, custom external player path, Windows anti-capture toggle, recovery export button, runtime diagnostics, full third-party attributions, and LGPL-2.1+ dynamic linking & replacement notice.
- Added executable `scripts/package-portable-zip.sh` and generated the deliverable Windows portable package:
  - Zip path: `/home/deck/workspace/antigravity/夸克网盘/dist/Quarkoad-v0.1.0-windows-x64-portable.zip` (`46 MiB`, SHA-256: `638206f129bd7fa4126c4373687ae8d8ee369776734ed6cd57a2b9cef03eb75b`)
  - Core binary `quarkoad.exe`: `15,182,336` bytes (`14.48 MiB`, `< 15 MiB` budget **passed**), PE32+ `x86_64` (`0x8664`/`0x020b`)
  - Dynamic runtime `libmpv-2.dll`: `103,630,336` bytes (`98.83 MiB`), non-`v3` LGPL-2.1+ (`zhongfly/mpv-winbuild` `2026-12-20-git-ec87451370`), PE32+ `x86_64` DLL
  - Included docs/helpers: `THIRD_PARTY_NOTICES.md`, `README.md`, `LICENSE-MIT`, `LICENSE-APACHE`, `fetch-libmpv-lgpl.ps1`
  - Frontend production bundle: JS `87.82 kB` (gzip `28.51 kB`), CSS `30.72 kB` (gzip `5.18 kB`)
- Finalized `README.md`, `CHANGELOG.md`, and this handoff acceptance table.

### Completed in M5
- Implemented `crates/player-engine` (`error`, `models`, `ffi`, `win32`, `player`, `lib`): minimal self-contained `libmpv` v2 C FFI via `libloading` (zero `bindgen`/`libclang`, cross-checked against extracted LGPL `include/mpv/client.h` v2.7, Windows `c_ulong` ABI fix), Win32 child `HWND` positioned at `HWND_BOTTOM`, `WDA_EXCLUDEFROMCAPTURE` anti-capture, DLL discovery, track-list parsing, portable `start` resume property, throttled ~12.5 Hz event loop, and external player handoff.
- Wired 10 player Tauri commands, resize forwarding (`WindowEvent::Resized`), and graceful progress/player/proxy teardown (`RunEvent::Exit`).
- Built SolidJS `PlayerOverlay` (transparent center stage, floating glass top bar & bottom capsule, hold-`→` temporary `2.0x`, tracks, A-B loop, resume progress, Boss Key `F9`/`Ctrl+Shift+B`) and `MissingLibmpvDialog`, plus `scripts/fetch-libmpv-lgpl.ps1`.
- Downloaded and verified non-`v3` LGPL `libmpv-2.dll` (`zhongfly/mpv-winbuild` `2026-12-20-ec87451370`, 99 MB, PE32+ `0x8664` DLL) strictly inside `/home/deck/workspace/.quarkoad-build/mpv-lgpl/` (outside Git).

### Completed in M4
- Implemented `crates/stream-proxy` (`error`, `cache`, `fetcher`, `server`, `lib`) with loopback-only `127.0.0.1:0` binding, constant-time 256-bit CSPRNG path token, RFC 9110 `HEAD`/`GET` `206 Partial Content` Range streaming, sliding prefetch during long single-GET streams, zero-size fallback metadata lookup, PC link cache with `401`/`403`/`410` refresh, batched ciphertext fetches (`32` chunks), `CancellationToken` seek preemption, L1 memory ciphertext LRU (`64 MiB` default), and L2 ciphertext-only disk LRU (`512 MiB` default, atomic writes, optional clear-on-exit).
- Wired `stream-proxy` into Tauri (`AppState::initialize`, `RunEvent::Exit` shutdown/cleanup, 5 IPC commands) and added `DiagnosticsView` + per-file speed test / copy-stream-URL controls in `LibraryView`.
- Added `crates/stream-proxy/tests/proxy_range.rs` verifying auth/token rejection, `HEAD`, 22 random `Range` requests byte-for-byte, `416`, 0-byte file, expired CDN link refresh, seek preemption, L2 LRU eviction cap, zero plaintext video headers (`ftyp`/`isom`/`EBML`) anywhere on disk, clear-on-exit, and `>= 10 MB/s` local loopback decryption speed.

### Completed in M3
- Added Quark multipart upload endpoints, `OSS_USER_AGENT` header, and `oss_base_override` to `crates/quark-client`.
- Implemented `crates/transfer-manager` (`error`, `slicer`, `protocol`, `manager`) with `spawn_blocking` offloaded zero-temp-disk streaming ciphertext hashing (cancellable), O(1) seekable window slicing, SQLite `ETag` & `x-oss-hash-ctx` resume, exponential backoff retry, HTTP `200`/`203` completion, and optional post-upload Poly1305 verification.
- Wired Tauri upload commands (`enqueue_uploads`, `list_upload_tasks`, `pause_upload_task`, `resume_upload_task`, `remove_upload_task`, `clear_completed_uploads`) and built SolidJS `TransfersView` with reactive Tauri v2 drag-and-drop support.
- Added Mock OSS integration tests verifying end-to-end encryption, zero temp files, HTTP `203` completion, `x-oss-user-agent`, persisted `x-oss-hash-ctx` across resume, 503 retry, fault injection + resume skipping completed parts, and CDN corruption detection.

### Completed in M2
- Implemented `crates/vault-store` SQLite WAL database (`vault_profiles`, `upload_tasks`, `upload_parts`, `playback_progress`, `app_settings`) and `WindowsKeyringStore` (`cfg(windows)` DPAPI).
- Implemented `crates/quark-client`: QR login + local SVG, `CookieMap` with `__puus` rotation hook, tolerant SVIP/capacity models with PC→web fallback, `/VaultEnc` folder provisioning, decrypted directory browsing, PC download link request, and `axum` Mock HTTP tests.
- Wired Tauri v2 dual-channel login commands (`start_qr_login`/`poll_qr_login` + `open_webview_login` using `WebviewWindow::cookies_for_url`), DPAPI persistence hooks, and decrypted directory commands.
- Built SolidJS 1.9 `LoginDialog`, `VaultSetupDialog`, and `LibraryView` strictly using `ui-vault` tokens (zero hardcoded colors, `backdrop-filter` restricted to floating chrome/modals).

### Completed in M1
- Implemented modular `crates/vault-crypt` (`error`, `keys`, `eme`, `filename`, `stream`, `obscure`, `recovery`):
  - `scrypt(N=16384, r=8, p=1, dkLen=80)` with `DEFAULT_SALT` fallback and `ZeroizeOnDrop` key material.
  - Pure-Rust AES-256-EME (matching `rfjakob/eme`, MIT) + PKCS#7 padding for `standard` filename/directory encryption (`base32hex` lowercase default with case-insensitive decode; optional `base64url`).
  - XSalsa20-Poly1305 64 KiB chunk streaming `EncryptingReader` (~130 KiB constant memory) and O(1) `Seek` `DecryptingReader` + `ciphertext_span_for_plaintext_range` range mapper.
  - `rclone obscure` / `reveal` and emergency recovery export (`rclone.conf` + Chinese guide).
- Verified bidirectional interoperability against official `rclone v1.76.1` (`/home/deck/workspace/.quarkoad-build/bin/rclone`) across `base32` & `base64`, custom & default salt, sizes `0B` / `1B` / `65535B` / `65536B` / `65537B` / `300000B`, nested long Chinese paths, random seeks, raw chunk range slicing, and tamper/wrong-key rejections.

### Completed in M0
- User-space Steam Deck cross-compile toolchain installed and verified (reusing existing `node-v22.23.5` and `pnpm-10.34.9` in `/home/deck/deck-node/apps/`).
- `scripts/env.sh` directing all temp/build/cache directories to `/home/deck/workspace/.quarkoad-build` (protecting `/tmp` 7.3 GiB `tmpfs`).
- Cargo Workspace with 7 default pure-Rust crates (`vault-crypt`, `quark-client`, `vault-store`, `transfer-manager`, `stream-proxy`, `player-engine`, `dev-daemon`) and Windows-targeted `apps/desktop/src-tauri`.
- Compliance artifacts: `LICENSE-MIT`, `LICENSE-APACHE`, `THIRD_PARTY_NOTICES.md`, `deny.toml`, strict `.gitignore`, CI workflows (`ci.yml`, `release-windows.yml`).
- Exported `ui-vault` themes (`sty-dark-glass-tech`, `sty-lenso-glass`) verbatim, bridged in `apps/desktop/src/styles/base.css`.
- SolidJS 1.9 + Vite 6 + strict TypeScript shell with theme toggle, IPC probe, and mandatory unofficial disclaimer in the About view.
- Original geometric Quarkoad icons (`icon.svg`, `32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.ico`).
- First cross-compiled Windows empty-shell `quarkoad.exe` built via `cargo-xwin`:
  - Path: `/home/deck/workspace/.quarkoad-build/target/x86_64-pc-windows-msvc/release/quarkoad.exe`
  - Size: `9.8M` (release, unstripped/default profile, with `rusqlite` bundled linked)
  - Header check: `PE32+` (`machine=0x8664`, `opt_magic=0x020b`)

### Verification Boundaries (Honest Status)
- **Verified on Steam Deck (`x86_64` SteamOS 3.7.20)**:
  - `vault-crypt` bidirectional compatibility with official `rclone v1.76.1`.
  - `vault-store` WAL persistence & cascade deletes; `quark-client` Mock HTTP tests covering QR login, expiry, `__puus` rotation, member fallback, vault root creation, decrypted directory listing, and PC download links.
  - `transfer-manager` Mock OSS tests verifying zero-temp-disk slicing, `ETag` & `hash_ctx` resume, retry backoff, `x-oss-user-agent`, HTTP `203` complete, and Poly1305 sample verification.
  - `stream-proxy` Mock CDN tests verifying loopback token auth, `HEAD`, 22 random `Range` responses, expired link refresh, seek preemption, L2 LRU eviction cap, zero plaintext video headers on disk, and `>= 10 MB/s` loopback decryption speed.
  - Host `cargo deny`, `cargo fmt`, `cargo clippy -D warnings`, `cargo test`, frontend `tsc --noEmit` + `vite build`, and Windows `x86_64-pc-windows-msvc` `cargo xwin check`.
- **NOT Yet Verified on Real Windows Hardware / Live Quark Account**:
  - Real Quark Drive QR scan / WebView2 `cookies_for_url` capture, live 1 GB SVIP encrypted upload (incl. verifying whether production OSS requires `x-oss-hash-ctx` on part 2+ and exact callback JSON format), and live SVIP `>= 10 MB/s` CDN streaming.
  - Windows Credential Manager / DPAPI `keyring` persistence across process restarts.
  - **Win32 HWND composition beneath transparent WebView2, `libmpv-2.dll` GPU hardware decode (`--vo=gpu-next --hwdec=auto-safe`), seek latency `< 1.5s`, hold-`→` `2.0x` UX, `WDA_EXCLUDEFROMCAPTURE` anti-capture, Boss Key hiding, and clean process teardown** (must be smoke-tested on Windows 10/11).

### Windows Smoke Test Steps (M5 Player)
1. Unzip the portable build (with `libmpv-2.dll` beside `quarkoad.exe`) and launch `quarkoad.exe`.
2. Sign in to Quark Drive, unlock the vault, and click **播放** on an encrypted MP4/MKV file.
3. Verify video renders smoothly beneath the transparent floating glass HUD (no black box covering controls, auto-hides after 3s idle).
4. Drag the scrub bar across several timestamps and confirm playback resumes in `< 1.5s` with audio/video sync.
5. Hold `→` for 1s to confirm temporary `2.0x` speed, release to verify original speed restores; test audio/subtitle switch and A-B loop.
6. Toggle **防截屏** and take a screenshot (Win+Shift+S / OBS): window should appear black/excluded in capture.
7. Press **F9** (Boss Key): verify immediate pause, mute, hidden video frame, and opaque lock screen; press F9 again to unlock (stays paused).
8. Close Quarkoad and check Task Manager: confirm no orphaned `quarkoad.exe` process remains.

### Toolchain Locations & Rollback
- Shared reusable tools: `~/.rustup`, `~/.cargo` (incl. `cargo-deny`), `/home/deck/deck-node/apps/zig-0.17.1`.
- Reused pre-existing tools: `/home/deck/deck-node/apps/node-v22.23.5-linux-x64`, `/home/deck/deck-node/apps/pnpm-10.34.9`.
- Project-isolated directory: `/home/deck/workspace/.quarkoad-build/` (~15 GB total: `tools/llvm-23.1.8/` ~12 GB, `target/` ~2.2 GB, `xwin/` ~616 MB after auto-cleanup of unpack temp files, `bin/` ~90 MB, `pnpm-store/` ~88 MB, `zig-cache/` ~61 MB, `zig-local-cache/` ~46 MB, `ui-vault/` ~42 MB, `tmp/` ~5.4 MB).
- Verified shared tool sizes: `zig-0.17.1` ~412 MB, `~/.rustup` ~742 MB, `~/.cargo` ~960 MB (`/home` has ~132 GiB free).

Rollback project-isolated artifacts only:
```bash
rm -rf /home/deck/workspace/.quarkoad-build
```

Rollback newly installed shared tools (does NOT touch `node`, `pnpm`, `kirocrew`, or `python3.12`):
```bash
rm -rf "$HOME/.rustup" "$HOME/.cargo" /home/deck/deck-node/apps/zig-0.17.1
```

### Build & Check Commands
```bash
source scripts/env.sh
cargo tree -e normal
cargo deny check licenses bans
cargo fmt --all -- --check
timeout 300s cargo clippy --all-targets -- -D warnings
timeout 300s cargo test -- --test-threads=2
timeout 180s pnpm --dir apps/desktop run typecheck
timeout 180s pnpm --dir apps/desktop run build
timeout 600s pnpm --dir apps/desktop tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --no-bundle
```

### Troubleshooting
- First-time `cargo xwin cache xwin --xwin-arch x86_64` takes ~19 minutes on Steam Deck because `cargo-xwin`'s vendored `xwin` splits solid LZX `.cab` payloads into 1 MiB parallel chunks, causing CPU-bound re-decompression while non-interactive output stays at `Downloading MSVC CRT...`. It is NOT hung and caches permanently in `/home/deck/workspace/.quarkoad-build/xwin/xwin/`.
- `lld-link` emits harmless `LNK4099` warnings for missing `libcmt.amd64.pdb` / `libvcruntime.amd64.pdb` because `xwin` skips debug PDBs by default.

### Windows Real-Machine Acceptance Table (`v0.1.0`)

| Check Item | Target | Deck Status | Windows Real-Machine Status |
| :--- | :--- | :--- | :--- |
| Core binary size (`quarkoad.exe`, excl. DLL) | `< 15 MiB` | **Verified** (`14.48 MiB`, PE32+ `0x8664`) | Ready to launch |
| LGPL `libmpv-2.dll` (non-`v3`) | Valid PE32+ DLL, dynamic load | **Verified** (`98.83 MiB`, `2026-12-20`) | Pending Windows load check |
| `rclone crypt` bidirectional interop | 100% byte-exact vs `rclone v1.76.1` | **Verified** (all boundary sizes, CN names, seeks) | Optional offline `rclone.conf` check |
| License & ban gate (`cargo deny`) | Zero GPL/AGPL/SSPL/BUSL | **Verified** (`bans ok, licenses ok`) | N/A |
| Idle resident RAM (excl. shared WebView2) | `< 60 MB` | Cannot measure Linux→Windows | **Pending Windows check** |
| 4K playback Rust backend RAM | `< 150 MB` | Cannot measure Linux→Windows | **Pending Windows check** |
| Credential Manager / DPAPI persistence | Cookies, password, salt survive restart | Mock/Memory tested only | **Pending Windows check** |
| Live Quark QR / WebView2 `cookies_for_url` login | Zero-F12 login + `__puus` auto-refresh | Mock HTTP tested only | **Pending Windows + account check** |
| Real 1 GB SVIP encrypted upload | Zero temp disk, resume, verify, no source delete | Mock OSS tested (`x-oss-hash-ctx`, `203`) | **Pending Windows + SVIP check** |
| Live SVIP CDN streaming throughput | `>= 10 MB/s` sustained | Mock CDN release `>= 10 MB/s` (`0.98s`/4 MiB) | **Pending Windows + SVIP check** |
| Win32 child `HWND` + GPU `hwdec` + `< 1.5s` seek | Smooth transparent glass HUD | Cross-compiled only | **Pending Windows check** |
| `WDA_EXCLUDEFROMCAPTURE` anti-capture & Boss Key `F9` | Black/excluded in capture, instant hide/mute | Cross-compiled only | **Pending Windows check** |
| Clean process teardown | Zero orphan `quarkoad.exe` on exit | Graceful hooks implemented | **Pending Windows check** |

### Next Steps (Post-`v0.1.0`)
- Copy `dist/Quarkoad-v0.1.0-windows-x64-portable.zip` to a Windows 10/11 `x86_64` PC, unzip, run `quarkoad.exe`, and walk through the acceptance table above.
- Record any live Quark API field differences (especially OSS `x-oss-hash-ctx` and `callback` response format) and tag subsequent patch releases as needed.
