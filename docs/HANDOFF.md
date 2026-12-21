# Handoff Guide

## Current Status: M1 Complete (Awaiting Review & Tag `v0.1.0-m1`)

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
  - Toolchain binaries & `zig cc` linking against glibc `2.41`.
  - Host Rust workspace checks (`cargo tree`, `cargo deny check licenses bans`, `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test -- --test-threads=2`).
  - Frontend `tsc --noEmit` and `vite build`.
  - Cross-compilation of `quarkoad.exe` for `x86_64-pc-windows-msvc` (PE32+ header check).
- **NOT Yet Verified on Real Windows 10/11 Hardware**:
  - Launching `quarkoad.exe` on Windows, WebView2 runtime rendering, transparent window composition, DPI scaling, and icon appearance.
  - Windows Credential Manager / DPAPI `keyring` backend (lands in M2).
  - Win32 HWND + `libmpv-2.dll` hardware decoding, seeking, anti-capture, and idle/4K memory budgets (lands in M5).
  - Real Quark Drive API authentication / upload / download (lands in M2–M4).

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

### Next Steps (Milestone M2)
- Implement `crates/vault-store` (SQLite WAL metadata + upload resume schema + Windows DPAPI `keyring` backend under `cfg(windows)`).
- Implement `crates/quark-client` (QR login SVG generation, `getServiceTicketByQrcodeToken` polling, cookie rotation `__puus`, SVIP/quota query, `/VaultEnc` directory browsing) with Mock HTTP unit tests.
- Add `apps/desktop` login modal & WebView `cookies_for_url` fallback + library browser UI.
