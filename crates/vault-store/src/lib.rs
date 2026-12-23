//! Local SQLite WAL metadata/resume store and platform credential store trait.

pub mod credentials;
pub mod db;

use thiserror::Error;

#[cfg(windows)]
pub use credentials::WindowsKeyringStore;
pub use credentials::{
    default_credential_store, CredentialStore, MemoryCredentialStore, KEY_QUARK_COOKIE,
    KEY_VAULT_PASSWORD, KEY_VAULT_SALT, SERVICE_NAME,
};
pub use db::{
    EncryptedThumbnailRecord, PlaybackProgress, UploadPartRecord, UploadTaskRecord, VaultDatabase,
    VaultProfile,
};

/// Errors returned by `vault-store`.
#[derive(Debug, Error)]
pub enum VaultStoreError {
    #[error("SQLite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("credential store error: {0}")]
    Credential(String),
    #[error("storage I/O error: {0}")]
    Io(String),
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static DB_COUNTER: AtomicU64 = AtomicU64::new(0);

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
    fn file_backed_wal_persists_crud_and_cascades_parts() {
        let id = DB_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("quarkoad-store-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let db_path = dir.join("vault.db");

        {
            let db = VaultDatabase::open(&db_path).expect("open wal db");
            assert_eq!(db.journal_mode().expect("journal mode"), "wal");

            let profile = VaultProfile {
                vault_root_fid: "fid-root".to_owned(),
                vault_root_name: "VaultEnc".to_owned(),
                filename_encoding: "base32".to_owned(),
                has_custom_salt: true,
                updated_at: 100,
            };
            db.save_vault_profile(&profile).expect("save profile");
            assert_eq!(db.get_vault_profile().expect("get profile"), Some(profile));

            let task = UploadTaskRecord {
                id: "task-1".to_owned(),
                local_path: "/video.mp4".to_owned(),
                remote_parent_fid: "fid-root".to_owned(),
                remote_encrypted_name: "abc".to_owned(),
                display_name: "video.mp4".to_owned(),
                plaintext_size: 1024,
                ciphertext_size: 1072,
                initial_nonce_hex: "00".repeat(24),
                task_id: Some("t1".to_owned()),
                upload_id: Some("u1".to_owned()),
                bucket: Some("b1".to_owned()),
                obj_key: Some("k1".to_owned()),
                auth_info: None,
                callback_json: None,
                part_size: 4_194_304,
                state: "running".to_owned(),
                uploaded_bytes: 512,
                error_message: None,
                created_at: 10,
                updated_at: 20,
            };
            db.upsert_upload_task(&task).expect("upsert task");
            db.save_upload_part(&UploadPartRecord {
                task_local_id: "task-1".to_owned(),
                part_number: 1,
                etag: "\"etag1\"".to_owned(),
                byte_len: 512,
            })
            .expect("save part");
            // Re-upserting the task must NOT cascade-delete saved upload_parts.
            let mut updated_task = task.clone();
            updated_task.uploaded_bytes = 512;
            updated_task.updated_at = 25;
            db.upsert_upload_task(&updated_task)
                .expect("upsert must preserve parts");
            assert_eq!(
                db.list_upload_parts("task-1")
                    .expect("parts preserved")
                    .len(),
                1
            );
            db.update_upload_task_state("task-1", "paused", 512, None, 30)
                .expect("update state");
            db.save_playback_progress(&PlaybackProgress {
                fid: "vid-1".to_owned(),
                position_secs: 42.5,
                duration_secs: 120.0,
                updated_at: 50,
            })
            .expect("save progress");
            db.set_setting("theme", "dark").expect("set setting");
        }

        // Re-open and verify persistence + cascade delete
        {
            let db = VaultDatabase::open(&db_path).expect("reopen wal db");
            let tasks = db.list_upload_tasks().expect("list tasks");
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].state, "paused");
            assert_eq!(db.list_upload_parts("task-1").expect("parts").len(), 1);
            assert_eq!(
                db.get_playback_progress("vid-1")
                    .expect("progress")
                    .unwrap()
                    .position_secs,
                42.5
            );
            assert_eq!(
                db.get_setting("theme").expect("setting"),
                Some("dark".to_owned())
            );

            db.delete_upload_task("task-1").expect("delete task");
            assert!(db.get_upload_task("task-1").expect("gone").is_none());
            assert!(db.list_upload_parts("task-1").expect("cascaded").is_empty());
            db.clear_vault_profile().expect("clear profile");
            assert!(db.get_vault_profile().expect("cleared").is_none());
        }

        let _ = fs::remove_dir_all(&dir);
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
