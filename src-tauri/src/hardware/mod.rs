use serde::{Deserialize, Serialize};
use transcribe_cpp::{Backend, DeviceType};

/// VRAM safety factor: require 1.35x model file bytes free before placing weights on GPU.
const VRAM_SAFETY_NUMERATOR: u128 = 135;
const VRAM_SAFETY_DENOMINATOR: u128 = 100;

/// Single discovered compute device reported to the UI and used for backend selection.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ComputeDevice {
    pub id: String,
    pub name: String,
    pub description: String,
    pub backend_kind: String,
    pub is_discrete: bool,
    pub is_gpu: bool,
    pub vram_total_bytes: u64,
    pub vram_free_bytes: u64,
    pub registry_index: Option<usize>,
}

/// Complete hardware snapshot enumerated at startup or on refresh.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareSummary {
    pub devices: Vec<ComputeDevice>,
    pub logical_cores: usize,
    pub physical_cores_estimate: usize,
    pub has_avx2: bool,
    #[serde(flatten)]
    pub backends: BackendAvailability,
    pub recommended_threads: u32,
}

/// Accelerator backends available in this runtime.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackendAvailability {
    pub vulkan_available: bool,
    pub cuda_available: bool,
    pub metal_available: bool,
}

/// User compute device preference stored in settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "mode", content = "deviceId", rename_all = "camelCase")]
pub enum DevicePreference {
    #[default]
    Auto,
    Cpu,
    Device(String),
}

/// Decision produced by the hardware selector & VRAM guard before model load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCompute {
    pub backend: Backend,
    pub device_label: String,
    pub backend_kind: String,
    pub registry_index: Option<usize>,
    pub fallback_notice: Option<String>,
}

/// Enumerate all available compute backends (Vulkan/CUDA/Metal/CPU) and CPU capabilities.
#[must_use]
pub fn discover_hardware() -> HardwareSummary {
    let raw_devices = transcribe_cpp::devices();
    let mut devices = Vec::with_capacity(raw_devices.len());

    for (idx, dev) in raw_devices.into_iter().enumerate() {
        let is_discrete = matches!(dev.device_type, DeviceType::Gpu);
        let is_gpu = matches!(dev.device_type, DeviceType::Gpu | DeviceType::Igpu);
        let stable = dev.device_uuid.or(dev.device_id);
        let id = stable.map_or_else(
            || format!("{}:{idx}", dev.kind),
            |id| format!("{}:{id}", dev.kind),
        );

        devices.push(ComputeDevice {
            id,
            name: dev.name,
            description: dev.description,
            backend_kind: dev.kind,
            is_discrete,
            is_gpu,
            vram_total_bytes: dev.memory_total,
            vram_free_bytes: dev.memory_free,
            registry_index: dev.index.or(Some(idx)),
        });
    }

    let logical_cores = std::thread::available_parallelism().map_or(4, std::num::NonZeroUsize::get);
    let physical_cores_estimate = (logical_cores / 2).max(1);
    let recommended_threads = u32::try_from(logical_cores.clamp(1, 16)).unwrap_or(4);

    let has_avx2 = detect_avx2();
    let vulkan_available = transcribe_cpp::backend_available(Backend::Vulkan);
    let cuda_available = transcribe_cpp::backend_available(Backend::Cuda);
    let metal_available = transcribe_cpp::backend_available(Backend::Metal);

    HardwareSummary {
        devices,
        logical_cores,
        physical_cores_estimate,
        has_avx2,
        backends: BackendAvailability {
            vulkan_available,
            cuda_available,
            metal_available,
        },
        recommended_threads,
    }
}

/// Calculate minimum required VRAM bytes with the 1.35x safety margin.
#[must_use]
pub fn required_vram_bytes(model_file_bytes: u64) -> u64 {
    let scaled = (u128::from(model_file_bytes) * VRAM_SAFETY_NUMERATOR) / VRAM_SAFETY_DENOMINATOR;
    u64::try_from(scaled).unwrap_or(u64::MAX)
}

/// Check whether a GPU device can safely hold a model of `model_file_bytes`.
#[must_use]
pub fn has_sufficient_vram(device: &ComputeDevice, model_file_bytes: u64) -> bool {
    if !device.is_gpu {
        return true;
    }
    let required = required_vram_bytes(model_file_bytes);
    let available = if device.vram_free_bytes > 0 {
        device.vram_free_bytes
    } else {
        device.vram_total_bytes
    };
    if available == 0 {
        // Some integrated drivers (e.g. unified memory / Metal) do not report free bytes.
        return device.backend_kind == "metal";
    }
    available >= required
}

/// Resolve the compute backend and exact device for a given model size, applying the VRAM safety guard.
#[must_use]
pub fn select_compute_device(
    preference: &DevicePreference,
    model_file_bytes: u64,
    summary: &HardwareSummary,
) -> ResolvedCompute {
    match preference {
        DevicePreference::Cpu => cpu_selection(summary, None),
        DevicePreference::Device(target_id) => {
            // Older settings saved a bare GPU UUID, shared by CUDA and Vulkan on NVIDIA.
            let exact = summary.devices.iter().find(|d| d.id == *target_id);
            let legacy = || {
                summary
                    .devices
                    .iter()
                    .filter(|d| d.id.split_once(':').is_some_and(|(_, id)| id == target_id))
                    .min_by_key(|d| d.backend_kind != "vulkan")
            };
            if let Some(dev) = exact.or_else(legacy) {
                if dev.is_gpu && !has_sufficient_vram(dev, model_file_bytes) {
                    return cpu_selection(
                        summary,
                        Some(format!(
                            "на {} недостаточно видеопамяти — переключено на CPU",
                            display_name(dev)
                        )),
                    );
                }
                return ResolvedCompute {
                    backend: backend_from_kind(&dev.backend_kind),
                    device_label: display_name(dev),
                    backend_kind: dev.backend_kind.clone(),
                    registry_index: dev.registry_index,
                    fallback_notice: None,
                };
            }
            cpu_selection(
                summary,
                Some("выбранное устройство недоступно — переключено на CPU".to_string()),
            )
        }
        DevicePreference::Auto => select_auto(model_file_bytes, summary),
    }
}

fn select_auto(model_file_bytes: u64, summary: &HardwareSummary) -> ResolvedCompute {
    // Prefer discrete GPU first (CUDA / Vulkan / Metal), then integrated GPU.
    let mut gpu_candidates: Vec<&ComputeDevice> =
        summary.devices.iter().filter(|d| d.is_gpu).collect();
    gpu_candidates.sort_by_key(|d| {
        let discrete_rank = u8::from(!d.is_discrete);
        let kind_rank = match d.backend_kind.as_str() {
            "metal" => 0_u8,
            "vulkan" => 1_u8,
            "cuda" if cfg!(windows) => 0_u8, // Windows registers CUDA only after verified opt-in.
            "cuda" => 2_u8,
            _ => 3_u8,
        };
        (
            discrete_rank,
            kind_rank,
            std::cmp::Reverse(d.vram_free_bytes),
        )
    });

    if let Some(best_fit) = gpu_candidates
        .iter()
        .copied()
        .find(|d| has_sufficient_vram(d, model_file_bytes))
    {
        return ResolvedCompute {
            backend: backend_from_kind(&best_fit.backend_kind),
            device_label: display_name(best_fit),
            backend_kind: best_fit.backend_kind.clone(),
            registry_index: best_fit.registry_index,
            fallback_notice: None,
        };
    }

    let notice = gpu_candidates.first().map(|gpu| {
        format!(
            "на {} недостаточно VRAM для модели — используется CPU",
            display_name(gpu)
        )
    });

    cpu_selection(summary, notice)
}

fn cpu_selection(summary: &HardwareSummary, fallback_notice: Option<String>) -> ResolvedCompute {
    let cpu_label = if summary.has_avx2 {
        format!("CPU ({} потоков · AVX2)", summary.logical_cores)
    } else {
        format!("CPU ({} потоков)", summary.logical_cores)
    };
    ResolvedCompute {
        backend: Backend::Cpu,
        device_label: cpu_label,
        backend_kind: "cpu".to_string(),
        registry_index: None,
        fallback_notice,
    }
}

#[must_use]
fn display_name(dev: &ComputeDevice) -> String {
    if !dev.description.is_empty() {
        format!("{} ({})", dev.description, dev.backend_kind.to_uppercase())
    } else if !dev.name.is_empty() {
        format!("{} ({})", dev.name, dev.backend_kind.to_uppercase())
    } else {
        dev.backend_kind.to_uppercase()
    }
}

#[must_use]
pub fn backend_from_kind(kind: &str) -> Backend {
    match kind {
        "vulkan" => Backend::Vulkan,
        "cuda" => Backend::Cuda,
        "metal" => Backend::Metal,
        "rocm" => Backend::Rocm,
        _ => Backend::Cpu,
    }
}

#[must_use]
fn detect_avx2() -> bool {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        std::arch::is_x86_feature_detected!("avx2")
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_summary(vram_free_mb: u64) -> HardwareSummary {
        HardwareSummary {
            devices: vec![
                ComputeDevice {
                    id: "vk-rx460".to_string(),
                    name: "Vulkan0".to_string(),
                    description: "AMD Radeon RX 460".to_string(),
                    backend_kind: "vulkan".to_string(),
                    is_discrete: true,
                    is_gpu: true,
                    vram_total_bytes: 2 * 1024 * 1024 * 1024,
                    vram_free_bytes: vram_free_mb * 1024 * 1024,
                    registry_index: Some(0),
                },
                ComputeDevice {
                    id: "cpu-0".to_string(),
                    name: "CPU".to_string(),
                    description: "CPU".to_string(),
                    backend_kind: "cpu".to_string(),
                    is_discrete: false,
                    is_gpu: false,
                    vram_total_bytes: 0,
                    vram_free_bytes: 0,
                    registry_index: Some(1),
                },
            ],
            logical_cores: 12,
            physical_cores_estimate: 6,
            has_avx2: true,
            backends: BackendAvailability {
                vulkan_available: true,
                cuda_available: false,
                metal_available: false,
            },
            recommended_threads: 12,
        }
    }

    #[test]
    fn grouped_backend_capabilities_keep_the_flat_ipc_contract() -> serde_json::Result<()> {
        let json = serde_json::to_value(sample_summary(900))?;
        assert_eq!(
            json.get("vulkanAvailable")
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );
        assert_eq!(
            json.get("cudaAvailable")
                .and_then(serde_json::Value::as_bool),
            Some(false)
        );
        assert_eq!(
            json.get("metalAvailable")
                .and_then(serde_json::Value::as_bool),
            Some(false)
        );
        assert!(json.get("backends").is_none());
        let restored: HardwareSummary = serde_json::from_value(json)?;
        assert!(restored.backends.vulkan_available);
        Ok(())
    }

    #[test]
    fn auto_picks_vulkan_gpu_when_vram_is_sufficient() {
        let summary = sample_summary(1500);
        // 739 MB Q8_0 model * 1.35 ~= 998 MB < 1500 MB free
        let resolved = select_compute_device(&DevicePreference::Auto, 739 * 1024 * 1024, &summary);
        assert_eq!(resolved.backend, Backend::Vulkan);
        assert_eq!(resolved.registry_index, Some(0));
        assert!(resolved.fallback_notice.is_none());
    }

    #[test]
    fn auto_falls_back_to_cpu_when_vram_guard_triggers() {
        let summary = sample_summary(900);
        // 1255 MB F16 model * 1.35 ~= 1694 MB > 900 MB free
        let resolved = select_compute_device(&DevicePreference::Auto, 1255 * 1024 * 1024, &summary);
        assert_eq!(resolved.backend, Backend::Cpu);
        assert!(resolved.fallback_notice.is_some());
    }

    #[test]
    fn same_uuid_on_two_backends_is_unambiguous() -> anyhow::Result<()> {
        let mut summary = sample_summary(1500);
        let vk = summary
            .devices
            .first_mut()
            .ok_or_else(|| anyhow::anyhow!("missing fixture GPU"))?;
        vk.id = "vulkan:example-uuid".into();
        let other = ComputeDevice {
            id: "cuda:example-uuid".into(),
            name: "CUDA0".into(),
            description: "same GPU".into(),
            backend_kind: "cuda".into(),
            is_discrete: true,
            is_gpu: true,
            vram_total_bytes: vk.vram_total_bytes,
            vram_free_bytes: vk.vram_free_bytes,
            registry_index: Some(2),
        };
        summary.devices.push(other);
        let selected =
            |id: &str| select_compute_device(&DevicePreference::Device(id.into()), 1, &summary);
        assert_eq!(selected("cuda:example-uuid").registry_index, Some(2));
        assert_eq!(selected("vulkan:example-uuid").backend, Backend::Vulkan);
        assert_eq!(selected("example-uuid").backend, Backend::Vulkan);
        #[cfg(windows)]
        assert_eq!(
            select_compute_device(&DevicePreference::Auto, 1, &summary).backend,
            Backend::Cuda
        );
        Ok(())
    }

    #[test]
    fn explicit_cpu_never_uses_gpu() {
        let summary = sample_summary(8000);
        let resolved = select_compute_device(&DevicePreference::Cpu, 500 * 1024 * 1024, &summary);
        assert_eq!(resolved.backend, Backend::Cpu);
        assert!(resolved.fallback_notice.is_none());
    }
}
