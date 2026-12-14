pub mod config;
pub mod db;
pub mod downloader;
pub mod engine;
pub mod gguf;
pub mod hardware;
pub mod hub;
pub mod modelfile;
pub mod reasoning;
pub mod types;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

pub use config::ConfigStore;
pub use db::Database;
pub use downloader::DownloadManager;
pub use engine::{EngineInstaller, RuntimeSupervisor};
pub use gguf::parse_gguf_file;
pub use hardware::{estimate_fit, probe_hardware};
pub use hub::HubClient;
pub use modelfile::{parse_modelfile, resolve_model};
pub use reasoning::ReasoningParser;
pub use types::*;

/// Shared application context passed into `case-server`, `case-cli`, and Tauri host.
pub struct CaseContext {
    pub data_dir: PathBuf,
    pub config_store: Arc<ConfigStore>,
    pub db: Arc<Database>,
    pub hardware: Arc<HardwareProfile>,
    pub hub: Arc<HubClient>,
    pub downloads: Arc<DownloadManager>,
    pub engine: Arc<EngineInstaller>,
    pub supervisor: Arc<RuntimeSupervisor>,
    shutdown_token: CancellationToken,
}

impl CaseContext {
    /// Initialize `CaseContext` using the default platform data directory (`%LOCALAPPDATA%\Case`).
    pub fn new() -> Result<Arc<Self>> {
        let data_dir = config::default_data_dir()?;
        Self::with_data_dir(data_dir)
    }

    /// Initialize `CaseContext` in an explicit data directory (ideal for isolated tests).
    pub fn with_data_dir(data_dir: PathBuf) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&data_dir)?;
        let config_store = Arc::new(ConfigStore::load_or_create(&data_dir)?);
        let cfg = config_store.get();
        std::fs::create_dir_all(&cfg.models_dir)?;
        std::fs::create_dir_all(&cfg.runtime_dir)?;

        let db_path = data_dir.join("case.db");
        let db = Arc::new(Database::open(&db_path)?);
        let hardware = Arc::new(hardware::probe_hardware());
        let hub = Arc::new(HubClient::new(config_store.clone(), hardware.clone())?);
        let downloads = Arc::new(DownloadManager::new(
            config_store.clone(),
            db.clone(),
            hub.clone(),
        )?);
        let engine = Arc::new(EngineInstaller::new(config_store.clone(), hardware.clone())?);
        let supervisor = Arc::new(RuntimeSupervisor::new(
            config_store.clone(),
            hardware.clone(),
            engine.clone(),
        ));

        let shutdown_token = CancellationToken::new();
        supervisor.start_keep_alive_sweeper(shutdown_token.clone());

        Ok(Arc::new(Self {
            data_dir,
            config_store,
            db,
            hardware,
            hub,
            downloads,
            engine,
            supervisor,
            shutdown_token,
        }))
    }

    /// Return the current persisted configuration snapshot.
    pub fn config(&self) -> AppConfig {
        self.config_store.get()
    }

    /// Patch and persist configuration.
    pub fn update_config(&self, patch: AppConfigPatch) -> Result<AppConfig> {
        let updated = self.config_store.update(patch)?;
        std::fs::create_dir_all(&updated.models_dir)?;
        std::fs::create_dir_all(&updated.runtime_dir)?;
        Ok(updated)
    }

    /// Return storage paths and available disk space for the configured model directory.
    pub fn storage_info(&self) -> StorageInfo {
        let cfg = self.config_store.get();
        let (free_bytes, total_bytes) = hardware::disk_space_for_path(&cfg.models_dir);
        StorageInfo {
            models_dir: cfg.models_dir.to_string_lossy().to_string(),
            runtime_dir: cfg.runtime_dir.to_string_lossy().to_string(),
            config_path: self.config_store.path().to_string_lossy().to_string(),
            free_bytes,
            total_bytes,
        }
    }

    /// Resolve a model or preset ID into its base model, merged system prompt, and parameters.
    pub fn resolve_model(&self, id: &str) -> Result<ResolvedModel> {
        let cfg = self.config_store.get();
        modelfile::resolve_model(&self.db, id, cfg.default_ctx_size)
    }

    /// Ensure the requested model (or preset's base model) is loaded into `llama-server`.
    pub async fn ensure_model_loaded(
        &self,
        model_id: &str,
        opts: LoadOptions,
    ) -> Result<(ResolvedModel, LoadedModelInfo)> {
        let resolved = self.resolve_model(model_id)?;
        let loaded = self.supervisor.ensure_loaded(&resolved, opts).await?;
        Ok((resolved, loaded))
    }

    /// Unload the currently active `llama-server` model if one is running.
    pub async fn unload_model(&self) -> Result<()> {
        self.supervisor.unload().await
    }

    /// Return metadata about the currently loaded model, if any.
    pub async fn loaded_model(&self) -> Option<LoadedModelInfo> {
        self.supervisor.status().await
    }

    /// Start a resumable Hugging Face download from an explicit request.
    pub async fn start_download(&self, req: StartDownloadRequest) -> Result<DownloadRecord> {
        self.downloads.start_download(req).await
    }

    /// Resolve a curated alias (e.g. `"qwen3:4b"`) or Hugging Face spec (`"owner/repo[:quant]"`)
    /// and begin downloading it.
    pub async fn pull_spec(&self, spec: &str) -> Result<DownloadRecord> {
        let req = self.hub.resolve_pull_spec(spec)?;
        self.downloads.start_download(req).await
    }

    /// Import a local `.gguf` file (copy or reference) and register it in SQLite.
    pub async fn import_local_model(&self, req: ImportModelRequest) -> Result<ModelRecord> {
        let cfg = self.config_store.get();
        let record = hub::import_local_gguf(&cfg.models_dir, req).await?;
        self.db.upsert_model(&record)?;
        Ok(record)
    }

    /// Create or update a custom model preset from an Ollama-compatible `Modelfile`.
    pub fn create_preset_from_modelfile(
        &self,
        preset_id: &str,
        modelfile_src: &str,
    ) -> Result<PresetRecord> {
        let parsed = modelfile::parse_modelfile(modelfile_src)?;
        // Verify base model exists (or resolve chained preset to its base model)
        let base_model_id = if let Some(existing_preset) = self.db.get_preset(&parsed.from)? {
            existing_preset.base_model_id
        } else if self.db.get_model(&parsed.from)?.is_some() {
            parsed.from.clone()
        } else {
            return Err(CaseError::NotFound(format!(
                "base model '{}' not found; pull or import it first",
                parsed.from
            )));
        };

        let now = chrono::Utc::now().to_rfc3339();
        let existing = self.db.get_preset(preset_id)?;
        let record = PresetRecord {
            id: preset_id.to_string(),
            base_model_id,
            system_prompt: parsed.system,
            template: parsed.template,
            parameters: parsed.parameters,
            modelfile_raw: Some(parsed.raw),
            created_at: existing
                .as_ref()
                .map(|p| p.created_at.clone())
                .unwrap_or_else(|| now.clone()),
            updated_at: now,
        };
        self.db.upsert_preset(&record)?;
        Ok(record)
    }

    /// Delete a preset or model. If deleting a model whose files live inside `models_dir`,
    /// removes unused GGUF files from disk (never deletes external referenced files outside `models_dir`).
    pub async fn delete_model_or_preset(&self, id: &str) -> Result<()> {
        if self.db.get_preset(id)?.is_some() {
            self.db.delete_preset(id)?;
            return Ok(());
        }

        let model = self
            .db
            .get_model(id)?
            .ok_or_else(|| CaseError::NotFound(format!("model or preset '{}' not found", id)))?;

        // Unload if currently active
        if let Some(loaded) = self.supervisor.status().await {
            if loaded.base_model_id == model.id || loaded.model_id == model.id {
                let _ = self.supervisor.unload().await;
            }
        }

        self.db.delete_model(&model.id)?;

        // Delete managed files inside models_dir if no other model references them
        let cfg = self.config_store.get();
        let remaining = self.db.list_models()?;
        let mut candidates = vec![model.file_path.clone()];
        candidates.extend(model.split_files.clone());
        if let Some(mm) = &model.mmproj_path {
            candidates.push(mm.clone());
        }

        let Ok(canonical_models_dir) = std::fs::canonicalize(&cfg.models_dir) else {
            return Ok(());
        };

        for path_str in candidates {
            let p = Path::new(&path_str);
            let Ok(canonical_p) = std::fs::canonicalize(p) else {
                continue;
            };
            if !canonical_p.starts_with(&canonical_models_dir) || canonical_p == canonical_models_dir {
                continue;
            }
            let still_referenced = remaining.iter().any(|m| {
                m.file_path == path_str
                    || m.split_files.iter().any(|s| s == &path_str)
                    || m.mmproj_path.as_deref() == Some(path_str.as_str())
            });
            if !still_referenced && canonical_p.exists() {
                let _ = std::fs::remove_file(&canonical_p);
            }
        }

        Ok(())
    }

    /// Gracefully shut down background tasks, active downloads, and `llama-server`.
    pub async fn shutdown(&self) {
        self.shutdown_token.cancel();
        self.downloads.shutdown().await;
        let _ = self.supervisor.unload().await;
    }
}
