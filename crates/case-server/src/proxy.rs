use crate::error::{ApiError, ApiResult};
use base64::Engine as _;
use case_core::{CaseError, ModelParameters};
use serde_json::{json, Map, Value};

/// Detect an image MIME type strictly from magic bytes.
fn detect_image_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() >= 8 && &bytes[..8] == b"\x89PNG\r\n\x1a\n" {
        return Some("image/png");
    }
    if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
        return Some("image/jpeg");
    }
    if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some("image/webp");
    }
    if bytes.len() >= 6 && (&bytes[..6] == b"GIF87a" || &bytes[..6] == b"GIF89a") {
        return Some("image/gif");
    }
    if bytes.len() >= 2 && &bytes[..2] == b"BM" {
        return Some("image/bmp");
    }
    None
}

/// Normalize an image reference (image data URI, HTTP(S) URL, or raw base64)
/// into a `data:<mime>;base64,...` URI (or pass through validated HTTP(S) URLs).
pub fn normalize_image_to_data_url(raw: &str) -> ApiResult<String> {
    normalize_image_to_data_url_with_policy(raw, true)
}

/// Normalize an image reference while enforcing whether remote `http(s)://` URLs are allowed.
pub fn normalize_image_to_data_url_with_policy(
    raw: &str,
    allow_remote_urls: bool,
) -> ApiResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::bad_request("Empty image payload"));
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("data:") {
        if !lower.starts_with("data:image/") || !lower.contains(";base64,") {
            return Err(ApiError::bad_request(
                "Invalid image data URL: must be data:image/*;base64,...",
            ));
        }
        return Ok(trimmed.to_string());
    }
    if lower.starts_with("http://") || lower.starts_with("https://") {
        let parsed = url::Url::parse(trimmed)
            .map_err(|_| ApiError::bad_request("Invalid image HTTP(S) URL"))?;
        if !matches!(parsed.scheme(), "http" | "https") || parsed.host_str().is_none() {
            return Err(ApiError::bad_request("Invalid image HTTP(S) URL"));
        }
        if !allow_remote_urls {
            return Err(CaseError::Offline(
                "Remote image URLs are blocked in Offline Mode. Attach a local image or turn off Offline Mode in Settings."
                    .into(),
            )
            .into());
        }
        return Ok(trimmed.to_string());
    }

    // Otherwise treat as raw base64-encoded image bytes.
    let cleaned: String = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    let sample_bytes = base64::engine::general_purpose::STANDARD
        .decode(&cleaned)
        .ok()
        .and_then(|bytes| detect_image_mime(&bytes).map(|mime| (bytes, mime)))
        .ok_or_else(|| {
            ApiError::bad_request(
                "Invalid image: expected an image data URL, http(s) URL, or base64-encoded PNG/JPEG/WebP/GIF/BMP",
            )
        })?;
    Ok(format!("data:{};base64,{}", sample_bytes.1, cleaned))
}

/// Convert a text message + optional image list into an OpenAI-compatible message JSON object.
pub fn build_openai_message(role: &str, content: &str, images: &[String]) -> ApiResult<Value> {
    build_openai_message_with_policy(role, content, images, true)
}

/// Convert a text message + optional image list into an OpenAI-compatible message JSON object,
/// enforcing whether remote `http(s)://` image URLs are permitted.
pub fn build_openai_message_with_policy(
    role: &str,
    content: &str,
    images: &[String],
    allow_remote_urls: bool,
) -> ApiResult<Value> {
    if images.is_empty() {
        return Ok(json!({
            "role": role,
            "content": content,
        }));
    }

    let mut parts: Vec<Value> = Vec::with_capacity(images.len() + 1);
    if !content.is_empty() {
        parts.push(json!({
            "type": "text",
            "text": content,
        }));
    }
    for img in images {
        let url = normalize_image_to_data_url_with_policy(img, allow_remote_urls)?;
        parts.push(json!({
            "type": "image_url",
            "image_url": { "url": url },
        }));
    }

    Ok(json!({
        "role": role,
        "content": parts,
    }))
}

/// Normalize any image references inside an OpenAI message's `image_url` content parts.
pub fn normalize_openai_messages(messages: &mut [Value]) -> ApiResult<()> {
    normalize_openai_messages_with_policy(messages, true)
}

/// Normalize any image references inside an OpenAI message's `image_url` content parts,
/// enforcing whether remote `http(s)://` image URLs are permitted.
pub fn normalize_openai_messages_with_policy(
    messages: &mut [Value],
    allow_remote_urls: bool,
) -> ApiResult<()> {
    for msg in messages.iter_mut() {
        // Support Ollama-style `images` array if someone passes it alongside OpenAI format.
        let extra_images: Vec<String> = msg
            .as_object_mut()
            .and_then(|o| o.remove("images"))
            .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
            .unwrap_or_default();

        if !extra_images.is_empty() {
            let role = msg
                .get("role")
                .and_then(|v| v.as_str())
                .unwrap_or("user")
                .to_string();
            let text = msg
                .get("content")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            *msg = build_openai_message_with_policy(&role, &text, &extra_images, allow_remote_urls)?;
            continue;
        }

        if let Some(parts) = msg.get_mut("content").and_then(|v| v.as_array_mut()) {
            for part in parts.iter_mut() {
                if part.get("type").and_then(|v| v.as_str()) == Some("image_url") {
                    if let Some(url_str) = part
                        .get("image_url")
                        .and_then(|v| v.get("url"))
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string())
                    {
                        let normalized =
                            normalize_image_to_data_url_with_policy(&url_str, allow_remote_urls)?;
                        if let Some(iu) = part.get_mut("image_url").and_then(|v| v.as_object_mut()) {
                            iu.insert("url".to_string(), Value::String(normalized));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Prepend a `system` message if `system_prompt` is non-empty and the conversation
/// does not already start with a `system` message.
pub fn inject_system_prompt(messages: &mut Vec<Value>, system_prompt: Option<&str>) {
    let Some(sys) = system_prompt.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let already_has_system = messages
        .first()
        .and_then(|m| m.get("role"))
        .and_then(|r| r.as_str())
        == Some("system");
    if !already_has_system {
        messages.insert(0, json!({ "role": "system", "content": sys }));
    }
}

/// Apply `ModelParameters` defaults to an OpenAI/`llama-server` JSON request map
/// without overwriting any field explicitly supplied by the caller.
pub fn apply_params_to_llama_payload(payload: &mut Map<String, Value>, params: &ModelParameters) {
    if let Some(v) = params.temperature {
        payload.entry("temperature").or_insert_with(|| json!(v));
    }
    if let Some(v) = params.top_p {
        payload.entry("top_p").or_insert_with(|| json!(v));
    }
    if let Some(v) = params.top_k {
        payload.entry("top_k").or_insert_with(|| json!(v));
    }
    if let Some(v) = params.repeat_penalty {
        payload.entry("repeat_penalty").or_insert_with(|| json!(v));
    }
    if let Some(v) = params.num_predict {
        if v > 0 {
            payload.entry("max_tokens").or_insert_with(|| json!(v));
        }
    }
    if let Some(v) = params.seed {
        payload.entry("seed").or_insert_with(|| json!(v));
    }
    if !params.stop.is_empty() {
        payload
            .entry("stop")
            .or_insert_with(|| json!(params.stop));
    }
    if let Some(v) = params.presence_penalty {
        payload
            .entry("presence_penalty")
            .or_insert_with(|| json!(v));
    }
    if let Some(v) = params.frequency_penalty {
        payload
            .entry("frequency_penalty")
            .or_insert_with(|| json!(v));
    }
    if let Some(v) = params.mirostat {
        payload.entry("mirostat").or_insert_with(|| json!(v));
    }
    if let Some(v) = params.mirostat_tau {
        payload.entry("mirostat_tau").or_insert_with(|| json!(v));
    }
    if let Some(v) = params.mirostat_eta {
        payload.entry("mirostat_eta").or_insert_with(|| json!(v));
    }
}

/// Parse an Ollama `options` JSON object into `ModelParameters`.
pub fn parse_ollama_options(opts: Option<&Value>) -> ModelParameters {
    let Some(obj) = opts.and_then(|v| v.as_object()) else {
        return ModelParameters::default();
    };
    let f32_field = |k: &str| obj.get(k).and_then(|v| v.as_f64()).map(|x| x as f32);
    let i32_field = |k: &str| obj.get(k).and_then(|v| v.as_i64()).map(|x| x as i32);
    let u32_field = |k: &str| obj.get(k).and_then(|v| v.as_u64()).map(|x| x as u32);
    let stop = match obj.get("stop") {
        Some(Value::Array(arr)) => arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.to_string()))
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    };

    ModelParameters {
        temperature: f32_field("temperature"),
        top_p: f32_field("top_p"),
        top_k: i32_field("top_k"),
        repeat_penalty: f32_field("repeat_penalty"),
        num_ctx: u32_field("num_ctx"),
        num_predict: i32_field("num_predict").or_else(|| i32_field("max_tokens")),
        seed: obj.get("seed").and_then(|v| v.as_i64()),
        stop,
        mirostat: i32_field("mirostat"),
        mirostat_tau: f32_field("mirostat_tau"),
        mirostat_eta: f32_field("mirostat_eta"),
        presence_penalty: f32_field("presence_penalty"),
        frequency_penalty: f32_field("frequency_penalty"),
    }
}

/// Parse an Ollama `keep_alive` field (number of seconds or duration string like `"5m"`, `"1h"`, `"0"`, `"-1"`).
pub fn parse_keep_alive(val: Option<&Value>) -> Option<i64> {
    match val? {
        Value::Number(n) => n.as_i64(),
        Value::String(s) => {
            let trimmed = s.trim();
            if let Ok(secs) = trimmed.parse::<i64>() {
                return Some(secs);
            }
            if let Some(num) = trimmed.strip_suffix("ms") {
                return num.parse::<i64>().ok().map(|ms| (ms / 1000).max(0));
            }
            if let Some(num) = trimmed.strip_suffix('s') {
                return num.parse::<i64>().ok();
            }
            if let Some(num) = trimmed.strip_suffix('m') {
                return num.parse::<i64>().ok().map(|m| m * 60);
            }
            if let Some(num) = trimmed.strip_suffix('h') {
                return num.parse::<i64>().ok().map(|h| h * 3600);
            }
            None
        }
        _ => None,
    }
}

/// Usage & timing statistics parsed from `llama-server` streaming or non-streaming responses.
#[derive(Debug, Default, Clone)]
pub struct LlamaStats {
    pub prompt_tokens: Option<u32>,
    pub completion_tokens: Option<u32>,
    pub prompt_ms: Option<f64>,
    pub predicted_ms: Option<f64>,
    pub predicted_per_second: Option<f64>,
}

impl LlamaStats {
    /// Merge `usage` and `timings` fields if present in a `llama-server` JSON chunk or response.
    pub fn update_from_json(&mut self, val: &Value) {
        if let Some(usage) = val.get("usage").and_then(|v| v.as_object()) {
            if let Some(pt) = usage.get("prompt_tokens").and_then(|v| v.as_u64()) {
                self.prompt_tokens = Some(pt as u32);
            }
            if let Some(ct) = usage.get("completion_tokens").and_then(|v| v.as_u64()) {
                self.completion_tokens = Some(ct as u32);
            }
        }
        if let Some(timings) = val.get("timings").and_then(|v| v.as_object()) {
            if let Some(pn) = timings.get("prompt_n").and_then(|v| v.as_u64()) {
                self.prompt_tokens = Some(pn as u32);
            }
            if let Some(en) = timings.get("predicted_n").and_then(|v| v.as_u64()) {
                self.completion_tokens = Some(en as u32);
            }
            if let Some(pm) = timings.get("prompt_ms").and_then(|v| v.as_f64()) {
                self.prompt_ms = Some(pm);
            }
            if let Some(em) = timings.get("predicted_ms").and_then(|v| v.as_f64()) {
                self.predicted_ms = Some(em);
            }
            if let Some(tps) = timings.get("predicted_per_second").and_then(|v| v.as_f64()) {
                self.predicted_per_second = Some(tps);
            }
        }
    }
}

/// Extract `(content_delta, reasoning_delta, tool_calls, finish_reason)` from a `llama-server`
/// OpenAI-style chat completion stream chunk.
pub fn extract_chat_chunk_delta(
    val: &Value,
) -> (Option<&str>, Option<&str>, Option<&Value>, Option<&str>) {
    let choice = val
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|a| a.first());
    let delta = choice.and_then(|c| c.get("delta"));
    let content = delta
        .and_then(|d| d.get("content"))
        .and_then(|v| v.as_str());
    let reasoning = delta
        .and_then(|d| d.get("reasoning_content").or_else(|| d.get("reasoning")))
        .and_then(|v| v.as_str());
    let tool_calls = delta.and_then(|d| d.get("tool_calls"));
    let finish_reason = choice
        .and_then(|c| c.get("finish_reason"))
        .and_then(|v| v.as_str());
    (content, reasoning, tool_calls, finish_reason)
}

/// Extract the data payload of an SSE line (`data: ...`).
pub fn extract_sse_data(line: &str) -> Option<&str> {
    let trimmed = line.trim();
    if let Some(rest) = trimmed.strip_prefix("data:") {
        Some(rest.trim())
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_keep_alive_variants() {
        assert_eq!(parse_keep_alive(Some(&json!(300))), Some(300));
        assert_eq!(parse_keep_alive(Some(&json!(-1))), Some(-1));
        assert_eq!(parse_keep_alive(Some(&json!("5m"))), Some(300));
        assert_eq!(parse_keep_alive(Some(&json!("2h"))), Some(7200));
        assert_eq!(parse_keep_alive(Some(&json!("45s"))), Some(45));
        assert_eq!(parse_keep_alive(Some(&json!("0"))), Some(0));
        assert_eq!(parse_keep_alive(None), None);
    }

    #[test]
    fn test_inject_system_prompt_idempotent() {
        let mut msgs = vec![json!({ "role": "user", "content": "hi" })];
        inject_system_prompt(&mut msgs, Some("Be brief."));
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["role"], "system");
        assert_eq!(msgs[0]["content"], "Be brief.");

        // Does not duplicate if system prompt is already first.
        inject_system_prompt(&mut msgs, Some("Another system."));
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[0]["content"], "Be brief.");
    }

    #[test]
    fn test_normalize_raw_base64_png() {
        // Minimal PNG signature bytes base64-encoded
        let png_b64 = base64::engine::general_purpose::STANDARD
            .encode(b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR");
        let url = normalize_image_to_data_url(&png_b64).unwrap();
        assert!(url.starts_with("data:image/png;base64,"));

        let data_url = format!("data:image/png;base64,{png_b64}");
        assert_eq!(normalize_image_to_data_url(&data_url).unwrap(), data_url);
        assert_eq!(
            normalize_image_to_data_url("https://example.com/a.png").unwrap(),
            "https://example.com/a.png"
        );
    }

    #[test]
    fn test_normalize_rejects_local_file_path_and_non_image_payloads() {
        let temp_file =
            std::env::temp_dir().join(format!("case-proxy-test-{}.json", uuid::Uuid::new_v4()));
        std::fs::write(&temp_file, b"{\"hf_token\":\"secret\"}").unwrap();
        let res = normalize_image_to_data_url(&temp_file.to_string_lossy());
        let _ = std::fs::remove_file(&temp_file);
        assert!(res.is_err());

        assert!(normalize_image_to_data_url("data:text/html,<script>alert(1)</script>").is_err());

        let non_image_b64 =
            base64::engine::general_purpose::STANDARD.encode(b"{\"hf_token\":\"secret\"}");
        assert!(normalize_image_to_data_url(&non_image_b64).is_err());
    }

    #[test]
    fn test_apply_params_preserves_explicit_overrides() {
        let mut payload = Map::new();
        payload.insert("temperature".to_string(), json!(0.9));
        let params = ModelParameters {
            temperature: Some(0.2),
            top_p: Some(0.85),
            num_predict: Some(512),
            ..Default::default()
        };
        apply_params_to_llama_payload(&mut payload, &params);
        assert_eq!(payload["temperature"], json!(0.9));
        assert!((payload["top_p"].as_f64().unwrap() - 0.85).abs() < 1e-6);
        assert_eq!(payload["max_tokens"], json!(512));
    }
}

