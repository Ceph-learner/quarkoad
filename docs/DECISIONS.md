# Architecture Decision Records (ADRs)

## ADR-001: Steam Deck User-Space Toolchain Layout & Workspace `default-members`

- **Status**: Accepted (M0)
- **Context**: SteamOS `/` is read-only without `/usr/include`, `podman`/`distrobox` cannot run due to `newuidmap`, and `/tmp` is a 7.3 GiB RAM-backed `tmpfs`. The host already contains reusable `node-v22.23.5-linux-x64` and `pnpm-10.34.9` under `/home/deck/deck-node/apps/`.
- **Decision**:
  - Reuse existing `/home/deck/deck-node/apps/node-v22.23.5-linux-x64` and `/home/deck/deck-node/apps/pnpm-10.34.9` via lightweight wrapper scripts inside `/home/deck/workspace/.quarkoad-build/bin/`.
  - Install universally reusable tools to standard user locations: Rustup/Cargo (`~/.rustup`, `~/.cargo`, including `cargo-deny`), Zig `0.17.1` (`/home/deck/deck-node/apps/zig-0.17.1`).
  - Isolate Quarkoad-specific cross-compile tools and caches (`llvm-23.1.8`, `cargo-xwin`, `rclone`, `cc`/`c++` shims, `xwin` SDK with `XWIN_ARCH=x86_64` skipping unneeded ARM64 payloads, `target`, `tmp`, `npm-cache`, `pnpm-store`, `ui-vault` shallow clone) under `/home/deck/workspace/.quarkoad-build/`.
  - Use domestic direct mirrors (`rsproxy.cn`, `registry.npmmirror.com`) for Rust/npm and Zig community mirror (`fs.liujiacai.net/zigbuilds`, SHA-256 verified) before falling back to the Deck loopback Xray proxy (`127.0.0.1:10808`).
  - Root `Cargo.toml` sets `default-members` to the 7 pure-Rust crates and excludes `apps/desktop/src-tauri` so host `cargo check`/`clippy`/`test` run without Linux GTK/WebKit headers.
- **Consequences**: Zero modifications to `/`, `/tmp`, `~/.bashrc`, `~/.profile`, or `~/.local/bin`; straightforward one-command cleanup of project-isolated artifacts.

## ADR-002: TLS Backend (`reqwest 0.12` + `rustls` `ring`) & Platform-Gated `keyring`

- **Status**: Accepted (M0)
- **Context**: Cross-compiling and SteamOS host compilation lack OpenSSL headers, `cmake`, and NASM. `keyring` Linux backends pull in D-Bus/libsecret dependencies unnecessary for the Windows-first target.
- **Decision**:
  - Pin `reqwest = "0.12"` with `default-features = false` and `features = ["rustls-tls-native-roots", "cookies", "json", "stream", "gzip"]` so TLS uses `ring` with OS native root CAs (Windows Root Store / Linux `/etc/ssl/certs/ca-certificates.crt`) rather than `openssl-sys`, `native-tls`, `aws-lc-sys`, or extra `CDLA-Permissive-2.0` root bundles.
  - Enforce bans for `openssl-sys`, `native-tls`, `aws-lc-sys`, `rclone-crypt`, and `libquarkpan` in `deny.toml`.
  - Gate `keyring` (`windows-native`) under `[target.'cfg(windows)'.dependencies]` in `crates/vault-store/Cargo.toml`, with a `CredentialStore` trait and `MemoryCredentialStore` for host tests.
- **Consequences**: Smooth, header-free builds on both SteamOS host and Windows MSVC cross-target.

## ADR-003: `ui-vault` Token Export & CSS Theme Bridging

- **Status**: Accepted (M0)
- **Context**: Exporting `sty-dark-glass-tech` and `sty-lenso-glass` from `ui-vault` generates two CSS files with distinct variable namespaces (`--color-bg` / `--color-text` vs `--color-background-primary` / `--color-label-primary`), and both contain `:root` rules.
- **Decision**: Keep both exported CSS files verbatim (never hand-edit generated files) and import them in `apps/desktop/src/styles/base.css`, bridging `sty-lenso-glass` variables onto the shared semantic `--color-*` roles inside `[data-theme="light"]`.
- **Consequences**: Clean upstream re-exports, strict token usage with zero hardcoded colors in UI components, and full `prefers-reduced-motion` support.

## ADR-004: `crates/vault-crypt` Pure-Rust Crates & ASCII-Hex Random Salt

- **Status**: Accepted (M1)
- **Context**: `rclone-crypt` 0.1.5 is unmaintained and lacks streaming `Read + Seek`, and `rclone`'s `obscure` / `rclone.conf` stores `password2` (salt) as a UTF-8 string. `scrypt 0.11` validates `Params::len` to `10..=64` (for PHC string formatting) while `scrypt::scrypt()` derives exactly `output.len()` (80) bytes.
- **Decision**:
  - Implement `vault-crypt` using audited pure-Rust permissive crates (`aes 0.8`, `crypto_secretbox 0.1`, `scrypt 0.11`, `data-encoding 2`, `getrandom 0.2`, `zeroize 1`), implementing AES-256-EME (matching `rfjakob/eme` MIT) and AES-256-CTR (`rclone obscure`) directly on `aes::Aes256` to keep dependencies minimal and strictly within `deny.toml`'s 10-license whitelist.
  - Pass `Params::RECOMMENDED_LEN` (32) to `scrypt::Params::new(14, 8, 1, ...)` and supply an 80-byte zeroize-on-drop buffer to `scrypt::scrypt()`.
  - Generate random salts as 32 CSPRNG bytes encoded into 64 lowercase ASCII hex characters (256-bit entropy) so `password2` survives `rclone obscure` and `rclone.conf` UTF-8 round-trips losslessly.
  - Base32hex filename decoding accepts both lowercase and uppercase (`Translate`) while always emitting lowercase unpadded `0-9a-v` for Windows case-insensitive filesystem safety.
- **Consequences**: Verified 100% byte-for-byte bidirectional compatibility with official `rclone v1.76.1` across both `base32` and `base64` modes, with and without custom salt.

## ADR-005: Unified SQLite WAL Schema, Zero-Secret DB & `cookies_for_url` WebView Login Fallback

- **Status**: Accepted (M2)
- **Context**: Upload resume (`initial_nonce`, part `ETag`s), playback progress, and vault root metadata must survive restarts cleanly, while cookies (`__pus`, `__puus`), master password, and salt must stay isolated inside OS-protected storage (Windows Credential Manager / DPAPI). Additionally, Quark QR login may occasionally be blocked by account risk control.
- **Decision**:
  - Enable `PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;` in `vault-store` with 5 tables (`vault_profiles`, `upload_tasks`, `upload_parts`, `playback_progress`, `app_settings`) and cascade delete from `upload_tasks` to `upload_parts`.
  - Keep all secrets strictly inside `CredentialStore` (`WindowsKeyringStore` on `cfg(windows)`, `MemoryCredentialStore` on non-Windows host).
  - Manage Quark cookies deterministically via `CookieMap` (`cookie_store(false)` on `reqwest`) so `__puus` rotation via `Set-Cookie` triggers an immediate persistence hook into `CredentialStore` with redacted logging.
  - Render QR codes as `data:image/svg+xml;charset=utf-8,...` inside `<img>` instead of `innerHTML`, keeping CSP strict (`img-src 'self' data: blob:`).
  - Provide a secondary Tauri `WebviewWindow` opening `https://pan.quark.cn` and polling `cookies_for_url` for automatic cookie capture without requiring user F12 inspection.
- **Consequences**: Clean separation of metadata vs secrets, verified Mock HTTP flows on Linux, and zero-F12 fallback login compiled for Windows MSVC.

## ADR-006: O(1) Seekable Ciphertext Window Slicer & Resumable Multipart Uploads

- **Status**: Accepted (M3)
- **Context**: Quark Drive OSS multipart uploads require pre-computing ciphertext `MD5` / `SHA1` before uploading parts, and resumable uploads after restart must re-emit identical ciphertext bytes for any unfinished part without storing a full duplicate encrypted copy on disk.
- **Decision**:
  - Persist a CSPRNG 24-byte `initial_nonce` in SQLite `upload_tasks` at enqueue time so every chunk ciphertext is deterministic across retries and restarts.
  - Stream plaintext through `EncryptingReader` in constant ~256 KiB RAM to compute ciphertext `MD5` / `SHA1` (`compute_encrypted_hashes`).
  - Slice arbitrary unaligned multipart windows (`read_ciphertext_window`) via O(1) file seek + per-chunk `encrypt_chunk`, ensuring zero temporary encrypted files on disk.
  - Propagate `x-oss-hash-ctx` from part N to part N+1 when returned by OSS, accept HTTP `200`/`203` on `CompleteMultipartUpload`, persist every part `ETag` immediately to SQLite, and retry transient failures with exponential backoff while never retrying `401 Unauthorized`.
  - Never auto-delete local source files.
- **Consequences**: Safe, resumable, zero-temp-disk encrypted uploads for arbitrarily large videos, verified end-to-end against a Mock OSS server.

## ADR-007: Dual-Layer Ciphertext-Only L1/L2 Cache & Seek-Preemptable Prefetching

- **Status**: Accepted (M4)
- **Context**: Smooth 4K video playback and instant seeking over encrypted cloud storage require bounded RAM (`< 150 MB` Rust backend), aggressive sequential prefetching, immediate cancellation when seeking far ahead/behind, and strict zero-plaintext-on-disk guarantees.
- **Decision**:
  - Bind `axum` exclusively to `127.0.0.1:0` with a per-launch 256-bit CSPRNG token (`/stream/{token}/{fid}`) verified in constant time; never log tokens or full stream URLs.
  - Store **only** raw encrypted ciphertext chunks (`<= 65_552 B`) and 32-byte encrypted file headers (`hdr.enc`) in both L1 memory LRU (`64 MiB` default) and L2 disk LRU (`512 MiB` default, SHA-1 hashed `fid` subdirectories, atomic `.tmp` + `rename`, optional `clear_on_exit`). Plaintext exists exclusively inside transient bounded HTTP stream buffers.
  - Coalesce upstream CDN Range fetches into contiguous `32`-chunk batches (`~2 MiB`) and cache Quark PC download links for 10 minutes with one automatic refresh on HTTP `401`/`403`/`410`.
  - Preempt stale background prefetch tasks immediately via per-`fid` `CancellationToken` whenever a non-sequential seek occurs.
  - Stream decrypted slices through a bounded `mpsc::channel(4)` using `futures-core` (`Stream`) and RAII active-stream guards so client disconnects terminate decryption promptly.
- **Consequences**: Verified byte-exact HTTP 206 Ranges, seek preemption, L2 LRU eviction, zero plaintext video magic bytes (`ftyp`/`EBML`) on disk, and loopback decryption speed `>= 10 MB/s` against a local Mock CDN. Live Quark SVIP `>= 10 MB/s` streaming remains to be verified on real Windows hardware/account.

## ADR-008: Runtime Dynamic LGPL `libmpv-2.dll` FFI & Win32 Child `HWND` Composition

- **Status**: Accepted (M5)
- **Context**: Embedding hardware-accelerated 4K video decoding without triggering GPL/AGPL contagion, avoiding `bindgen`/`libclang` on Steam Deck cross-builds, and keeping core installer size `< 15 MB` require a clean dynamic linking boundary.
- **Decision**:
  - Dynamically load **non-`v3` LGPL-2.1+** `libmpv-2.dll` (from `zhongfly/mpv-winbuild`) at runtime via `libloading` using ~260 lines of self-contained `#[repr(C)]` v2 C FFI (inspired by MIT `abcdlsj/zoet`), cross-checked against `include/mpv/client.h` API v2.7.
  - Keep `Arc<libloading::Library>` alive inside `MpvApi` so `mpv_terminate_destroy` always runs before library unload.
  - Host `libmpv` inside a Win32 child `HWND` (`WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN`) placed at `HWND_BOTTOM` beneath a transparent WebView2 (`transparent: true`), keeping the center playback viewport completely transparent while rendering floating glass HUD controls on top.
  - Expose Windows screen-capture exclusion via `SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE)`, global Boss Key (`F9` / `Ctrl+Shift+B`) pausing/muting/hiding the child `HWND`, external player handoff (PotPlayer/MPV/VLC), missing-DLL guided download/selection, and `scripts/fetch-libmpv-lgpl.ps1`.
- **Consequences**: Zero GPL/LGPL static linking, compact `quarkoad.exe`, user-replaceable `libmpv-2.dll`, and clean Linux cross-compilation. Actual Win32 HWND composition, GPU hardware decode, `< 1.5s` seek latency, anti-capture behavior, and clean process teardown require Windows real-machine smoke testing.
