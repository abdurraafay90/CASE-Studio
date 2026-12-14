use crate::config::ConfigStore;
use crate::engine::installer::EngineInstaller;
use crate::hardware::estimate_fit;
use crate::types::{
    AccelerationMode, CaseError, ComputeBackend, HardwareProfile, LoadOptions, LoadedModelInfo,
    ResolvedModel, Result,
};
use std::collections::VecDeque;
use std::net::TcpListener;
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

struct RunningInstance {
    child: Child,
    #[cfg(windows)]
    _job: Option<WindowsJobObject>,
    info: LoadedModelInfo,
    last_used: Instant,
    keep_alive_seconds: i64,
    stderr_tail: Arc<Mutex<VecDeque<String>>>,
}

/// Manages the lifecycle of the single active `llama-server` child process:
/// auto-load, single-model swap, automatic GPU -> CPU fallback, keep-alive unloading,
/// and Windows Job Object cleanup (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`).
pub struct RuntimeSupervisor {
    config_store: Arc<ConfigStore>,
    hardware: Arc<HardwareProfile>,
    installer: Arc<EngineInstaller>,
    http: reqwest::Client,
    state: Arc<Mutex<Option<RunningInstance>>>,
    load_lock: Arc<Mutex<()>>,
}

impl RuntimeSupervisor {
    pub fn new(
        config_store: Arc<ConfigStore>,
        hardware: Arc<HardwareProfile>,
        installer: Arc<EngineInstaller>,
    ) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .expect("reqwest client build");

        Self {
            config_store,
            hardware,
            installer,
            http,
            state: Arc::new(Mutex::new(None)),
            load_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Return metadata about the currently loaded model, if `llama-server` is alive.
    pub async fn status(&self) -> Option<LoadedModelInfo> {
        let mut guard = self.state.lock().await;
        if let Some(ref mut inst) = *guard {
            // Check if process exited unexpectedly
            if let Ok(Some(_)) = inst.child.try_wait() {
                *guard = None;
                return None;
            }
            let mut info = inst.info.clone();
            info.expires_at = compute_expires_at(inst.last_used, inst.keep_alive_seconds);
            return Some(info);
        }
        None
    }

    /// Return recent stderr lines captured from the active `llama-server` process.
    pub async fn recent_stderr(&self) -> Vec<String> {
        let tail = {
            let guard = self.state.lock().await;
            guard.as_ref().map(|inst| inst.stderr_tail.clone())
        };
        if let Some(tail) = tail {
            return tail.lock().await.iter().cloned().collect();
        }
        Vec::new()
    }

    /// Refresh the `last_used` timestamp so keep-alive does not unload an actively used model.
    pub async fn touch(&self) {
        let mut guard = self.state.lock().await;
        if let Some(ref mut inst) = *guard {
            inst.last_used = Instant::now();
            inst.info.last_used_at = chrono::Utc::now().to_rfc3339();
            inst.info.expires_at = compute_expires_at(inst.last_used, inst.keep_alive_seconds);
        }
    }

    /// Ensure the requested model is loaded in `llama-server`, swapping cleanly if another
    /// model or incompatible context/embeddings mode is currently loaded.
    pub async fn ensure_loaded(
        &self,
        resolved: &ResolvedModel,
        opts: LoadOptions,
    ) -> Result<LoadedModelInfo> {
        let _load_guard = self.load_lock.lock().await;

        let cfg = self.config_store.get();
        let target_ctx = opts.ctx_size.unwrap_or(resolved.effective_ctx_size).max(512);
        let keep_alive = opts.keep_alive_seconds.unwrap_or(cfg.keep_alive_seconds);

        // Fast path: already loaded with compatible base model, ctx, and embeddings flag
        {
            let mut guard = self.state.lock().await;
            if let Some(ref mut inst) = *guard {
                let alive = matches!(inst.child.try_wait(), Ok(None));
                if alive
                    && inst.info.base_model_id == resolved.base_model.id
                    && inst.info.ctx_size >= target_ctx
                    && inst.info.embeddings_mode == opts.embeddings
                {
                    inst.last_used = Instant::now();
                    inst.keep_alive_seconds = keep_alive;
                    inst.info.model_id = resolved.requested_id.clone();
                    inst.info.last_used_at = chrono::Utc::now().to_rfc3339();
                    inst.info.expires_at = compute_expires_at(inst.last_used, keep_alive);
                    return Ok(inst.info.clone());
                }
            }
        }

        // Verify model file exists on disk before terminating any running instance
        let model_path = Path::new(&resolved.base_model.file_path);
        if !model_path.exists() {
            return Err(CaseError::NotFound(format!(
                "GGUF file missing on disk: {}",
                resolved.base_model.file_path
            )));
        }

        // Cleanly stop previous model BEFORE loading next model to avoid RAM spikes.
        // Release `self.state` lock before waiting on process termination, engine install,
        // or model startup so status/stderr/touch remain non-blocking.
        let previous = {
            let mut guard = self.state.lock().await;
            guard.take()
        };
        if let Some(mut inst) = previous {
            terminate_instance(&mut inst).await;
        }

        // Ensure llama-server binary is installed (auto-install if missing)
        let (binary_path, installed_backend) = match self.installer.installed_binary() {
            Some(pair) => pair,
            None => {
                tracing::info!("llama-server not installed yet; auto-installing engine...");
                let status = self.installer.install(false, None).await?;
                let path = status
                    .binary_path
                    .ok_or_else(|| CaseError::Engine("engine install produced no binary path".into()))?;
                let backend = status.backend.unwrap_or(self.hardware.recommended_backend);
                (std::path::PathBuf::from(path), backend)
            }
        };

        let use_gpu = cfg.acceleration != AccelerationMode::Cpu
            && installed_backend != ComputeBackend::Cpu
            && cfg.gpu_layers != 0;
        let requested_ngl = if use_gpu {
            if cfg.gpu_layers < 0 {
                999
            } else {
                cfg.gpu_layers
            }
        } else {
            0
        };

        let primary_backend = if requested_ngl == 0 {
            ComputeBackend::Cpu
        } else {
            installed_backend
        };

        let first_attempt = self
            .spawn_and_wait(
                &binary_path,
                resolved,
                target_ctx,
                requested_ngl,
                primary_backend,
                opts.embeddings,
                keep_alive,
                None,
            )
            .await;

        let instance = match first_attempt {
            Ok(inst) => inst,
            Err(first_err) if requested_ngl > 0 => {
                tracing::warn!(
                    "llama-server failed with GPU offload ({primary_backend}, ngl={requested_ngl}): {first_err}; retrying on CPU (ngl=0)"
                );
                let warning = format!(
                    "GPU acceleration ({}) failed during model load; automatically fell back to CPU mode.",
                    primary_backend
                );
                self.spawn_and_wait(
                    &binary_path,
                    resolved,
                    target_ctx,
                    0,
                    ComputeBackend::Cpu,
                    opts.embeddings,
                    keep_alive,
                    Some(warning),
                )
                .await
                .map_err(|cpu_err| {
                    CaseError::Engine(format!(
                        "GPU load failed ({first_err}) and CPU fallback also failed ({cpu_err})"
                    ))
                })?
            }
            Err(err) => return Err(err),
        };

        let info = instance.info.clone();
        {
            let mut guard = self.state.lock().await;
            *guard = Some(instance);
        }
        Ok(info)
    }

    /// Unload the currently active `llama-server` immediately.
    pub async fn unload(&self) -> Result<()> {
        let _load_guard = self.load_lock.lock().await;
        let existing = {
            let mut guard = self.state.lock().await;
            guard.take()
        };
        if let Some(mut inst) = existing {
            terminate_instance(&mut inst).await;
        }
        Ok(())
    }

    /// Spawn a background Tokio task that automatically unloads `llama-server`
    /// once it has been idle for `keep_alive_seconds`.
    pub fn start_keep_alive_sweeper(&self, shutdown: CancellationToken) {
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            tracing::debug!("no active Tokio runtime; skipping keep-alive sweeper spawn");
            return;
        };
        let state = self.state.clone();
        handle.spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(10));
            loop {
                tokio::select! {
                    _ = shutdown.cancelled() => {
                        let existing = {
                            let mut guard = state.lock().await;
                            guard.take()
                        };
                        if let Some(mut inst) = existing {
                            terminate_instance(&mut inst).await;
                        }
                        break;
                    }
                    _ = interval.tick() => {
                        let expired = {
                            let mut guard = state.lock().await;
                            if let Some(ref inst) = *guard {
                                if inst.keep_alive_seconds >= 0
                                    && inst.last_used.elapsed()
                                        >= Duration::from_secs(inst.keep_alive_seconds as u64)
                                {
                                    tracing::info!(
                                        "Unloading idle model '{}' after {}s inactivity",
                                        inst.info.model_id,
                                        inst.keep_alive_seconds
                                    );
                                    guard.take()
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        };
                        if let Some(mut inst) = expired {
                            terminate_instance(&mut inst).await;
                        }
                    }
                }
            }
        });
    }

    #[allow(clippy::too_many_arguments)]
    async fn spawn_and_wait(
        &self,
        binary_path: &Path,
        resolved: &ResolvedModel,
        ctx_size: u32,
        gpu_layers: i32,
        backend: ComputeBackend,
        embeddings: bool,
        keep_alive_seconds: i64,
        fallback_warning: Option<String>,
    ) -> Result<RunningInstance> {
        let port = reserve_ephemeral_port()?;
        let base_url = format!("http://127.0.0.1:{port}");

        let mut cmd = Command::new(binary_path);
        if let Some(bin_dir) = binary_path.parent() {
            cmd.current_dir(bin_dir);
        }
        cmd.arg("--host")
            .arg("127.0.0.1")
            .arg("--port")
            .arg(port.to_string())
            .arg("--model")
            .arg(&resolved.base_model.file_path)
            .arg("--ctx-size")
            .arg(ctx_size.to_string())
            .arg("--n-gpu-layers")
            .arg(gpu_layers.to_string())
            .arg("--flash-attn")
            .arg("auto")
            .arg("--jinja")
            .arg("--metrics");

        if let Some(ref mmproj) = resolved.base_model.mmproj_path {
            if Path::new(mmproj).exists() {
                cmd.arg("--mmproj").arg(mmproj);
            }
        }
        if embeddings {
            cmd.arg("--embeddings").arg("--pooling").arg("mean");
        }

        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        #[cfg(target_os = "windows")]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd.spawn().map_err(|e| {
            CaseError::Engine(format!(
                "failed to spawn llama-server ({}): {e}",
                binary_path.display()
            ))
        })?;

        #[cfg(windows)]
        let job = {
            match WindowsJobObject::new_kill_on_close() {
                Ok(j) => {
                    if let Some(raw_handle) = child.raw_handle() {
                        if let Err(e) = j.assign_process(raw_handle) {
                            tracing::warn!("failed to assign llama-server to Windows Job Object: {e}");
                        }
                    }
                    Some(j)
                }
                Err(e) => {
                    tracing::warn!("failed to create Windows Job Object: {e}");
                    None
                }
            }
        };

        let stderr_tail = Arc::new(Mutex::new(VecDeque::<String>::with_capacity(80)));
        if let Some(stderr) = child.stderr.take() {
            let tail_clone = stderr_tail.clone();
            tokio::spawn(async move {
                let mut reader = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    let mut g = tail_clone.lock().await;
                    if g.len() >= 80 {
                        g.pop_front();
                    }
                    g.push_back(line);
                }
            });
        }

        // Poll /health until HTTP 200 OK or early process exit
        let health_url = format!("{base_url}/health");
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Ok(Some(exit_status)) = child.try_wait() {
                tokio::time::sleep(Duration::from_millis(50)).await;
                let tail = stderr_tail.lock().await;
                let excerpt = tail
                    .iter()
                    .rev()
                    .take(12)
                    .cloned()
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<Vec<_>>()
                    .join("\n");
                return Err(CaseError::Engine(format!(
                    "llama-server exited prematurely ({exit_status}):\n{excerpt}"
                )));
            }

            if let Ok(resp) = self.http.get(&health_url).send().await {
                if resp.status().is_success() {
                    break;
                }
            }

            if Instant::now() >= deadline {
                let _ = child.kill().await;
                return Err(CaseError::Engine(
                    "timed out waiting for llama-server /health to become ready".into(),
                ));
            }
            tokio::time::sleep(Duration::from_millis(250)).await;
        }

        let fit = estimate_fit(resolved.base_model.file_size_bytes, ctx_size, &self.hardware);
        let now_instant = Instant::now();
        let now_iso = chrono::Utc::now().to_rfc3339();
        let info = LoadedModelInfo {
            model_id: resolved.requested_id.clone(),
            base_model_id: resolved.base_model.id.clone(),
            port,
            base_url,
            ctx_size,
            gpu_layers,
            backend,
            fallback_warning,
            embeddings_mode: embeddings,
            has_mmproj: resolved.base_model.mmproj_path.is_some(),
            estimated_ram_bytes: fit.estimated_ram_bytes,
            loaded_at: now_iso.clone(),
            last_used_at: now_iso,
            expires_at: compute_expires_at(now_instant, keep_alive_seconds),
        };

        Ok(RunningInstance {
            child,
            #[cfg(windows)]
            _job: job,
            info,
            last_used: now_instant,
            keep_alive_seconds,
            stderr_tail,
        })
    }
}

async fn terminate_instance(inst: &mut RunningInstance) {
    let _ = inst.child.kill().await;
    let _ = tokio::time::timeout(Duration::from_secs(5), inst.child.wait()).await;
}

fn reserve_ephemeral_port() -> Result<u16> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    Ok(listener.local_addr()?.port())
}

fn compute_expires_at(last_used: Instant, keep_alive_seconds: i64) -> Option<String> {
    if keep_alive_seconds < 0 {
        return None;
    }
    let elapsed = last_used.elapsed().as_secs() as i64;
    let remaining = (keep_alive_seconds - elapsed).max(0);
    let expires = chrono::Utc::now() + chrono::Duration::seconds(remaining);
    Some(expires.to_rfc3339())
}

// ---------------------------------------------------------------------------
// Windows Job Object (JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
// ---------------------------------------------------------------------------

#[cfg(windows)]
struct WindowsJobObject {
    handle: windows_sys::Win32::Foundation::HANDLE,
}

#[cfg(windows)]
unsafe impl Send for WindowsJobObject {}
#[cfg(windows)]
unsafe impl Sync for WindowsJobObject {}

#[cfg(windows)]
impl WindowsJobObject {
    fn new_kill_on_close() -> std::io::Result<Self> {
        use std::ptr::null;
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::JobObjects::{
            CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        };

        unsafe {
            let handle = CreateJobObjectW(null(), null());
            if handle.is_null() {
                return Err(std::io::Error::last_os_error());
            }

            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            let ok = SetInformationJobObject(
                handle,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const std::ffi::c_void,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            if ok == 0 {
                let err = std::io::Error::last_os_error();
                CloseHandle(handle);
                return Err(err);
            }
            Ok(Self { handle })
        }
    }

    fn assign_process(&self, process_raw_handle: *mut std::ffi::c_void) -> std::io::Result<()> {
        use windows_sys::Win32::System::JobObjects::AssignProcessToJobObject;
        unsafe {
            let ok = AssignProcessToJobObject(self.handle, process_raw_handle);
            if ok == 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        }
    }
}

#[cfg(windows)]
impl Drop for WindowsJobObject {
    fn drop(&mut self) {
        use windows_sys::Win32::Foundation::CloseHandle;
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}
