# Third-Party Notices

## Project License & Disclaimer

**Quarkoad** is licensed under either of:

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT License ([LICENSE-MIT](LICENSE-MIT))

at your option.

> **Unofficial Notice**: Quarkoad 为非官方第三方开源加密工具，与夸克网盘及阿里巴巴集团无任何隶属、授权或合作关系。

## Reference Projects & Specifications

The following open-source projects were consulted strictly within their permissive licenses for protocol specification, interoperability verification, and architectural reference. No copyleft (GPL/AGPL/SSPL/BUSL) code is incorporated.

| Project | License | Usage |
| :--- | :--- | :--- |
| [rclone/rclone](https://github.com/rclone/rclone) | MIT | `rclone crypt` byte-level format specification, `obscure` specification, and bidirectional CLI interoperability tests |
| [rfjakob/eme](https://github.com/rfjakob/eme) | MIT | AES-256-EME wide-block cipher algorithm specification (as used by `rclone crypt`) |
| [lich0821/QuarkPan](https://github.com/lich0821/QuarkPan) | MIT | Quark QR login, PC download endpoint, and OSS multipart upload flow reference |
| [ihmily/QuarkPanTool](https://github.com/ihmily/QuarkPanTool) | Apache-2.0 | Auxiliary Quark Drive API protocol reference |
| [abcdlsj/zoet](https://github.com/abcdlsj/zoet) | MIT | Tauri v2 + SolidJS 1.9 + minimal self-contained `libmpv` v2 C FFI and transparent WebView composition architectural reference |

## Design Tokens (`ui-vault`)

Exported read-only from [Ceph-learner/ui-vault](https://github.com/Ceph-learner/ui-vault):

| Entry ID | License | Output File |
| :--- | :--- | :--- |
| `sty-dark-glass-tech` | Apache-2.0 | `apps/desktop/src/styles/theme-dark.css` |
| `sty-lenso-glass` | MIT | `apps/desktop/src/styles/theme-light.css` |

Blacklisted non-OSI / unverified entries (`react-bits`, `command-code-wrapped`) are explicitly excluded and never imported.

## Dynamic Runtime Dependency (Not Statically Linked)

### `libmpv-2.dll` (LGPL-2.1+)

- **Source builds**: `mpv-dev-lgpl-x86_64-*.7z` (non-GPL, non-`v3` x86_64 baseline) from [zhongfly/mpv-winbuild](https://github.com/zhongfly/mpv-winbuild/releases).
- **Upstream source code**:
  - mpv: https://github.com/mpv-player/mpv
  - FFmpeg: https://ffmpeg.org/download.html
  - Build scripts: https://github.com/zhongfly/mpv-winbuild
- **Linking model**: Quarkoad loads `libmpv-2.dll` **dynamically at runtime** via `libloading`. It is never statically linked into `quarkoad.exe`, and it is not bundled into the core installer. Users may inspect, modify, or replace `libmpv-2.dll` with any ABI-compatible LGPL build of their choice.
- **License text**: GNU Lesser General Public License v2.1 or later — https://www.gnu.org/licenses/old-licenses/lgpl-2.1.html

## Rust & Frontend Dependencies

All Rust dependencies are checked automatically by `cargo deny check licenses bans` against `deny.toml`.
