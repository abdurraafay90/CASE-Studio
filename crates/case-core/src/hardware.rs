use crate::types::{ComputeBackend, FitEstimate, FitTier, GpuInfo, HardwareProfile};
use std::path::Path;
use sysinfo::{Disks, System};

const MIB: u64 = 1024 * 1024;
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Probe host CPU, RAM, and GPU hardware to produce a `HardwareProfile`.
pub fn probe_hardware() -> HardwareProfile {
    let mut sys = System::new_all();
    sys.refresh_memory();
    sys.refresh_cpu_all();

    let total_ram_bytes = sys.total_memory();
    let available_ram_bytes = sys.available_memory();

    let cpu_brand = sys
        .cpus()
        .first()
        .map(|c| c.brand().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown CPU".to_string());
    let cpu_logical_cores = sys.cpus().len().max(1);
    let cpu_physical_cores = sys.physical_core_count().unwrap_or(cpu_logical_cores);

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    let has_avx2 = std::is_x86_feature_detected!("avx2");
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let has_avx2 = false;

    let gpus = detect_gpus();
    let recommended_backend = choose_recommended_backend(&gpus);

    let ram_gb = total_ram_bytes as f64 / GIB;
    let summary = if let Some(primary_gpu) = select_primary_gpu(&gpus) {
        format!(
            "{:.1} GB RAM · {} ({})",
            ram_gb,
            primary_gpu.name,
            backend_display_name(recommended_backend)
        )
    } else {
        format!(
            "{:.1} GB RAM · {} ({})",
            ram_gb,
            cpu_brand,
            backend_display_name(recommended_backend)
        )
    };

    HardwareProfile {
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
        total_ram_bytes,
        available_ram_bytes,
        cpu_brand,
        cpu_physical_cores,
        cpu_logical_cores,
        has_avx2,
        gpus,
        recommended_backend,
        summary,
    }
}

fn backend_display_name(b: ComputeBackend) -> &'static str {
    match b {
        ComputeBackend::Cuda => "CUDA",
        ComputeBackend::Vulkan => "Vulkan",
        ComputeBackend::Metal => "Metal",
        ComputeBackend::Cpu => "CPU",
    }
}

fn select_primary_gpu(gpus: &[GpuInfo]) -> Option<&GpuInfo> {
    gpus.iter()
        .find(|g| g.backend == ComputeBackend::Cuda)
        .or_else(|| gpus.iter().find(|g| !g.is_integrated && g.backend == ComputeBackend::Vulkan))
        .or_else(|| gpus.iter().find(|g| g.backend == ComputeBackend::Metal))
        .or_else(|| gpus.iter().find(|g| g.backend == ComputeBackend::Vulkan))
        .or_else(|| gpus.first())
}

fn choose_recommended_backend(gpus: &[GpuInfo]) -> ComputeBackend {
    #[cfg(target_os = "macos")]
    {
        if cfg!(target_arch = "aarch64") {
            return ComputeBackend::Metal;
        }
    }

    if gpus.iter().any(|g| g.backend == ComputeBackend::Cuda) {
        return ComputeBackend::Cuda;
    }
    if gpus.iter().any(|g| g.backend == ComputeBackend::Vulkan) {
        return ComputeBackend::Vulkan;
    }
    ComputeBackend::Cpu
}

#[cfg(target_os = "windows")]
fn detect_gpus() -> Vec<GpuInfo> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let has_vulkan_dll = Path::new(&system_root)
        .join("System32")
        .join("vulkan-1.dll")
        .exists();
    let has_cuda_dll = Path::new(&system_root)
        .join("System32")
        .join("nvcuda.dll")
        .exists();

    let output = std::process::Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "Get-CimInstance Win32_VideoController | Select-Object Name,AdapterRAM,AdapterCompatibility | ConvertTo-Json -Compress",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let mut gpus = Vec::new();
    if let Ok(out) = output {
        if out.status.success() {
            let stdout = String::from_utf8_lossy(&out.stdout);
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(stdout.trim()) {
                let items: Vec<serde_json::Value> = match val {
                    serde_json::Value::Array(arr) => arr,
                    obj @ serde_json::Value::Object(_) => vec![obj],
                    _ => Vec::new(),
                };
                for item in items {
                    let name = item
                        .get("Name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_string();
                    if name.is_empty()
                        || name.to_ascii_lowercase().contains("microsoft basic")
                        || name.to_ascii_lowercase().contains("virtual")
                    {
                        continue;
                    }
                    let compat = item
                        .get("AdapterCompatibility")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let adapter_ram = item
                        .get("AdapterRAM")
                        .and_then(|v| v.as_u64())
                        .filter(|&v| v > 0);

                    let lower = format!("{} {}", name, compat).to_ascii_lowercase();
                    let (vendor, is_integrated, backend) = if lower.contains("nvidia") {
                        let backend = if has_cuda_dll {
                            ComputeBackend::Cuda
                        } else if has_vulkan_dll {
                            ComputeBackend::Vulkan
                        } else {
                            ComputeBackend::Cuda
                        };
                        ("NVIDIA".to_string(), false, backend)
                    } else if lower.contains("amd") || lower.contains("radeon") || lower.contains("ati") {
                        let integrated = lower.contains("radeon(tm) graphics")
                            || lower.contains("vega")
                            || lower.contains("780m")
                            || lower.contains("680m");
                        let backend = if has_vulkan_dll {
                            ComputeBackend::Vulkan
                        } else {
                            ComputeBackend::Cpu
                        };
                        ("AMD".to_string(), integrated, backend)
                    } else if lower.contains("intel") {
                        let integrated = !lower.contains("arc");
                        let backend = if has_vulkan_dll {
                            ComputeBackend::Vulkan
                        } else {
                            ComputeBackend::Cpu
                        };
                        ("Intel".to_string(), integrated, backend)
                    } else {
                        let backend = if has_vulkan_dll {
                            ComputeBackend::Vulkan
                        } else {
                            ComputeBackend::Cpu
                        };
                        (
                            if compat.is_empty() {
                                "Unknown".to_string()
                            } else {
                                compat
                            },
                            true,
                            backend,
                        )
                    };

                    gpus.push(GpuInfo {
                        name,
                        vendor,
                        // WMI AdapterRAM is capped at 4GB and misleading for integrated GPUs;
                        // only report explicit VRAM for discrete GPUs.
                        vram_bytes: if is_integrated { None } else { adapter_ram },
                        backend,
                        is_integrated,
                    });
                }
            }
        }
    }

    gpus
}

#[cfg(target_os = "macos")]
fn detect_gpus() -> Vec<GpuInfo> {
    if cfg!(target_arch = "aarch64") {
        vec![GpuInfo {
            name: "Apple Silicon GPU".to_string(),
            vendor: "Apple".to_string(),
            vram_bytes: None,
            backend: ComputeBackend::Metal,
            is_integrated: true,
        }]
    } else {
        Vec::new()
    }
}

#[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
fn detect_gpus() -> Vec<GpuInfo> {
    let mut gpus = Vec::new();
    if let Ok(out) = std::process::Command::new("nvidia-smi")
        .args(["--query-gpu=name,memory.total", "--format=csv,noheader,nounits"])
        .output()
    {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let parts: Vec<&str> = line.split(',').collect();
                if let Some(name) = parts.first() {
                    let vram = parts
                        .get(1)
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .map(|mb| mb * MIB);
                    gpus.push(GpuInfo {
                        name: name.trim().to_string(),
                        vendor: "NVIDIA".to_string(),
                        vram_bytes: vram,
                        backend: ComputeBackend::Cuda,
                        is_integrated: false,
                    });
                }
            }
        }
    }
    if gpus.is_empty() && Path::new("/dev/dri/renderD128").exists() {
        gpus.push(GpuInfo {
            name: "Vulkan GPU".to_string(),
            vendor: "Unknown".to_string(),
            vram_bytes: None,
            backend: ComputeBackend::Vulkan,
            is_integrated: true,
        });
    }
    gpus
}

/// Estimate working memory footprint and fit tier for a GGUF file on the given host hardware.
///
/// Footprint model:
/// `model_weights (~file_bytes * 1.12) + kv_cache_bytes(ctx_size) + runtime_overhead (~450 MB)`
///
/// Tiers:
/// - `Comfortable`: < 70% of usable host memory
/// - `Tight`: 70% ..= 90% of usable host memory
/// - `TooLarge`: > 90% of usable host memory
pub fn estimate_fit(file_bytes: u64, ctx_size: u32, hw: &HardwareProfile) -> FitEstimate {
    let ctx = ctx_size.max(512);
    let model_weights = ((file_bytes as f64) * 1.12) as u64;
    let size_scale = ((file_bytes as f64) / (4.0 * GIB)).clamp(0.35, 4.0);
    let kv_cache_bytes = ((ctx as f64) * 65_536.0 * size_scale) as u64;
    let runtime_overhead = 450 * MIB;
    let estimated_ram_bytes = model_weights
        .saturating_add(kv_cache_bytes)
        .saturating_add(runtime_overhead);

    // Usable memory: total system RAM (unified/shared for iGPU/CPU; host ceiling for partial offload).
    let usable_memory_bytes = hw.total_ram_bytes.max(1);
    let ratio = estimated_ram_bytes as f64 / usable_memory_bytes as f64;

    let (tier, label, verb) = if ratio < 0.70 {
        (FitTier::Comfortable, "Fits comfortably", "Fits comfortably")
    } else if ratio <= 0.90 {
        (FitTier::Tight, "Tight fit", "Tight fit")
    } else {
        (FitTier::TooLarge, "May not fit", "May exceed")
    };

    let needed_gb = estimated_ram_bytes as f64 / GIB;
    let total_gb = usable_memory_bytes as f64 / GIB;
    let explanation = if tier == FitTier::TooLarge {
        format!("~{:.1} GB needed · {} {:.1} GB RAM", needed_gb, verb, total_gb)
    } else {
        format!(
            "~{:.1} GB needed · {} in {:.1} GB RAM",
            needed_gb, verb, total_gb
        )
    };

    FitEstimate {
        tier,
        estimated_ram_bytes,
        usable_memory_bytes,
        utilization_ratio: (ratio * 1000.0).round() / 1000.0,
        label: label.to_string(),
        explanation,
    }
}

/// Returns `(available_bytes, total_bytes)` for the disk containing `path`.
pub fn disk_space_for_path(path: &Path) -> (Option<u64>, Option<u64>) {
    let disks = Disks::new_with_refreshed_list();
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let target_str = canonical
        .to_string_lossy()
        .trim_start_matches("\\\\?\\")
        .to_ascii_lowercase();

    let mut best_len = 0usize;
    let mut best: Option<(u64, u64)> = None;

    for disk in disks.list() {
        let mount = disk.mount_point().to_string_lossy().to_ascii_lowercase();
        if target_str.starts_with(&mount) && mount.len() >= best_len {
            best_len = mount.len();
            best = Some((disk.available_space(), disk.total_space()));
        }
    }

    match best {
        Some((avail, total)) => (Some(avail), Some(total)),
        None => (None, None),
    }
}
