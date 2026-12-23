# Changelog

All notable changes to Quarkoad will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - 2026-12-23

### Added
- **Arke-inspired desktop file-manager UI/UX**: frameless 40px custom titlebar (`Titlebar.tsx`) with minimize/maximize/close controls, full-viewport non-scrolling two-column shell (216px sidebar + internal scrollable workspace), Thumbnail Grid & Detail List explorer views (`localStorage` persisted), Back/Forward/Up navigation, search filter, sort selector (`name`/`size`/`time`, folders first), right-click & `⋯` context menu, keyboard shortcuts (`Enter`, `F2`, `Backspace`/`Alt+←`, `F5`, `Esc`), live active-upload badge on `传输队列`, and centered modal `RenameDialog` with non-secret `nameIssue` diagnostics.
- **Zero-plaintext local encrypted video thumbnails**: `vault_thumbnails` SQLite table with 500-row LRU cap, authenticated XSalsa20-Poly1305 `seal_blob`/`open_blob` helpers in `vault-crypt`, loopback CORS headers (`OPTIONS` preflight), background WebView `<video>`/`<canvas>` lazy thumbnail queue (`thumbGenerator.ts`), and `libmpv` `screenshot-raw video` capture (`mpv_command_ret` + bilinear RGB PNG downsampler in `player-engine`).
- **System tray & close behavior**: Tauri v2 tray icon (`显示 Quarkoad` / `老板键` / `退出 Quarkoad`), `CloseRequested` close-to-tray interception (pauses playback & hides video host window), and `窗口与系统托盘` setting toggle in `AboutSettingsView`.
- **Self-verifying 4-way concurrent multipart upload**: pure-Rust incremental FIPS 180-4 `Sha1CtxTracker` (`sha1_ctx.rs`), Phase 1 `upload/pre`-first ordering (skips hashing on rapid-upload hit), single-pass hashing + aligned SHA-1 snapshots, 4-way concurrent `JoinSet` uploads when the server omits `x-oss-hash-ctx` or matches Part 1's state bit-for-bit (with pipelined sequential fallback otherwise), HTTP connection pooling (`pool_max_idle_per_host(8)`, `tcp_nodelay(true)`), and 3-second rolling upload speed meter.

### Changed
- **Non-blocking instant startup**: moved DPAPI keyring reads, `scrypt` vault unlock, and interrupted-queue recovery into `AppState::hydrate_background` (`spawn_blocking` + `Notify`), and added `L2DiskCache::open_lazy` background directory scan so the main window appears immediately.
- **Binary size optimization**: switched `[profile.release]` to `opt-level = "s"` with `opt-level = 3` overrides on crypto/hash crates (`vault-crypt`, `crypto_secretbox`, `aes`, `scrypt`, `sha1`, `md-5`), shrinking `quarkoad.exe` from `14.63 MiB` (`v0.1.2`) down to **`11.33 MiB`** (`-22.6%`).
- **Removed landing bloat & fixed Windows fonts**: removed `M0–M6` roadmap cards, landing hero, and bottom footer capsule; replaced serif fallback with explicit Windows sans/mono stacks (`Segoe UI Variable`/`Microsoft YaHei UI`/`Cascadia Mono`).

### Fixed
- **Bulletproof cloud filename limits & rename endpoint**: lowered `CLOUD_MAX_ENCODED_CHARS` from `240` to **`160`** with illegal-character sanitization and trailing space/dot trimming; added full-width Chinese `（N）` and `_YYYYMMDD_HHMMSS` duplicate-suffix decoding plus non-secret `name_issue` hints; updated `rename_file` URL to include `&uc_param_str=`.

## [0.1.2] - 2026-12-23

### Fixed
- **Long/duplicate cloud filenames showing as gibberish (`未加密文件`)**: added `clamp_segment_for_cloud` (`CLOUD_MAX_ENCODED_CHARS = 240`, preserving file extension + deterministic 8-hex-char FNV-1a suffix) in `vault-crypt` and applied it across uploads, subfolder creation, and rename; added Quark `(1)` / ` (2)` duplicate-suffix decoding in `quark-client::list_decrypted_dir`.
- **Subfolder drag-and-drop uploading to outer `VaultEnc`**: lifted `crumbs` breadcrumb state into `App.tsx` so dragging files/folders anywhere always targets the exact subfolder currently open in `LibraryView`.
- **Embedded player audio-only & transparent desktop showing through**: replaced sibling `WS_CHILD` `HWND_BOTTOM` host window (bypassed by `DwmEnableBlurBehindWindow` + WebView2 `(0,0,0,0)`) with an unowned borderless `WS_POPUP` backdrop window driven by a dedicated 60 Hz Win32 message-pump thread positioned directly behind `main_hwnd` in DWM Z-order (with `WDA_EXCLUDEFROMCAPTURE` forwarding), passed `wid` via `mpv_set_option(MPV_FORMAT_INT64)`, and configured `vo=gpu-next,gpu` + `gpu-context=auto` fallback.
- **Truncated-file recovery UX**: added `rename_vault_entry` command and inline rename bar in `LibraryView`, and enabled `尝试播放` / `外部播放` / `重命名` even on entries whose cloud filenames were truncated before `v0.1.2`.

## [0.1.1] - 2026-12-21

### Fixed
- **Crash on drag-and-drop & resume**: replaced bare `tokio::spawn` calls inside synchronous Tauri commands (`enqueue_uploads`, `resume_upload_task`, `open_webview_login`, `download_libmpv_lgpl`) with `tauri::async_runtime::spawn` / `spawn_blocking` and converted `enqueue_uploads` to `async fn`.
- **Stuck upload queue after restart**: reset interrupted `queued`/`running`/`hashing` tasks to `paused` on startup (`reset_interrupted_upload_tasks`), added `resume_all_uploads` button (`全部继续`), and emitted live progress updates during Phase 1 pre-flight hashing (`准备加密校验中`).
- **Recursive folder upload & quoted Windows paths**: added recursive directory walking (`collect_upload_targets`, skipping symlinks & OS junk files), remote encrypted subfolder caching (`ensure_encrypted_dir`), automatic double-quote stripping for Explorer paths, and global drag-and-drop across all tabs.
- **Quark OSS upload robustness**: added `connect_timeout`/`read_timeout`, honored `upload_pre`'s `data.upload_url` host (persisted per task), and surfaced real OSS HTTP `403` XML error details for retryability instead of collapsing them into generic `Unauthorized`.
- **Crash diagnostics**: added `<app_data_dir>/crash.log` panic hook logger (never logs secrets).
- **UI cleanup**: removed the verbose third-party license bullet card from the Settings & About page (license files remain intact in `THIRD_PARTY_NOTICES.md`, `LICENSE-MIT`, and `LICENSE-APACHE`).

## [0.1.0] - 2026-12-21

### Added
- Emergency recovery export dialog (`RecoveryExportDialog`) and Tauri commands (`generate_recovery_bundle`, `save_recovery_bundle_files`) exporting standard `rclone.conf` and plain-Chinese offline recovery guide.
- Full Settings & About view (`AboutSettingsView`) with `libmpv-2.dll` management, external player path configuration, Windows anti-capture toggle, recovery export trigger, runtime diagnostics, complete third-party notices, LGPL-2.1+ dynamic linking & replacement notice, and unofficial Quark/Alibaba disclaimer.
- Compact release profile (`lto = "thin"`, `codegen-units = 1`, `strip = true`), Windows NSIS installer metadata in `tauri.conf.json`, and `scripts/package-portable-zip.sh` generating `dist/Quarkoad-v0.1.0-windows-x64-portable.zip`.
- Complete `README.md` and Windows real-machine acceptance matrix in `docs/HANDOFF.md`.

## [0.1.0-m5] - 2026-12-21

### Added
- `crates/player-engine`: runtime `libloading` loader & minimal self-contained `libmpv` v2 C FFI (cross-checked against API v2.7 `client.h`), Win32 child `HWND` host window beneath transparent WebView2, `SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)` anti-capture toggle, DLL discovery, JSON track parsing, throttled ~12.5 Hz playback state callback, and external player launcher (PotPlayer/MPV/VLC).
- `apps/desktop`: transparent floating glass `PlayerOverlay` (`0.25x`–`4.0x` speed, hold `→` temporary `2.0x`, audio/subtitle tracks, A-B loop, resume playback via SQLite `playback_progress`, Boss Key `F9`/`Ctrl+Shift+B`, external player button), `MissingLibmpvDialog`, topbar anti-capture toggle, and `scripts/fetch-libmpv-lgpl.ps1`.

## [0.1.0-m4] - 2026-12-21

### Added
- `crates/stream-proxy`: loopback-only `axum` HTTP `HEAD`/`GET` `206 Partial Content` decryption gateway with constant-time 256-bit per-launch token, RFC 9110 Range parsing, MIME inference, 10-minute PC download link cache with `401`/`403`/`410` auto-refresh, batched upstream fetches (`~2 MiB`), `CancellationToken` seek preemption, L1 memory ciphertext LRU (`64 MiB` default), L2 ciphertext-only disk LRU (`512 MiB` default, atomic writes, optional clear-on-exit), and loopback speed test runner.
- `apps/desktop`: wired `stream-proxy` lifecycle into Tauri setup/exit, added `get_stream_url`, `get_proxy_diagnostics`, `update_cache_settings`, `clear_l2_cache`, `run_stream_speed_test`, built `DiagnosticsView` cache/diagnostics tab, and added speed test & copy-stream-URL actions on encrypted library items.

## [0.1.0-m3] - 2026-12-21

### Added
- `crates/quark-client`: Quark Drive multipart upload APIs (`upload_pre`, `upload_update_hash`, `upload_auth`, `oss_put_part`, `oss_complete_multipart` accepting HTTP 200/203, `upload_finish`) and configurable `oss_base_override`.
- `crates/transfer-manager`: zero-temp-disk streaming ciphertext MD5/SHA1 pre-hashing, O(1) seekable ciphertext window slicer, resumable OSS multipart uploads with persisted `initial_nonce` & part `ETag`s, `x-oss-hash-ctx` propagation, exponential backoff retry, and optional post-upload header+tail/full verification (never auto-deletes local source files).
- `apps/desktop`: drag-and-drop transfer queue UI (`TransfersView`), manual path input fallback, pause/resume/remove controls, and verification mode selector.

## [0.1.0-m2] - 2026-12-21

### Added
- `crates/vault-store`: full SQLite WAL schema (`vault_profiles`, `upload_tasks`, `upload_parts`, `playback_progress`, `app_settings`) with zero secret storage, plus `WindowsKeyringStore` (`keyring` `windows-native` DPAPI) under `cfg(windows)`.
- `crates/quark-client`: QR login with local SVG generation, `service_ticket` exchange, deterministic `CookieMap` with `__puus` rotation hook, tolerant SVIP/capacity parsing with PC->web fallback, `/VaultEnc` directory browsing with `VaultCipher` decryption, PC download link API, and `axum` Mock HTTP integration tests.
- `apps/desktop`: dual-channel Tauri login (`start_qr_login`/`poll_qr_login` + `WebviewWindow::cookies_for_url` fallback), vault setup/unlock dialog, SVIP quota bar, breadcrumb navigation, and decrypted folder creation/browsing UI strictly using `ui-vault` semantic CSS tokens.

## [0.1.0-m1] - 2026-12-21

### Added
- `crates/vault-crypt`: full `rclone crypt` compatible encryption engine (`scrypt` KDF, `zeroize` key material, XSalsa20-Poly1305 64 KiB chunk streaming `EncryptingReader`, O(1) `Seek` `DecryptingReader`, `ciphertext_span_for_plaintext_range`, pure-Rust AES-256-EME `base32hex`/`base64url` filename encryption, `rclone obscure`/`reveal`, `rclone.conf` and Chinese offline recovery guide export).
- Official `rclone v1.76.1` bidirectional interoperability test suite covering `obscure`/`reveal`, `base32` & `base64`, custom/default salt, boundary file sizes (`0B`..`300KB`), nested long Chinese filenames, random seeks, raw range decryption, and tamper rejection.

## [0.1.0-m0] - 2026-12-21

### Added
- Monorepo Cargo workspace with 7 default pure-Rust crates (`vault-crypt`, `quark-client`, `vault-store`, `transfer-manager`, `stream-proxy`, `player-engine`, `dev-daemon`) and Windows-targeted `apps/desktop/src-tauri` shell.
- Dual license (`MIT OR Apache-2.0`), `THIRD_PARTY_NOTICES.md`, `deny.toml` license/ban policy, strict `.gitignore`, and GitHub Actions workflows (`ci.yml`, `release-windows.yml`).
- Steam Deck user-space environment script (`scripts/env.sh`) keeping all caches, temp files, and project-only tools under `/home/deck/workspace/.quarkoad-build`.
- SolidJS 1.9 + Vite 6 + strict TypeScript desktop shell styled with semantic CSS tokens exported from `ui-vault` (`sty-dark-glass-tech` and `sty-lenso-glass`).
- Original geometric Quarkoad SVG, PNG, and multi-resolution ICO icons.
- Initial documentation skeletons (`README.md`, `docs/ARCHITECTURE.md`, `docs/PROTOCOL.md`, `docs/DECISIONS.md`, `docs/HANDOFF.md`).
