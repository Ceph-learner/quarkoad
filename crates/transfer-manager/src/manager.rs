//! Resumable zero-temp-disk encrypted upload manager.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use quark_client::{QuarkClient, QuarkClientError};
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use vault_crypt::{
    ciphertext_size, clamp_segment_for_cloud, decrypt_chunk, generate_random_nonce, VaultCipher,
    CHUNK_CIPHERTEXT_SIZE, CHUNK_DATA_SIZE, CHUNK_MAC_SIZE, CLOUD_MAX_ENCODED_CHARS,
    FILE_HEADER_SIZE, NONCE_SIZE, RCLONE_MAGIC,
};
use vault_store::{UploadPartRecord, UploadTaskRecord, VaultDatabase};

use crate::error::TransferError;
use crate::protocol::{
    build_complete_auth_meta, build_complete_multipart_xml, build_put_auth_meta,
    content_md5_base64, format_oss_date, RetryPolicy,
};
use crate::sha1_ctx::Sha1Snapshot;
use crate::slicer::{compute_encrypted_hashes_and_part_ctxs, read_ciphertext_window};

const DEFAULT_MAX_CONCURRENT: usize = 2;
const PART_CONCURRENCY: usize = 4;
const SPEED_WINDOW: Duration = Duration::from_secs(3);

struct RollingSpeed {
    samples: VecDeque<(Instant, u64)>,
}

impl RollingSpeed {
    fn new() -> Self {
        Self {
            samples: VecDeque::new(),
        }
    }

    fn record_and_rate(&mut self, bytes: u64, now: Instant) -> u64 {
        self.samples.push_back((now, bytes));
        let cutoff = now.checked_sub(SPEED_WINDOW).unwrap_or(now);
        while self.samples.len() > 1 && self.samples.front().is_some_and(|(t, _)| *t < cutoff) {
            self.samples.pop_front();
        }
        let total: u64 = self.samples.iter().map(|(_, b)| *b).sum();
        let oldest = self.samples.front().map(|(t, _)| *t).unwrap_or(now);
        let span = now.duration_since(oldest).as_secs_f64().max(0.2);
        (total as f64 / span) as u64
    }
}

fn hash_ctx_setting_key(task_local_id: &str) -> String {
    format!("upload_hash_ctx:{task_local_id}")
}

fn upload_host_setting_key(task_local_id: &str) -> String {
    format!("upload_host:{task_local_id}")
}

/// Post-upload cloud integrity check mode (local source file is NEVER deleted automatically).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum VerifyMode {
    None,
    #[default]
    SampleHeaderAndTail,
    Full,
}

/// Serializable transfer queue row exposed to the desktop UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferTaskView {
    pub id: String,
    pub local_path: String,
    pub remote_parent_fid: String,
    pub display_name: String,
    pub plaintext_size: u64,
    pub ciphertext_size: u64,
    pub uploaded_bytes: u64,
    pub state: String,
    pub progress_percent: f64,
    pub speed_bytes_per_sec: u64,
    pub error_message: Option<String>,
    pub updated_at: i64,
}

impl TransferTaskView {
    pub fn from_record(record: UploadTaskRecord, speed_bytes_per_sec: u64) -> Self {
        let pct = if record.ciphertext_size == 0 {
            100.0
        } else {
            ((record.uploaded_bytes as f64 / record.ciphertext_size as f64) * 100.0)
                .clamp(0.0, 100.0)
        };
        Self {
            id: record.id,
            local_path: record.local_path,
            remote_parent_fid: record.remote_parent_fid,
            display_name: record.display_name,
            plaintext_size: record.plaintext_size,
            ciphertext_size: record.ciphertext_size,
            uploaded_bytes: record.uploaded_bytes,
            state: record.state,
            progress_percent: (pct * 10.0).round() / 10.0,
            speed_bytes_per_sec,
            error_message: record.error_message,
            updated_at: record.updated_at,
        }
    }
}

/// Progress notification emitted during upload execution.
pub type ProgressCallback = Arc<dyn Fn(TransferTaskView) + Send + Sync>;

enum CancelReason {
    Pause,
    Cancel,
}

struct ActiveTaskHandle {
    token: CancellationToken,
    reason: Arc<Mutex<Option<CancelReason>>>,
}

/// Orchestrates streaming encrypted uploads with SQLite-backed `ETag` resume and retries.
#[derive(Clone)]
pub struct TransferManager {
    client: QuarkClient,
    db: Arc<Mutex<VaultDatabase>>,
    retry_policy: RetryPolicy,
    semaphore: Arc<Semaphore>,
    active: Arc<Mutex<HashMap<String, ActiveTaskHandle>>>,
}

impl TransferManager {
    /// Creates a transfer manager with default retry policy and concurrency limit (2).
    pub fn new(client: QuarkClient, db: Arc<Mutex<VaultDatabase>>) -> Self {
        Self::with_retry_policy(client, db, RetryPolicy::default())
    }

    /// Creates a transfer manager with a custom retry policy (useful for tests).
    pub fn with_retry_policy(
        client: QuarkClient,
        db: Arc<Mutex<VaultDatabase>>,
        retry_policy: RetryPolicy,
    ) -> Self {
        Self {
            client,
            db,
            retry_policy,
            semaphore: Arc::new(Semaphore::new(DEFAULT_MAX_CONCURRENT)),
            active: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Enqueues a local file for encrypted upload, persisting its deterministic 24-byte nonce.
    ///
    /// Never modifies or deletes the local source file.
    pub fn enqueue_file(
        &self,
        local_path: &Path,
        remote_parent_fid: &str,
        cipher: &VaultCipher,
    ) -> Result<UploadTaskRecord, TransferError> {
        let meta = std::fs::metadata(local_path)?;
        if !meta.is_file() {
            return Err(TransferError::InvalidTask(format!(
                "path is not a regular file: {}",
                local_path.display()
            )));
        }

        let display_name = local_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| TransferError::InvalidTask("invalid file name".to_owned()))?
            .to_owned();

        let safe_name =
            clamp_segment_for_cloud(&display_name, cipher.encoding(), CLOUD_MAX_ENCODED_CHARS);
        let encrypted_name = cipher.encrypt_segment(&safe_name)?;
        let initial_nonce = generate_random_nonce()?;
        let pt_size = meta.len();
        let ct_size = ciphertext_size(pt_size);
        let now = now_epoch_secs();

        let record = UploadTaskRecord {
            id: Uuid::new_v4().to_string(),
            local_path: local_path.to_string_lossy().into_owned(),
            remote_parent_fid: remote_parent_fid.to_owned(),
            remote_encrypted_name: encrypted_name,
            display_name,
            plaintext_size: pt_size,
            ciphertext_size: ct_size,
            initial_nonce_hex: data_encoding::HEXLOWER.encode(&initial_nonce),
            task_id: None,
            upload_id: None,
            bucket: None,
            obj_key: None,
            auth_info: None,
            callback_json: None,
            part_size: 0,
            state: "queued".to_owned(),
            uploaded_bytes: 0,
            error_message: None,
            created_at: now,
            updated_at: now,
        };

        self.db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
            .upsert_upload_task(&record)?;

        Ok(record)
    }

    /// Resets tasks interrupted by a previous crash/exit so they can be resumed.
    pub fn recover_interrupted_tasks(&self) -> Result<usize, TransferError> {
        let count = self
            .db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
            .reset_interrupted_upload_tasks(now_epoch_secs())?;
        Ok(count)
    }

    /// Returns all persisted upload tasks as UI-ready view models.
    pub fn list_tasks(&self) -> Result<Vec<TransferTaskView>, TransferError> {
        let records = self
            .db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
            .list_upload_tasks()?;
        Ok(records
            .into_iter()
            .map(|r| TransferTaskView::from_record(r, 0))
            .collect())
    }

    /// Requests pausing an active upload task (keeping persisted `ETag`s for resume).
    pub fn pause_task(&self, id: &str) -> Result<(), TransferError> {
        if let Ok(guard) = self.active.lock() {
            if let Some(handle) = guard.get(id) {
                if let Ok(mut r) = handle.reason.lock() {
                    *r = Some(CancelReason::Pause);
                }
                handle.token.cancel();
                return Ok(());
            }
        }
        if let Some(record) = self
            .db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
            .get_upload_task(id)?
        {
            if record.state == "queued" || record.state == "running" {
                self.db
                    .lock()
                    .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
                    .update_upload_task_state(
                        id,
                        "paused",
                        record.uploaded_bytes,
                        None,
                        now_epoch_secs(),
                    )?;
            }
        }
        Ok(())
    }

    /// Cancels an active task and deletes its database record (never deletes local source file).
    pub fn remove_task(&self, id: &str) -> Result<(), TransferError> {
        if let Ok(guard) = self.active.lock() {
            if let Some(handle) = guard.get(id) {
                if let Ok(mut r) = handle.reason.lock() {
                    *r = Some(CancelReason::Cancel);
                }
                handle.token.cancel();
            }
        }
        let db = self
            .db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?;
        db.delete_upload_task(id)?;
        let _ = db.delete_setting(&hash_ctx_setting_key(id));
        let _ = db.delete_setting(&upload_host_setting_key(id));
        Ok(())
    }

    /// Removes all completed upload records from SQLite.
    pub fn clear_completed(&self) -> Result<(), TransferError> {
        let tasks = self
            .db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
            .list_upload_tasks()?;
        let db = self
            .db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?;
        for t in tasks {
            if t.state == "completed" {
                db.delete_upload_task(&t.id)?;
            }
        }
        Ok(())
    }

    /// Executes or resumes an upload task end-to-end, returning the remote `fid`.
    pub async fn run_task(
        &self,
        task_local_id: &str,
        cipher: VaultCipher,
        verify_mode: VerifyMode,
        progress_cb: Option<ProgressCallback>,
    ) -> Result<String, TransferError> {
        let cancel = CancellationToken::new();
        let reason: Arc<Mutex<Option<CancelReason>>> = Arc::new(Mutex::new(None));
        {
            let mut guard = self
                .active
                .lock()
                .map_err(|_| TransferError::InvalidTask("active map poisoned".to_owned()))?;
            if guard.contains_key(task_local_id) {
                return Err(TransferError::InvalidTask(
                    "task is already running".to_owned(),
                ));
            }
            guard.insert(
                task_local_id.to_owned(),
                ActiveTaskHandle {
                    token: cancel.clone(),
                    reason: reason.clone(),
                },
            );
        }

        let _permit = self
            .semaphore
            .acquire()
            .await
            .map_err(|_| TransferError::Cancelled)?;

        let result = self
            .run_task_inner(task_local_id, &cipher, verify_mode, &cancel, &progress_cb)
            .await;

        if let Ok(mut guard) = self.active.lock() {
            guard.remove(task_local_id);
        }

        match result {
            Ok(fid) => Ok(fid),
            Err(err) => {
                let is_pause = matches!(
                    reason
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|r| matches!(r, CancelReason::Pause))),
                    Some(true)
                );
                let is_cancel = matches!(
                    reason
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|r| matches!(r, CancelReason::Cancel))),
                    Some(true)
                );

                if is_cancel {
                    return Err(TransferError::Cancelled);
                }

                let final_state = if is_pause || matches!(err, TransferError::Paused) {
                    "paused"
                } else {
                    "failed"
                };
                let msg = if final_state == "paused" {
                    None
                } else {
                    Some(err.to_string())
                };
                if let Ok(db) = self.db.lock() {
                    if let Ok(Some(rec)) = db.get_upload_task(task_local_id) {
                        let _ = db.update_upload_task_state(
                            task_local_id,
                            final_state,
                            rec.uploaded_bytes,
                            msg.as_deref(),
                            now_epoch_secs(),
                        );
                        if let Some(cb) = &progress_cb {
                            let mut updated = rec;
                            updated.state = final_state.to_owned();
                            updated.error_message = msg;
                            cb(TransferTaskView::from_record(updated, 0));
                        }
                    }
                }
                if final_state == "paused" {
                    Err(TransferError::Paused)
                } else {
                    Err(err)
                }
            }
        }
    }

    async fn run_task_inner(
        &self,
        task_local_id: &str,
        cipher: &VaultCipher,
        verify_mode: VerifyMode,
        cancel: &CancellationToken,
        progress_cb: &Option<ProgressCallback>,
    ) -> Result<String, TransferError> {
        let mut record = self
            .db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
            .get_upload_task(task_local_id)?
            .ok_or_else(|| TransferError::InvalidTask("upload task not found".to_owned()))?;

        let initial_nonce = decode_nonce(&record.initial_nonce_hex)?;
        let local_path = Path::new(&record.local_path).to_path_buf();

        record.state = "running".to_owned();
        record.error_message = None;
        record.updated_at = now_epoch_secs();
        self.persist_task(&record, progress_cb, 0)?;

        // Phase 1: upload/pre FIRST (instant math ciphertext_size) so we learn part_size
        // and skip hashing entirely on rapid-upload hit, then single-pass hash + SHA-1 ctx snapshots.
        let mut part_snapshots: Vec<Sha1Snapshot> = Vec::new();
        if record.upload_id.is_none() {
            if cancel.is_cancelled() {
                return Err(TransferError::Paused);
            }
            let pt_size = std::fs::metadata(&local_path)?.len();
            record.plaintext_size = pt_size;
            record.ciphertext_size = ciphertext_size(pt_size);
            record.updated_at = now_epoch_secs();
            self.persist_task(&record, progress_cb, 0)?;

            let pre = self
                .client
                .upload_pre(
                    &record.remote_parent_fid,
                    &record.remote_encrypted_name,
                    record.ciphertext_size,
                )
                .await?;

            if pre.finish {
                if let Some(fid) = pre.fid {
                    return self
                        .finish_and_verify(
                            &mut record,
                            &fid,
                            cipher,
                            &initial_nonce,
                            verify_mode,
                            progress_cb,
                        )
                        .await;
                }
            }

            let part_size_hint = pre.part_size.max(1024);
            record.state = "hashing".to_owned();
            record.updated_at = now_epoch_secs();
            self.persist_task(&record, progress_cb, 0)?;

            let hash_path = local_path.clone();
            let hash_cipher = cipher.clone();
            let hash_cancel = cancel.clone();
            let hash_cb = progress_cb.clone();
            let mut hash_view_rec = record.clone();
            let hash_started = Instant::now();
            let (hashes, snapshots) = tokio::task::spawn_blocking(move || {
                compute_encrypted_hashes_and_part_ctxs(
                    &hash_path,
                    &hash_cipher,
                    &initial_nonce,
                    part_size_hint,
                    &hash_cancel,
                    |done, total| {
                        if let Some(cb) = &hash_cb {
                            let elapsed = hash_started.elapsed().as_secs_f64().max(0.001);
                            let speed = (done as f64 / elapsed) as u64;
                            hash_view_rec.ciphertext_size = total;
                            hash_view_rec.uploaded_bytes = done;
                            cb(TransferTaskView::from_record(hash_view_rec.clone(), speed));
                        }
                    },
                )
            })
            .await
            .map_err(|e| TransferError::InvalidTask(format!("hash task join error: {e}")))??;
            part_snapshots = snapshots;
            record.plaintext_size = hashes.plaintext_size;
            record.ciphertext_size = hashes.ciphertext_size;
            record.state = "running".to_owned();
            record.uploaded_bytes = 0;
            record.updated_at = now_epoch_secs();
            self.persist_task(&record, progress_cb, 0)?;

            let hash_resp = self
                .client
                .upload_update_hash(&pre.task_id, &hashes.md5_hex, &hashes.sha1_hex)
                .await?;

            if hash_resp.finish {
                if let Some(fid) = hash_resp.fid {
                    return self
                        .finish_and_verify(
                            &mut record,
                            &fid,
                            cipher,
                            &initial_nonce,
                            verify_mode,
                            progress_cb,
                        )
                        .await;
                }
            }

            record.task_id = Some(pre.task_id);
            record.upload_id = Some(pre.upload_id);
            record.bucket = Some(pre.bucket);
            record.obj_key = Some(pre.obj_key);
            record.auth_info = Some(pre.auth_info);
            record.callback_json = Some(pre.callback_json);
            record.part_size = part_size_hint;
            record.updated_at = now_epoch_secs();
            if !pre.upload_url.is_empty() {
                if let Ok(db) = self.db.lock() {
                    let _ =
                        db.set_setting(&upload_host_setting_key(task_local_id), &pre.upload_url);
                }
            }
            self.persist_task(&record, progress_cb, 0)?;
        }

        let task_id = record
            .task_id
            .clone()
            .ok_or_else(|| TransferError::InvalidTask("missing server task_id".to_owned()))?;
        let upload_id = record
            .upload_id
            .clone()
            .ok_or_else(|| TransferError::InvalidTask("missing upload_id".to_owned()))?;
        let bucket = record
            .bucket
            .clone()
            .ok_or_else(|| TransferError::InvalidTask("missing OSS bucket".to_owned()))?;
        let obj_key = record
            .obj_key
            .clone()
            .ok_or_else(|| TransferError::InvalidTask("missing OSS obj_key".to_owned()))?;
        let auth_info = record.auth_info.clone().unwrap_or_default();
        let callback_json = record.callback_json.clone().unwrap_or_default();
        let part_size = record.part_size.max(1024);

        let existing_parts = self
            .db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
            .list_upload_parts(task_local_id)?;
        let mut part_etags: BTreeMap<u32, String> = existing_parts
            .iter()
            .map(|p| (p.part_number, p.etag.clone()))
            .collect();
        let mut uploaded_bytes: u64 = existing_parts.iter().map(|p| p.byte_len).sum();
        record.uploaded_bytes = uploaded_bytes;

        let total_parts = record.ciphertext_size.div_ceil(part_size) as u32;
        let mut speed_meter = RollingSpeed::new();
        let mut hash_ctx: Option<String> = self
            .db
            .lock()
            .ok()
            .and_then(|db| db.get_setting(&hash_ctx_setting_key(task_local_id)).ok())
            .flatten()
            .filter(|s| !s.is_empty());
        let upload_host: String = self
            .db
            .lock()
            .ok()
            .and_then(|db| db.get_setting(&upload_host_setting_key(task_local_id)).ok())
            .flatten()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "pds.quark.cn".to_owned());

        // Phase 2a: Upload Part 1 first (without x-oss-hash-ctx) so we can verify whether the
        // server omits x-oss-hash-ctx or matches our precomputed SHA-1 state bit-for-bit.
        if !part_etags.contains_key(&1) && total_parts >= 1 {
            if cancel.is_cancelled() {
                return Err(TransferError::Paused);
            }
            let ct_len = record.ciphertext_size.min(part_size) as usize;
            let slice_path = local_path.clone();
            let slice_cipher = cipher.clone();
            let pt_size = record.plaintext_size;
            let part_bytes = tokio::task::spawn_blocking(move || {
                read_ciphertext_window(
                    &slice_path,
                    &slice_cipher,
                    &initial_nonce,
                    pt_size,
                    0,
                    ct_len,
                )
            })
            .await
            .map_err(|e| TransferError::InvalidTask(format!("slice task join error: {e}")))??;

            let part_result = self
                .upload_part_with_retry(
                    &task_id,
                    &auth_info,
                    &bucket,
                    &upload_host,
                    &obj_key,
                    1,
                    &upload_id,
                    None,
                    &part_bytes,
                    cancel,
                )
                .await?;

            if let Some(next_ctx) = part_result.next_hash_ctx.filter(|s| !s.is_empty()) {
                hash_ctx = Some(next_ctx.clone());
                if let Ok(db) = self.db.lock() {
                    let _ = db.set_setting(&hash_ctx_setting_key(task_local_id), &next_ctx);
                }
            } else {
                hash_ctx = None;
            }

            self.db
                .lock()
                .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
                .save_upload_part(&UploadPartRecord {
                    task_local_id: task_local_id.to_owned(),
                    part_number: 1,
                    etag: part_result.etag.clone(),
                    byte_len: ct_len as u64,
                })?;

            part_etags.insert(1, part_result.etag);
            uploaded_bytes += ct_len as u64;
            record.uploaded_bytes = uploaded_bytes;
            record.updated_at = now_epoch_secs();
            let speed = speed_meter.record_and_rate(ct_len as u64, Instant::now());
            self.persist_task(&record, progress_cb, speed)?;
        }

        // Phase 2b: Upload remaining missing parts concurrently when safe, else pipelined sequential.
        let remaining: Vec<u32> = (2..=total_parts)
            .filter(|n| !part_etags.contains_key(n))
            .collect();

        if !remaining.is_empty() {
            let server_uses_ctx = hash_ctx.as_deref().is_some_and(|s| !s.is_empty());
            let verified_ctx_match = server_uses_ctx
                && hash_ctx.as_deref().is_some_and(|srv| {
                    part_snapshots
                        .get(1)
                        .is_some_and(|snap| snap.matches_server_ctx(srv))
                });
            let can_parallel = !server_uses_ctx || verified_ctx_match;

            if can_parallel {
                tracing::debug!(
                    task = task_local_id,
                    remaining = remaining.len(),
                    verified_ctx_match,
                    "uploading remaining parts concurrently ({PART_CONCURRENCY}-way)"
                );
                let part_sem = Arc::new(Semaphore::new(PART_CONCURRENCY));
                let mut join_set = JoinSet::new();
                let snapshots_arc = Arc::new(part_snapshots.clone());

                for part_number in remaining {
                    let permit_sem = part_sem.clone();
                    let mgr = self.clone();
                    let task_id_c = task_id.clone();
                    let auth_info_c = auth_info.clone();
                    let bucket_c = bucket.clone();
                    let upload_host_c = upload_host.clone();
                    let obj_key_c = obj_key.clone();
                    let upload_id_c = upload_id.clone();
                    let slice_path = local_path.clone();
                    let slice_cipher = cipher.clone();
                    let pt_size = record.plaintext_size;
                    let ct_total = record.ciphertext_size;
                    let cancel_c = cancel.clone();
                    let pre_ctx = if verified_ctx_match {
                        snapshots_arc
                            .get((part_number - 1) as usize)
                            .map(Sha1Snapshot::to_oss_hash_ctx_base64)
                    } else {
                        None
                    };

                    join_set.spawn(async move {
                        let _permit = permit_sem
                            .acquire_owned()
                            .await
                            .map_err(|_| TransferError::Paused)?;
                        if cancel_c.is_cancelled() {
                            return Err(TransferError::Paused);
                        }
                        let ct_start = (u64::from(part_number - 1)) * part_size;
                        let ct_len = (ct_total - ct_start).min(part_size) as usize;
                        let part_bytes = tokio::task::spawn_blocking(move || {
                            read_ciphertext_window(
                                &slice_path,
                                &slice_cipher,
                                &initial_nonce,
                                pt_size,
                                ct_start,
                                ct_len,
                            )
                        })
                        .await
                        .map_err(|e| {
                            TransferError::InvalidTask(format!("slice task join error: {e}"))
                        })??;
                        let res = mgr
                            .upload_part_with_retry(
                                &task_id_c,
                                &auth_info_c,
                                &bucket_c,
                                &upload_host_c,
                                &obj_key_c,
                                part_number,
                                &upload_id_c,
                                pre_ctx.as_deref(),
                                &part_bytes,
                                &cancel_c,
                            )
                            .await?;
                        Ok::<(u32, usize, String), TransferError>((part_number, ct_len, res.etag))
                    });
                }

                let mut first_err: Option<TransferError> = None;
                while let Some(joined) = join_set.join_next().await {
                    match joined {
                        Ok(Ok((part_number, ct_len, etag))) => {
                            self.db
                                .lock()
                                .map_err(|_| {
                                    TransferError::InvalidTask("db mutex poisoned".to_owned())
                                })?
                                .save_upload_part(&UploadPartRecord {
                                    task_local_id: task_local_id.to_owned(),
                                    part_number,
                                    etag: etag.clone(),
                                    byte_len: ct_len as u64,
                                })?;
                            part_etags.insert(part_number, etag);
                            uploaded_bytes += ct_len as u64;
                            record.uploaded_bytes = uploaded_bytes;
                            record.updated_at = now_epoch_secs();
                            if verified_ctx_match {
                                let mut prefix = 0u32;
                                for p in 1..=total_parts {
                                    if part_etags.contains_key(&p) {
                                        prefix = p;
                                    } else {
                                        break;
                                    }
                                }
                                if let Some(snap) = part_snapshots.get(prefix as usize) {
                                    if let Ok(db) = self.db.lock() {
                                        let _ = db.set_setting(
                                            &hash_ctx_setting_key(task_local_id),
                                            &snap.to_oss_hash_ctx_base64(),
                                        );
                                    }
                                }
                            }
                            let speed = speed_meter.record_and_rate(ct_len as u64, Instant::now());
                            self.persist_task(&record, progress_cb, speed)?;
                        }
                        Ok(Err(e)) => {
                            if first_err.is_none() {
                                first_err = Some(e);
                                join_set.abort_all();
                            }
                        }
                        Err(e) => {
                            if first_err.is_none() && !e.is_cancelled() {
                                first_err = Some(TransferError::InvalidTask(format!(
                                    "part task join error: {e}"
                                )));
                                join_set.abort_all();
                            }
                        }
                    }
                }
                if let Some(err) = first_err {
                    return Err(err);
                }
            } else {
                // Safe fallback: pipelined sequential upload preserving server-provided x-oss-hash-ctx.
                let spawn_slice = |part_num: u32| {
                    let ct_start = (u64::from(part_num - 1)) * part_size;
                    let ct_len = (record.ciphertext_size - ct_start).min(part_size) as usize;
                    let slice_path = local_path.clone();
                    let slice_cipher = cipher.clone();
                    let pt_size = record.plaintext_size;
                    tokio::task::spawn_blocking(move || {
                        read_ciphertext_window(
                            &slice_path,
                            &slice_cipher,
                            &initial_nonce,
                            pt_size,
                            ct_start,
                            ct_len,
                        )
                        .map(|bytes| (ct_len, bytes))
                    })
                };

                let mut prefetched = Some(spawn_slice(remaining[0]));
                for (idx, &part_number) in remaining.iter().enumerate() {
                    if cancel.is_cancelled() {
                        return Err(TransferError::Paused);
                    }
                    let (ct_len, part_bytes) = prefetched
                        .take()
                        .expect("prefetch initialized")
                        .await
                        .map_err(|e| {
                            TransferError::InvalidTask(format!("slice task join error: {e}"))
                        })??;
                    if let Some(&next_part) = remaining.get(idx + 1) {
                        prefetched = Some(spawn_slice(next_part));
                    }

                    let part_result = self
                        .upload_part_with_retry(
                            &task_id,
                            &auth_info,
                            &bucket,
                            &upload_host,
                            &obj_key,
                            part_number,
                            &upload_id,
                            hash_ctx.as_deref(),
                            &part_bytes,
                            cancel,
                        )
                        .await?;

                    if let Some(next_ctx) = part_result.next_hash_ctx {
                        hash_ctx = Some(next_ctx.clone());
                        if let Ok(db) = self.db.lock() {
                            let _ = db.set_setting(&hash_ctx_setting_key(task_local_id), &next_ctx);
                        }
                    }

                    self.db
                        .lock()
                        .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
                        .save_upload_part(&UploadPartRecord {
                            task_local_id: task_local_id.to_owned(),
                            part_number,
                            etag: part_result.etag.clone(),
                            byte_len: ct_len as u64,
                        })?;

                    part_etags.insert(part_number, part_result.etag);
                    uploaded_bytes += ct_len as u64;
                    record.uploaded_bytes = uploaded_bytes;
                    record.updated_at = now_epoch_secs();
                    let speed = speed_meter.record_and_rate(ct_len as u64, Instant::now());
                    self.persist_task(&record, progress_cb, speed)?;
                }
            }
        }

        // Phase 3: CompleteMultipartUpload (accepts HTTP 200 or 203) + /file/upload/finish.
        let ordered_parts: Vec<(u32, String)> = part_etags.into_iter().collect();
        let xml_body = build_complete_multipart_xml(&ordered_parts);
        let content_md5_b64 = content_md5_base64(xml_body.as_bytes());
        let callback_b64 = if callback_json.is_empty() {
            String::new()
        } else {
            data_encoding::BASE64.encode(callback_json.as_bytes())
        };
        let date = format_oss_date(SystemTime::now());
        let complete_meta = build_complete_auth_meta(
            &bucket,
            &obj_key,
            &upload_id,
            &content_md5_b64,
            &callback_b64,
            &date,
        );
        let complete_auth = self
            .client
            .upload_auth(&task_id, &auth_info, &complete_meta)
            .await?;
        self.client
            .oss_complete_multipart(
                &bucket,
                &upload_host,
                &obj_key,
                &upload_id,
                &date,
                &complete_auth,
                &content_md5_b64,
                &callback_b64,
                xml_body,
            )
            .await?;

        let remote_fid = self.client.upload_finish(&task_id, &obj_key).await?;

        self.finish_and_verify(
            &mut record,
            &remote_fid,
            cipher,
            &initial_nonce,
            verify_mode,
            progress_cb,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn upload_part_with_retry(
        &self,
        task_id: &str,
        auth_info: &str,
        bucket: &str,
        upload_host: &str,
        obj_key: &str,
        part_number: u32,
        upload_id: &str,
        hash_ctx: Option<&str>,
        data: &[u8],
        cancel: &CancellationToken,
    ) -> Result<quark_client::OssPartResult, TransferError> {
        let mut attempt = 0u32;
        loop {
            if cancel.is_cancelled() {
                return Err(TransferError::Paused);
            }

            let date = format_oss_date(SystemTime::now());
            let auth_meta =
                build_put_auth_meta(bucket, obj_key, part_number, upload_id, &date, hash_ctx);
            let res = async {
                let auth_key = self
                    .client
                    .upload_auth(task_id, auth_info, &auth_meta)
                    .await?;
                self.client
                    .oss_put_part(
                        bucket,
                        upload_host,
                        obj_key,
                        part_number,
                        upload_id,
                        &date,
                        &auth_key,
                        hash_ctx,
                        data.to_vec(),
                    )
                    .await
            }
            .await;

            match res {
                Ok(ok) => return Ok(ok),
                Err(QuarkClientError::Unauthorized) => {
                    return Err(TransferError::Quark(QuarkClientError::Unauthorized));
                }
                Err(err) if attempt < self.retry_policy.max_retries => {
                    let delay = self.retry_policy.delay_for_attempt(attempt);
                    tracing::warn!(
                        part = part_number,
                        attempt,
                        delay_ms = delay.as_millis() as u64,
                        error = %err,
                        "retrying failed OSS part upload"
                    );
                    attempt += 1;
                    tokio::select! {
                        () = cancel.cancelled() => return Err(TransferError::Paused),
                        () = tokio::time::sleep(delay) => {}
                    }
                }
                Err(err) => return Err(TransferError::Quark(err)),
            }
        }
    }

    async fn finish_and_verify(
        &self,
        record: &mut UploadTaskRecord,
        remote_fid: &str,
        cipher: &VaultCipher,
        initial_nonce: &[u8; NONCE_SIZE],
        verify_mode: VerifyMode,
        progress_cb: &Option<ProgressCallback>,
    ) -> Result<String, TransferError> {
        if verify_mode != VerifyMode::None {
            self.verify_remote_file(
                remote_fid,
                cipher,
                initial_nonce,
                record.plaintext_size,
                verify_mode,
            )
            .await?;
        }

        record.state = "completed".to_owned();
        record.uploaded_bytes = record.ciphertext_size;
        record.error_message = None;
        record.updated_at = now_epoch_secs();
        self.persist_task(record, progress_cb, 0)?;
        if let Ok(db) = self.db.lock() {
            let _ = db.delete_setting(&hash_ctx_setting_key(&record.id));
            let _ = db.delete_setting(&upload_host_setting_key(&record.id));
        }
        Ok(remote_fid.to_owned())
    }

    async fn verify_remote_file(
        &self,
        fid: &str,
        cipher: &VaultCipher,
        expected_nonce: &[u8; NONCE_SIZE],
        plaintext_size: u64,
        mode: VerifyMode,
    ) -> Result<(), TransferError> {
        let link = self.client.get_download_link(fid).await?;
        let ct_total = ciphertext_size(plaintext_size);

        // Verify 32-byte header magic + initial nonce.
        let hdr_resp = self
            .client
            .http_get_range(&link.download_url, 0, (FILE_HEADER_SIZE - 1) as u64)
            .await?;
        let hdr_bytes = hdr_resp
            .bytes()
            .await
            .map_err(|e| TransferError::VerificationFailed(e.to_string()))?;
        if hdr_bytes.len() != FILE_HEADER_SIZE
            || &hdr_bytes[..RCLONE_MAGIC.len()] != RCLONE_MAGIC
            || &hdr_bytes[RCLONE_MAGIC.len()..] != expected_nonce
        {
            return Err(TransferError::VerificationFailed(
                "remote header magic or nonce mismatch".to_owned(),
            ));
        }

        if plaintext_size == 0 {
            return Ok(());
        }

        let num_chunks = plaintext_size.div_ceil(CHUNK_DATA_SIZE as u64);
        let chunks_to_check: Vec<u64> = match mode {
            VerifyMode::None => Vec::new(),
            VerifyMode::SampleHeaderAndTail => {
                if num_chunks <= 1 {
                    vec![0]
                } else {
                    vec![0, num_chunks - 1]
                }
            }
            VerifyMode::Full => (0..num_chunks).collect(),
        };

        for block_idx in chunks_to_check {
            let block_plain_start = block_idx * CHUNK_DATA_SIZE as u64;
            let block_plain_len = (plaintext_size - block_plain_start).min(CHUNK_DATA_SIZE as u64);
            let start = FILE_HEADER_SIZE as u64 + block_idx * CHUNK_CIPHERTEXT_SIZE as u64;
            let end = (start + CHUNK_MAC_SIZE as u64 + block_plain_len - 1).min(ct_total - 1);

            let resp = self
                .client
                .http_get_range(&link.download_url, start, end)
                .await?;
            let ct_chunk = resp
                .bytes()
                .await
                .map_err(|e| TransferError::VerificationFailed(e.to_string()))?;
            decrypt_chunk(cipher.keys(), expected_nonce, block_idx, &ct_chunk).map_err(|_| {
                TransferError::VerificationFailed(format!(
                    "Poly1305 verification failed on chunk {block_idx}"
                ))
            })?;
        }

        Ok(())
    }

    fn persist_task(
        &self,
        record: &UploadTaskRecord,
        progress_cb: &Option<ProgressCallback>,
        speed_bytes_per_sec: u64,
    ) -> Result<(), TransferError> {
        self.db
            .lock()
            .map_err(|_| TransferError::InvalidTask("db mutex poisoned".to_owned()))?
            .upsert_upload_task(record)?;
        if let Some(cb) = progress_cb {
            cb(TransferTaskView::from_record(
                record.clone(),
                speed_bytes_per_sec,
            ));
        }
        Ok(())
    }
}

fn decode_nonce(hex: &str) -> Result<[u8; NONCE_SIZE], TransferError> {
    let bytes = data_encoding::HEXLOWER
        .decode(hex.as_bytes())
        .map_err(|_| TransferError::InvalidTask("invalid initial_nonce hex".to_owned()))?;
    bytes
        .try_into()
        .map_err(|_| TransferError::InvalidTask("initial_nonce must be 24 bytes".to_owned()))
}

fn now_epoch_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
