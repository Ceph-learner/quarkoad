//! SQLite WAL database for vault metadata, resumable uploads, playback progress, and settings.
//!
//! No cookies, passwords, salts, or plaintext media ever enter this database.

use std::fs;
use std::path::Path;

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

use crate::VaultStoreError;

const SCHEMA_VERSION: &str = "1";

/// Non-secret vault profile metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultProfile {
    pub vault_root_fid: String,
    pub vault_root_name: String,
    pub filename_encoding: String,
    pub has_custom_salt: bool,
    pub updated_at: i64,
}

/// Persisted upload task state supporting zero-temp-disk deterministic resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadTaskRecord {
    pub id: String,
    pub local_path: String,
    pub remote_parent_fid: String,
    pub remote_encrypted_name: String,
    pub display_name: String,
    pub plaintext_size: u64,
    pub ciphertext_size: u64,
    pub initial_nonce_hex: String,
    pub task_id: Option<String>,
    pub upload_id: Option<String>,
    pub bucket: Option<String>,
    pub obj_key: Option<String>,
    pub auth_info: Option<String>,
    pub callback_json: Option<String>,
    pub part_size: u64,
    pub state: String,
    pub uploaded_bytes: u64,
    pub error_message: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// Persisted OSS multipart `ETag` record for resumable uploads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadPartRecord {
    pub task_local_id: String,
    pub part_number: u32,
    pub etag: String,
    pub byte_len: u64,
}

/// Saved playback resume position for an encrypted video `fid`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackProgress {
    pub fid: String,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub updated_at: i64,
}

/// Encrypted thumbnail blob stored locally (never plaintext on disk).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedThumbnailRecord {
    pub fid: String,
    pub nonce_hex: String,
    pub mime: String,
    pub enc_blob: Vec<u8>,
    pub updated_at: i64,
}

const MAX_THUMBNAIL_ROWS: i64 = 500;

/// SQLite-backed store for vault metadata, upload resume state, and playback positions.
pub struct VaultDatabase {
    conn: Connection,
}

impl VaultDatabase {
    /// Opens or creates a file-backed SQLite database with WAL mode and foreign keys enabled.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, VaultStoreError> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)
                    .map_err(|e| VaultStoreError::Io(format!("create db dir failed: {e}")))?;
            }
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA foreign_keys = ON;
             PRAGMA synchronous = NORMAL;",
        )?;
        let db = Self { conn };
        db.migrate()?;
        tracing::debug!(path = %path.display(), "opened vault SQLite WAL database");
        Ok(db)
    }

    /// Opens an in-memory SQLite database and initializes the full schema.
    pub fn open_in_memory() -> Result<Self, VaultStoreError> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        let db = Self { conn };
        db.migrate()?;
        tracing::debug!("opened in-memory vault database");
        Ok(db)
    }

    fn migrate(&self) -> Result<(), VaultStoreError> {
        self.conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS schema_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS vault_profiles (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                vault_root_fid TEXT NOT NULL,
                vault_root_name TEXT NOT NULL,
                filename_encoding TEXT NOT NULL,
                has_custom_salt INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS upload_tasks (
                id TEXT PRIMARY KEY,
                local_path TEXT NOT NULL,
                remote_parent_fid TEXT NOT NULL,
                remote_encrypted_name TEXT NOT NULL,
                display_name TEXT NOT NULL,
                plaintext_size INTEGER NOT NULL,
                ciphertext_size INTEGER NOT NULL,
                initial_nonce_hex TEXT NOT NULL,
                task_id TEXT,
                upload_id TEXT,
                bucket TEXT,
                obj_key TEXT,
                auth_info TEXT,
                callback_json TEXT,
                part_size INTEGER NOT NULL DEFAULT 0,
                state TEXT NOT NULL,
                uploaded_bytes INTEGER NOT NULL DEFAULT 0,
                error_message TEXT,
                created_at INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS upload_parts (
                task_local_id TEXT NOT NULL REFERENCES upload_tasks(id) ON DELETE CASCADE,
                part_number INTEGER NOT NULL,
                etag TEXT NOT NULL,
                byte_len INTEGER NOT NULL,
                PRIMARY KEY (task_local_id, part_number)
            );

            CREATE TABLE IF NOT EXISTS playback_progress (
                fid TEXT PRIMARY KEY,
                position_secs REAL NOT NULL,
                duration_secs REAL NOT NULL,
                updated_at INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS vault_thumbnails (
                fid TEXT PRIMARY KEY,
                nonce_hex TEXT NOT NULL,
                mime TEXT NOT NULL,
                enc_blob BLOB NOT NULL,
                updated_at INTEGER NOT NULL
            );",
        )?;
        self.conn.execute(
            "INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('schema_version', ?1);",
            params![SCHEMA_VERSION],
        )?;
        Ok(())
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

    pub fn get_vault_profile(&self) -> Result<Option<VaultProfile>, VaultStoreError> {
        self.conn
            .query_row(
                "SELECT vault_root_fid, vault_root_name, filename_encoding, has_custom_salt, updated_at
                 FROM vault_profiles WHERE id = 1;",
                [],
                |row| {
                    Ok(VaultProfile {
                        vault_root_fid: row.get(0)?,
                        vault_root_name: row.get(1)?,
                        filename_encoding: row.get(2)?,
                        has_custom_salt: row.get::<_, i64>(3)? != 0,
                        updated_at: row.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn save_vault_profile(&self, profile: &VaultProfile) -> Result<(), VaultStoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO vault_profiles
                (id, vault_root_fid, vault_root_name, filename_encoding, has_custom_salt, updated_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5);",
            params![
                profile.vault_root_fid,
                profile.vault_root_name,
                profile.filename_encoding,
                i64::from(profile.has_custom_salt),
                profile.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn clear_vault_profile(&self) -> Result<(), VaultStoreError> {
        self.conn
            .execute("DELETE FROM vault_profiles WHERE id = 1;", [])?;
        Ok(())
    }

    pub fn upsert_upload_task(&self, task: &UploadTaskRecord) -> Result<(), VaultStoreError> {
        // Use ON CONFLICT DO UPDATE (never INSERT OR REPLACE) so foreign-key ON DELETE CASCADE
        // does not wipe persisted `upload_parts` ETags when task progress updates.
        self.conn.execute(
            "INSERT INTO upload_tasks (
                id, local_path, remote_parent_fid, remote_encrypted_name, display_name,
                plaintext_size, ciphertext_size, initial_nonce_hex,
                task_id, upload_id, bucket, obj_key, auth_info, callback_json,
                part_size, state, uploaded_bytes, error_message, created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, ?5,
                ?6, ?7, ?8,
                ?9, ?10, ?11, ?12, ?13, ?14,
                ?15, ?16, ?17, ?18, ?19, ?20
             )
             ON CONFLICT(id) DO UPDATE SET
                local_path = excluded.local_path,
                remote_parent_fid = excluded.remote_parent_fid,
                remote_encrypted_name = excluded.remote_encrypted_name,
                display_name = excluded.display_name,
                plaintext_size = excluded.plaintext_size,
                ciphertext_size = excluded.ciphertext_size,
                initial_nonce_hex = excluded.initial_nonce_hex,
                task_id = excluded.task_id,
                upload_id = excluded.upload_id,
                bucket = excluded.bucket,
                obj_key = excluded.obj_key,
                auth_info = excluded.auth_info,
                callback_json = excluded.callback_json,
                part_size = excluded.part_size,
                state = excluded.state,
                uploaded_bytes = excluded.uploaded_bytes,
                error_message = excluded.error_message,
                updated_at = excluded.updated_at;",
            params![
                task.id,
                task.local_path,
                task.remote_parent_fid,
                task.remote_encrypted_name,
                task.display_name,
                task.plaintext_size as i64,
                task.ciphertext_size as i64,
                task.initial_nonce_hex,
                task.task_id,
                task.upload_id,
                task.bucket,
                task.obj_key,
                task.auth_info,
                task.callback_json,
                task.part_size as i64,
                task.state,
                task.uploaded_bytes as i64,
                task.error_message,
                task.created_at,
                task.updated_at,
            ],
        )?;
        Ok(())
    }

    pub fn get_upload_task(&self, id: &str) -> Result<Option<UploadTaskRecord>, VaultStoreError> {
        self.conn
            .query_row(
                "SELECT id, local_path, remote_parent_fid, remote_encrypted_name, display_name,
                        plaintext_size, ciphertext_size, initial_nonce_hex,
                        task_id, upload_id, bucket, obj_key, auth_info, callback_json,
                        part_size, state, uploaded_bytes, error_message, created_at, updated_at
                 FROM upload_tasks WHERE id = ?1;",
                params![id],
                row_to_upload_task,
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn list_upload_tasks(&self) -> Result<Vec<UploadTaskRecord>, VaultStoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT id, local_path, remote_parent_fid, remote_encrypted_name, display_name,
                    plaintext_size, ciphertext_size, initial_nonce_hex,
                    task_id, upload_id, bucket, obj_key, auth_info, callback_json,
                    part_size, state, uploaded_bytes, error_message, created_at, updated_at
             FROM upload_tasks ORDER BY created_at DESC;",
        )?;
        let rows = stmt.query_map([], row_to_upload_task)?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn update_upload_task_state(
        &self,
        id: &str,
        state: &str,
        uploaded_bytes: u64,
        error_message: Option<&str>,
        updated_at: i64,
    ) -> Result<(), VaultStoreError> {
        self.conn.execute(
            "UPDATE upload_tasks
             SET state = ?2, uploaded_bytes = ?3, error_message = ?4, updated_at = ?5
             WHERE id = ?1;",
            params![id, state, uploaded_bytes as i64, error_message, updated_at],
        )?;
        Ok(())
    }

    pub fn delete_upload_task(&self, id: &str) -> Result<(), VaultStoreError> {
        self.conn
            .execute("DELETE FROM upload_tasks WHERE id = ?1;", params![id])?;
        Ok(())
    }

    pub fn save_upload_part(&self, part: &UploadPartRecord) -> Result<(), VaultStoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO upload_parts (task_local_id, part_number, etag, byte_len)
             VALUES (?1, ?2, ?3, ?4);",
            params![
                part.task_local_id,
                part.part_number,
                part.etag,
                part.byte_len as i64
            ],
        )?;
        Ok(())
    }

    pub fn list_upload_parts(
        &self,
        task_local_id: &str,
    ) -> Result<Vec<UploadPartRecord>, VaultStoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT task_local_id, part_number, etag, byte_len
             FROM upload_parts WHERE task_local_id = ?1 ORDER BY part_number ASC;",
        )?;
        let rows = stmt.query_map(params![task_local_id], |row| {
            Ok(UploadPartRecord {
                task_local_id: row.get(0)?,
                part_number: row.get(1)?,
                etag: row.get(2)?,
                byte_len: row.get::<_, i64>(3)? as u64,
            })
        })?;
        let mut items = Vec::new();
        for row in rows {
            items.push(row?);
        }
        Ok(items)
    }

    pub fn get_playback_progress(
        &self,
        fid: &str,
    ) -> Result<Option<PlaybackProgress>, VaultStoreError> {
        self.conn
            .query_row(
                "SELECT fid, position_secs, duration_secs, updated_at
                 FROM playback_progress WHERE fid = ?1;",
                params![fid],
                |row| {
                    Ok(PlaybackProgress {
                        fid: row.get(0)?,
                        position_secs: row.get(1)?,
                        duration_secs: row.get(2)?,
                        updated_at: row.get(3)?,
                    })
                },
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn save_playback_progress(
        &self,
        progress: &PlaybackProgress,
    ) -> Result<(), VaultStoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO playback_progress (fid, position_secs, duration_secs, updated_at)
             VALUES (?1, ?2, ?3, ?4);",
            params![
                progress.fid,
                progress.position_secs,
                progress.duration_secs,
                progress.updated_at
            ],
        )?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> Result<Option<String>, VaultStoreError> {
        self.conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = ?1;",
                params![key],
                |row| row.get(0),
            )
            .optional()
            .map_err(Into::into)
    }

    pub fn set_setting(&self, key: &str, value: &str) -> Result<(), VaultStoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO app_settings (key, value) VALUES (?1, ?2);",
            params![key, value],
        )?;
        Ok(())
    }

    pub fn delete_setting(&self, key: &str) -> Result<(), VaultStoreError> {
        self.conn
            .execute("DELETE FROM app_settings WHERE key = ?1;", params![key])?;
        Ok(())
    }

    /// Resets any upload tasks left in `running`/`queued`/`hashing` state to `paused` on startup.
    pub fn reset_interrupted_upload_tasks(
        &self,
        updated_at: i64,
    ) -> Result<usize, VaultStoreError> {
        let changed = self.conn.execute(
            "UPDATE upload_tasks
             SET state = 'paused', updated_at = ?1
             WHERE state IN ('running', 'queued', 'hashing');",
            params![updated_at],
        )?;
        Ok(changed)
    }

    pub fn save_encrypted_thumbnail(
        &self,
        rec: &EncryptedThumbnailRecord,
    ) -> Result<(), VaultStoreError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO vault_thumbnails (fid, nonce_hex, mime, enc_blob, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5);",
            params![
                rec.fid,
                rec.nonce_hex,
                rec.mime,
                rec.enc_blob,
                rec.updated_at
            ],
        )?;
        // Cap stored thumbnail rows to the most recent MAX_THUMBNAIL_ROWS entries.
        self.conn.execute(
            "DELETE FROM vault_thumbnails
             WHERE fid IN (
                 SELECT fid FROM vault_thumbnails
                 ORDER BY updated_at DESC
                 LIMIT -1 OFFSET ?1
             );",
            params![MAX_THUMBNAIL_ROWS],
        )?;
        Ok(())
    }

    pub fn get_encrypted_thumbnails(
        &self,
        fids: &[String],
    ) -> Result<Vec<EncryptedThumbnailRecord>, VaultStoreError> {
        if fids.is_empty() {
            return Ok(Vec::new());
        }
        let mut stmt = self.conn.prepare(
            "SELECT fid, nonce_hex, mime, enc_blob, updated_at
             FROM vault_thumbnails WHERE fid = ?1;",
        )?;
        let mut out = Vec::new();
        for fid in fids {
            if let Some(rec) = stmt
                .query_row(params![fid], |row| {
                    Ok(EncryptedThumbnailRecord {
                        fid: row.get(0)?,
                        nonce_hex: row.get(1)?,
                        mime: row.get(2)?,
                        enc_blob: row.get(3)?,
                        updated_at: row.get(4)?,
                    })
                })
                .optional()?
            {
                out.push(rec);
            }
        }
        Ok(out)
    }

    pub fn has_thumbnail(&self, fid: &str) -> Result<bool, VaultStoreError> {
        let exists: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM vault_thumbnails WHERE fid = ?1;",
            params![fid],
            |row| row.get(0),
        )?;
        Ok(exists > 0)
    }

    pub fn delete_thumbnail(&self, fid: &str) -> Result<(), VaultStoreError> {
        self.conn
            .execute("DELETE FROM vault_thumbnails WHERE fid = ?1;", params![fid])?;
        Ok(())
    }
}

fn row_to_upload_task(row: &rusqlite::Row<'_>) -> rusqlite::Result<UploadTaskRecord> {
    Ok(UploadTaskRecord {
        id: row.get(0)?,
        local_path: row.get(1)?,
        remote_parent_fid: row.get(2)?,
        remote_encrypted_name: row.get(3)?,
        display_name: row.get(4)?,
        plaintext_size: row.get::<_, i64>(5)? as u64,
        ciphertext_size: row.get::<_, i64>(6)? as u64,
        initial_nonce_hex: row.get(7)?,
        task_id: row.get(8)?,
        upload_id: row.get(9)?,
        bucket: row.get(10)?,
        obj_key: row.get(11)?,
        auth_info: row.get(12)?,
        callback_json: row.get(13)?,
        part_size: row.get::<_, i64>(14)? as u64,
        state: row.get(15)?,
        uploaded_bytes: row.get::<_, i64>(16)? as u64,
        error_message: row.get(17)?,
        created_at: row.get(18)?,
        updated_at: row.get(19)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reset_interrupted_tasks_marks_active_queued_and_hashing_paused() {
        let db = VaultDatabase::open_in_memory().unwrap();
        let make = |id: &str, state: &str| UploadTaskRecord {
            id: id.to_owned(),
            local_path: "/a.mp4".to_owned(),
            remote_parent_fid: "root".to_owned(),
            remote_encrypted_name: "enc".to_owned(),
            display_name: "a.mp4".to_owned(),
            plaintext_size: 100,
            ciphertext_size: 148,
            initial_nonce_hex: "00".repeat(24),
            task_id: None,
            upload_id: None,
            bucket: None,
            obj_key: None,
            auth_info: None,
            callback_json: None,
            part_size: 0,
            state: state.to_owned(),
            uploaded_bytes: 0,
            error_message: None,
            created_at: 1,
            updated_at: 1,
        };
        db.upsert_upload_task(&make("t1", "queued")).unwrap();
        db.upsert_upload_task(&make("t2", "running")).unwrap();
        db.upsert_upload_task(&make("t3", "hashing")).unwrap();
        db.upsert_upload_task(&make("t4", "completed")).unwrap();

        let count = db.reset_interrupted_upload_tasks(99).unwrap();
        assert_eq!(count, 3);
        assert_eq!(db.get_upload_task("t1").unwrap().unwrap().state, "paused");
        assert_eq!(db.get_upload_task("t2").unwrap().unwrap().state, "paused");
        assert_eq!(db.get_upload_task("t3").unwrap().unwrap().state, "paused");
        assert_eq!(
            db.get_upload_task("t4").unwrap().unwrap().state,
            "completed"
        );
    }

    #[test]
    fn encrypted_thumbnails_crud_and_cap_pruning() {
        let db = VaultDatabase::open_in_memory().unwrap();
        assert!(!db.has_thumbnail("f1").unwrap());

        let rec = EncryptedThumbnailRecord {
            fid: "f1".to_owned(),
            nonce_hex: "aa".repeat(24),
            mime: "image/webp".to_owned(),
            enc_blob: vec![1, 2, 3, 4],
            updated_at: 1000,
        };
        db.save_encrypted_thumbnail(&rec).unwrap();
        assert!(db.has_thumbnail("f1").unwrap());
        let batch = db
            .get_encrypted_thumbnails(&["f1".to_owned(), "missing".to_owned()])
            .unwrap();
        assert_eq!(batch, vec![rec]);

        db.delete_thumbnail("f1").unwrap();
        assert!(!db.has_thumbnail("f1").unwrap());

        // Insert 505 records and verify oldest 5 are pruned.
        for i in 0..505i64 {
            db.save_encrypted_thumbnail(&EncryptedThumbnailRecord {
                fid: format!("k{i}"),
                nonce_hex: "bb".repeat(24),
                mime: "image/png".to_owned(),
                enc_blob: vec![0u8; 8],
                updated_at: i,
            })
            .unwrap();
        }
        assert!(!db.has_thumbnail("k0").unwrap());
        assert!(!db.has_thumbnail("k4").unwrap());
        assert!(db.has_thumbnail("k5").unwrap());
        assert!(db.has_thumbnail("k504").unwrap());
    }
}
