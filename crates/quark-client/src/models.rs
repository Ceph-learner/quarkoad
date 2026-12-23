//! Tolerant data models for Quark Drive HTTP API responses.

use serde::{Deserialize, Deserializer, Serialize};

/// Active QR code login session with locally rendered SVG markup.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QrLoginSession {
    pub token: String,
    pub qr_url: String,
    pub qr_svg: String,
}

/// Result of polling `getServiceTicketByQrcodeToken`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum QrPollStatus {
    Waiting,
    Confirmed { service_ticket: String },
    Expired,
}

/// Basic Quark account metadata returned by `/account/info`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub nickname: String,
    pub avatar_uri: Option<String>,
    pub mobilekps: Option<String>,
}

/// Quark membership tier and storage capacity info.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberInfo {
    pub member_type: String,
    pub is_vip: bool,
    pub is_svip: bool,
    pub use_capacity: u64,
    pub total_capacity: u64,
    pub exp_at: Option<i64>,
}

/// Raw encrypted remote entry as reported by Quark Drive.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteItem {
    pub fid: String,
    pub file_name: String,
    pub pdir_fid: String,
    pub size: u64,
    pub is_dir: bool,
    pub updated_at: i64,
    pub format_type: Option<String>,
}

/// Paginated remote directory listing.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileListPage {
    pub items: Vec<RemoteItem>,
    pub total: u64,
}

/// Remote entry after attempting `rclone crypt` filename decryption and plaintext size computation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecryptedEntry {
    pub fid: String,
    pub pdir_fid: String,
    pub encrypted_name: String,
    pub display_name: String,
    pub is_dir: bool,
    pub encrypted_valid: bool,
    pub ciphertext_size: u64,
    pub plaintext_size: u64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_issue: Option<String>,
}

/// Cached PC high-speed download link for a remote file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadLink {
    pub fid: String,
    pub file_name: String,
    pub download_url: String,
    pub size: u64,
    pub md5: Option<String>,
    pub fetched_at_epoch_secs: u64,
}

/// Response payload from `POST /1/clouddrive/file/upload/pre`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadPreResponse {
    pub task_id: String,
    pub upload_id: String,
    pub bucket: String,
    pub obj_key: String,
    pub auth_info: String,
    pub upload_url: String,
    pub callback_json: String,
    pub part_size: u64,
    pub finish: bool,
    pub fid: Option<String>,
}

/// Response payload from `POST /1/clouddrive/file/update/hash`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadHashResponse {
    pub finish: bool,
    pub fid: Option<String>,
}

/// Response payload from OSS part PUT.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OssPartResult {
    pub etag: String,
    pub next_hash_ctx: Option<String>,
}

/// Parses an optional JSON integer that might arrive as number, float, string, or null.
pub(crate) fn deserialize_opt_u64<'de, D>(deserializer: D) -> Result<Option<u64>, D::Error>
where
    D: Deserializer<'de>,
{
    let val: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    Ok(val.and_then(|v| match v {
        serde_json::Value::Number(n) => n.as_u64().or_else(|| n.as_i64().map(|x| x.max(0) as u64)),
        serde_json::Value::String(s) => s.trim().parse::<u64>().ok(),
        _ => None,
    }))
}

/// Parses an optional JSON signed integer that might arrive as number, string, or null.
pub(crate) fn deserialize_opt_i64<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: Deserializer<'de>,
{
    let val: Option<serde_json::Value> = Option::deserialize(deserializer)?;
    Ok(val.and_then(|v| match v {
        serde_json::Value::Number(n) => n.as_i64().or_else(|| n.as_u64().map(|x| x as i64)),
        serde_json::Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }))
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawMemberData {
    #[serde(default)]
    pub member_type: Option<String>,
    #[serde(default)]
    pub member_status: Option<serde_json::Value>,
    #[serde(default, deserialize_with = "deserialize_opt_u64")]
    pub use_capacity: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_u64")]
    pub total_capacity: Option<u64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub exp_at: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct RawFileItem {
    #[serde(default)]
    pub fid: Option<String>,
    #[serde(default)]
    pub file_name: Option<String>,
    #[serde(default)]
    pub pdir_fid: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_u64")]
    pub size: Option<u64>,
    #[serde(default)]
    pub dir: Option<bool>,
    #[serde(default)]
    pub file: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub updated_at: Option<i64>,
    #[serde(default, deserialize_with = "deserialize_opt_i64")]
    pub l_updated_at: Option<i64>,
    #[serde(default)]
    pub format_type: Option<String>,
}

impl RawFileItem {
    pub(crate) fn into_remote_item(self) -> Option<RemoteItem> {
        let fid = self.fid?;
        let file_name = self.file_name.unwrap_or_default();
        let is_dir = self.dir.unwrap_or_else(|| !self.file.unwrap_or(true));
        Some(RemoteItem {
            fid,
            file_name,
            pdir_fid: self.pdir_fid.unwrap_or_else(|| "0".to_owned()),
            size: self.size.unwrap_or(0),
            is_dir,
            updated_at: self.updated_at.or(self.l_updated_at).unwrap_or(0),
            format_type: self.format_type,
        })
    }
}
