use crate::types::{AccelerationMode, AppConfig, AppConfigPatch, CaseError, Result, ThemeMode};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

/// Returns the default platform-specific data directory (`%LOCALAPPDATA%\Case` on Windows).
pub fn default_data_dir() -> Result<PathBuf> {
    if let Ok(override_dir) = std::env::var("CASE_DATA_DIR") {
        if !override_dir.trim().is_empty() {
            return Ok(PathBuf::from(override_dir));
        }
    }
    let base = dirs::data_local_dir()
        .or_else(dirs::home_dir)
        .ok_or_else(|| CaseError::Config("unable to resolve local application data dir".into()))?;
    Ok(base.join("Case"))
}

impl AppConfig {
    pub fn default_for_dir(data_dir: &Path) -> Self {
        Self {
            host: "127.0.0.1".to_string(),
            port: 11435,
            models_dir: data_dir.join("models"),
            runtime_dir: data_dir.join("runtime"),
            keep_alive_seconds: 300,
            acceleration: AccelerationMode::Auto,
            gpu_layers: -1,
            default_ctx_size: 4096,
            hf_token: None,
            theme: ThemeMode::Dark,
            minimize_to_tray: true,
            offline_mode: false,
        }
    }
}

/// Thread-safe persisted configuration store backed by `config.json`.
pub struct ConfigStore {
    path: PathBuf,
    inner: RwLock<AppConfig>,
}

impl ConfigStore {
    pub fn load_or_create(data_dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(data_dir)?;
        let path = data_dir.join("config.json");
        let cfg = if path.exists() {
            let raw = std::fs::read_to_string(&path)?;
            match serde_json::from_str::<AppConfig>(&raw) {
                Ok(parsed) => parsed,
                Err(e) => {
                    tracing::warn!("config.json malformed ({e}); merging with defaults");
                    let mut fallback = AppConfig::default_for_dir(data_dir);
                    if let Ok(patch) = serde_json::from_str::<AppConfigPatch>(&raw) {
                        apply_patch(&mut fallback, patch);
                    }
                    write_config_atomic(&path, &fallback)?;
                    fallback
                }
            }
        } else {
            let defaults = AppConfig::default_for_dir(data_dir);
            write_config_atomic(&path, &defaults)?;
            defaults
        };

        Ok(Self {
            path,
            inner: RwLock::new(cfg),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn get(&self) -> AppConfig {
        self.inner
            .read()
            .expect("config rwlock poisoned")
            .clone()
    }

    pub fn is_offline(&self) -> bool {
        self.get().offline_mode
    }

    pub fn require_online(&self, action: &str) -> Result<()> {
        if self.is_offline() {
            return Err(CaseError::Offline(format!(
                "Internet access is turned off ({action}). Turn off Offline Mode in Settings to allow network connections."
            )));
        }
        Ok(())
    }

    pub fn update(&self, patch: AppConfigPatch) -> Result<AppConfig> {
        let mut guard = self.inner.write().expect("config rwlock poisoned");
        let mut next = guard.clone();
        apply_patch(&mut next, patch);
        validate_config(&next)?;
        write_config_atomic(&self.path, &next)?;
        *guard = next.clone();
        Ok(next)
    }
}

fn apply_patch(cfg: &mut AppConfig, patch: AppConfigPatch) {
    if let Some(host) = patch.host {
        if !host.trim().is_empty() {
            cfg.host = host.trim().to_string();
        }
    }
    if let Some(port) = patch.port {
        cfg.port = port;
    }
    if let Some(models_dir) = patch.models_dir {
        if !models_dir.as_os_str().is_empty() {
            cfg.models_dir = models_dir;
        }
    }
    if let Some(runtime_dir) = patch.runtime_dir {
        if !runtime_dir.as_os_str().is_empty() {
            cfg.runtime_dir = runtime_dir;
        }
    }
    if let Some(keep_alive) = patch.keep_alive_seconds {
        cfg.keep_alive_seconds = keep_alive;
    }
    if let Some(accel) = patch.acceleration {
        cfg.acceleration = accel;
    }
    if let Some(gpu_layers) = patch.gpu_layers {
        cfg.gpu_layers = gpu_layers;
    }
    if let Some(ctx) = patch.default_ctx_size {
        cfg.default_ctx_size = ctx.max(512);
    }
    if let Some(token) = patch.hf_token {
        let trimmed = token.trim();
        cfg.hf_token = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        };
    }
    if let Some(theme) = patch.theme {
        cfg.theme = theme;
    }
    if let Some(min_tray) = patch.minimize_to_tray {
        cfg.minimize_to_tray = min_tray;
    }
    if let Some(offline) = patch.offline_mode {
        cfg.offline_mode = offline;
    }
}

/// Returns `true` if `host` refers to a loopback address (`127.0.0.1`, `::1`, `localhost`, etc.).
pub fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim();
    if let Ok(ip) = trimmed.parse::<std::net::IpAddr>() {
        return ip.is_loopback();
    }
    trimmed.eq_ignore_ascii_case("localhost")
}

fn validate_config(cfg: &AppConfig) -> Result<()> {
    if cfg.port == 0 {
        return Err(CaseError::Config("port must be between 1 and 65535".into()));
    }
    let host = cfg.host.trim();
    if host.is_empty() {
        return Err(CaseError::Config("host cannot be empty".into()));
    }
    if host.parse::<std::net::IpAddr>().is_err() && !host.eq_ignore_ascii_case("localhost") {
        return Err(CaseError::Config(format!(
            "invalid host '{host}': expected an IP address or 'localhost'"
        )));
    }
    Ok(())
}

fn write_config_atomic(path: &Path, cfg: &AppConfig) -> Result<()> {
    let serialized =
        serde_json::to_string_pretty(cfg).map_err(|e| CaseError::Config(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serialized)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, path)?;
    Ok(())
}
