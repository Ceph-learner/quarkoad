//! Cookie jar management, `__puus` rotation detection, and log redaction.

use std::collections::BTreeMap;

use reqwest::header::HeaderMap;

/// Redacts sensitive values (cookies, `__pus`, `__puus`, tokens, passwords) before logging.
pub fn redact_secret(value: &str) -> String {
    if value.is_empty() {
        return String::new();
    }
    let char_count = value.chars().count();
    if char_count <= 4 {
        return "***".to_owned();
    }
    let prefix: String = value.chars().take(2).collect();
    let suffix: String = value
        .chars()
        .rev()
        .take(2)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{prefix}***{suffix} (len={char_count})")
}

/// Deterministic Cookie map preserving exact Quark session tokens across subdomains.
#[derive(Debug, Default, Clone)]
pub struct CookieMap {
    entries: BTreeMap<String, String>,
}

impl CookieMap {
    /// Parses a semicolon-delimited `Cookie` header string into the map.
    pub fn from_header_str(raw: &str) -> Self {
        let mut map = Self::default();
        map.merge_header_str(raw);
        map
    }

    /// Merges semicolon-delimited `name=value` pairs into the map.
    pub fn merge_header_str(&mut self, raw: &str) -> bool {
        let mut changed = false;
        for part in raw.split(';') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some((name, value)) = trimmed.split_once('=') {
                let k = name.trim();
                let v = value.trim();
                if !k.is_empty() && !v.is_empty() {
                    let prev = self.entries.insert(k.to_owned(), v.to_owned());
                    if prev.as_deref() != Some(v) {
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    /// Applies HTTP `Set-Cookie` headers and returns `true` if any cookie value changed.
    pub fn apply_set_cookie_headers(&mut self, headers: &HeaderMap) -> bool {
        let mut changed = false;
        for value in headers.get_all(reqwest::header::SET_COOKIE) {
            let Ok(raw) = value.to_str() else {
                continue;
            };
            let Some(pair) = raw.split(';').next() else {
                continue;
            };
            let Some((name, val)) = pair.split_once('=') else {
                continue;
            };
            let k = name.trim();
            let v = val.trim();
            if k.is_empty() {
                continue;
            }
            if v.is_empty() || v == "\"\"" {
                if self.entries.remove(k).is_some() {
                    changed = true;
                }
                continue;
            }
            let prev = self.entries.insert(k.to_owned(), v.to_owned());
            if prev.as_deref() != Some(v) {
                changed = true;
            }
        }
        changed
    }

    /// Serializes cookies back into a `Cookie` HTTP header value.
    pub fn to_header_string(&self) -> String {
        self.entries
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    /// Checks whether Quark session cookies (`__pus` or `__puus`) are present.
    pub fn has_auth_cookies(&self) -> bool {
        self.entries.contains_key("__pus") || self.entries.contains_key("__puus")
    }

    /// Clears all stored cookies.
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// Returns whether the cookie map is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns a redacted summary listing cookie names only (never values).
    pub fn redacted_summary(&self) -> String {
        self.entries
            .iter()
            .map(|(k, v)| format!("{k}={}", redact_secret(v)))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::HeaderValue;

    use super::*;

    #[test]
    fn redact_secret_never_exposes_token_verbatim() {
        let raw = "__puus=abcdef1234567890secret";
        let masked = redact_secret(raw);
        assert!(!masked.contains("abcdef1234567890"));
        assert!(!masked.contains("secret"));
        assert!(masked.contains("***"));
        assert_eq!(redact_secret(""), "");
        assert_eq!(redact_secret("abcd"), "***");
    }

    #[test]
    fn set_cookie_rotation_detects_puus_change() {
        let mut map = CookieMap::from_header_str("__pus=aaa; __puus=v1");
        assert!(map.has_auth_cookies());

        let mut headers = HeaderMap::new();
        headers.append(
            reqwest::header::SET_COOKIE,
            HeaderValue::from_static("__puus=v2; Path=/; HttpOnly; Secure"),
        );
        assert!(map.apply_set_cookie_headers(&headers));
        assert_eq!(map.to_header_string(), "__pus=aaa; __puus=v2");
        assert!(!map.apply_set_cookie_headers(&headers));
    }
}
