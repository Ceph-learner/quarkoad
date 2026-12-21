//! Local SQLite metadata/resume store and platform credential store trait.
//!
//! Full schema and Windows DPAPI `keyring` backend land in milestone M2.

use std::collections::HashMap;
use std::sync::Mutex;

use rusqlite::Connection;
use thiserror::Error;

/// Errors returned by `vault-store`.
#[derive(Debug, Error)]
pub enum VaultStoreError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("credential store error: {0}")]
    Credential(String),
}

/// Platform-abstracted credential store (DPAPI/Credential Manager on Windows, memory backend for tests).
pub trait CredentialStore: Send + Sync {
    fn get_secret(&self, key: &str) -> Result<Option<String>, VaultStoreError>;
    fn set_secret(&self, key: &str, value: &str) -> Result<(), VaultStoreError>;
    fn delete_secret(&self, key: &str) -> Result<(), VaultStoreError>;
}

/// In-memory credential store intended for unit tests and non-Windows host development.
#[derive(Default)]
pub struct MemoryCredentialStore {
    inner: Mutex<HashMap<String, String>>,
}

impl CredentialStore for MemoryCredentialStore {
    fn get_secret(&self, key: &str) -> Result<Option<String>, VaultStoreError> {
        let guard = self
            .inner
            .lock()
            .map_err(|_| VaultStoreError::Credential("mutex poisoned".to_owned()))?;
        Ok(guard.get(key).cloned())
    }

    fn set_secret(&self, key: &str, value: &str) -> Result<(), VaultStoreError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| VaultStoreError::Credential("mutex poisoned".to_owned()))?;
        guard.insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn delete_secret(&self, key: &str) -> Result<(), VaultStoreError> {
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| VaultStoreError::Credential("mutex poisoned".to_owned()))?;
        guard.remove(key);
        Ok(())
    }
}

/// SQLite-backed store for vault metadata, upload resume state, and playback positions.
pub struct VaultDatabase {
    conn: Connection,
}

impl VaultDatabase {
    /// Opens an in-memory SQLite database and initializes the base metadata table.
    pub fn open_in_memory() -> Result<Self, VaultStoreError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );",
        )?;
        tracing::debug!("opened in-memory vault database");
        Ok(Self { conn })
    }

    /// Queries the active SQLite journal mode.
    pub fn journal_mode(&self) -> Result<String, VaultStoreError> {
        let mode: String = self
            .conn
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))?;
        Ok(mode)
    }

    /// Checks whether the base metadata table exists.
    pub fn has_schema_meta_table(&self) -> Result<bool, VaultStoreError> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'schema_meta';",
            [],
            |row| row.get(0),
        )?;
        Ok(count == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_sqlite_opens_and_initializes_schema() {
        let db = VaultDatabase::open_in_memory().expect("in-memory sqlite should open");
        assert!(db
            .has_schema_meta_table()
            .expect("schema check should succeed"));
        assert!(!db
            .journal_mode()
            .expect("journal mode query should succeed")
            .is_empty());
    }

    #[test]
    fn memory_credential_store_round_trip() {
        let store = MemoryCredentialStore::default();
        assert_eq!(store.get_secret("k").expect("get"), None);
        store.set_secret("k", "v").expect("set");
        assert_eq!(store.get_secret("k").expect("get"), Some("v".to_owned()));
        store.delete_secret("k").expect("delete");
        assert_eq!(store.get_secret("k").expect("get"), None);
    }
}
