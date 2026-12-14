use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use thiserror::Error;

/// Core error type returned by `case-core` operations.
#[derive(Debug, Error)]
pub enum CaseError {
    #[error("configuration error: {0}")]
    Config(String),
    #[error("database error: {0}")]
    Database(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("http error: {0}")]
    Http(String),
    #[error("gguf parse error: {0}")]
    Gguf(String),
    #[error("modelfile parse error: {0}")]
    Modelfile(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid input: {0}")]
    InvalidInput(String),
    #[error("download error: {0}")]
    Download(String),
    #[error("engine error: {0}")]
    Engine(String),
    #[error("operation cancelled")]
    Cancelled,
    #[error("offline mode enabled: {0}")]
    Offline(String),
    #[error("internal error: {0}")]
    Internal(String),
}

pub type Result<T> = std::result::Result<T, CaseError>;

// ---------------------------------------------------------------------------
// Configuration
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccelerationMode {
    #[default]
    Auto,
    Gpu,
    Cpu,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub models_dir: PathBuf,
    pub runtime_dir: PathBuf,
    /// Seconds before an idle model is unloaded. `0` = immediate, `-1` = never unload.
    pub keep_alive_seconds: i64,
    pub acceleration: AccelerationMode,
    /// `-1` = offload all layers automatically, `0` = CPU only, `>0` = explicit layer count.
    pub gpu_layers: i32,
    pub default_ctx_size: u32,
    #[serde(default)]
    pub hf_token: Option<String>,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default = "default_true")]
    pub minimize_to_tray: bool,
    #[serde(default)]
    pub offline_mode: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AppConfigPatch {
    pub host: Option<String>,
    pub port: Option<u16>,
    pub models_dir: Option<PathBuf>,
    pub runtime_dir: Option<PathBuf>,
    pub keep_alive_seconds: Option<i64>,
    pub acceleration: Option<AccelerationMode>,
    pub gpu_layers: Option<i32>,
    pub default_ctx_size: Option<u32>,
    /// Provide `Some("")` to clear the stored token.
    pub hf_token: Option<String>,
    pub theme: Option<ThemeMode>,
    pub minimize_to_tray: Option<bool>,
    pub offline_mode: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StorageInfo {
    pub models_dir: String,
    pub runtime_dir: String,
    pub config_path: String,
    pub free_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

// ---------------------------------------------------------------------------
// Hardware & Fit Estimation
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComputeBackend {
    Cuda,
    Vulkan,
    Metal,
    Cpu,
}

impl ComputeBackend {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Cuda => "cuda",
            Self::Vulkan => "vulkan",
            Self::Metal => "metal",
            Self::Cpu => "cpu",
        }
    }
}

impl std::fmt::Display for ComputeBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuInfo {
    pub name: String,
    pub vendor: String,
    pub vram_bytes: Option<u64>,
    pub backend: ComputeBackend,
    pub is_integrated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareProfile {
    pub os: String,
    pub arch: String,
    pub total_ram_bytes: u64,
    pub available_ram_bytes: u64,
    pub cpu_brand: String,
    pub cpu_physical_cores: usize,
    pub cpu_logical_cores: usize,
    pub has_avx2: bool,
    pub gpus: Vec<GpuInfo>,
    pub recommended_backend: ComputeBackend,
    pub summary: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FitTier {
    Comfortable,
    Tight,
    TooLarge,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FitEstimate {
    pub tier: FitTier,
    pub estimated_ram_bytes: u64,
    pub usable_memory_bytes: u64,
    pub utilization_ratio: f64,
    pub label: String,
    pub explanation: String,
}

// ---------------------------------------------------------------------------
// GGUF Metadata
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GgufMetadata {
    pub version: u32,
    pub tensor_count: u64,
    pub kv_count: u64,
    pub architecture: Option<String>,
    pub name: Option<String>,
    pub file_type: Option<u32>,
    pub quantization: Option<String>,
    pub size_label: Option<String>,
    pub context_length: Option<u64>,
    pub embedding_length: Option<u64>,
    pub chat_template: Option<String>,
    pub capabilities: Vec<String>,
    pub is_mmproj: bool,
    pub raw_metadata: BTreeMap<String, serde_json::Value>,
}

// ---------------------------------------------------------------------------
// Models, Presets & Modelfiles
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ModelParameters {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_p: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_k: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeat_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_ctx: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub num_predict: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirostat: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirostat_tau: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mirostat_eta: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub presence_penalty: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequency_penalty: Option<f32>,
}

impl ModelParameters {
    /// Overlay non-None fields from `other` onto `self`.
    pub fn merge_with(&self, other: &ModelParameters) -> ModelParameters {
        ModelParameters {
            temperature: other.temperature.or(self.temperature),
            top_p: other.top_p.or(self.top_p),
            top_k: other.top_k.or(self.top_k),
            repeat_penalty: other.repeat_penalty.or(self.repeat_penalty),
            num_ctx: other.num_ctx.or(self.num_ctx),
            num_predict: other.num_predict.or(self.num_predict),
            seed: other.seed.or(self.seed),
            stop: if !other.stop.is_empty() {
                other.stop.clone()
            } else {
                self.stop.clone()
            },
            mirostat: other.mirostat.or(self.mirostat),
            mirostat_tau: other.mirostat_tau.or(self.mirostat_tau),
            mirostat_eta: other.mirostat_eta.or(self.mirostat_eta),
            presence_penalty: other.presence_penalty.or(self.presence_penalty),
            frequency_penalty: other.frequency_penalty.or(self.frequency_penalty),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelRecord {
    pub id: String,
    pub display_name: String,
    /// `"curated" | "huggingface" | "local"`
    pub source: String,
    pub hf_repo: Option<String>,
    pub hf_filename: Option<String>,
    pub file_path: String,
    #[serde(default)]
    pub split_files: Vec<String>,
    pub mmproj_path: Option<String>,
    pub file_size_bytes: u64,
    pub sha256: Option<String>,
    pub architecture: Option<String>,
    pub parameter_label: Option<String>,
    pub quantization: Option<String>,
    pub context_length: Option<u32>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    pub model_card_md: Option<String>,
    pub license: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PresetRecord {
    pub id: String,
    pub base_model_id: String,
    pub system_prompt: Option<String>,
    pub template: Option<String>,
    pub parameters: ModelParameters,
    pub modelfile_raw: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedModelfile {
    pub from: String,
    pub system: Option<String>,
    pub template: Option<String>,
    pub parameters: ModelParameters,
    pub license: Option<String>,
    pub raw: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedModel {
    pub requested_id: String,
    pub base_model: ModelRecord,
    pub preset: Option<PresetRecord>,
    pub system_prompt: Option<String>,
    pub template: Option<String>,
    pub parameters: ModelParameters,
    pub effective_ctx_size: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportModelRequest {
    pub file_path: String,
    pub name: Option<String>,
    pub display_name: Option<String>,
    pub mmproj_path: Option<String>,
    #[serde(default, alias = "copy")]
    pub copy_to_models_dir: bool,
}

// ---------------------------------------------------------------------------
// Chats & Messages
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MessageMetrics {
    pub ttft_ms: Option<u64>,
    pub tok_per_sec: Option<f64>,
    pub prompt_tokens: Option<u32>,
    pub eval_tokens: Option<u32>,
    #[serde(alias = "total_ms")]
    pub total_duration_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatRecord {
    pub id: String,
    pub title: String,
    pub model_id: String,
    pub system_prompt: Option<String>,
    pub params: Option<ModelParameters>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MessageRecord {
    pub id: String,
    pub chat_id: String,
    pub role: String,
    pub content: String,
    pub reasoning: Option<String>,
    #[serde(default)]
    pub images: Vec<String>,
    pub metrics: Option<MessageMetrics>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatWithMessages {
    pub chat: ChatRecord,
    pub messages: Vec<MessageRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateChatRequest {
    pub title: Option<String>,
    pub model_id: String,
    pub system_prompt: Option<String>,
    pub params: Option<ModelParameters>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct UpdateChatRequest {
    pub title: Option<String>,
    pub model_id: Option<String>,
    pub system_prompt: Option<String>,
    pub params: Option<ModelParameters>,
}

// ---------------------------------------------------------------------------
// Curated Catalog & Hugging Face Hub
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CuratedModel {
    pub id: String,
    pub name: String,
    pub tagline: String,
    pub category: String,
    pub hf_repo: String,
    pub default_quant: String,
    pub parameter_label: String,
    pub capabilities: Vec<String>,
    pub approx_size_bytes: u64,
    pub context_length: u32,
    #[serde(default)]
    pub fit: Option<FitEstimate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfModelSummary {
    pub repo_id: String,
    pub author: String,
    pub name: String,
    pub downloads: u64,
    pub likes: u64,
    pub last_modified: Option<String>,
    pub tags: Vec<String>,
    pub pipeline_tag: Option<String>,
    pub gated: bool,
    pub capabilities: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfQuantFile {
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfMmprojFile {
    pub filename: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    pub download_url: String,
    pub precision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfQuantOption {
    pub quant: String,
    pub model_id: String,
    pub primary_filename: String,
    pub files: Vec<HfQuantFile>,
    pub is_split: bool,
    pub total_size_bytes: u64,
    pub mmproj: Option<HfMmprojFile>,
    pub recommended: bool,
    pub fit: FitEstimate,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HfModelCard {
    pub repo_id: String,
    pub author: String,
    pub name: String,
    pub downloads: u64,
    pub likes: u64,
    pub license: Option<String>,
    pub pipeline_tag: Option<String>,
    pub tags: Vec<String>,
    pub gated: bool,
    pub capabilities: Vec<String>,
    pub readme_md: String,
    pub frontmatter: Option<serde_json::Value>,
    pub quants: Vec<HfQuantOption>,
    pub mmproj_files: Vec<HfMmprojFile>,
    #[serde(default)]
    pub related_gguf_repos: Vec<HfModelSummary>,
    pub hardware_summary: String,
}

// ---------------------------------------------------------------------------
// Downloads
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    Queued,
    Downloading,
    Paused,
    Verifying,
    Completed,
    Failed,
    Cancelled,
}

impl DownloadStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Downloading => "downloading",
            Self::Paused => "paused",
            Self::Verifying => "verifying",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse_status(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "downloading" => Self::Downloading,
            "paused" => Self::Paused,
            "verifying" => Self::Verifying,
            "completed" => Self::Completed,
            "failed" => Self::Failed,
            "cancelled" => Self::Cancelled,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadFileSpec {
    pub filename: String,
    pub url: String,
    pub size_bytes: u64,
    pub sha256: Option<String>,
    #[serde(default)]
    pub is_mmproj: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRecord {
    pub id: String,
    pub model_id: String,
    pub hf_repo: String,
    pub files: Vec<DownloadFileSpec>,
    pub status: DownloadStatus,
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
    #[serde(default)]
    pub speed_bytes_per_sec: f64,
    #[serde(default)]
    pub eta_seconds: Option<u64>,
    #[serde(default)]
    pub current_file: Option<String>,
    pub error_message: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StartDownloadRequest {
    #[serde(alias = "repo")]
    pub hf_repo: String,
    pub quant: Option<String>,
    pub model_id: Option<String>,
    pub filename: Option<String>,
    pub mmproj_filename: Option<String>,
    pub include_mmproj: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadEvent {
    pub download_id: String,
    pub model_id: String,
    pub hf_repo: String,
    pub status: DownloadStatus,
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
    pub speed_bytes_per_sec: f64,
    pub eta_seconds: Option<u64>,
    pub current_file: Option<String>,
    pub phase_message: Option<String>,
    pub error: Option<String>,
}

// ---------------------------------------------------------------------------
// Engine & Runtime Supervisor
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineStatus {
    pub installed: bool,
    pub version: Option<String>,
    pub backend: Option<ComputeBackend>,
    pub binary_path: Option<String>,
    pub recommended_backend: ComputeBackend,
    pub update_available: Option<String>,
    pub installing: bool,
    pub last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EngineInstallProgress {
    pub stage: String,
    pub version: Option<String>,
    pub backend: Option<ComputeBackend>,
    pub bytes_downloaded: u64,
    pub bytes_total: u64,
    pub percent: f64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoadedModelInfo {
    pub model_id: String,
    pub base_model_id: String,
    pub port: u16,
    pub base_url: String,
    pub ctx_size: u32,
    pub gpu_layers: i32,
    pub backend: ComputeBackend,
    pub fallback_warning: Option<String>,
    pub embeddings_mode: bool,
    pub has_mmproj: bool,
    pub estimated_ram_bytes: u64,
    pub loaded_at: String,
    pub last_used_at: String,
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LoadOptions {
    pub ctx_size: Option<u32>,
    #[serde(default)]
    pub embeddings: bool,
    pub keep_alive_seconds: Option<i64>,
}

// ---------------------------------------------------------------------------
// Reasoning Parser Output
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningChunk {
    pub reasoning: String,
    pub content: String,
}
