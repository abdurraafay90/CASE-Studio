use crate::config::ConfigStore;
use crate::db::Database;
use crate::gguf::parse_gguf_file;
use crate::hub::{sanitize_path_segment, HubClient};
use crate::types::{
    CaseError, DownloadEvent, DownloadFileSpec, DownloadRecord, DownloadStatus, ModelRecord,
    Result, StartDownloadRequest,
};
use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION, RANGE, USER_AGENT};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, Mutex};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopReason {
    None,
    Pause,
    OfflinePause,
    Cancel,
}

struct ActiveDownload {
    token: CancellationToken,
    stop_reason: Arc<Mutex<StopReason>>,
    live_bytes_downloaded: Arc<Mutex<u64>>,
    live_speed_bps: Arc<Mutex<f64>>,
    live_eta_seconds: Arc<Mutex<Option<u64>>>,
    live_current_file: Arc<Mutex<Option<String>>>,
    dest_paths: Vec<PathBuf>,
    done_notify: Arc<tokio::sync::Notify>,
}

/// Resumable, SQLite-persisted multi-file Hugging Face downloader with SHA-256 verification.
pub struct DownloadManager {
    http: reqwest::Client,
    config_store: Arc<ConfigStore>,
    db: Arc<Database>,
    hub: Arc<HubClient>,
    events_tx: broadcast::Sender<DownloadEvent>,
    active: Arc<Mutex<HashMap<String, ActiveDownload>>>,
}

impl DownloadManager {
    pub fn new(
        config_store: Arc<ConfigStore>,
        db: Arc<Database>,
        hub: Arc<HubClient>,
    ) -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent("Case/0.1.0 (https://github.com/case-llm/case)")
            .connect_timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| CaseError::Http(e.to_string()))?;

        let (events_tx, _) = broadcast::channel(256);

        Ok(Self {
            http,
            config_store,
            db,
            hub,
            events_tx,
            active: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    /// Subscribe to real-time download progress & status events.
    pub fn subscribe(&self) -> broadcast::Receiver<DownloadEvent> {
        self.events_tx.subscribe()
    }

    /// List all persisted downloads, enriched with live speed/ETA for active transfers.
    pub async fn list_downloads(&self) -> Result<Vec<DownloadRecord>> {
        let mut records = self.db.list_downloads()?;
        let active = self.active.lock().await;
        for rec in &mut records {
            if let Some(a) = active.get(&rec.id) {
                rec.bytes_downloaded = *a.live_bytes_downloaded.lock().await;
                rec.speed_bytes_per_sec = *a.live_speed_bps.lock().await;
                rec.eta_seconds = *a.live_eta_seconds.lock().await;
                rec.current_file = a.live_current_file.lock().await.clone();
            }
        }
        Ok(records)
    }

    /// Fetch a single download record enriched with live telemetry if active.
    pub async fn get_download(&self, id: &str) -> Result<Option<DownloadRecord>> {
        let Some(mut rec) = self.db.get_download(id)? else {
            return Ok(None);
        };
        let active = self.active.lock().await;
        if let Some(a) = active.get(&rec.id) {
            rec.bytes_downloaded = *a.live_bytes_downloaded.lock().await;
            rec.speed_bytes_per_sec = *a.live_speed_bps.lock().await;
            rec.eta_seconds = *a.live_eta_seconds.lock().await;
            rec.current_file = a.live_current_file.lock().await.clone();
        }
        Ok(Some(rec))
    }

    /// Resolve target GGUF files (+ split shards & optional mmproj) from Hugging Face,
    /// persist a `DownloadRecord`, and spawn the background download task.
    pub async fn start_download(&self, req: StartDownloadRequest) -> Result<DownloadRecord> {
        self.config_store.require_online("download models")?;
        let card = self.hub.get_model_card(&req.hf_repo).await?;
        if card.quants.is_empty() {
            return Err(CaseError::NotFound(format!(
                "no downloadable model files found in Hugging Face repository '{}'",
                req.hf_repo
            )));
        }

        let selected = if let Some(ref fname) = req.filename {
            card.quants
                .iter()
                .find(|q| {
                    q.primary_filename.eq_ignore_ascii_case(fname)
                        || q.files.iter().any(|f| f.filename.eq_ignore_ascii_case(fname))
                })
                .ok_or_else(|| {
                    CaseError::NotFound(format!(
                        "file '{}' not found in '{}'",
                        fname, req.hf_repo
                    ))
                })?
        } else if let Some(ref quant) = req.quant {
            let target = quant.trim();
            card.quants
                .iter()
                .find(|q| q.quant.eq_ignore_ascii_case(target))
                .or_else(|| {
                    card.quants
                        .iter()
                        .find(|q| q.quant.to_ascii_lowercase().contains(&target.to_ascii_lowercase()))
                })
                .ok_or_else(|| {
                    CaseError::NotFound(format!(
                        "quantization '{}' not found in '{}' (available: {})",
                        target,
                        req.hf_repo,
                        card.quants
                            .iter()
                            .map(|q| q.quant.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                })?
        } else {
            card.quants
                .iter()
                .find(|q| q.recommended)
                .unwrap_or(&card.quants[0])
        };

        let mut files: Vec<DownloadFileSpec> = selected
            .files
            .iter()
            .map(|f| DownloadFileSpec {
                filename: f.filename.clone(),
                url: f.download_url.clone(),
                size_bytes: f.size_bytes,
                sha256: f.sha256.clone(),
                is_mmproj: false,
            })
            .collect();

        let include_mmproj = req.include_mmproj.unwrap_or(true);
        if include_mmproj {
            let chosen_mmproj = if let Some(ref mm_name) = req.mmproj_filename {
                card.mmproj_files
                    .iter()
                    .find(|m| m.filename.eq_ignore_ascii_case(mm_name))
                    .cloned()
                    .or_else(|| selected.mmproj.clone())
            } else {
                selected.mmproj.clone()
            };

            if let Some(mm) = chosen_mmproj {
                files.push(DownloadFileSpec {
                    filename: mm.filename,
                    url: mm.download_url,
                    size_bytes: mm.size_bytes,
                    sha256: mm.sha256,
                    is_mmproj: true,
                });
            }
        }

        let bytes_total: u64 = files.iter().map(|f| f.size_bytes).sum();
        let model_id = req
            .model_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| selected.model_id.clone());

        let target_dir = self.model_dir_for_repo(&card.repo_id);
        let new_dest_paths = compute_dest_paths(&target_dir, &files);

        let mut active = self.active.lock().await;
        if let Some(existing) = find_overlapping_active(&active, &new_dest_paths) {
            drop(active);
            if let Some(rec) = self.enrich_existing_record(existing).await? {
                return Ok(rec);
            }
            return Err(CaseError::Internal(
                "overlapping active download disappeared before lookup".into(),
            ));
        }

        let now = chrono::Utc::now().to_rfc3339();
        let record = DownloadRecord {
            id: uuid::Uuid::new_v4().to_string(),
            model_id,
            hf_repo: card.repo_id.clone(),
            files,
            status: DownloadStatus::Queued,
            bytes_downloaded: 0,
            bytes_total,
            speed_bytes_per_sec: 0.0,
            eta_seconds: None,
            current_file: None,
            error_message: None,
            created_at: now.clone(),
            updated_at: now,
        };

        self.db.upsert_download(&record)?;
        self.insert_and_spawn_worker_locked(
            &mut active,
            record.clone(),
            new_dest_paths,
            Some(card.readme_md),
            card.license,
            card.capabilities,
            Some(card.name),
        );

        Ok(record)
    }

    /// Pause an active download cleanly (preserving `.part` files on disk).
    pub async fn pause(&self, id: &str) -> Result<()> {
        let active = self.active.lock().await;
        if let Some(handle) = active.get(id) {
            *handle.stop_reason.lock().await = StopReason::Pause;
            handle.token.cancel();
            return Ok(());
        }
        drop(active);

        let rec = self
            .db
            .get_download(id)?
            .ok_or_else(|| CaseError::NotFound(format!("download '{id}' not found")))?;
        if matches!(rec.status, DownloadStatus::Queued | DownloadStatus::Downloading) {
            self.db.update_download_progress(
                id,
                DownloadStatus::Paused,
                rec.bytes_downloaded,
                rec.bytes_total,
                None,
            )?;
        }
        Ok(())
    }

    /// Resume a paused or failed download from its existing `.part` file byte offsets.
    pub async fn resume(&self, id: &str) -> Result<DownloadRecord> {
        self.config_store.require_online("resume model download")?;
        {
            let active = self.active.lock().await;
            if active.contains_key(id) {
                return self
                    .db
                    .get_download(id)?
                    .ok_or_else(|| CaseError::NotFound(format!("download '{id}' not found")));
            }
        }

        let mut rec = self
            .db
            .get_download(id)?
            .ok_or_else(|| CaseError::NotFound(format!("download '{id}' not found")))?;
        if rec.status == DownloadStatus::Completed {
            return Ok(rec);
        }
        rec.status = DownloadStatus::Queued;
        rec.error_message = None;
        rec.updated_at = chrono::Utc::now().to_rfc3339();
        let target_dir = self.model_dir_for_repo(&rec.hf_repo);
        let dest_paths = compute_dest_paths(&target_dir, &rec.files);
        let mut active = self.active.lock().await;
        if let Some(existing) = find_overlapping_active(&active, &dest_paths) {
            drop(active);
            if let Some(existing_rec) = self.enrich_existing_record(existing).await? {
                return Ok(existing_rec);
            }
            active = self.active.lock().await;
        }
        self.db.upsert_download(&rec)?;
        self.insert_and_spawn_worker_locked(
            &mut active,
            rec.clone(),
            dest_paths,
            None,
            None,
            Vec::new(),
            None,
        );
        Ok(rec)
    }

    /// Cancel a download and clean up any incomplete `.part` files.
    pub async fn cancel(&self, id: &str) -> Result<()> {
        let wait_target = {
            let active = self.active.lock().await;
            if let Some(handle) = active.get(id) {
                *handle.stop_reason.lock().await = StopReason::Cancel;
                handle.token.cancel();
                Some(handle.done_notify.clone())
            } else {
                None
            }
        };

        if let Some(notify) = wait_target {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
            wait_for_worker_exit(&self.active, id, &notify, deadline).await;
        } else if let Some(rec) = self.db.get_download(id)? {
            let target_dir = self.model_dir_for_repo(&rec.hf_repo);
            cleanup_part_files(&target_dir, &rec.files);
            self.db.update_download_progress(
                id,
                DownloadStatus::Cancelled,
                rec.bytes_downloaded,
                rec.bytes_total,
                None,
            )?;
            let _ = self.events_tx.send(DownloadEvent {
                download_id: rec.id,
                model_id: rec.model_id,
                hf_repo: rec.hf_repo,
                status: DownloadStatus::Cancelled,
                bytes_downloaded: rec.bytes_downloaded,
                bytes_total: rec.bytes_total,
                speed_bytes_per_sec: 0.0,
                eta_seconds: None,
                current_file: None,
                phase_message: Some("Download cancelled".into()),
                error: None,
            });
        }
        Ok(())
    }

    /// Pause all active downloads gracefully during application shutdown.
    pub async fn shutdown(&self) {
        let waiters: Vec<(String, Arc<tokio::sync::Notify>)> = {
            let active = self.active.lock().await;
            let mut list = Vec::with_capacity(active.len());
            for (id, handle) in active.iter() {
                *handle.stop_reason.lock().await = StopReason::Pause;
                handle.token.cancel();
                list.push((id.clone(), handle.done_notify.clone()));
            }
            list
        };

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        for (id, notify) in waiters {
            wait_for_worker_exit(&self.active, &id, &notify, deadline).await;
        }
    }

    /// Pause all active or queued downloads when Offline Mode (zero internet access) is enabled.
    pub async fn pause_all_for_offline(&self) -> Vec<String> {
        let mut paused_ids = Vec::new();
        {
            let active = self.active.lock().await;
            for (id, handle) in active.iter() {
                *handle.stop_reason.lock().await = StopReason::OfflinePause;
                handle.token.cancel();
                paused_ids.push(id.clone());
            }
        }

        let offline_msg =
            "Paused: Internet access turned off (Offline Mode). Turn it back on in Settings to resume.";
        if let Ok(records) = self.db.list_downloads() {
            for rec in records {
                if matches!(
                    rec.status,
                    DownloadStatus::Queued | DownloadStatus::Downloading
                ) && !paused_ids.contains(&rec.id)
                {
                    let _ = self.db.update_download_progress(
                        &rec.id,
                        DownloadStatus::Paused,
                        rec.bytes_downloaded,
                        rec.bytes_total,
                        Some(offline_msg),
                    );
                    let _ = self.events_tx.send(DownloadEvent {
                        download_id: rec.id.clone(),
                        model_id: rec.model_id,
                        hf_repo: rec.hf_repo,
                        status: DownloadStatus::Paused,
                        bytes_downloaded: rec.bytes_downloaded,
                        bytes_total: rec.bytes_total,
                        speed_bytes_per_sec: 0.0,
                        eta_seconds: None,
                        current_file: rec.current_file,
                        phase_message: Some(
                            "Paused: Internet access turned off (Offline Mode).".into(),
                        ),
                        error: Some(
                            "Internet access is turned off. Turn off Offline Mode in Settings to resume."
                                .into(),
                        ),
                    });
                    paused_ids.push(rec.id);
                }
            }
        }

        paused_ids
    }

    fn model_dir_for_repo(&self, hf_repo: &str) -> PathBuf {
        let cfg = self.config_store.get();
        cfg.models_dir
            .join("huggingface")
            .join(sanitize_path_segment(hf_repo))
    }

    async fn enrich_existing_record(
        &self,
        snapshot: ActiveLiveSnapshot,
    ) -> Result<Option<DownloadRecord>> {
        let Some(mut rec) = self.db.get_download(&snapshot.id)? else {
            return Ok(None);
        };
        rec.bytes_downloaded = *snapshot.live_bytes.lock().await;
        rec.speed_bytes_per_sec = *snapshot.live_speed.lock().await;
        rec.eta_seconds = *snapshot.live_eta.lock().await;
        rec.current_file = snapshot.live_file.lock().await.clone();
        Ok(Some(rec))
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_and_spawn_worker_locked(
        &self,
        active_guard: &mut HashMap<String, ActiveDownload>,
        record: DownloadRecord,
        dest_paths: Vec<PathBuf>,
        readme_md: Option<String>,
        license: Option<String>,
        hub_capabilities: Vec<String>,
        display_name_hint: Option<String>,
    ) {
        let token = CancellationToken::new();
        let stop_reason = Arc::new(Mutex::new(StopReason::None));
        let live_bytes = Arc::new(Mutex::new(record.bytes_downloaded));
        let live_speed = Arc::new(Mutex::new(0.0f64));
        let live_eta = Arc::new(Mutex::new(None));
        let live_file = Arc::new(Mutex::new(None));
        let done_notify = Arc::new(tokio::sync::Notify::new());

        let handle = ActiveDownload {
            token: token.clone(),
            stop_reason: stop_reason.clone(),
            live_bytes_downloaded: live_bytes.clone(),
            live_speed_bps: live_speed.clone(),
            live_eta_seconds: live_eta.clone(),
            live_current_file: live_file.clone(),
            dest_paths,
            done_notify: done_notify.clone(),
        };

        active_guard.insert(record.id.clone(), handle);

        let http = self.http.clone();
        let config_store = self.config_store.clone();
        let db = self.db.clone();
        let hub = self.hub.clone();
        let events_tx = self.events_tx.clone();
        let active_map = self.active.clone();
        let target_dir = self.model_dir_for_repo(&record.hf_repo);

        tokio::spawn(async move {
            let download_id = record.id.clone();
            let res = run_download_job(
                &http,
                &config_store,
                &db,
                &hub,
                &events_tx,
                &target_dir,
                &record,
                readme_md,
                license,
                hub_capabilities,
                display_name_hint,
                token,
                live_bytes.clone(),
                live_speed.clone(),
                live_eta.clone(),
                live_file.clone(),
            )
            .await;

            let reason = *stop_reason.lock().await;
            let final_bytes = *live_bytes.lock().await;

            match res {
                Ok(()) => {}
                Err(CaseError::Cancelled) => {
                    if reason == StopReason::Cancel {
                        cleanup_part_files(&target_dir, &record.files);
                        let _ = db.update_download_progress(
                            &download_id,
                            DownloadStatus::Cancelled,
                            final_bytes,
                            record.bytes_total,
                            None,
                        );
                        let _ = events_tx.send(DownloadEvent {
                            download_id: download_id.clone(),
                            model_id: record.model_id.clone(),
                            hf_repo: record.hf_repo.clone(),
                            status: DownloadStatus::Cancelled,
                            bytes_downloaded: final_bytes,
                            bytes_total: record.bytes_total,
                            speed_bytes_per_sec: 0.0,
                            eta_seconds: None,
                            current_file: None,
                            phase_message: Some("Download cancelled".into()),
                            error: None,
                        });
                    } else if reason == StopReason::OfflinePause || config_store.is_offline() {
                        let offline_msg = "Paused: Internet access turned off (Offline Mode). Turn it back on in Settings to resume.";
                        let _ = db.update_download_progress(
                            &download_id,
                            DownloadStatus::Paused,
                            final_bytes,
                            record.bytes_total,
                            Some(offline_msg),
                        );
                        let _ = events_tx.send(DownloadEvent {
                            download_id: download_id.clone(),
                            model_id: record.model_id.clone(),
                            hf_repo: record.hf_repo.clone(),
                            status: DownloadStatus::Paused,
                            bytes_downloaded: final_bytes,
                            bytes_total: record.bytes_total,
                            speed_bytes_per_sec: 0.0,
                            eta_seconds: None,
                            current_file: None,
                            phase_message: Some(
                                "Paused: Internet access turned off (Offline Mode).".into(),
                            ),
                            error: Some(
                                "Internet access is turned off. Turn off Offline Mode in Settings to resume."
                                    .into(),
                            ),
                        });
                    } else {
                        let _ = db.update_download_progress(
                            &download_id,
                            DownloadStatus::Paused,
                            final_bytes,
                            record.bytes_total,
                            None,
                        );
                        let _ = events_tx.send(DownloadEvent {
                            download_id: download_id.clone(),
                            model_id: record.model_id.clone(),
                            hf_repo: record.hf_repo.clone(),
                            status: DownloadStatus::Paused,
                            bytes_downloaded: final_bytes,
                            bytes_total: record.bytes_total,
                            speed_bytes_per_sec: 0.0,
                            eta_seconds: None,
                            current_file: None,
                            phase_message: Some("Download paused".into()),
                            error: None,
                        });
                    }
                }
                Err(err) => {
                    let msg = err.to_string();
                    tracing::error!("download {} failed: {}", download_id, msg);
                    let _ = db.update_download_progress(
                        &download_id,
                        DownloadStatus::Failed,
                        final_bytes,
                        record.bytes_total,
                        Some(&msg),
                    );
                    let _ = events_tx.send(DownloadEvent {
                        download_id: download_id.clone(),
                        model_id: record.model_id.clone(),
                        hf_repo: record.hf_repo.clone(),
                        status: DownloadStatus::Failed,
                        bytes_downloaded: final_bytes,
                        bytes_total: record.bytes_total,
                        speed_bytes_per_sec: 0.0,
                        eta_seconds: None,
                        current_file: None,
                        phase_message: None,
                        error: Some(msg),
                    });
                }
            }

            active_map.lock().await.remove(&download_id);
            done_notify.notify_waiters();
        });
    }
}

struct ActiveLiveSnapshot {
    id: String,
    live_bytes: Arc<Mutex<u64>>,
    live_speed: Arc<Mutex<f64>>,
    live_eta: Arc<Mutex<Option<u64>>>,
    live_file: Arc<Mutex<Option<String>>>,
}

fn find_overlapping_active(
    active: &HashMap<String, ActiveDownload>,
    candidate_dests: &[PathBuf],
) -> Option<ActiveLiveSnapshot> {
    active.iter().find_map(|(id, handle)| {
        if paths_overlap(&handle.dest_paths, candidate_dests) {
            Some(ActiveLiveSnapshot {
                id: id.clone(),
                live_bytes: handle.live_bytes_downloaded.clone(),
                live_speed: handle.live_speed_bps.clone(),
                live_eta: handle.live_eta_seconds.clone(),
                live_file: handle.live_current_file.clone(),
            })
        } else {
            None
        }
    })
}

fn compute_dest_paths(target_dir: &Path, files: &[DownloadFileSpec]) -> Vec<PathBuf> {
    files
        .iter()
        .map(|f| safe_join_relative(target_dir, &f.filename))
        .collect()
}

fn paths_overlap(a: &[PathBuf], b: &[PathBuf]) -> bool {
    #[cfg(windows)]
    {
        a.iter().any(|pa| {
            let sa = pa.to_string_lossy().to_ascii_lowercase();
            b.iter()
                .any(|pb| pb.to_string_lossy().to_ascii_lowercase() == sa)
        })
    }
    #[cfg(not(windows))]
    {
        a.iter().any(|pa| b.contains(pa))
    }
}

async fn wait_for_worker_exit(
    active: &Arc<Mutex<HashMap<String, ActiveDownload>>>,
    id: &str,
    notify: &tokio::sync::Notify,
    deadline: tokio::time::Instant,
) {
    loop {
        let notified = notify.notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        if !active.lock().await.contains_key(id) {
            break;
        }
        let now = tokio::time::Instant::now();
        if now >= deadline {
            break;
        }
        if tokio::time::timeout(deadline - now, notified).await.is_err() {
            break;
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_download_job(
    http: &reqwest::Client,
    config_store: &Arc<ConfigStore>,
    db: &Arc<Database>,
    hub: &Arc<HubClient>,
    events_tx: &broadcast::Sender<DownloadEvent>,
    target_dir: &Path,
    record: &DownloadRecord,
    mut readme_md: Option<String>,
    mut license: Option<String>,
    mut hub_capabilities: Vec<String>,
    mut display_name_hint: Option<String>,
    cancel: CancellationToken,
    live_bytes: Arc<Mutex<u64>>,
    live_speed: Arc<Mutex<f64>>,
    live_eta: Arc<Mutex<Option<u64>>>,
    live_file: Arc<Mutex<Option<String>>>,
) -> Result<()> {
    tokio::fs::create_dir_all(target_dir).await?;
    let hf_token = config_store.get().hf_token;

    // Compute initial completed bytes across already-finished files or `.part` offsets
    let mut completed_prior_bytes: u64 = 0;
    let total_bytes: u64 = record.bytes_total.max(
        record.files.iter().map(|f| f.size_bytes).sum(),
    );

    db.update_download_progress(
        &record.id,
        DownloadStatus::Downloading,
        record.bytes_downloaded,
        total_bytes,
        None,
    )?;

    let mut ema_speed: f64 = 0.0;
    let mut last_tick = Instant::now();
    let mut bytes_since_tick: u64 = 0;
    let mut last_db_persist = Instant::now();

    let mut main_gguf_paths: Vec<PathBuf> = Vec::new();
    let mut mmproj_path: Option<PathBuf> = None;
    let mut primary_sha256: Option<String> = None;

    for file_spec in &record.files {
        if config_store.is_offline() || cancel.is_cancelled() {
            return Err(CaseError::Cancelled);
        }
        let dest_path = safe_join_relative(target_dir, &file_spec.filename);
        *live_file.lock().await = Some(file_spec.filename.clone());

        let base_offset_for_job = completed_prior_bytes;
        let record_id = record.id.clone();
        let model_id = record.model_id.clone();
        let hf_repo = record.hf_repo.clone();
        let current_fname = file_spec.filename.clone();

        let verified_sha = download_file_resumable(
            http,
            &file_spec.url,
            &dest_path,
            file_spec.sha256.as_deref(),
            Some(file_spec.size_bytes),
            hf_token.as_deref(),
            cancel.clone(),
            |file_downloaded, chunk_len, phase| {
                let agg_downloaded = (base_offset_for_job + file_downloaded).min(total_bytes.max(base_offset_for_job + file_downloaded));
                bytes_since_tick = bytes_since_tick.saturating_add(chunk_len);

                let now = Instant::now();
                let dt = now.duration_since(last_tick).as_secs_f64();
                let is_verifying = phase == TransferPhase::Verifying;

                if is_verifying || dt >= 0.25 {
                    if dt > 0.05 && !is_verifying {
                        let inst = bytes_since_tick as f64 / dt;
                        ema_speed = if ema_speed <= 0.0 {
                            inst
                        } else {
                            0.3 * inst + 0.7 * ema_speed
                        };
                    }
                    bytes_since_tick = 0;
                    last_tick = now;

                    let eta = if !is_verifying && ema_speed > 1.0 && total_bytes > agg_downloaded {
                        Some(((total_bytes - agg_downloaded) as f64 / ema_speed) as u64)
                    } else {
                        None
                    };

                    if let Ok(mut g) = live_bytes.try_lock() {
                        *g = agg_downloaded;
                    }
                    if let Ok(mut g) = live_speed.try_lock() {
                        *g = if is_verifying { 0.0 } else { ema_speed };
                    }
                    if let Ok(mut g) = live_eta.try_lock() {
                        *g = eta;
                    }

                    let status = if is_verifying {
                        DownloadStatus::Verifying
                    } else {
                        DownloadStatus::Downloading
                    };

                    if is_verifying || now.duration_since(last_db_persist) >= Duration::from_secs(1) {
                        let _ = db.update_download_progress(
                            &record_id,
                            status,
                            agg_downloaded,
                            total_bytes,
                            None,
                        );
                        last_db_persist = now;
                    }

                    let _ = events_tx.send(DownloadEvent {
                        download_id: record_id.clone(),
                        model_id: model_id.clone(),
                        hf_repo: hf_repo.clone(),
                        status,
                        bytes_downloaded: agg_downloaded,
                        bytes_total: total_bytes,
                        speed_bytes_per_sec: if is_verifying { 0.0 } else { ema_speed },
                        eta_seconds: eta,
                        current_file: Some(current_fname.clone()),
                        phase_message: if is_verifying {
                            Some(format!("Verifying SHA-256 for {current_fname}..."))
                        } else {
                            None
                        },
                        error: None,
                    });
                }
            },
        )
        .await?;

        let actual_size = tokio::fs::metadata(&dest_path)
            .await
            .map(|m| m.len())
            .unwrap_or(file_spec.size_bytes);
        completed_prior_bytes = completed_prior_bytes.saturating_add(actual_size);
        *live_bytes.lock().await = completed_prior_bytes;

        if file_spec.is_mmproj {
            mmproj_path = Some(dest_path);
        } else {
            if primary_sha256.is_none() {
                primary_sha256 = verified_sha.or_else(|| file_spec.sha256.clone());
            }
            main_gguf_paths.push(dest_path);
        }
    }

    let primary_path = main_gguf_paths.first().cloned().ok_or_else(|| {
        CaseError::Download("download contained no primary model file".into())
    })?;

    // If resumed after restart without cached readme/license, fetch card metadata best-effort
    if readme_md.is_none() {
        if let Ok(card) = hub.get_model_card(&record.hf_repo).await {
            readme_md = Some(card.readme_md);
            if license.is_none() {
                license = card.license;
            }
            if hub_capabilities.is_empty() {
                hub_capabilities = card.capabilities;
            }
            if display_name_hint.is_none() {
                display_name_hint = Some(card.name);
            }
        }
    }

    // Parse binary GGUF header metadata on blocking thread
    let parse_target = primary_path.clone();
    let gguf_meta = tokio::task::spawn_blocking(move || parse_gguf_file(&parse_target))
        .await
        .map_err(|e| CaseError::Internal(format!("gguf task join error: {e}")))?
        .ok();

    let mut capabilities = gguf_meta
        .as_ref()
        .map(|m| m.capabilities.clone())
        .unwrap_or_default();
    for cap in hub_capabilities {
        if !capabilities.iter().any(|c| c == &cap) {
            capabilities.push(cap);
        }
    }
    if mmproj_path.is_some() && !capabilities.iter().any(|c| c == "vision") {
        capabilities.push("vision".to_string());
    }
    if capabilities.is_empty() {
        capabilities.push("chat".to_string());
    }

    let display_name = gguf_meta
        .as_ref()
        .and_then(|m| m.name.clone())
        .or(display_name_hint)
        .unwrap_or_else(|| record.model_id.clone());

    let split_files: Vec<String> = if main_gguf_paths.len() > 1 {
        main_gguf_paths
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect()
    } else {
        Vec::new()
    };

    let model = ModelRecord {
        id: record.model_id.clone(),
        display_name,
        source: "huggingface".to_string(),
        hf_repo: Some(record.hf_repo.clone()),
        hf_filename: record.files.first().map(|f| f.filename.clone()),
        file_path: primary_path.to_string_lossy().to_string(),
        split_files,
        mmproj_path: mmproj_path.map(|p| p.to_string_lossy().to_string()),
        file_size_bytes: completed_prior_bytes,
        sha256: primary_sha256,
        architecture: gguf_meta.as_ref().and_then(|m| m.architecture.clone()),
        parameter_label: gguf_meta.as_ref().and_then(|m| m.size_label.clone()),
        quantization: gguf_meta
            .as_ref()
            .and_then(|m| m.quantization.clone())
            .or_else(|| {
                record
                    .model_id
                    .split_once(':')
                    .map(|(_, tag)| tag.to_ascii_uppercase())
            }),
        context_length: gguf_meta
            .as_ref()
            .and_then(|m| m.context_length.map(|v| v as u32)),
        capabilities,
        model_card_md: readme_md,
        license,
        created_at: chrono::Utc::now().to_rfc3339(),
    };

    db.upsert_model(&model)?;
    db.update_download_progress(
        &record.id,
        DownloadStatus::Completed,
        completed_prior_bytes,
        completed_prior_bytes.max(total_bytes),
        None,
    )?;

    let _ = events_tx.send(DownloadEvent {
        download_id: record.id.clone(),
        model_id: record.model_id.clone(),
        hf_repo: record.hf_repo.clone(),
        status: DownloadStatus::Completed,
        bytes_downloaded: completed_prior_bytes,
        bytes_total: completed_prior_bytes.max(total_bytes),
        speed_bytes_per_sec: 0.0,
        eta_seconds: Some(0),
        current_file: None,
        phase_message: Some("Ready".into()),
        error: None,
    });

    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransferPhase {
    Downloading,
    Verifying,
}

/// Resumable HTTP Range file downloader using `<dest>.part` + streaming SHA-256 verification
/// before atomic rename into `dest_path`.
#[allow(clippy::too_many_arguments)]
pub async fn download_file_resumable<F>(
    http: &reqwest::Client,
    url: &str,
    dest_path: &Path,
    expected_sha256: Option<&str>,
    expected_size: Option<u64>,
    auth_token: Option<&str>,
    cancel: CancellationToken,
    mut on_progress: F,
) -> Result<Option<String>>
where
    F: FnMut(u64, u64, TransferPhase),
{
    if let Some(parent) = dest_path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    // Fast path: destination already exists and passes verification
    if dest_path.exists() {
        if let Some(expected) = expected_sha256 {
            on_progress(
                tokio::fs::metadata(dest_path).await.map(|m| m.len()).unwrap_or(0),
                0,
                TransferPhase::Verifying,
            );
            let actual = compute_file_sha256(dest_path).await?;
            if actual.eq_ignore_ascii_case(expected) {
                return Ok(Some(actual));
            }
        } else if let Some(exp_sz) = expected_size {
            if exp_sz > 0 {
                if let Ok(meta) = tokio::fs::metadata(dest_path).await {
                    if meta.len() == exp_sz {
                        return Ok(None);
                    }
                }
            }
        }
    }

    let part_path = part_path_for(dest_path);
    let mut existing_offset = tokio::fs::metadata(&part_path)
        .await
        .map(|m| m.len())
        .unwrap_or(0);

    // If `.part` is already at exact expected size, skip directly to SHA-256 check
    let already_complete = expected_size
        .filter(|&sz| sz > 0 && existing_offset == sz)
        .is_some();

    if !already_complete {
        let initial_headers = build_download_headers(
            auth_token,
            if existing_offset > 0 {
                Some(existing_offset)
            } else {
                None
            },
        );

        let mut resp = tokio::select! {
            _ = cancel.cancelled() => return Err(CaseError::Cancelled),
            res = http.get(url).headers(initial_headers).send() => {
                res.map_err(|e| CaseError::Download(format!("HTTP request failed: {e}")))?
            }
        };

        if resp.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            let can_accept_416 = existing_offset > 0
                && (expected_sha256.is_some()
                    || expected_size
                        .map(|sz| sz > 0 && sz == existing_offset)
                        .unwrap_or(false));
            if !can_accept_416 {
                let _ = tokio::fs::remove_file(&part_path).await;
                existing_offset = 0;
                let fresh_headers = build_download_headers(auth_token, None);
                resp = tokio::select! {
                    _ = cancel.cancelled() => return Err(CaseError::Cancelled),
                    res = http.get(url).headers(fresh_headers).send() => {
                        res.map_err(|e| CaseError::Download(format!("HTTP request failed: {e}")))?
                    }
                };
            }
        }

        let status = resp.status();
        let (mut file, mut written) = if status == reqwest::StatusCode::PARTIAL_CONTENT {
            let f = tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&part_path)
                .await?;
            (f, existing_offset)
        } else if status == reqwest::StatusCode::OK {
            // Server ignored Range or offset was 0 -> start cleanly from 0
            let f = tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
                .await?;
            (f, 0u64)
        } else if status == reqwest::StatusCode::RANGE_NOT_SATISFIABLE
            && existing_offset > 0
            && (expected_sha256.is_some()
                || expected_size
                    .map(|sz| sz > 0 && sz == existing_offset)
                    .unwrap_or(false))
        {
            // Possibly already fully downloaded or stale part; verified by SHA-256 or exact expected_size below
            let f = tokio::fs::OpenOptions::new()
                .read(true)
                .open(&part_path)
                .await?;
            (f, existing_offset)
        } else if status == reqwest::StatusCode::UNAUTHORIZED
            || status == reqwest::StatusCode::FORBIDDEN
        {
            return Err(CaseError::Download(
                "Access denied (HTTP 401/403). Configure a Hugging Face token in Settings for gated models.".into(),
            ));
        } else {
            return Err(CaseError::Download(format!(
                "download server returned HTTP {status} for {url}"
            )));
        };

        if status != reqwest::StatusCode::RANGE_NOT_SATISFIABLE {
            let mut stream = resp.bytes_stream();
            loop {
                let next_chunk = tokio::select! {
                    _ = cancel.cancelled() => {
                        let _ = file.flush().await;
                        return Err(CaseError::Cancelled);
                    }
                    item = stream.next() => item,
                };
                match next_chunk {
                    Some(Ok(chunk)) => {
                        file.write_all(&chunk).await?;
                        let len = chunk.len() as u64;
                        written = written.saturating_add(len);
                        on_progress(written, len, TransferPhase::Downloading);
                    }
                    Some(Err(e)) => {
                        let _ = file.flush().await;
                        return Err(CaseError::Download(format!("stream read error: {e}")));
                    }
                    None => break,
                }
            }
            file.flush().await?;
        }
        existing_offset = written;
    }

    // Verify SHA-256 if expected digest is provided
    on_progress(existing_offset, 0, TransferPhase::Verifying);
    let computed_sha = if let Some(expected) = expected_sha256 {
        let actual = compute_file_sha256(&part_path).await?;
        if !actual.eq_ignore_ascii_case(expected) {
            let _ = tokio::fs::remove_file(&part_path).await;
            return Err(CaseError::Download(format!(
                "SHA-256 verification failed for {}: expected {}, got {}",
                dest_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("file"),
                expected,
                actual
            )));
        }
        Some(actual)
    } else {
        None
    };

    // Atomic rename `.part` -> final destination (replace existing on Windows)
    if dest_path.exists() {
        let _ = tokio::fs::remove_file(dest_path).await;
    }
    tokio::fs::rename(&part_path, dest_path).await?;

    Ok(computed_sha)
}

/// Compute lowercase hex SHA-256 of a file using streaming 1 MiB reads.
pub async fn compute_file_sha256(path: &Path) -> Result<String> {
    let mut file = tokio::fs::File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn build_download_headers(auth_token: Option<&str>, range_offset: Option<u64>) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(USER_AGENT, HeaderValue::from_static("Case/0.1.0"));
    if let Some(tok) = auth_token {
        if let Ok(val) = HeaderValue::from_str(&format!("Bearer {tok}")) {
            headers.insert(AUTHORIZATION, val);
        }
    }
    if let Some(offset) = range_offset.filter(|&o| o > 0) {
        if let Ok(val) = HeaderValue::from_str(&format!("bytes={offset}-")) {
            headers.insert(RANGE, val);
        }
    }
    headers
}

pub fn part_path_for(dest: &Path) -> PathBuf {
    let mut os: OsString = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

fn safe_join_relative(target_dir: &Path, filename: &str) -> PathBuf {
    let mut dest = target_dir.to_path_buf();
    let mut pushed = false;
    for comp in Path::new(filename).components() {
        if let std::path::Component::Normal(seg) = comp {
            dest.push(seg);
            pushed = true;
        }
    }
    if pushed {
        dest
    } else {
        target_dir.join(sanitize_path_segment(filename))
    }
}

fn cleanup_part_files(target_dir: &Path, files: &[DownloadFileSpec]) {
    for f in files {
        let part = part_path_for(&safe_join_relative(target_dir, &f.filename));
        let _ = std::fs::remove_file(part);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn paths_overlap_detects_shared_destinations() {
        let a = vec![PathBuf::from("models/org/file1.gguf")];
        let b = vec![
            PathBuf::from("models/org/other.gguf"),
            PathBuf::from("models/org/file1.gguf"),
        ];
        let c = vec![PathBuf::from("models/org/file2.gguf")];
        assert!(paths_overlap(&a, &b));
        assert!(!paths_overlap(&a, &c));
    }

    #[tokio::test]
    async fn http_416_with_stale_part_and_no_hash_refetches_from_zero() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let mut seen_requests = Vec::new();
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap();
                let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
                let has_range = req_str
                    .lines()
                    .any(|l| l.to_ascii_lowercase().starts_with("range:"));
                seen_requests.push(has_range);

                let resp = if has_range {
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        .to_string()
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\nfreshdata"
                        .to_string()
                };
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
            seen_requests
        });

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("model.gguf");
        let part = part_path_for(&dest);
        tokio::fs::write(&part, b"stale-oversized-part-data")
            .await
            .unwrap();

        let http = reqwest::Client::new();
        let url = format!("http://{addr}/model.gguf");
        let sha = download_file_resumable(
            &http,
            &url,
            &dest,
            None,
            Some(9),
            None,
            CancellationToken::new(),
            |_, _, _| {},
        )
        .await
        .expect("416 should recover by refetching from byte 0");

        assert!(sha.is_none());
        let final_bytes = tokio::fs::read(&dest).await.unwrap();
        assert_eq!(final_bytes, b"freshdata");
        assert!(!part.exists());

        let seen = server.await.unwrap();
        assert_eq!(seen, vec![true, false]);
    }
}
