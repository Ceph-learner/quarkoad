# Changelog

All notable changes to Quarkoad will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.0-m1] - Unreleased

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
