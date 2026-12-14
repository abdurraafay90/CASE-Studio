use crate::types::{CaseError, GgufMetadata, Result};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::Path;

const GGUF_MAGIC: &[u8; 4] = b"GGUF";
const MAX_KV_COUNT: u64 = 65_536;
const MAX_KEY_LEN: u64 = 4_096;
const MAX_STRING_CAPTURE_LEN: u64 = 256 * 1024; // 256 KiB (plenty for chat templates)
const MAX_STRING_SKIP_LEN: u64 = 64 * 1024 * 1024;
const MAX_ARRAY_LEN: u64 = 10_000_000;

/// GGUF value types per the ggml GGUF v2/v3 specification.
const GGUF_TYPE_UINT8: u32 = 0;
const GGUF_TYPE_INT8: u32 = 1;
const GGUF_TYPE_UINT16: u32 = 2;
const GGUF_TYPE_INT16: u32 = 3;
const GGUF_TYPE_UINT32: u32 = 4;
const GGUF_TYPE_INT32: u32 = 5;
const GGUF_TYPE_FLOAT32: u32 = 6;
const GGUF_TYPE_BOOL: u32 = 7;
const GGUF_TYPE_STRING: u32 = 8;
const GGUF_TYPE_ARRAY: u32 = 9;
const GGUF_TYPE_UINT64: u32 = 10;
const GGUF_TYPE_INT64: u32 = 11;
const GGUF_TYPE_FLOAT64: u32 = 12;

/// Parse a local `.gguf` file header without loading tensor weights.
pub fn parse_gguf_file(path: &Path) -> Result<GgufMetadata> {
    let file = File::open(path)?;
    let mut reader = BufReader::new(file);
    let mut meta = parse_gguf_reader(&mut reader)?;

    if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
        let lower = fname.to_ascii_lowercase();
        if lower.contains("mmproj") {
            meta.is_mmproj = true;
            meta.capabilities.clear();
        }
        if meta.quantization.is_none() {
            meta.quantization = extract_quant_from_filename(fname);
        }
    }
    Ok(meta)
}

/// Parse a GGUF v2/v3 binary header from any seekable reader.
pub fn parse_gguf_reader<R: Read + Seek>(reader: &mut R) -> Result<GgufMetadata> {
    let mut magic = [0u8; 4];
    reader
        .read_exact(&mut magic)
        .map_err(|e| CaseError::Gguf(format!("failed to read GGUF magic: {e}")))?;
    if &magic != GGUF_MAGIC {
        return Err(CaseError::Gguf(format!(
            "invalid GGUF magic bytes: {:02X?}",
            magic
        )));
    }

    let version = read_u32(reader)?;
    if version != 2 && version != 3 {
        return Err(CaseError::Gguf(format!(
            "unsupported GGUF version {version} (expected 2 or 3)"
        )));
    }

    let tensor_count = read_u64(reader)?;
    let kv_count = read_u64(reader)?;
    if kv_count > MAX_KV_COUNT {
        return Err(CaseError::Gguf(format!(
            "suspiciously large GGUF kv_count: {kv_count}"
        )));
    }

    let mut raw_metadata = BTreeMap::new();
    let mut has_vision_key = false;

    for _ in 0..kv_count {
        let key = read_gguf_string(reader, MAX_KEY_LEN)?;
        let value_type = read_u32(reader)?;

        if key.starts_with("clip.") || key.contains(".vision.") {
            has_vision_key = true;
        }

        if let Some(val) = read_or_skip_value(reader, value_type, &key)? {
            raw_metadata.insert(key, val);
        }
    }

    let architecture = get_str(&raw_metadata, "general.architecture");
    let name = get_str(&raw_metadata, "general.name");
    let file_type = get_u64(&raw_metadata, "general.file_type").map(|v| v as u32);
    let quantization = file_type.and_then(file_type_to_quant_string);
    let size_label = get_str(&raw_metadata, "general.size_label");
    let chat_template = get_str(&raw_metadata, "tokenizer.chat_template");

    let context_length = architecture
        .as_deref()
        .and_then(|arch| get_u64(&raw_metadata, &format!("{arch}.context_length")))
        .or_else(|| get_u64(&raw_metadata, "llama.context_length"));

    let embedding_length = architecture
        .as_deref()
        .and_then(|arch| get_u64(&raw_metadata, &format!("{arch}.embedding_length")))
        .or_else(|| get_u64(&raw_metadata, "llama.embedding_length"));

    let is_mmproj = matches!(
        architecture.as_deref().map(|s| s.to_ascii_lowercase()).as_deref(),
        Some("clip" | "mmproj" | "projector")
    ) || raw_metadata.contains_key("clip.has_vision_encoder")
        || raw_metadata.contains_key("clip.projector_type");

    let capabilities = infer_capabilities(
        architecture.as_deref(),
        name.as_deref(),
        chat_template.as_deref(),
        has_vision_key,
        is_mmproj,
    );

    Ok(GgufMetadata {
        version,
        tensor_count,
        kv_count,
        architecture,
        name,
        file_type,
        quantization,
        size_label,
        context_length,
        embedding_length,
        chat_template,
        capabilities,
        is_mmproj,
        raw_metadata,
    })
}

fn infer_capabilities(
    architecture: Option<&str>,
    name: Option<&str>,
    chat_template: Option<&str>,
    has_vision_key: bool,
    is_mmproj: bool,
) -> Vec<String> {
    if is_mmproj {
        return Vec::new();
    }

    let mut caps = Vec::new();
    let arch_lower = architecture.unwrap_or("").to_ascii_lowercase();
    let name_lower = name.unwrap_or("").to_ascii_lowercase();
    let tmpl_lower = chat_template.unwrap_or("").to_ascii_lowercase();

    let is_embed = matches!(
        arch_lower.as_str(),
        "bert" | "nomic-bert" | "jina-bert-v2" | "bge" | "snowflake-arctic-embed"
    ) || name_lower.contains("embed")
        || name_lower.contains("bge-")
        || name_lower.contains("e5-");

    if is_embed {
        caps.push("embed".to_string());
    } else {
        caps.push("chat".to_string());
    }

    let is_vision = has_vision_key
        || arch_lower.contains("vl")
        || arch_lower.contains("llava")
        || arch_lower.contains("mllama")
        || name_lower.contains("-vl")
        || name_lower.contains("vision")
        || name_lower.contains("llava")
        || name_lower.contains("pixtral")
        || name_lower.contains("minicpm-v")
        || name_lower.contains("internvl")
        || (arch_lower == "gemma3" && !name_lower.contains("1b"));
    if is_vision {
        caps.push("vision".to_string());
    }

    let is_reasoning = tmpl_lower.contains("<think>")
        || tmpl_lower.contains("reasoning_content")
        || name_lower.contains("deepseek-r1")
        || name_lower.contains("r1-distill")
        || name_lower.contains("qwq")
        || name_lower.contains("qwen3")
        || name_lower.contains("qwen-3")
        || name_lower.contains("reasoning")
        || name_lower.contains("thinking");
    if is_reasoning {
        caps.push("reasoning".to_string());
    }

    let is_tools = tmpl_lower.contains("tool_call")
        || tmpl_lower.contains("tools")
        || tmpl_lower.contains("<|python_tag|>")
        || tmpl_lower.contains("function_call");
    if is_tools {
        caps.push("tools".to_string());
    }

    caps
}

/// Maps `general.file_type` integer enum from `llama.cpp` to canonical quantization string.
pub fn file_type_to_quant_string(ft: u32) -> Option<String> {
    let label = match ft {
        0 => "F32",
        1 => "F16",
        2 => "Q4_0",
        3 => "Q4_1",
        7 => "Q8_0",
        8 => "Q5_0",
        9 => "Q5_1",
        10 => "Q2_K",
        11 => "Q3_K_S",
        12 => "Q3_K_M",
        13 => "Q3_K_L",
        14 => "Q4_K_S",
        15 => "Q4_K_M",
        16 => "Q5_K_S",
        17 => "Q5_K_M",
        18 => "Q6_K",
        19 => "IQ2_XXS",
        20 => "IQ2_XS",
        21 => "Q2_K_S",
        22 => "IQ3_XS",
        23 => "IQ3_XXS",
        24 => "IQ1_S",
        25 => "IQ4_NL",
        26 => "IQ3_S",
        27 => "IQ3_M",
        28 => "IQ2_S",
        29 => "IQ2_M",
        30 => "IQ4_XS",
        31 => "IQ1_M",
        32 => "BF16",
        36 => "TQ1_0",
        37 => "TQ2_0",
        38 => "MXFP4",
        _ => return None,
    };
    Some(label.to_string())
}

/// Best-effort quantization tag extractor from a GGUF filename.
pub fn extract_quant_from_filename(filename: &str) -> Option<String> {
    let re = regex::Regex::new(
        r"(?i)(?:^|[-._])((?:UD-)?(?:IQ[1-4]_(?:XXS|XS|NL|S|M)|Q[2-8]_K(?:_[SML]|_XL)?|Q[458]_[01]|TQ[12]_0|MXFP4|BF16|F16|F32))(?:[-._]|$)",
    )
    .ok()?;
    let stem = filename
        .strip_suffix(".gguf")
        .or_else(|| filename.strip_suffix(".GGUF"))
        .unwrap_or(filename);
    re.captures(stem)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_ascii_uppercase())
}

fn get_str(map: &BTreeMap<String, serde_json::Value>, key: &str) -> Option<String> {
    map.get(key)
        .and_then(|v| v.as_str())
        .map(|s| s.to_string())
}

fn get_u64(map: &BTreeMap<String, serde_json::Value>, key: &str) -> Option<u64> {
    map.get(key).and_then(|v| v.as_u64())
}

fn read_or_skip_value<R: Read + Seek>(
    reader: &mut R,
    value_type: u32,
    key: &str,
) -> Result<Option<serde_json::Value>> {
    match value_type {
        GGUF_TYPE_UINT8 => Ok(Some(serde_json::json!(read_u8(reader)?))),
        GGUF_TYPE_INT8 => Ok(Some(serde_json::json!(read_u8(reader)? as i8))),
        GGUF_TYPE_UINT16 => Ok(Some(serde_json::json!(read_u16(reader)?))),
        GGUF_TYPE_INT16 => Ok(Some(serde_json::json!(read_i16(reader)?))),
        GGUF_TYPE_UINT32 => Ok(Some(serde_json::json!(read_u32(reader)?))),
        GGUF_TYPE_INT32 => Ok(Some(serde_json::json!(read_i32(reader)?))),
        GGUF_TYPE_FLOAT32 => Ok(Some(serde_json::json!(read_f32(reader)?))),
        GGUF_TYPE_BOOL => Ok(Some(serde_json::json!(read_u8(reader)? != 0))),
        GGUF_TYPE_UINT64 => Ok(Some(serde_json::json!(read_u64(reader)?))),
        GGUF_TYPE_INT64 => Ok(Some(serde_json::json!(read_i64(reader)?))),
        GGUF_TYPE_FLOAT64 => Ok(Some(serde_json::json!(read_f64(reader)?))),
        GGUF_TYPE_STRING => {
            let len = read_u64(reader)?;
            if len > MAX_STRING_SKIP_LEN {
                return Err(CaseError::Gguf(format!(
                    "GGUF string value for '{key}' too large: {len}"
                )));
            }
            if len <= MAX_STRING_CAPTURE_LEN {
                let mut buf = vec![0u8; len as usize];
                reader
                    .read_exact(&mut buf)
                    .map_err(|e| CaseError::Gguf(format!("unexpected EOF reading '{key}': {e}")))?;
                let s = String::from_utf8_lossy(&buf).into_owned();
                Ok(Some(serde_json::Value::String(s)))
            } else {
                reader
                    .seek(SeekFrom::Current(len as i64))
                    .map_err(|e| CaseError::Gguf(format!("seek failed skipping '{key}': {e}")))?;
                Ok(None)
            }
        }
        GGUF_TYPE_ARRAY => {
            skip_array(reader)?;
            Ok(None)
        }
        other => Err(CaseError::Gguf(format!(
            "unknown GGUF value type {other} for key '{key}'"
        ))),
    }
}

fn fixed_type_width(value_type: u32) -> Option<u64> {
    match value_type {
        GGUF_TYPE_UINT8 | GGUF_TYPE_INT8 | GGUF_TYPE_BOOL => Some(1),
        GGUF_TYPE_UINT16 | GGUF_TYPE_INT16 => Some(2),
        GGUF_TYPE_UINT32 | GGUF_TYPE_INT32 | GGUF_TYPE_FLOAT32 => Some(4),
        GGUF_TYPE_UINT64 | GGUF_TYPE_INT64 | GGUF_TYPE_FLOAT64 => Some(8),
        _ => None,
    }
}

fn skip_array<R: Read + Seek>(reader: &mut R) -> Result<()> {
    let elem_type = read_u32(reader)?;
    let count = read_u64(reader)?;
    if count > MAX_ARRAY_LEN {
        return Err(CaseError::Gguf(format!(
            "suspiciously large GGUF array length: {count}"
        )));
    }
    if let Some(width) = fixed_type_width(elem_type) {
        let skip_bytes = count
            .checked_mul(width)
            .ok_or_else(|| CaseError::Gguf("GGUF array byte length overflow".into()))?;
        reader
            .seek(SeekFrom::Current(skip_bytes as i64))
            .map_err(|e| CaseError::Gguf(format!("failed to seek past GGUF array: {e}")))?;
        return Ok(());
    }
    match elem_type {
        GGUF_TYPE_STRING => {
            for _ in 0..count {
                let len = read_u64(reader)?;
                if len > MAX_STRING_SKIP_LEN {
                    return Err(CaseError::Gguf(format!(
                        "GGUF array string too large: {len}"
                    )));
                }
                reader
                    .seek(SeekFrom::Current(len as i64))
                    .map_err(|e| CaseError::Gguf(format!("seek failed in string array: {e}")))?;
            }
            Ok(())
        }
        GGUF_TYPE_ARRAY => {
            for _ in 0..count {
                skip_array(reader)?;
            }
            Ok(())
        }
        other => Err(CaseError::Gguf(format!(
            "unknown GGUF array element type {other}"
        ))),
    }
}

fn read_gguf_string<R: Read>(reader: &mut R, max_len: u64) -> Result<String> {
    let len = read_u64(reader)?;
    if len > max_len {
        return Err(CaseError::Gguf(format!(
            "GGUF string length {len} exceeds maximum {max_len}"
        )));
    }
    let mut buf = vec![0u8; len as usize];
    reader
        .read_exact(&mut buf)
        .map_err(|e| CaseError::Gguf(format!("failed to read GGUF string: {e}")))?;
    String::from_utf8(buf).map_err(|e| CaseError::Gguf(format!("invalid UTF-8 in GGUF key: {e}")))
}

fn read_u8<R: Read>(r: &mut R) -> Result<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(b[0])
}

fn read_u16<R: Read>(r: &mut R) -> Result<u16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(u16::from_le_bytes(b))
}

fn read_i16<R: Read>(r: &mut R) -> Result<i16> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(i16::from_le_bytes(b))
}

fn read_u32<R: Read>(r: &mut R) -> Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(u32::from_le_bytes(b))
}

fn read_i32<R: Read>(r: &mut R) -> Result<i32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(i32::from_le_bytes(b))
}

fn read_u64<R: Read>(r: &mut R) -> Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(u64::from_le_bytes(b))
}

fn read_i64<R: Read>(r: &mut R) -> Result<i64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(i64::from_le_bytes(b))
}

fn read_f32<R: Read>(r: &mut R) -> Result<f32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(f32::from_le_bytes(b))
}

fn read_f64<R: Read>(r: &mut R) -> Result<f64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)
        .map_err(|e| CaseError::Gguf(format!("unexpected EOF: {e}")))?;
    Ok(f64::from_le_bytes(b))
}
