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
