pub mod downloader;
pub mod gguf;

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{AppResult, MeetupError};
use crate::models::gguf::{parse_gguf_header, ModelRole};

/// A `.gguf` model discovered inside the external models directory.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedModel {
    pub id: String,
    pub file_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub architecture: String,
    pub variant: Option<String>,
    pub quantization: String,
    pub tensor_count: u64,
    pub role: ModelRole,
    pub display_name: String,
}

/// Downloadable GGUF model entry in the built-in catalog.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogModel {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub file_name: String,
    pub url: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub quantization: String,
    pub role: ModelRole,
    pub recommended: bool,
}

/// Built-in verified GGUF catalog (Orukeet TDT, `GigaAM` v4, Silero VAD v6.2, Sortformer & Nemotron Diarization).
#[must_use]
pub fn builtin_catalog() -> Vec<CatalogModel> {
    vec![
        CatalogModel {
            id: "orukeet-q8_0".to_string(),
            title: "Orukeet 0.6B".to_string(),
            subtitle: "parakeet tdt · русский и английский · оптимальный баланс скорости и точности".to_string(),
            file_name: "orukeet-Q8_0.gguf".to_string(),
            url: "https://huggingface.co/handy-computer/orukeet-gguf/resolve/main/orukeet-Q8_0.gguf".to_string(),
            size_bytes: 739_508_704,
            sha256: "68cd64b2a6c3c747f0a9f109884ed75b277c266c0fb8e5888c5a9f4d824fb9f7".to_string(),
            quantization: "Q8_0".to_string(),
            role: ModelRole::Asr,
            recommended: true,
        },
        CatalogModel {
            id: "orukeet-q5_k_m".to_string(),
            title: "Orukeet 0.6B (компактная)".to_string(),
            subtitle: "parakeet tdt · для видеокарт с 2 ГБ VRAM и лёгкого запуска на CPU".to_string(),
            file_name: "orukeet-Q5_K_M.gguf".to_string(),
            url: "https://huggingface.co/handy-computer/orukeet-gguf/resolve/main/orukeet-Q5_K_M.gguf".to_string(),
            size_bytes: 548_946_400,
            sha256: "9c05613300c17ed293c6a7ec7058883dc3ffa22c7e13250fba0e94d76522b486".to_string(),
            quantization: "Q5_K_M".to_string(),
            role: ModelRole::Asr,
            recommended: false,
        },
        CatalogModel {
            id: "orukeet-f16".to_string(),
            title: "Orukeet 0.6B (высокая точность)".to_string(),
            subtitle: "parakeet tdt · полная точность F16 · рекомендуется от 4 ГБ VRAM".to_string(),
            file_name: "orukeet-F16.gguf".to_string(),
            url: "https://huggingface.co/handy-computer/orukeet-gguf/resolve/main/orukeet-F16.gguf".to_string(),
            size_bytes: 1_255_869_984,
            sha256: "cd10c7a65197a7d3c07fe182652ed2af0699c1b7a375809a6426dd7a126c1621".to_string(),
            quantization: "F16".to_string(),
            role: ModelRole::Asr,
            recommended: false,
        },
        CatalogModel {
            id: "gigaam-v4-q8_0".to_string(),
            title: "GigaAM v4 E2E RNNT".to_string(),
            subtitle: "быстрая русско-английская модель с пунктуацией · всего 243 МБ".to_string(),
            file_name: "gigaam-v4-e2e-rnnt-Q8_0.gguf".to_string(),
            url: "https://huggingface.co/handy-computer/gigaam-v4-e2e-rnnt-gguf/resolve/main/gigaam-v4-e2e-rnnt-Q8_0.gguf".to_string(),
            size_bytes: 255_076_352,
            sha256: "debd6179b9948beba5c60c0944285e577f732610dd50dee1233884e4b46e3e29".to_string(),
            quantization: "Q8_0".to_string(),
            role: ModelRole::Asr,
            recommended: false,
        },
        CatalogModel {
            id: "silero-vad-v6_2".to_string(),
            title: "Silero VAD v6.2".to_string(),
            subtitle: "детектор голосовой активности для точной нарезки речевых фрагментов".to_string(),
            file_name: "silero-vad-v6.2-F32.gguf".to_string(),
            url: "https://huggingface.co/handy-computer/silero-vad-v6.2-gguf/resolve/main/silero-vad-v6.2-F32.gguf".to_string(),
            size_bytes: 1_241_056,
            sha256: "0d871a800c420fdd5d1b17a3aea4296d1c39608f0ff4a9295eb76457eb1c88e6".to_string(),
            quantization: "F32".to_string(),
            role: ModelRole::Vad,
            recommended: true,
        },
        CatalogModel {
            id: "sortformer-4spk-q8_0".to_string(),
            title: "Sortformer 4spk v2.1".to_string(),
            subtitle: "локальное разделение спикеров для митапов и интервью".to_string(),
            file_name: "diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf".to_string(),
            url: "https://huggingface.co/handy-computer/diar_streaming_sortformer_4spk-v2.1-gguf/resolve/main/diar_streaming_sortformer_4spk-v2.1-Q8_0.gguf".to_string(),
            size_bytes: 139_310_336,
            sha256: "a5dacdc650790266c7a362e54e6bf51952015487edaa606c4e11632bc32442a9".to_string(),
            quantization: "Q8_0".to_string(),
            role: ModelRole::Diarize,
            recommended: true,
        },
        CatalogModel {
            id: "nemotron-3-diar-q8_0".to_string(),
            title: "Nemotron 3 Diarization".to_string(),
            subtitle: "альтернативная модель разделения спикеров".to_string(),
            file_name: "nemotron-3-diarization-Q8_0.gguf".to_string(),
            url: "https://huggingface.co/Glimpse-Dictation/Nemotron-3-Diarization-gguf/resolve/main/nemotron-3-diarization-Q8_0.gguf".to_string(),
            size_bytes: 105_936_416,
            sha256: "877ff9e77e829e30158528cfaabf56188fca11d05349e09821b3033a97d31688".to_string(),
            quantization: "Q8_0".to_string(),
            role: ModelRole::Diarize,
            recommended: false,
        },
    ]
}

/// Ensure the models directory exists and scan all `*.gguf` files via header-only inspection.
///
/// # Errors
/// Returns an error if the directory cannot be created or read.
pub fn scan_models_dir(dir: impl AsRef<Path>) -> AppResult<Vec<ScannedModel>> {
    let dir_ref = dir.as_ref();
    if !dir_ref.exists() {
        fs::create_dir_all(dir_ref)?;
        return Ok(Vec::new());
    }

    let mut models = Vec::new();
    for entry in fs::read_dir(dir_ref)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_gguf = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("gguf"));
        if !is_gguf {
            continue;
        }

        let size_bytes = entry.metadata()?.len();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("model.gguf")
            .to_string();

        match parse_gguf_header(&path) {
            Ok(header) => {
                let display_name = build_display_name(&file_name, &header);
                models.push(ScannedModel {
                    id: file_name.clone(),
                    file_name,
                    path: path.to_string_lossy().into_owned(),
                    size_bytes,
                    architecture: header.architecture,
                    variant: header.variant,
                    quantization: header.quantization,
                    tensor_count: header.tensor_count,
                    role: header.role,
                    display_name,
                });
            }
            Err(err) => {
                tracing::warn!("skipping invalid GGUF {}: {err}", path.display());
            }
        }
    }

    models.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    Ok(models)
}

/// A verified local ASR model for one additional pass.
pub struct PassModel {
    pub path: PathBuf,
    pub file_name: String,
}

/// Resolve the whole requested chain against one trusted directory scan.
///
/// # Errors
/// Returns an error before inference if any explicit model ID is stale or not an ASR model.
pub fn resolve_pass_models(
    models: &[ScannedModel],
    preferred: Option<&str>,
    ids: Option<&[Option<String>]>,
    count: u8,
) -> AppResult<Vec<PassModel>> {
    if !(1..=crate::engine::MAX_EXTRA_PASSES).contains(&count)
        || ids.is_some_and(|plan| plan.len() != usize::from(count))
    {
        return Err(MeetupError::InvalidInput(
            "число моделей должно совпадать с числом дополнительных прогонов".into(),
        ));
    }
    let asr = || models.iter().filter(|model| model.role == ModelRole::Asr);
    let default = preferred
        .and_then(|id| asr().find(|m| m.id == id || m.path == id || m.file_name == id))
        .or_else(|| asr().next());
    (0..usize::from(count))
        .map(|index| {
            let selected = ids
                .and_then(|plan| plan.get(index))
                .and_then(Option::as_deref)
                .map_or(default, |id| asr().find(|m| m.id == id))
                .ok_or_else(|| {
                    MeetupError::Model(format!(
                        "выбранная модель распознавания для прогона {} недоступна",
                        index + 2
                    ))
                })?;
            Ok(PassModel {
                path: PathBuf::from(&selected.path),
                file_name: selected.file_name.clone(),
            })
        })
        .collect()
}

/// Find a model in `dir` matching a specific role (or exact filename if requested).
#[must_use]
pub fn find_model_by_role(
    models: &[ScannedModel],
    role: ModelRole,
    preferred_id: Option<&str>,
) -> Option<PathBuf> {
    if let Some(pref) = preferred_id {
        if let Some(found) = models
            .iter()
            .find(|m| m.role == role && (m.id == pref || m.path == pref || m.file_name == pref))
        {
            return Some(PathBuf::from(&found.path));
        }
    }
    models
        .iter()
        .find(|m| m.role == role)
        .map(|m| PathBuf::from(&m.path))
}

fn build_display_name(file_name: &str, header: &gguf::GgufHeaderInfo) -> String {
    if let Some(ref name) = header.name {
        if !name.trim().is_empty() {
            return format!("{name} ({})", header.quantization);
        }
    }
    let stem = file_name
        .strip_suffix(".gguf")
        .or_else(|| file_name.strip_suffix(".GGUF"))
        .unwrap_or(file_name);
    stem.to_string()
}

#[cfg(test)]
mod pass_model_tests {
    use super::*;
    fn scanned(id: &str, role: ModelRole) -> ScannedModel {
        ScannedModel {
            id: id.into(),
            role,
            file_name: id.into(),
            path: format!("models/{id}"),
            size_bytes: 0,
            architecture: String::new(),
            variant: None,
            quantization: String::new(),
            tensor_count: 0,
            display_name: id.into(),
        }
    }

    #[test]
    fn resolves_mixed_chain_in_order_and_rejects_stale_or_non_asr_ids(
    ) -> Result<(), Box<dyn std::error::Error>> {
        let scanned = [
            scanned("a.gguf", ModelRole::Asr),
            scanned("b.gguf", ModelRole::Asr),
            scanned("vad.gguf", ModelRole::Vad),
        ];
        let ids = [Some("a.gguf".into()), None, Some("a.gguf".into())];
        let plan = resolve_pass_models(&scanned, Some("b.gguf"), Some(&ids), 3)?;
        assert!(plan
            .iter()
            .map(|m| m.file_name.as_str())
            .eq(["a.gguf", "b.gguf", "a.gguf"]));
        let inherited = resolve_pass_models(&scanned, None, None, 2)?;
        assert!(inherited
            .iter()
            .map(|m| m.file_name.as_str())
            .eq(["a.gguf", "a.gguf"]));
        for id in ["missing", "vad.gguf", "../a.gguf"] {
            assert!(resolve_pass_models(&scanned, None, Some(&[Some(id.into())]), 1).is_err());
        }
        assert!(resolve_pass_models(&scanned, None, Some(&ids), 2).is_err());
        assert!(resolve_pass_models(&scanned, None, None, 0).is_err());
        Ok(())
    }
}
