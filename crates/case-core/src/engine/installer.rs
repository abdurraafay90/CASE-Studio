use crate::config::ConfigStore;
use crate::types::{
    AccelerationMode, CaseError, ComputeBackend, EngineInstallProgress, EngineStatus,
    HardwareProfile, Result,
};
use futures_util::StreamExt;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const GITHUB_RELEASES_URL: &str =
    "https://api.github.com/repos/ggml-org/llama.cpp/releases?per_page=10";
const PINNED_FALLBACK_TAG: &str = "b13171";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct InstalledEngineManifest {
    version: String,
    backend: ComputeBackend,
    binary_path: String,
    installed_at: String,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    assets: Vec<GitHubAsset>,
}

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

impl GitHubAsset {
    fn sha256(&self) -> Option<String> {
        self.digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .map(|h| h.trim().to_string())
            .filter(|h| !h.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SelectedAsset {
    name: String,
    download_url: String,
    size: u64,
    sha256: Option<String>,
}

impl SelectedAsset {
    fn from_asset(asset: &GitHubAsset) -> Self {
        Self {
            name: asset.name.clone(),
            download_url: asset.browser_download_url.clone(),
            size: asset.size,
            sha256: asset.sha256(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SelectedRelease {
    effective_backend: ComputeBackend,
    assets: Vec<SelectedAsset>,
}

/// Manages discovering, downloading, extracting, and verifying prebuilt `ggml-org/llama.cpp`
/// `llama-server` binaries tailored to host hardware.
pub struct EngineInstaller {
    http: reqwest::Client,
    config_store: Arc<ConfigStore>,
    hardware: Arc<HardwareProfile>,
    installing: AtomicBool,
    active_cancel: RwLock<Option<CancellationToken>>,
    last_error: RwLock<Option<String>>,
    cached_update: RwLock<Option<String>>,
}

impl EngineInstaller {
    pub fn new(config_store: Arc<ConfigStore>, hardware: Arc<HardwareProfile>) -> Result<Self> {
        let http = reqwest::Client::builder()
            .user_agent("Case/0.1.0 (https://github.com/case-llm/case)")
            .connect_timeout(std::time::Duration::from_secs(20))
            .build()
            .map_err(|e| CaseError::Http(e.to_string()))?;

        Ok(Self {
            http,
            config_store,
            hardware,
            installing: AtomicBool::new(false),
            active_cancel: RwLock::new(None),
            last_error: RwLock::new(None),
            cached_update: RwLock::new(None),
        })
    }

    /// Cancel any in-flight engine binary download (e.g., when Offline Mode is enabled).
    pub fn cancel_active_install(&self) {
        if let Ok(guard) = self.active_cancel.read() {
            if let Some(ref token) = *guard {
                token.cancel();
            }
        }
    }

    fn manifest_path(&self) -> PathBuf {
        self.config_store
            .get()
            .runtime_dir
            .join("llama-cpp")
            .join("active.json")
    }

    fn desired_backend(&self) -> ComputeBackend {
        match self.config_store.get().acceleration {
            AccelerationMode::Cpu => ComputeBackend::Cpu,
            AccelerationMode::Auto | AccelerationMode::Gpu => self.hardware.recommended_backend,
        }
    }

    fn read_manifest(&self) -> Option<InstalledEngineManifest> {
        let path = self.manifest_path();
        let raw = std::fs::read_to_string(path).ok()?;
        let manifest: InstalledEngineManifest = serde_json::from_str(&raw).ok()?;
        if Path::new(&manifest.binary_path).exists() {
            Some(manifest)
        } else {
            None
        }
    }

    /// Return current installation status of `llama-server`.
    pub fn status(&self) -> EngineStatus {
        let manifest = self.read_manifest();
        let installing = self.installing.load(Ordering::SeqCst);
        let last_error = self.last_error.read().ok().and_then(|g| g.clone());
        let update_available = self.cached_update.read().ok().and_then(|g| g.clone());

        match manifest {
            Some(m) => EngineStatus {
                installed: true,
                version: Some(m.version),
                backend: Some(m.backend),
                binary_path: Some(m.binary_path),
                recommended_backend: self.desired_backend(),
                update_available,
                installing,
                last_error,
            },
            None => EngineStatus {
                installed: false,
                version: None,
                backend: None,
                binary_path: None,
                recommended_backend: self.desired_backend(),
                update_available,
                installing,
                last_error,
            },
        }
    }

    /// Return the path and backend of the installed `llama-server` binary, if installed.
    pub fn installed_binary(&self) -> Option<(PathBuf, ComputeBackend)> {
        self.read_manifest()
            .map(|m| (PathBuf::from(m.binary_path), m.backend))
    }

    /// Check GitHub Releases for a newer `bNNNN` `llama.cpp` build.
    pub async fn check_for_update(&self) -> Result<Option<String>> {
        self.config_store
            .require_online("check for llama.cpp engine updates")?;
        let (tag, _assets) = self.fetch_latest_binary_release().await?;
        let current = self.read_manifest().map(|m| m.version);
        let update = match current {
            Some(ref cur) if cur == &tag => None,
            _ => Some(tag),
        };
        if let Ok(mut g) = self.cached_update.write() {
            *g = update.clone();
        }
        Ok(update)
    }

    /// Download, extract, and verify the optimal prebuilt `llama-server` release.
    pub async fn install(
        &self,
        force: bool,
        progress_tx: Option<mpsc::UnboundedSender<EngineInstallProgress>>,
    ) -> Result<EngineStatus> {
        let target_backend = self.desired_backend();
        if !force {
            if let Some(m) = self.read_manifest() {
                if m.backend == target_backend {
                    return Ok(self.status());
                }
            }
        }

        self.config_store
            .require_online("download llama.cpp inference engine")?;

        if self
            .installing
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(CaseError::Engine(
                "engine installation is already in progress".into(),
            ));
        }

        let cancel = CancellationToken::new();
        if let Ok(mut guard) = self.active_cancel.write() {
            *guard = Some(cancel.clone());
        }

        let res = self
            .install_inner(target_backend, progress_tx.as_ref(), cancel)
            .await;

        if let Ok(mut guard) = self.active_cancel.write() {
            *guard = None;
        }
        self.installing.store(false, Ordering::SeqCst);

        match res {
            Ok(()) => {
                if let Ok(mut g) = self.last_error.write() {
                    *g = None;
                }
                if let Ok(mut g) = self.cached_update.write() {
                    *g = None;
                }
                Ok(self.status())
            }
            Err(e) => {
                let msg = e.to_string();
                if let Ok(mut g) = self.last_error.write() {
                    *g = Some(msg.clone());
                }
                emit_progress(
                    progress_tx.as_ref(),
                    "failed",
                    None,
                    Some(target_backend),
                    0,
                    0,
                    0.0,
                    msg,
                );
                Err(e)
            }
        }
    }

    async fn install_inner(
        &self,
        backend: ComputeBackend,
        progress_tx: Option<&mpsc::UnboundedSender<EngineInstallProgress>>,
        cancel: CancellationToken,
    ) -> Result<()> {
        emit_progress(
            progress_tx,
            "checking",
            None,
            Some(backend),
            0,
            0,
            0.0,
            format!("Checking latest llama.cpp release for {backend}..."),
        );

        let (tag, assets) = match self.fetch_latest_binary_release().await {
            Ok(pair) => pair,
            Err(e @ CaseError::Offline(_)) => return Err(e),
            Err(e) => {
                tracing::warn!(
                    "GitHub releases API lookup failed ({e}); falling back to pinned tag {PINNED_FALLBACK_TAG}"
                );
                (PINNED_FALLBACK_TAG.to_string(), Vec::new())
            }
        };

        let selected = select_release_assets(&tag, backend, &assets)?;
        let effective_backend = selected.effective_backend;
        let runtime_dir = self.config_store.get().runtime_dir;
        let install_dir = runtime_dir
            .join("llama-cpp")
            .join(format!("{}-{}", tag, effective_backend.as_str()));
        tokio::fs::create_dir_all(&install_dir).await?;

        let total_expected: u64 = selected.assets.iter().map(|a| a.size).sum();
        let mut cumulative_downloaded: u64 = 0;

        for asset in &selected.assets {
            if cancel.is_cancelled() || self.config_store.is_offline() {
                return Err(CaseError::Offline(
                    "Engine download stopped because Offline Mode was enabled. Turn off Offline Mode in Settings to install the engine.".into(),
                ));
            }
            let asset_name = &asset.name;
            let archive_path = install_dir.join(asset_name);
            emit_progress(
                progress_tx,
                "downloading",
                Some(tag.clone()),
                Some(effective_backend),
                cumulative_downloaded,
                total_expected,
                percent(cumulative_downloaded, total_expected),
                format!("Downloading {asset_name}..."),
            );

            let resp = tokio::select! {
                _ = cancel.cancelled() => {
                    return Err(CaseError::Offline(
                        "Engine download stopped because Offline Mode was enabled. Turn off Offline Mode in Settings to install the engine.".into(),
                    ));
                }
                res = self.http.get(&asset.download_url).send() => {
                    res.map_err(|e| CaseError::Engine(format!("failed to download {asset_name}: {e}")))?
                }
            };

            if !resp.status().is_success() {
                return Err(CaseError::Engine(format!(
                    "download of {asset_name} failed with HTTP {}",
                    resp.status()
                )));
            }

            let content_len = resp.content_length().unwrap_or(asset.size);
            let effective_total = total_expected.max(cumulative_downloaded + content_len);

            let mut file = tokio::fs::File::create(&archive_path).await?;
            let mut stream = resp.bytes_stream();
            let mut last_emit = std::time::Instant::now();

            loop {
                let next_chunk = tokio::select! {
                    _ = cancel.cancelled() => {
                        drop(file);
                        let _ = tokio::fs::remove_file(&archive_path).await;
                        return Err(CaseError::Offline(
                            "Engine download stopped because Offline Mode was enabled. Turn off Offline Mode in Settings to install the engine.".into(),
                        ));
                    }
                    item = stream.next() => item,
                };
                let Some(chunk_res) = next_chunk else {
                    break;
                };
                if self.config_store.is_offline() {
                    drop(file);
                    let _ = tokio::fs::remove_file(&archive_path).await;
                    return Err(CaseError::Offline(
                        "Engine download stopped because Offline Mode was enabled. Turn off Offline Mode in Settings to install the engine.".into(),
                    ));
                }
                let chunk = chunk_res
                    .map_err(|e| CaseError::Engine(format!("download stream error: {e}")))?;
                tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
                cumulative_downloaded = cumulative_downloaded.saturating_add(chunk.len() as u64);

                if last_emit.elapsed() >= std::time::Duration::from_millis(200) {
                    emit_progress(
                        progress_tx,
                        "downloading",
                        Some(tag.clone()),
                        Some(effective_backend),
                        cumulative_downloaded,
                        effective_total,
                        percent(cumulative_downloaded, effective_total),
                        format!("Downloading {asset_name}..."),
                    );
                    last_emit = std::time::Instant::now();
                }
            }
            tokio::io::AsyncWriteExt::flush(&mut file).await?;
            drop(file);

            verify_archive_sha256(&archive_path, asset_name, asset.sha256.as_deref()).await?;

            emit_progress(
                progress_tx,
                "extracting",
                Some(tag.clone()),
                Some(effective_backend),
                cumulative_downloaded,
                effective_total,
                95.0,
                format!("Extracting {asset_name}..."),
            );

            let extract_archive = archive_path.clone();
            let extract_dest = install_dir.clone();
            tokio::task::spawn_blocking(move || extract_archive_file(&extract_archive, &extract_dest))
                .await
                .map_err(|e| CaseError::Engine(format!("extract task failed: {e}")))??;

            let _ = tokio::fs::remove_file(&archive_path).await;
        }

        let binary_path = locate_llama_server_binary(&install_dir).ok_or_else(|| {
            CaseError::Engine(format!(
                "llama-server executable not found after extracting into {}",
                install_dir.display()
            ))
        })?;

        emit_progress(
            progress_tx,
            "verifying",
            Some(tag.clone()),
            Some(effective_backend),
            cumulative_downloaded,
            cumulative_downloaded,
            98.0,
            "Verifying llama-server binary...".into(),
        );

        let verify_path = binary_path.clone();
        let version_check = tokio::task::spawn_blocking(move || verify_binary(&verify_path))
            .await
            .map_err(|e| CaseError::Engine(format!("verify task failed: {e}")))?;

        if let Err(e) = version_check {
            tracing::warn!("llama-server --version returned non-zero ({e}); continuing if binary exists");
        }

        let manifest = InstalledEngineManifest {
            version: tag.clone(),
            backend: effective_backend,
            binary_path: binary_path.to_string_lossy().to_string(),
            installed_at: chrono::Utc::now().to_rfc3339(),
        };
        let manifest_path = self.manifest_path();
        if let Some(parent) = manifest_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let serialized = serde_json::to_string_pretty(&manifest)
            .map_err(|e| CaseError::Engine(e.to_string()))?;
        tokio::fs::write(&manifest_path, serialized).await?;

        emit_progress(
            progress_tx,
            "completed",
            Some(tag),
            Some(effective_backend),
            cumulative_downloaded,
            cumulative_downloaded,
            100.0,
            "Engine ready".into(),
        );

        Ok(())
    }

    async fn fetch_latest_binary_release(&self) -> Result<(String, Vec<GitHubAsset>)> {
        self.config_store
            .require_online("check for llama.cpp releases")?;
        let resp = self
            .http
            .get(GITHUB_RELEASES_URL)
            .header("Accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|e| CaseError::Http(format!("GitHub releases request failed: {e}")))?;

        if !resp.status().is_success() {
            return Err(CaseError::Http(format!(
                "GitHub releases returned HTTP {}",
                resp.status()
            )));
        }

        let releases: Vec<GitHubRelease> = resp
            .json()
            .await
            .map_err(|e| CaseError::Http(format!("invalid GitHub releases JSON: {e}")))?;

        // ggml-org/llama.cpp binary releases use `bNNNN` tags (often marked prerelease=true)
        let tag_re = Regex::new(r"^b\d+$").expect("valid llama tag regex");
        for rel in releases {
            if tag_re.is_match(&rel.tag_name) && !rel.assets.is_empty() {
                return Ok((rel.tag_name, rel.assets));
            }
        }

        Err(CaseError::Engine(
            "no matching llama.cpp binary release (bNNNN) found on GitHub".into(),
        ))
    }
}

async fn verify_archive_sha256(
    archive_path: &Path,
    asset_name: &str,
    expected_sha256: Option<&str>,
) -> Result<()> {
    let Some(expected) = expected_sha256 else {
        return Ok(());
    };
    let actual = crate::downloader::compute_file_sha256(archive_path).await?;
    if !actual.eq_ignore_ascii_case(expected) {
        let _ = tokio::fs::remove_file(archive_path).await;
        return Err(CaseError::Engine(format!(
            "SHA-256 verification failed for {asset_name}: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}

/// Select the exact archive asset(s) to download for the current OS, arch, and backend.
fn select_release_assets(
    tag: &str,
    backend: ComputeBackend,
    assets: &[GitHubAsset],
) -> Result<SelectedRelease> {
    select_release_assets_for(
        std::env::consts::OS,
        std::env::consts::ARCH,
        tag,
        backend,
        assets,
    )
}

fn select_release_assets_for(
    os: &str,
    arch: &str,
    tag: &str,
    backend: ComputeBackend,
    assets: &[GitHubAsset],
) -> Result<SelectedRelease> {
    let base_dl = format!("https://github.com/ggml-org/llama.cpp/releases/download/{tag}");

    let primary_candidates: Vec<String> = match (os, arch, backend) {
        ("windows", "x86_64", ComputeBackend::Vulkan) => {
            vec![format!("llama-{tag}-bin-win-vulkan-x64.zip")]
        }
        ("windows", "x86_64", ComputeBackend::Cuda) => vec![
            format!("llama-{tag}-bin-win-cuda-12.4-x64.zip"),
            format!("llama-{tag}-bin-win-cuda-13.5-x64.zip"),
        ],
        ("windows", "x86_64", _) => {
            vec![format!("llama-{tag}-bin-win-cpu-x64.zip")]
        }
        ("macos", "aarch64", _) => vec![
            format!("llama-{tag}-bin-macos-arm64.tar.gz"),
            format!("llama-{tag}-bin-macos-arm64.zip"),
        ],
        ("macos", _, _) => vec![
            format!("llama-{tag}-bin-macos-x64.tar.gz"),
            format!("llama-{tag}-bin-macos-x64.zip"),
        ],
        ("linux", "x86_64", ComputeBackend::Vulkan) => vec![
            format!("llama-{tag}-bin-ubuntu-vulkan-x64.tar.gz"),
            format!("llama-{tag}-bin-ubuntu-x64.tar.gz"),
        ],
        ("linux", "x86_64", _) => vec![format!("llama-{tag}-bin-ubuntu-x64.tar.gz")],
        _ => {
            return Err(CaseError::Engine(format!(
                "unsupported platform for automatic llama.cpp install: {os}/{arch}"
            )));
        }
    };

    let mut chosen: Vec<SelectedAsset> = Vec::new();
    let mut effective_backend = backend;

    if !assets.is_empty() {
        for cand in &primary_candidates {
            if let Some(a) = assets.iter().find(|a| a.name.eq_ignore_ascii_case(cand)) {
                chosen.push(SelectedAsset::from_asset(a));
                if let Some(rt) = find_matching_cudart_asset(&a.name, assets) {
                    chosen.push(SelectedAsset::from_asset(rt));
                }
                if os == "linux"
                    && backend == ComputeBackend::Vulkan
                    && !a.name.to_ascii_lowercase().contains("vulkan")
                {
                    effective_backend = ComputeBackend::Cpu;
                }
                break;
            }
        }
        // Fallback fuzzy match inside live release assets for CUDA version shifts
        if chosen.is_empty() && os == "windows" && arch == "x86_64" && backend == ComputeBackend::Cuda
        {
            if let Some(a) = assets.iter().find(|a| {
                let lower = a.name.to_ascii_lowercase();
                lower.contains("bin-win-cuda")
                    && lower.ends_with("-x64.zip")
                    && !lower.starts_with("cudart-")
            }) {
                chosen.push(SelectedAsset::from_asset(a));
                if let Some(rt) = find_matching_cudart_asset(&a.name, assets) {
                    chosen.push(SelectedAsset::from_asset(rt));
                }
            }
        }
        // Only fall back to Vulkan on Windows x64 CUDA if NO CUDA asset exists in `assets`
        if chosen.is_empty() && os == "windows" && arch == "x86_64" && backend == ComputeBackend::Cuda
        {
            let vulkan_cand = format!("llama-{tag}-bin-win-vulkan-x64.zip");
            if let Some(a) = assets
                .iter()
                .find(|a| a.name.eq_ignore_ascii_case(&vulkan_cand))
            {
                chosen.push(SelectedAsset::from_asset(a));
                effective_backend = ComputeBackend::Vulkan;
            }
        }
    }

    if chosen.is_empty() {
        let fallback_name = primary_candidates[0].clone();
        chosen.push(SelectedAsset {
            name: fallback_name.clone(),
            download_url: format!("{base_dl}/{fallback_name}"),
            size: 0,
            sha256: None,
        });
        if let Some(ver) = extract_win_cuda_version(&fallback_name) {
            let rt = format!("cudart-llama-bin-win-cuda-{ver}-x64.zip");
            chosen.push(SelectedAsset {
                name: rt.clone(),
                download_url: format!("{base_dl}/{rt}"),
                size: 0,
                sha256: None,
            });
        }
    }

    Ok(SelectedRelease {
        effective_backend,
        assets: chosen,
    })
}

fn extract_win_cuda_version(asset_name: &str) -> Option<String> {
    let lower = asset_name.to_ascii_lowercase();
    if lower.starts_with("cudart-") {
        return None;
    }
    let marker = "-bin-win-cuda-";
    let idx = lower.find(marker)?;
    let after = &asset_name[idx + marker.len()..];
    let suffix_len = "-x64.zip".len();
    if after.len() <= suffix_len || !after.to_ascii_lowercase().ends_with("-x64.zip") {
        return None;
    }
    let ver = &after[..after.len() - suffix_len];
    if ver.is_empty() {
        None
    } else {
        Some(ver.to_string())
    }
}

fn find_matching_cudart_asset<'a>(
    cuda_asset_name: &str,
    assets: &'a [GitHubAsset],
) -> Option<&'a GitHubAsset> {
    let ver = extract_win_cuda_version(cuda_asset_name)?;
    let expected = format!("cudart-llama-bin-win-cuda-{ver}-x64.zip");
    assets.iter().find(|x| x.name.eq_ignore_ascii_case(&expected))
}

fn extract_archive_file(archive_path: &Path, dest_dir: &Path) -> Result<()> {
    let fname = archive_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    if fname.ends_with(".zip") {
        let file = std::fs::File::open(archive_path)?;
        let mut archive = zip::ZipArchive::new(file)
            .map_err(|e| CaseError::Engine(format!("failed to open zip archive: {e}")))?;

        for i in 0..archive.len() {
            let mut entry = archive
                .by_index(i)
                .map_err(|e| CaseError::Engine(format!("zip entry error: {e}")))?;
            let Some(enclosed) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
                continue;
            };
            if entry.is_dir() {
                continue;
            }
            // Flatten into dest_dir so llama-server.exe and companion .dll files sit together
            let Some(file_name) = enclosed.file_name() else {
                continue;
            };
            let out_path = dest_dir.join(file_name);
            let mut out_file = std::fs::File::create(&out_path)?;
            std::io::copy(&mut entry, &mut out_file)?;
            out_file.flush()?;

            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if let Some(mode) = entry.unix_mode() {
                    let _ = std::fs::set_permissions(&out_path, std::fs::Permissions::from_mode(mode));
                }
            }
        }
        Ok(())
    } else if fname.ends_with(".tar.gz") || fname.ends_with(".tgz") {
        let status = std::process::Command::new("tar")
            .args([
                "-xzf",
                &archive_path.to_string_lossy(),
                "-C",
                &dest_dir.to_string_lossy(),
            ])
            .status()
            .map_err(|e| CaseError::Engine(format!("failed to invoke tar: {e}")))?;
        if !status.success() {
            return Err(CaseError::Engine("tar extraction failed".into()));
        }
        Ok(())
    } else {
        Err(CaseError::Engine(format!(
            "unsupported archive format: {fname}"
        )))
    }
}

fn locate_llama_server_binary(root: &Path) -> Option<PathBuf> {
    let target = if cfg!(windows) {
        "llama-server.exe"
    } else {
        "llama-server"
    };
    let direct = root.join(target);
    if direct.exists() {
        return Some(direct);
    }
    // Walk 2 levels deep in case tar extracted a subdirectory
    for entry in std::fs::read_dir(root).ok()?.flatten() {
        let p = entry.path();
        if p.is_dir() {
            let nested = p.join(target);
            if nested.exists() {
                return Some(nested);
            }
            let bin_nested = p.join("build").join("bin").join(target);
            if bin_nested.exists() {
                return Some(bin_nested);
            }
        }
    }
    None
}

fn verify_binary(binary_path: &Path) -> Result<()> {
    let mut cmd = std::process::Command::new(binary_path);
    cmd.arg("--version");
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| CaseError::Engine(format!("failed to execute llama-server --version: {e}")))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(CaseError::Engine(format!(
            "llama-server --version failed ({}): {}",
            out.status,
            stderr.trim()
        )));
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn emit_progress(
    tx: Option<&mpsc::UnboundedSender<EngineInstallProgress>>,
    stage: &str,
    version: Option<String>,
    backend: Option<ComputeBackend>,
    bytes_downloaded: u64,
    bytes_total: u64,
    percent: f64,
    message: String,
) {
    if let Some(sender) = tx {
        let _ = sender.send(EngineInstallProgress {
            stage: stage.to_string(),
            version,
            backend,
            bytes_downloaded,
            bytes_total,
            percent,
            message,
        });
    }
}

fn percent(downloaded: u64, total: u64) -> f64 {
    if total == 0 {
        0.0
    } else {
        ((downloaded as f64 / total as f64) * 100.0).clamp(0.0, 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_asset(name: &str, digest: Option<&str>) -> GitHubAsset {
        GitHubAsset {
            name: name.to_string(),
            browser_download_url: format!("https://example.test/{name}"),
            size: 1234,
            digest: digest.map(|d| d.to_string()),
        }
    }

    #[test]
    fn windows_cuda_fuzzy_match_selects_cuda_and_cudart_before_vulkan() {
        let assets = vec![
            mock_asset("llama-b15000-bin-win-vulkan-x64.zip", Some("sha256:1111")),
            mock_asset("cudart-llama-bin-win-cuda-12.8-x64.zip", Some("sha256:2222")),
            mock_asset("llama-b15000-bin-win-cuda-12.8-x64.zip", Some("sha256:3333")),
            mock_asset("llama-b15000-bin-win-cpu-x64.zip", None),
        ];

        let selected = select_release_assets_for(
            "windows",
            "x86_64",
            "b15000",
            ComputeBackend::Cuda,
            &assets,
        )
        .expect("asset selection should succeed");

        assert_eq!(selected.effective_backend, ComputeBackend::Cuda);
        assert_eq!(selected.assets.len(), 2);
        assert_eq!(selected.assets[0].name, "llama-b15000-bin-win-cuda-12.8-x64.zip");
        assert_eq!(selected.assets[0].sha256.as_deref(), Some("3333"));
        assert_eq!(
            selected.assets[1].name,
            "cudart-llama-bin-win-cuda-12.8-x64.zip"
        );
        assert_eq!(selected.assets[1].sha256.as_deref(), Some("2222"));
    }

    #[test]
    fn windows_cuda_falls_back_to_vulkan_only_when_no_cuda_asset_exists() {
        let assets = vec![
            mock_asset("llama-b15000-bin-win-vulkan-x64.zip", Some("sha256:abcd")),
            mock_asset("llama-b15000-bin-win-cpu-x64.zip", None),
        ];

        let selected = select_release_assets_for(
            "windows",
            "x86_64",
            "b15000",
            ComputeBackend::Cuda,
            &assets,
        )
        .expect("vulkan fallback should succeed");

        assert_eq!(selected.effective_backend, ComputeBackend::Vulkan);
        assert_eq!(selected.assets.len(), 1);
        assert_eq!(
            selected.assets[0].name,
            "llama-b15000-bin-win-vulkan-x64.zip"
        );
        assert_eq!(selected.assets[0].sha256.as_deref(), Some("abcd"));
    }

    #[test]
    fn github_asset_digest_deserializes_optional_sha256() {
        let with_digest: GitHubAsset = serde_json::from_str(
            r#"{"name":"a.zip","browser_download_url":"https://x/a.zip","size":10,"digest":"sha256:deadbeef"}"#,
        )
        .unwrap();
        assert_eq!(with_digest.sha256().as_deref(), Some("deadbeef"));

        let without_digest: GitHubAsset = serde_json::from_str(
            r#"{"name":"b.zip","browser_download_url":"https://x/b.zip","size":10}"#,
        )
        .unwrap();
        assert_eq!(without_digest.sha256(), None);
    }

    #[tokio::test]
    async fn verify_archive_sha256_deletes_archive_on_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let archive = dir.path().join("test.zip");
        tokio::fs::write(&archive, b"corrupted payload").await.unwrap();

        let err = verify_archive_sha256(
            &archive,
            "test.zip",
            Some("0000000000000000000000000000000000000000000000000000000000000000"),
        )
        .await
        .expect_err("mismatch must return Engine error");

        assert!(matches!(err, CaseError::Engine(_)));
        assert!(!archive.exists(), "mismatched archive must be deleted");
    }
}
