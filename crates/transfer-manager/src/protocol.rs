//! OSS multipart upload XML formatting, canonical signing metadata, and retry policy.

use std::time::{Duration, SystemTime};

use md5::{Digest as _, Md5};
use quark_client::OSS_USER_AGENT;

/// Exponential backoff retry configuration for transient upload failures.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base_delay_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 4,
            base_delay_ms: 1_000,
        }
    }
}

impl RetryPolicy {
    /// Returns the backoff delay for a 0-indexed retry attempt (`base * 2^attempt`).
    pub fn delay_for_attempt(self, attempt: u32) -> Duration {
        let factor = 1u64.checked_shl(attempt.min(10)).unwrap_or(1024);
        Duration::from_millis(self.base_delay_ms.saturating_mul(factor))
    }
}

/// Formats the current UTC timestamp in RFC 1123 GMT format for `x-oss-date`.
pub fn format_oss_date(now: SystemTime) -> String {
    httpdate::fmt_http_date(now)
}

/// Computes base64-encoded MD5 digest for the `Content-MD5` header.
pub fn content_md5_base64(bytes: &[u8]) -> String {
    let digest = Md5::digest(bytes);
    data_encoding::BASE64.encode(&digest)
}

/// Builds the canonical OSS PUT auth metadata string passed to `/file/upload/auth`.
pub fn build_put_auth_meta(
    bucket: &str,
    obj_key: &str,
    part_number: u32,
    upload_id: &str,
    date_rfc1123: &str,
    hash_ctx: Option<&str>,
) -> String {
    let key = obj_key.trim_start_matches('/');
    let hash_line = match hash_ctx.filter(|s| !s.is_empty()) {
        Some(ctx) => format!("x-oss-hash-ctx:{ctx}\n"),
        None => String::new(),
    };
    format!(
        "PUT\n\napplication/octet-stream\n{date_rfc1123}\n\
x-oss-date:{date_rfc1123}\n{hash_line}x-oss-user-agent:{OSS_USER_AGENT}\n\
/{bucket}/{key}?partNumber={part_number}&uploadId={upload_id}"
    )
}

/// Builds the canonical OSS `CompleteMultipartUpload` POST auth metadata string.
pub fn build_complete_auth_meta(
    bucket: &str,
    obj_key: &str,
    upload_id: &str,
    content_md5_b64: &str,
    callback_b64: &str,
    date_rfc1123: &str,
) -> String {
    let key = obj_key.trim_start_matches('/');
    let callback_line = if callback_b64.is_empty() {
        String::new()
    } else {
        format!("x-oss-callback:{callback_b64}\n")
    };
    format!(
        "POST\n{content_md5_b64}\napplication/xml\n{date_rfc1123}\n\
{callback_line}x-oss-date:{date_rfc1123}\nx-oss-user-agent:{OSS_USER_AGENT}\n\
/{bucket}/{key}?uploadId={upload_id}"
    )
}

/// Builds a sorted Alibaba OSS `CompleteMultipartUpload` XML document.
pub fn build_complete_multipart_xml(parts: &[(u32, String)]) -> String {
    let mut sorted = parts.to_vec();
    sorted.sort_by_key(|(num, _)| *num);

    let mut xml = String::from("<CompleteMultipartUpload>");
    for (num, etag) in sorted {
        let escaped = escape_xml(&etag);
        xml.push_str(&format!(
            "<Part><PartNumber>{num}</PartNumber><ETag>{escaped}</ETag></Part>"
        ));
    }
    xml.push_str("</CompleteMultipartUpload>");
    xml
}

fn escape_xml(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_xml_sorts_parts_and_preserves_etag() {
        let xml = build_complete_multipart_xml(&[
            (2, "\"etag-b\"".to_owned()),
            (1, "\"etag-a\"".to_owned()),
        ]);
        assert_eq!(
            xml,
            "<CompleteMultipartUpload><Part><PartNumber>1</PartNumber><ETag>\"etag-a\"</ETag></Part><Part><PartNumber>2</PartNumber><ETag>\"etag-b\"</ETag></Part></CompleteMultipartUpload>"
        );
    }

    #[test]
    fn put_auth_meta_orders_oss_headers_alphabetically() {
        let meta = build_put_auth_meta(
            "bkt",
            "/dir/obj",
            2,
            "uid",
            "Mon, 21 Dec 2026 08:00:00 GMT",
            Some("ctx123"),
        );
        assert!(meta.contains("x-oss-date:Mon, 21 Dec 2026 08:00:00 GMT\n"));
        assert!(meta.contains("x-oss-hash-ctx:ctx123\n"));
        assert!(meta.contains(&format!("x-oss-user-agent:{OSS_USER_AGENT}\n")));
        let date_pos = meta.find("x-oss-date:").unwrap();
        let hash_pos = meta.find("x-oss-hash-ctx:").unwrap();
        let ua_pos = meta.find("x-oss-user-agent:").unwrap();
        assert!(hash_pos > date_pos);
        assert!(ua_pos > hash_pos);
        assert!(meta.ends_with("/bkt/dir/obj?partNumber=2&uploadId=uid"));
    }

    #[test]
    fn complete_auth_meta_orders_oss_headers_alphabetically() {
        let meta = build_complete_auth_meta(
            "bkt",
            "/dir/obj",
            "uid",
            "md5==",
            "cb==",
            "Mon, 21 Dec 2026 08:00:00 GMT",
        );
        let cb_pos = meta.find("x-oss-callback:").unwrap();
        let date_pos = meta.find("x-oss-date:").unwrap();
        let ua_pos = meta.find("x-oss-user-agent:").unwrap();
        assert!(date_pos > cb_pos);
        assert!(ua_pos > date_pos);
        assert!(meta.ends_with("/bkt/dir/obj?uploadId=uid"));
    }

    #[test]
    fn backoff_doubles_exponentially() {
        let policy = RetryPolicy {
            max_retries: 4,
            base_delay_ms: 100,
        };
        assert_eq!(policy.delay_for_attempt(0), Duration::from_millis(100));
        assert_eq!(policy.delay_for_attempt(1), Duration::from_millis(200));
        assert_eq!(policy.delay_for_attempt(2), Duration::from_millis(400));
        assert_eq!(policy.delay_for_attempt(3), Duration::from_millis(800));
    }
}
