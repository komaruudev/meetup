use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind, Read};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{AppResult, MeetupError};

const GGUF_MAGIC: &[u8; 4] = b"GGUF";
/// Safety cap on metadata KV entries so corrupted files cannot cause runaway allocation.
const MAX_KV_ENTRIES: u64 = 16_384;
/// Safety cap on string lengths inside GGUF metadata headers.
const MAX_STRING_LEN: usize = 4 * 1024 * 1024;
/// Maximum nesting of metadata arrays; each level occupies another parser stack frame.
const MAX_ARRAY_DEPTH: u8 = 64;

/// High-level functional role of a GGUF model file.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ModelRole {
    Asr,
    Vad,
    Diarize,
    Unknown,
}

/// Metadata extracted strictly from the GGUF binary header without touching tensor weights.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GgufHeaderInfo {
    pub version: u32,
    pub tensor_count: u64,
    pub architecture: String,
    pub name: Option<String>,
    pub variant: Option<String>,
    pub quantization: String,
    pub role: ModelRole,
}

/// Parse only the GGUF v2/v3 header and KV metadata via `BufReader` (zero tensor weights loaded).
///
/// # Errors
/// Returns [`MeetupError::Model`] if the file is not a valid GGUF v2/v3 file or has corrupt metadata.
pub fn parse_gguf_header(path: impl AsRef<Path>) -> AppResult<GgufHeaderInfo> {
    let path_ref = path.as_ref();
    let file = File::open(path_ref)?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    parse_gguf_header_from_reader(&mut reader, path_ref)
}

fn parse_gguf_header_from_reader<R: BufRead>(
    reader: &mut R,
    path: &Path,
) -> AppResult<GgufHeaderInfo> {
    let mut magic = [0_u8; 4];
    reader.read_exact(&mut magic)?;
    if &magic != GGUF_MAGIC {
        return Err(MeetupError::Model(format!(
            "файл {} не является GGUF (неверная сигнатура)",
            path.display()
        )));
    }

    let version = read_u32(reader)?;
    if !(2..=3).contains(&version) {
        return Err(MeetupError::Model(format!(
            "неподдерживаемая версия GGUF: {version}"
        )));
    }

    let tensor_count = read_u64(reader)?;
    let kv_count = read_u64(reader)?;
    if kv_count > MAX_KV_ENTRIES {
        return Err(MeetupError::Model(format!(
            "слишком много метаданных в заголовке GGUF: {kv_count}"
        )));
    }

    let mut architecture: Option<String> = None;
    let mut name: Option<String> = None;
    let mut variant: Option<String> = None;
    let mut file_type: Option<u32> = None;

    for _ in 0..kv_count {
        let key = read_gguf_string(reader)?;
        let value_type = read_u32(reader)?;

        match (key.as_str(), value_type) {
            ("general.architecture", 8) => {
                architecture = Some(read_gguf_string(reader)?);
            }
            ("general.name", 8) => {
                name = Some(read_gguf_string(reader)?);
            }
            ("stt.variant" | "general.basename", 8) => {
                let parsed = read_gguf_string(reader)?;
                if variant.is_none() || key == "stt.variant" {
                    variant = Some(parsed);
                }
            }
            ("general.file_type", 4) => {
                file_type = Some(read_u32(reader)?);
            }
            ("general.file_type", 5) => {
                let signed = read_i32(reader)?;
                if let Ok(v) = u32::try_from(signed) {
                    file_type = Some(v);
                }
            }
            _ => {
                skip_value(reader, value_type, 0)?;
            }
        }
    }

    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();

    let arch = architecture.unwrap_or_else(|| infer_arch_from_filename(file_name));
    let quantization = file_type
        .and_then(file_type_to_quant_tag)
        .map_or_else(|| infer_quant_from_filename(file_name), str::to_string);

    let role = classify_role(&arch, file_name);

    Ok(GgufHeaderInfo {
        version,
        tensor_count,
        architecture: arch,
        name,
        variant,
        quantization,
        role,
    })
}

fn classify_role(arch: &str, file_name: &str) -> ModelRole {
    let arch_l = arch.to_ascii_lowercase();
    let name_l = file_name.to_ascii_lowercase();

    if arch_l.contains("vad") || name_l.contains("silero") || name_l.contains("-vad") {
        return ModelRole::Vad;
    }
    if arch_l.contains("sortformer")
        || arch_l.contains("diar")
        || name_l.contains("sortformer")
        || name_l.contains("diar")
    {
        return ModelRole::Diarize;
    }
    if arch_l.contains("parakeet")
        || arch_l.contains("orukeet")
        || arch_l.contains("whisper")
        || arch_l.contains("gigaam")
        || arch_l.contains("canary")
        || arch_l.contains("conformer")
        || arch_l.contains("moonshine")
        || arch_l.contains("qwen")
        || arch_l.contains("voxtral")
        || arch_l.contains("cohere")
        || arch_l.contains("granite")
        || arch_l.contains("sensevoice")
        || name_l.contains("orukeet")
        || name_l.contains("parakeet")
        || name_l.contains("whisper")
        || name_l.contains("gigaam")
    {
        return ModelRole::Asr;
    }
    ModelRole::Unknown
}

fn infer_arch_from_filename(file_name: &str) -> String {
    let lower = file_name.to_ascii_lowercase();
    if lower.contains("orukeet") || lower.contains("parakeet") {
        "parakeet".to_string()
    } else if lower.contains("sortformer") {
        "sortformer".to_string()
    } else if lower.contains("diar") {
        "diarize".to_string()
    } else if lower.contains("vad") || lower.contains("silero") {
        "silero_vad".to_string()
    } else if lower.contains("gigaam") {
        "gigaam".to_string()
    } else if lower.contains("whisper") {
        "whisper".to_string()
    } else {
        "gguf".to_string()
    }
}

fn infer_quant_from_filename(file_name: &str) -> String {
    let upper = file_name.to_ascii_uppercase();
    for tag in [
        "Q8_0", "Q6_K", "Q5_K_M", "Q5_K_S", "Q5_0", "Q4_K_M", "Q4_K_S", "Q4_0", "BF16", "F16",
        "F32",
    ] {
        if upper.contains(tag) {
            return tag.to_string();
        }
    }
    "GGUF".to_string()
}

const fn file_type_to_quant_tag(ft: u32) -> Option<&'static str> {
    match ft {
        0 => Some("F32"),
        1 => Some("F16"),
        2 => Some("Q4_0"),
        3 => Some("Q4_1"),
        7 => Some("Q8_0"),
        8 => Some("Q5_0"),
        9 => Some("Q5_1"),
        10 => Some("Q2_K"),
        11 => Some("Q3_K_S"),
        12 => Some("Q3_K_M"),
        13 => Some("Q3_K_L"),
        14 => Some("Q4_K_S"),
        15 => Some("Q4_K_M"),
        16 => Some("Q5_K_S"),
        17 => Some("Q5_K_M"),
        18 => Some("Q6_K"),
        30 => Some("BF16"),
        _ => None,
    }
}

fn skip_value<R: BufRead>(reader: &mut R, value_type: u32, array_depth: u8) -> AppResult<()> {
    // Metadata can contain other arrays. Bound recursion independently of file size.
    if array_depth > MAX_ARRAY_DEPTH {
        return Err(MeetupError::Model(
            "слишком глубокая вложенность массивов GGUF".into(),
        ));
    }
    match value_type {
        0 | 1 | 7 => skip_exact(reader, 1),
        2 | 3 => skip_exact(reader, 2),
        4..=6 => skip_exact(reader, 4),
        8 => {
            let len = read_u64(reader)?;
            skip_exact(reader, len)
        }
        9 => {
            let elem_type = read_u32(reader)?;
            let count = read_u64(reader)?;
            if let Some(fixed) = fixed_elem_size(elem_type) {
                let total = count.checked_mul(fixed).ok_or_else(|| {
                    MeetupError::Model("переполнение размера массива GGUF".into())
                })?;
                skip_exact(reader, total)
            } else {
                for _ in 0..count {
                    skip_value(reader, elem_type, array_depth + 1)?;
                }
                Ok(())
            }
        }
        10..=12 => skip_exact(reader, 8),
        other => Err(MeetupError::Model(format!(
            "неизвестный тип значения GGUF: {other}"
        ))),
    }
}

const fn fixed_elem_size(value_type: u32) -> Option<u64> {
    match value_type {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    }
}

fn skip_exact<R: BufRead>(reader: &mut R, mut remaining: u64) -> AppResult<()> {
    while remaining != 0 {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            return Err(std::io::Error::from(ErrorKind::UnexpectedEof).into());
        }
        let count = available
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        reader.consume(count);
        remaining -= count as u64;
    }
    Ok(())
}

fn read_gguf_string<R: Read>(reader: &mut R) -> AppResult<String> {
    let len_u64 = read_u64(reader)?;
    let len = usize::try_from(len_u64)
        .map_err(|_| MeetupError::Model("некорректная длина строки GGUF".into()))?;
    if len > MAX_STRING_LEN {
        return Err(MeetupError::Model(format!(
            "строка метаданных GGUF превышает лимит: {len}"
        )));
    }
    let mut bytes = vec![0_u8; len];
    reader.read_exact(&mut bytes)?;
    // Reuse the read buffer on valid UTF-8; keep lossy decoding for older metadata.
    Ok(String::from_utf8(bytes)
        .unwrap_or_else(|invalid| String::from_utf8_lossy(invalid.as_bytes()).into_owned()))
}

fn read_u32<R: Read>(reader: &mut R) -> AppResult<u32> {
    let mut buf = [0_u8; 4];
    reader.read_exact(&mut buf)?;
    Ok(u32::from_le_bytes(buf))
}

fn read_i32<R: Read>(reader: &mut R) -> AppResult<i32> {
    let mut buf = [0_u8; 4];
    reader.read_exact(&mut buf)?;
    Ok(i32::from_le_bytes(buf))
}

fn read_u64<R: Read>(reader: &mut R) -> AppResult<u64> {
    let mut buf = [0_u8; 8];
    reader.read_exact(&mut buf)?;
    Ok(u64::from_le_bytes(buf))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn push_gguf_str(buf: &mut Vec<u8>, s: &str) {
        buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    }

    #[test]
    fn parses_synthetic_gguf_v3_header() -> Result<(), Box<dyn std::error::Error>> {
        let mut raw = Vec::with_capacity(256);
        raw.extend_from_slice(b"GGUF");
        raw.extend_from_slice(&3_u32.to_le_bytes()); // version 3
        raw.extend_from_slice(&412_u64.to_le_bytes()); // tensor count
        raw.extend_from_slice(&4_u64.to_le_bytes()); // kv count

        // KV 1: general.architecture = "parakeet"
        push_gguf_str(&mut raw, "general.architecture");
        raw.extend_from_slice(&8_u32.to_le_bytes());
        push_gguf_str(&mut raw, "parakeet");

        // KV 2: stt.variant = "orukeet"
        push_gguf_str(&mut raw, "stt.variant");
        raw.extend_from_slice(&8_u32.to_le_bytes());
        push_gguf_str(&mut raw, "orukeet");

        // KV 3: general.file_type = 7 (Q8_0)
        push_gguf_str(&mut raw, "general.file_type");
        raw.extend_from_slice(&4_u32.to_le_bytes());
        raw.extend_from_slice(&7_u32.to_le_bytes());

        // KV 4: dummy array of 3 u32s to ensure skipping works
        push_gguf_str(&mut raw, "tokenizer.dummy");
        raw.extend_from_slice(&9_u32.to_le_bytes());
        raw.extend_from_slice(&4_u32.to_le_bytes());
        raw.extend_from_slice(&3_u64.to_le_bytes());
        raw.extend_from_slice(&[1, 0, 0, 0, 2, 0, 0, 0, 3, 0, 0, 0]);

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("orukeet-Q8_0.gguf");
        let mut f = File::create(&path)?;
        f.write_all(&raw)?;

        let info = parse_gguf_header(&path)?;
        assert_eq!(info.version, 3);
        assert_eq!(info.tensor_count, 412);
        assert_eq!(info.architecture, "parakeet");
        assert_eq!(info.variant.as_deref(), Some("orukeet"));
        assert_eq!(info.quantization, "Q8_0");
        assert_eq!(info.role, ModelRole::Asr);
        Ok(())
    }

    #[test]
    fn skips_only_declared_bytes_across_buffer_refills() -> Result<(), Box<dyn std::error::Error>> {
        let mut input = BufReader::with_capacity(2, b"abcde!".as_slice());
        skip_exact(&mut input, 5)?;
        assert_eq!(input.fill_buf()?, b"!");
        assert!(
            matches!(skip_exact(&mut input, 2), Err(MeetupError::Io(err)) if err.kind() == ErrorKind::UnexpectedEof)
        );
        Ok(())
    }

    #[test]
    fn rejects_excessive_array_nesting() {
        let mut metadata = Vec::with_capacity(70 * 12);
        for _ in 0..70 {
            metadata.extend_from_slice(&9_u32.to_le_bytes());
            metadata.extend_from_slice(&1_u64.to_le_bytes());
        }
        assert!(matches!(
            skip_value(&mut metadata.as_slice(), 9, 0),
            Err(MeetupError::Model(_))
        ));
    }

    #[test]
    fn rejects_non_gguf_magic() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("not-a-model.gguf");
        std::fs::write(&path, b"NOPE1234567890")?;
        let res = parse_gguf_header(&path);
        assert!(res.is_err());
        Ok(())
    }
}
