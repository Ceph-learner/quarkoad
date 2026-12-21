# Quarkoad

> **非官方声明**：Quarkoad 为非官方第三方开源加密工具，与夸克网盘及阿里巴巴集团无任何隶属、授权或合作关系。

Quarkoad is an open-source, low-memory desktop client (Windows 10/11 `x86_64` first, built with Rust + Tauri v2 + SolidJS 1.9 + dynamic LGPL `libmpv-2.dll`) that streams locally encrypted videos (`rclone crypt` compatible) to Quark Drive and decrypts them on demand for smooth hardware-accelerated playback.

## Milestones & Status

- **M0 (In Progress)**: User-space Steam Deck cross-compile toolchain, Cargo Workspace, license compliance gates, `ui-vault` design tokens, and empty-shell `quarkoad.exe` cross-compile.
- **M1**: `crates/vault-crypt` — 100% `rclone crypt` compatibility (`XSalsa20-Poly1305`, `scrypt`, `AES-256-EME`, `rclone obscure`).
- **M2**: `crates/vault-store` + `crates/quark-client` — QR login, WebView cookie fallback, DPAPI credential storage, directory browsing.
- **M3**: `crates/transfer-manager` — Zero-temp-disk streaming encrypted multipart upload with resumable ETags.
- **M4**: `crates/stream-proxy` — Loopback-only HTTP 206 decrypting gateway with L1 memory & L2 ciphertext-only LRU disk cache.
- **M5**: `crates/player-engine` — Dynamic LGPL `libmpv-2.dll` player with Win32 HWND composition and privacy enhancements.
- **M6**: Recovery export wizard, portable zip packaging, full notices, and release hardening.

## Building from Steam Deck (Cross-Compile to Windows `x86_64`)

```bash
source scripts/env.sh
cargo deny check licenses bans
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test -- --test-threads=2
pnpm --dir apps/desktop run build
pnpm --dir apps/desktop tauri build --runner cargo-xwin --target x86_64-pc-windows-msvc --no-bundle
```

## License

Dual-licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for attributions and the LGPL-2.1+ dynamic linking notice for `libmpv-2.dll`.
