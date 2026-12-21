# Quarkoad

> **非官方声明**：Quarkoad 为非官方第三方开源加密工具，与夸克网盘及阿里巴巴集团无任何隶属、授权或合作关系。

Quarkoad 是一款面向个人隐私影音备份的开源低内存桌面客户端（Windows 10/11 `x86_64` 首发）。基于 **Rust + Tauri v2 + SolidJS 1.9 + 动态加载 LGPL `libmpv-2.dll`** 构建，将本地视频实时流式加密后上传至夸克网盘（云端仅看到乱码文件名与密文块），并支持在线流畅解密观看与任意拖进度条。

## 核心特性

- **100% 兼容 `rclone crypt`**：采用 `scrypt(N=16384, r=8, p=1, dkLen=80)` + `XSalsa20-Poly1305`（64 KiB 分块）+ `AES-256-EME` 文件名/目录名加密（支持 `base32hex` 默认与 `base64url` 兼容），与官方 `rclone v1.76.1` 双向互通测试通过。
- **零 F12 双通道登录**：内置本地生成 SVG 二维码扫码登录，并提供内嵌受控 WebView 网页登录备用通道（`cookies_for_url` 自动抓取并写入系统凭据管理器 / DPAPI）。
- **零等大临时盘流式加密上传**：持久化 `initial_nonce` 与每个分片 `ETag`（及 `x-oss-hash-ctx`），支持断点续传、指数退避重试与可选首尾/全量校验，**绝不自动删除本地源文件**。
- **回环解密流网关与双层密文缓存**：仅绑定 `127.0.0.1:<随机端口>` 与一次性 256-bit 路径令牌；L1 内存（默认 `64 MiB`）与 L2 磁盘 LRU（默认 `512 MiB`，支持退出自动清空）**强制只存放未解密密文块**，磁盘绝不残留明文视频。
- **动态 LGPL `libmpv-2.dll` 硬解播放器与隐私增强**：通过 `libloading` 运行时动态加载（免静态链接、可自由替换），支持 `0.25x–4.0x` 倍速、长按 `→` 临时 `2.0x`、音轨/字幕切换、A-B 循环、断点续播、一键唤起外部播放器（PotPlayer / MPV / VLC）、老板键（`F9` / `Ctrl+Shift+B`）及 Windows 防截屏开关（`WDA_EXCLUDEFROMCAPTURE`）。
- **离线应急恢复导出**：软件内一键导出标准 `rclone.conf` 与中文离线恢复说明书，即使脱离 Quarkoad 也能使用任意官方 `rclone` 无损解密全部数据。

## Windows 便携版快速上手

1. 解压 `Quarkoad-v0.1.0-windows-x64-portable.zip` 到任意英文或中文文件夹（确保 `quarkoad.exe` 与 `libmpv-2.dll` 在同一目录）。
2. 双击运行 **`quarkoad.exe`**（若系统提示缺少 WebView2 Runtime，可从微软官网免费安装）。
3. 点击 **扫码 / 网页登录** 登录夸克网盘（推荐开启 SVIP 以获得高速 PC 下载链路）。
4. 点击 **设置 / 解锁保险库** 设置主密码并生成随机盐；**请务必点击「导出恢复包」将 `rclone.conf` 保存到安全离线位置！**
5. 拖入本地视频即可实时加密上传；在 **媒体库** 中点击加密视频的 **播放** 即可在线硬解观看。

> 若您自行下载了核心安装包而缺少 `libmpv-2.dll`，可在软件弹窗中一键下载，或运行随包附带的 `fetch-libmpv-lgpl.ps1`。

## 脱离 Quarkoad 的应急恢复（`rclone`）

1. 下载并安装官方 [`rclone`](https://rclone.org/downloads/)。
2. 将夸克网盘里的加密目录（如 `/VaultEnc`）下载到本地，例如 `D:\VaultEnc`。
3. 打开导出的 `rclone.conf`，把 `remote = ...` 改为上述本地加密目录路径。
4. 执行：
   ```text
   rclone --config rclone.conf copy quarkoad_vault: D:\RestoredVideos --progress
   ```

## 从源码构建（Steam Deck / Linux 交叉编译至 Windows `x86_64`）

```bash
source scripts/env.sh
cargo deny check licenses bans
cargo fmt --all -- --check
cargo clippy --all-targets -- -D warnings
cargo test -- --test-threads=2
pnpm --dir apps/desktop run typecheck
pnpm --dir apps/desktop run build
bash scripts/package-portable-zip.sh
```

最终便携包输出路径：`dist/Quarkoad-v0.1.0-windows-x64-portable.zip`。

Windows 安装向导（NSIS）也可通过 GitHub Actions 工作流 `.github/workflows/release-windows.yml` 在 `windows-latest` 自动构建。

## 开源协议与 LGPL 声明

本项目源码采用以下双协议开源（任选其一）：

- Apache License, Version 2.0（[LICENSE-APACHE](LICENSE-APACHE)）
- MIT License（[LICENSE-MIT](LICENSE-MIT)）

动态加载的 `libmpv-2.dll` 遵循 **LGPL-2.1+**（取自 [`zhongfly/mpv-winbuild`](https://github.com/zhongfly/mpv-winbuild) 非 `v3` 构建），不与 `quarkoad.exe` 静态链接，用户可随时自由替换。完整第三方开源署名与上游源码地址见 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
