//! Emergency recovery export (`rclone.conf` and Chinese offline guide).

use crate::error::VaultCryptError;
use crate::filename::FilenameEncoding;
use crate::obscure::obscure;

/// Exports a standard `rclone.conf` crypt section using `rclone obscure` for credentials.
pub fn export_rclone_conf(
    remote_name: &str,
    upstream_remote: &str,
    password: &str,
    salt: Option<&str>,
    encoding: FilenameEncoding,
) -> Result<String, VaultCryptError> {
    if remote_name.is_empty()
        || remote_name.contains(['[', ']', '\r', '\n'])
        || remote_name.trim() != remote_name
    {
        return Err(VaultCryptError::InvalidConfigField("remote_name"));
    }
    if upstream_remote.is_empty() || upstream_remote.contains(['\r', '\n']) {
        return Err(VaultCryptError::InvalidConfigField("upstream_remote"));
    }
    if password.is_empty() {
        return Err(VaultCryptError::EmptyPassword);
    }

    let obs_password = obscure(password)?;
    let mut conf = format!(
        "[{remote_name}]\n\
type = crypt\n\
remote = {upstream_remote}\n\
filename_encryption = standard\n\
directory_name_encryption = true\n\
filename_encoding = {}\n\
password = {obs_password}\n",
        encoding.rclone_name()
    );

    if let Some(s) = salt {
        if !s.is_empty() {
            let obs_salt = obscure(s)?;
            conf.push_str(&format!("password2 = {obs_salt}\n"));
        }
    }

    Ok(conf)
}

/// Generates a plain-Chinese offline disaster recovery guide for decrypting files via `rclone`.
pub fn export_recovery_guide_zh(remote_name: &str, encoding: FilenameEncoding) -> String {
    format!(
        "# Quarkoad 离线应急恢复说明书\n\n\
重要提示：请将导出的 `rclone.conf` 与本说明书保存在安全位置（例如离线 U 盘或加密密码库），\
切勿上传至公开仓库或发送给他人。\n\n\
## 1. 加密参数摘要\n\
- 兼容协议：`rclone crypt`（XSalsa20-Poly1305 文件分块 + AES-256-EME 文件名加密）\n\
- 文件名模式：`standard`（含目录名加密）\n\
- 文件名编码：`{}`\n\
- 配置文件节点：`[{remote_name}]`\n\n\
## 2. 不依赖 Quarkoad 的解密步骤\n\
1. 从官方地址下载并安装 `rclone`：https://rclone.org/downloads/\n\
2. 将夸克网盘中加密目录（如 `/VaultEnc`）下载到本地目录（例如 `D:\\VaultEnc`）。\n\
3. 将 `rclone.conf` 中 `remote = ...` 修改为上述本地加密目录路径（例如 `remote = D:\\VaultEnc`）。\n\
4. 运行以下命令查看解密后的文件列表：\n\
   ```text\n\
   rclone --config rclone.conf ls {remote_name}:\n\
   ```\n\
5. 运行以下命令将全部文件解密导出到本地目录：\n\
   ```text\n\
   rclone --config rclone.conf copy {remote_name}: D:\\RestoredVideos --progress\n\
   ```\n\n\
注：即使 Quarkoad 停止维护，只要保存好主密码与盐（即 `rclone.conf` 中的 `password` 与 `password2`），\
您仍可通过任意版本的官方 `rclone` 无损恢复全部数据。\n",
        encoding.rclone_name()
    )
}
