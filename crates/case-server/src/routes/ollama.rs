use crate::error::{ApiError, ApiResult};
use crate::proxy::{
    apply_params_to_llama_payload, build_openai_message_with_policy, extract_chat_chunk_delta,
    extract_sse_data, inject_system_prompt, parse_keep_alive, parse_ollama_options, LlamaStats,
};
use crate::AppState;
use axum::body::Body;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use bytes::Bytes;
use case_core::{
    DownloadStatus, LoadOptions, ModelParameters, ModelRecord, PresetRecord, ReasoningParser,
};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::convert::Infallible;
use std::time::Instant;
use tokio_stream::wrappers::UnboundedReceiverStream;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/api/version", get(api_version))
        .route("/api/tags", get(api_tags))
        .route("/api/ps", get(api_ps))
        .route("/api/show", post(api_show))
        .route("/api/chat", post(api_chat))
        .route("/api/generate", post(api_generate))
        .route("/api/embed", post(api_embed))
        .route("/api/embeddings", post(api_embeddings))
        .route("/api/pull", post(api_pull))
        .route("/api/create", post(api_create))
        .route("/api/delete", delete(api_delete))
}

fn ndjson_response(
    rx: tokio::sync::mpsc::UnboundedReceiver<Result<Bytes, Infallible>>,
) -> Response {
    let stream = UnboundedReceiverStream::new(rx);
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/x-ndjson")
        .header(header::CACHE_CONTROL, "no-cache")
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

fn send_ndjson(
    tx: &tokio::sync::mpsc::UnboundedSender<Result<Bytes, Infallible>>,
    val: &Value,
) -> bool {
    let mut s = val.to_string();
    s.push('\n');
    tx.send(Ok(Bytes::from(s))).is_ok()
}

fn model_details_json(model: &ModelRecord, parent_model: &str) -> Value {
    let family = model
        .architecture
        .clone()
        .unwrap_or_else(|| "gguf".to_string());
    json!({
        "parent_model": parent_model,
        "format": "gguf",
        "family": family,
        "families": [family],
        "parameter_size": model.parameter_label.clone().unwrap_or_default(),
        "quantization_level": model.quantization.clone().unwrap_or_default(),
    })
}

fn format_parameters_text(params: &ModelParameters) -> String {
    let mut lines = Vec::new();
    if let Some(v) = params.temperature {
        lines.push(format!("temperature {}", v));
    }
    if let Some(v) = params.top_p {
        lines.push(format!("top_p {}", v));
    }
    if let Some(v) = params.top_k {
        lines.push(format!("top_k {}", v));
    }
    if let Some(v) = params.repeat_penalty {
        lines.push(format!("repeat_penalty {}", v));
    }
    if let Some(v) = params.num_ctx {
        lines.push(format!("num_ctx {}", v));
    }
    if let Some(v) = params.num_predict {
        lines.push(format!("num_predict {}", v));
    }
    if let Some(v) = params.seed {
        lines.push(format!("seed {}", v));
    }
    for stop in &params.stop {
        lines.push(format!("stop \"{}\"", stop));
    }
    if let Some(v) = params.mirostat {
        lines.push(format!("mirostat {}", v));
    }
    if let Some(v) = params.mirostat_tau {
        lines.push(format!("mirostat_tau {}", v));
    }
    if let Some(v) = params.mirostat_eta {
        lines.push(format!("mirostat_eta {}", v));
    }
    lines.join("\n")
}

async fn api_version() -> Json<Value> {
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "case_version": env!("CARGO_PKG_VERSION"),
        "ollama_compat": "0.6.0",
    }))
}

async fn api_tags(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let models = state.ctx.db.list_models()?;
    let presets = state.ctx.db.list_presets()?;
    let model_map: HashMap<String, &ModelRecord> =
        models.iter().map(|m| (m.id.clone(), m)).collect();

    let mut out: Vec<Value> = Vec::with_capacity(models.len() + presets.len());
    for m in &models {
        out.push(json!({
            "name": m.id,
            "model": m.id,
            "modified_at": m.created_at,
            "size": m.file_size_bytes,
            "digest": m.sha256.clone().unwrap_or_default(),
            "details": model_details_json(m, ""),
        }));
    }
    for p in &presets {
        let base = model_map.get(&p.base_model_id).copied();
        let (size, digest, details) = match base {
            Some(m) => (
                m.file_size_bytes,
                m.sha256.clone().unwrap_or_default(),
                model_details_json(m, &m.id),
            ),
            None => (
                0,
                String::new(),
                json!({
                    "parent_model": p.base_model_id,
                    "format": "gguf",
                    "family": "gguf",
                    "families": ["gguf"],
                    "parameter_size": "",
                    "quantization_level": "",
                }),
            ),
        };
        out.push(json!({
            "name": p.id,
            "model": p.id,
            "modified_at": p.updated_at,
            "size": size,
            "digest": digest,
            "details": details,
        }));
    }

    Ok(Json(json!({ "models": out })))
}

async fn api_ps(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let mut models = Vec::new();
    if let Some(loaded) = state.ctx.loaded_model().await {
        let base = state.ctx.db.get_model(&loaded.base_model_id)?;
        let (digest, details, file_size) = match base {
            Some(m) => (
                m.sha256.clone().unwrap_or_default(),
                model_details_json(&m, ""),
                m.file_size_bytes,
            ),
            None => (
                String::new(),
                json!({
                    "parent_model": "",
                    "format": "gguf",
                    "family": "gguf",
                    "families": ["gguf"],
                    "parameter_size": "",
                    "quantization_level": "",
                }),
                loaded.estimated_ram_bytes,
            ),
        };

        let size_vram = if loaded.gpu_layers == 0
            || loaded.backend == case_core::ComputeBackend::Cpu
        {
            0
        } else {
            loaded.estimated_ram_bytes
        };

        models.push(json!({
            "name": loaded.model_id,
            "model": loaded.model_id,
            "size": loaded.estimated_ram_bytes.max(file_size),
            "digest": digest,
            "details": details,
            "expires_at": loaded.expires_at.unwrap_or_else(|| "never".to_string()),
            "size_vram": size_vram,
            "context_length": loaded.ctx_size,
            "backend": loaded.backend.as_str(),
        }));
    }
    Ok(Json(json!({ "models": models })))
}

#[derive(Debug, Deserialize)]
struct NameOrModelReq {
    #[serde(alias = "model")]
    name: String,
}

async fn api_show(
    State(state): State<AppState>,
    Json(req): Json<NameOrModelReq>,
) -> ApiResult<Json<Value>> {
    let resolved = state.ctx.resolve_model(req.name.trim())?;
    let base = &resolved.base_model;
    let params_text = format_parameters_text(&resolved.parameters);

    let modelfile = resolved
        .preset
        .as_ref()
        .and_then(|p| p.modelfile_raw.clone())
        .unwrap_or_else(|| {
            let mut mf = format!("FROM {}\n", base.file_path);
            if let Some(sys) = &resolved.system_prompt {
                mf.push_str(&format!("SYSTEM \"\"\"{}\"\"\"\n", sys));
            }
            if !params_text.is_empty() {
                for line in params_text.lines() {
                    mf.push_str(&format!("PARAMETER {}\n", line));
                }
            }
            mf
        });

    let parent = if resolved.preset.is_some() {
        base.id.as_str()
    } else {
        ""
    };

    let mut model_info = Map::new();
    if let Some(arch) = &base.architecture {
        model_info.insert("general.architecture".to_string(), json!(arch));
    }
    model_info.insert("general.name".to_string(), json!(base.display_name));
    if let Some(ctx) = base.context_length {
        model_info.insert("context_length".to_string(), json!(ctx));
    }
    model_info.insert("file_path".to_string(), json!(base.file_path));
    model_info.insert("file_size_bytes".to_string(), json!(base.file_size_bytes));
    if let Some(mm) = &base.mmproj_path {
        model_info.insert("mmproj_path".to_string(), json!(mm));
    }

    Ok(Json(json!({
        "modelfile": modelfile,
        "parameters": params_text,
        "template": resolved.template.clone().unwrap_or_default(),
        "system": resolved.system_prompt.clone().unwrap_or_default(),
        "license": base.license.clone().unwrap_or_default(),
        "details": model_details_json(base, parent),
        "model_info": Value::Object(model_info),
        "capabilities": base.capabilities,
        "modified_at": resolved
            .preset
            .as_ref()
            .map(|p| p.updated_at.clone())
            .unwrap_or_else(|| base.created_at.clone()),
    })))
}

#[derive(Debug, Deserialize)]
struct OllamaChatMessage {
    role: String,
    #[serde(default)]
    content: String,
    #[serde(default)]
    images: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct OllamaChatReq {
    model: String,
    messages: Vec<OllamaChatMessage>,
    #[serde(default = "default_stream_true")]
    stream: bool,
    options: Option<Value>,
    keep_alive: Option<Value>,
    tools: Option<Value>,
    format: Option<Value>,
}

fn default_stream_true() -> bool {
    true
}

async fn api_chat(
    State(state): State<AppState>,
    Json(req): Json<OllamaChatReq>,
) -> ApiResult<Response> {
    let total_started = Instant::now();
    let req_params = parse_ollama_options(req.options.as_ref());
    let keep_alive_seconds = parse_keep_alive(req.keep_alive.as_ref());

    let load_started = Instant::now();
    let (resolved, loaded) = state
        .ctx
        .ensure_model_loaded(
            req.model.trim(),
            LoadOptions {
                ctx_size: req_params.num_ctx,
                embeddings: false,
                keep_alive_seconds,
            },
        )
        .await?;
    let load_duration_ns = load_started.elapsed().as_nanos() as u64;

    let merged_params = resolved.parameters.merge_with(&req_params);

    let allow_remote_urls = !state.ctx.config().offline_mode;
    let mut wire_messages: Vec<Value> = Vec::with_capacity(req.messages.len() + 1);
    for m in &req.messages {
        wire_messages.push(build_openai_message_with_policy(
            &m.role,
            &m.content,
            &m.images,
            allow_remote_urls,
        )?);
    }
    inject_system_prompt(&mut wire_messages, resolved.system_prompt.as_deref());

    let mut payload = Map::new();
    payload.insert("model".to_string(), Value::String(req.model.clone()));
    payload.insert("messages".to_string(), Value::Array(wire_messages));
    payload.insert("stream".to_string(), Value::Bool(req.stream));
    if req.stream {
        payload.insert(
            "stream_options".to_string(),
            json!({ "include_usage": true }),
        );
    }
    if let Some(tools) = req.tools {
        payload.insert("tools".to_string(), tools);
    }
    if let Some(fmt) = req.format {
        if fmt.as_str() == Some("json") {
            payload.insert(
                "response_format".to_string(),
                json!({ "type": "json_object" }),
            );
        }
    }
    apply_params_to_llama_payload(&mut payload, &merged_params);

    let upstream_url = format!("{}/v1/chat/completions", loaded.base_url);
    let upstream_resp = state
        .http
        .post(&upstream_url)
        .json(&Value::Object(payload))
        .send()
        .await?;

    if !upstream_resp.status().is_success() {
        let status = upstream_resp.status();
        let err_text = upstream_resp.text().await.unwrap_or_default();
        return Err(ApiError::new(
            StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            format!("Inference engine error: {}", err_text),
        ));
    }

    let model_name = req.model.clone();

    if !req.stream {
        let val: Value = upstream_resp.json().await?;
        let mut stats = LlamaStats::default();
        stats.update_from_json(&val);

        let choice = val
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first());
        let msg = choice.and_then(|c| c.get("message"));
        let raw_content = msg.and_then(|m| m.get("content")).and_then(|v| v.as_str());
        let raw_reasoning = msg
            .and_then(|m| m.get("reasoning_content").or_else(|| m.get("reasoning")))
            .and_then(|v| v.as_str());
        let tool_calls = msg.and_then(|m| m.get("tool_calls")).cloned();
        let done_reason = choice
            .and_then(|c| c.get("finish_reason"))
            .and_then(|v| v.as_str())
            .unwrap_or("stop");

        let mut parser = ReasoningParser::new();
        let mut parsed = parser.feed(raw_content, raw_reasoning);
        let tail = parser.finish();
        parsed.reasoning.push_str(&tail.reasoning);
        parsed.content.push_str(&tail.content);

        let total_duration_ns = total_started.elapsed().as_nanos() as u64;
        let prompt_eval_duration_ns = stats
            .prompt_ms
            .map(|ms| (ms * 1_000_000.0) as u64)
            .unwrap_or(0);
        let eval_duration_ns = stats
            .predicted_ms
            .map(|ms| (ms * 1_000_000.0) as u64)
            .unwrap_or_else(|| total_duration_ns.saturating_sub(load_duration_ns));

        let mut msg_obj = Map::new();
        msg_obj.insert("role".to_string(), json!("assistant"));
        msg_obj.insert("content".to_string(), json!(parsed.content));
        if !parsed.reasoning.is_empty() {
            msg_obj.insert("thinking".to_string(), json!(parsed.reasoning));
        }
        if let Some(tc) = tool_calls {
            msg_obj.insert("tool_calls".to_string(), tc);
        }

        state.ctx.supervisor.touch().await;

        return Ok(Json(json!({
            "model": model_name,
            "created_at": chrono::Utc::now().to_rfc3339(),
            "message": Value::Object(msg_obj),
            "done": true,
            "done_reason": done_reason,
            "total_duration": total_duration_ns,
            "load_duration": load_duration_ns,
            "prompt_eval_count": stats.prompt_tokens.unwrap_or(0),
            "prompt_eval_duration": prompt_eval_duration_ns,
            "eval_count": stats.completion_tokens.unwrap_or(0),
            "eval_duration": eval_duration_ns,
        }))
        .into_response());
    }

    // Streaming NDJSON response.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, Infallible>>();
    let supervisor = state.ctx.supervisor.clone();

    tokio::spawn(async move {
        let mut byte_stream = upstream_resp.bytes_stream();
        let mut line_buf = Vec::<u8>::new();
        let mut parser = ReasoningParser::new();
        let mut stats = LlamaStats::default();
        let mut eval_chunks: u32 = 0;
        let mut eval_started: Option<Instant> = None;
        let mut done_reason = "stop".to_string();

        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
                let _ = send_ndjson(&tx, &json!({ "error": "Upstream stream interrupted" }));
                break;
            };
            line_buf.extend_from_slice(&chunk);

            while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
                let raw_line: Vec<u8> = line_buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&raw_line);
                let Some(data) = extract_sse_data(&line) else {
                    continue;
                };
                if data == "[DONE]" {
                    break;
                }
                let Ok(val) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                stats.update_from_json(&val);

                let (content_d, reasoning_d, tool_calls, finish_reason) =
                    extract_chat_chunk_delta(&val);
                if let Some(fr) = finish_reason {
                    done_reason = fr.to_string();
                }

                let parsed = parser.feed(content_d, reasoning_d);
                if !parsed.content.is_empty() || !parsed.reasoning.is_empty() || tool_calls.is_some()
                {
                    if eval_started.is_none() {
                        eval_started = Some(Instant::now());
                    }
                    eval_chunks = eval_chunks.saturating_add(1);

                    let mut msg_obj = Map::new();
                    msg_obj.insert("role".to_string(), json!("assistant"));
                    msg_obj.insert("content".to_string(), json!(parsed.content));
                    if !parsed.reasoning.is_empty() {
                        msg_obj.insert("thinking".to_string(), json!(parsed.reasoning));
                    }
                    if let Some(tc) = tool_calls {
                        msg_obj.insert("tool_calls".to_string(), tc.clone());
                    }

                    if !send_ndjson(
                        &tx,
                        &json!({
                            "model": model_name,
                            "created_at": chrono::Utc::now().to_rfc3339(),
                            "message": Value::Object(msg_obj),
                            "done": false,
                        }),
                    ) {
                        supervisor.touch().await;
                        return;
                    }
                }
            }
        }

        let tail = parser.finish();
        if !tail.content.is_empty() || !tail.reasoning.is_empty() {
            let mut msg_obj = Map::new();
            msg_obj.insert("role".to_string(), json!("assistant"));
            msg_obj.insert("content".to_string(), json!(tail.content));
            if !tail.reasoning.is_empty() {
                msg_obj.insert("thinking".to_string(), json!(tail.reasoning));
            }
            let _ = send_ndjson(
                &tx,
                &json!({
                    "model": model_name,
                    "created_at": chrono::Utc::now().to_rfc3339(),
                    "message": Value::Object(msg_obj),
                    "done": false,
                }),
            );
        }

        let total_duration_ns = total_started.elapsed().as_nanos() as u64;
        let prompt_eval_duration_ns = stats
            .prompt_ms
            .map(|ms| (ms * 1_000_000.0) as u64)
            .unwrap_or(0);
        let eval_duration_ns = stats
            .predicted_ms
            .map(|ms| (ms * 1_000_000.0) as u64)
            .unwrap_or_else(|| {
                eval_started
                    .map(|t| t.elapsed().as_nanos() as u64)
                    .unwrap_or(0)
            });

        let _ = send_ndjson(
            &tx,
            &json!({
                "model": model_name,
                "created_at": chrono::Utc::now().to_rfc3339(),
                "message": { "role": "assistant", "content": "" },
                "done": true,
                "done_reason": done_reason,
                "total_duration": total_duration_ns,
                "load_duration": load_duration_ns,
                "prompt_eval_count": stats.prompt_tokens.unwrap_or(0),
                "prompt_eval_duration": prompt_eval_duration_ns,
                "eval_count": stats.completion_tokens.unwrap_or(eval_chunks),
                "eval_duration": eval_duration_ns,
            }),
        );

        supervisor.touch().await;
    });

    Ok(ndjson_response(rx))
}

#[derive(Debug, Deserialize)]
struct OllamaGenerateReq {
    model: String,
    #[serde(default)]
    prompt: String,
    system: Option<String>,
    #[serde(default)]
    images: Vec<String>,
    #[serde(default = "default_stream_true")]
    stream: bool,
    options: Option<Value>,
    keep_alive: Option<Value>,
    #[serde(default)]
    raw: bool,
    suffix: Option<String>,
}

async fn api_generate(
    State(state): State<AppState>,
    Json(req): Json<OllamaGenerateReq>,
) -> ApiResult<Response> {
    let total_started = Instant::now();
    let req_params = parse_ollama_options(req.options.as_ref());
    let keep_alive_seconds = parse_keep_alive(req.keep_alive.as_ref());

    let load_started = Instant::now();
    let (resolved, loaded) = state
        .ctx
        .ensure_model_loaded(
            req.model.trim(),
            LoadOptions {
                ctx_size: req_params.num_ctx,
                embeddings: false,
                keep_alive_seconds,
            },
        )
        .await?;
    let load_duration_ns = load_started.elapsed().as_nanos() as u64;
    let merged_params = resolved.parameters.merge_with(&req_params);

    // If `raw` is requested (and no images), forward directly to llama-server `/completion`.
    if req.raw && req.images.is_empty() {
        let mut payload = Map::new();
        payload.insert("prompt".to_string(), json!(req.prompt));
        payload.insert("stream".to_string(), json!(req.stream));
        if let Some(suf) = req.suffix {
            payload.insert("input_suffix".to_string(), json!(suf));
        }
        apply_params_to_llama_payload(&mut payload, &merged_params);
        if let Some(max_tok) = payload.remove("max_tokens") {
            payload.insert("n_predict".to_string(), max_tok);
        }

        let upstream_url = format!("{}/completion", loaded.base_url);
        let upstream_resp = state
            .http
            .post(&upstream_url)
            .json(&Value::Object(payload))
            .send()
            .await?;

        if !upstream_resp.status().is_success() {
            let status = upstream_resp.status();
            let err_text = upstream_resp.text().await.unwrap_or_default();
            return Err(ApiError::new(
                StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
                format!("Inference engine error: {}", err_text),
            ));
        }

        let model_name = req.model.clone();
        if !req.stream {
            let val: Value = upstream_resp.json().await?;
            let content = val.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let mut stats = LlamaStats::default();
            stats.update_from_json(&val);
            let total_duration_ns = total_started.elapsed().as_nanos() as u64;
            state.ctx.supervisor.touch().await;
            return Ok(Json(json!({
                "model": model_name,
                "created_at": chrono::Utc::now().to_rfc3339(),
                "response": content,
                "done": true,
                "done_reason": "stop",
                "total_duration": total_duration_ns,
                "load_duration": load_duration_ns,
                "prompt_eval_count": stats.prompt_tokens.unwrap_or(0),
                "eval_count": stats.completion_tokens.unwrap_or(0),
            }))
            .into_response());
        }

        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, Infallible>>();
        let supervisor = state.ctx.supervisor.clone();
        tokio::spawn(async move {
            let mut byte_stream = upstream_resp.bytes_stream();
            let mut line_buf = Vec::<u8>::new();
            let mut stats = LlamaStats::default();
            let mut eval_chunks: u32 = 0;

            while let Some(chunk_res) = byte_stream.next().await {
                let Ok(chunk) = chunk_res else { break };
                line_buf.extend_from_slice(&chunk);
                while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
                    let raw_line: Vec<u8> = line_buf.drain(..=pos).collect();
                    let line = String::from_utf8_lossy(&raw_line);
                    let Some(data) = extract_sse_data(&line) else {
                        continue;
                    };
                    let Ok(val) = serde_json::from_str::<Value>(data) else {
                        continue;
                    };
                    stats.update_from_json(&val);
                    if let Some(piece) = val.get("content").and_then(|v| v.as_str()) {
                        if !piece.is_empty() {
                            eval_chunks = eval_chunks.saturating_add(1);
                            let _ = send_ndjson(
                                &tx,
                                &json!({
                                    "model": model_name,
                                    "created_at": chrono::Utc::now().to_rfc3339(),
                                    "response": piece,
                                    "done": false,
                                }),
                            );
                        }
                    }
                }
            }

            let total_duration_ns = total_started.elapsed().as_nanos() as u64;
            let _ = send_ndjson(
                &tx,
                &json!({
                    "model": model_name,
                    "created_at": chrono::Utc::now().to_rfc3339(),
                    "response": "",
                    "done": true,
                    "done_reason": "stop",
                    "total_duration": total_duration_ns,
                    "load_duration": load_duration_ns,
                    "prompt_eval_count": stats.prompt_tokens.unwrap_or(0),
                    "eval_count": stats.completion_tokens.unwrap_or(eval_chunks),
                }),
            );
            supervisor.touch().await;
        });
        return Ok(ndjson_response(rx));
    }

    // Standard chat-templated generation via `/v1/chat/completions`.
    let allow_remote_urls = !state.ctx.config().offline_mode;
    let mut wire_messages = Vec::new();
    let effective_system = req
        .system
        .as_deref()
        .or(resolved.system_prompt.as_deref());
    inject_system_prompt(&mut wire_messages, effective_system);
    wire_messages.push(build_openai_message_with_policy(
        "user",
        &req.prompt,
        &req.images,
        allow_remote_urls,
    )?);

    let mut payload = Map::new();
    payload.insert("model".to_string(), json!(req.model));
    payload.insert("messages".to_string(), Value::Array(wire_messages));
    payload.insert("stream".to_string(), json!(req.stream));
    if req.stream {
        payload.insert(
            "stream_options".to_string(),
            json!({ "include_usage": true }),
        );
    }
    apply_params_to_llama_payload(&mut payload, &merged_params);

    let upstream_url = format!("{}/v1/chat/completions", loaded.base_url);
    let upstream_resp = state
        .http
        .post(&upstream_url)
        .json(&Value::Object(payload))
        .send()
        .await?;

    if !upstream_resp.status().is_success() {
        let status = upstream_resp.status();
        let err_text = upstream_resp.text().await.unwrap_or_default();
        return Err(ApiError::new(
            StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            format!("Inference engine error: {}", err_text),
        ));
    }

    let model_name = req.model.clone();

    if !req.stream {
        let val: Value = upstream_resp.json().await?;
        let mut stats = LlamaStats::default();
        stats.update_from_json(&val);
        let choice = val
            .get("choices")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first());
        let msg = choice.and_then(|c| c.get("message"));
        let raw_content = msg.and_then(|m| m.get("content")).and_then(|v| v.as_str());
        let raw_reasoning = msg
            .and_then(|m| m.get("reasoning_content").or_else(|| m.get("reasoning")))
            .and_then(|v| v.as_str());
        let mut parser = ReasoningParser::new();
        let mut parsed = parser.feed(raw_content, raw_reasoning);
        let tail = parser.finish();
        parsed.reasoning.push_str(&tail.reasoning);
        parsed.content.push_str(&tail.content);

        let total_duration_ns = total_started.elapsed().as_nanos() as u64;
        let eval_duration_ns = stats
            .predicted_ms
            .map(|ms| (ms * 1_000_000.0) as u64)
            .unwrap_or_else(|| total_duration_ns.saturating_sub(load_duration_ns));

        state.ctx.supervisor.touch().await;

        let mut resp_obj = json!({
            "model": model_name,
            "created_at": chrono::Utc::now().to_rfc3339(),
            "response": parsed.content,
            "done": true,
            "done_reason": "stop",
            "total_duration": total_duration_ns,
            "load_duration": load_duration_ns,
            "prompt_eval_count": stats.prompt_tokens.unwrap_or(0),
            "prompt_eval_duration": stats.prompt_ms.map(|ms| (ms * 1_000_000.0) as u64).unwrap_or(0),
            "eval_count": stats.completion_tokens.unwrap_or(0),
            "eval_duration": eval_duration_ns,
        });
        if !parsed.reasoning.is_empty() {
            resp_obj
                .as_object_mut()
                .unwrap()
                .insert("thinking".to_string(), json!(parsed.reasoning));
        }
        return Ok(Json(resp_obj).into_response());
    }

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, Infallible>>();
    let supervisor = state.ctx.supervisor.clone();

    tokio::spawn(async move {
        let mut byte_stream = upstream_resp.bytes_stream();
        let mut line_buf = Vec::<u8>::new();
        let mut parser = ReasoningParser::new();
        let mut stats = LlamaStats::default();
        let mut eval_chunks: u32 = 0;
        let mut eval_started: Option<Instant> = None;

        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else { break };
            line_buf.extend_from_slice(&chunk);

            while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
                let raw_line: Vec<u8> = line_buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&raw_line);
                let Some(data) = extract_sse_data(&line) else {
                    continue;
                };
                if data == "[DONE]" {
                    break;
                }
                let Ok(val) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                stats.update_from_json(&val);
                let (content_d, reasoning_d, _, _) = extract_chat_chunk_delta(&val);
                let parsed = parser.feed(content_d, reasoning_d);
                if !parsed.content.is_empty() || !parsed.reasoning.is_empty() {
                    if eval_started.is_none() {
                        eval_started = Some(Instant::now());
                    }
                    eval_chunks = eval_chunks.saturating_add(1);
                    let mut obj = json!({
                        "model": model_name,
                        "created_at": chrono::Utc::now().to_rfc3339(),
                        "response": parsed.content,
                        "done": false,
                    });
                    if !parsed.reasoning.is_empty() {
                        obj.as_object_mut()
                            .unwrap()
                            .insert("thinking".to_string(), json!(parsed.reasoning));
                    }
                    if !send_ndjson(&tx, &obj) {
                        supervisor.touch().await;
                        return;
                    }
                }
            }
        }

        let tail = parser.finish();
        if !tail.content.is_empty() || !tail.reasoning.is_empty() {
            let mut obj = json!({
                "model": model_name,
                "created_at": chrono::Utc::now().to_rfc3339(),
                "response": tail.content,
                "done": false,
            });
            if !tail.reasoning.is_empty() {
                obj.as_object_mut()
                    .unwrap()
                    .insert("thinking".to_string(), json!(tail.reasoning));
            }
            let _ = send_ndjson(&tx, &obj);
        }

        let total_duration_ns = total_started.elapsed().as_nanos() as u64;
        let eval_duration_ns = stats
            .predicted_ms
            .map(|ms| (ms * 1_000_000.0) as u64)
            .unwrap_or_else(|| {
                eval_started
                    .map(|t| t.elapsed().as_nanos() as u64)
                    .unwrap_or(0)
            });

        let _ = send_ndjson(
            &tx,
            &json!({
                "model": model_name,
                "created_at": chrono::Utc::now().to_rfc3339(),
                "response": "",
                "done": true,
                "done_reason": "stop",
                "total_duration": total_duration_ns,
                "load_duration": load_duration_ns,
                "prompt_eval_count": stats.prompt_tokens.unwrap_or(0),
                "prompt_eval_duration": stats.prompt_ms.map(|ms| (ms * 1_000_000.0) as u64).unwrap_or(0),
                "eval_count": stats.completion_tokens.unwrap_or(eval_chunks),
                "eval_duration": eval_duration_ns,
            }),
        );
        supervisor.touch().await;
    });

    Ok(ndjson_response(rx))
}

#[derive(Debug, Deserialize)]
struct OllamaEmbedReq {
    model: String,
    input: Value,
    keep_alive: Option<Value>,
}

async fn api_embed(
    State(state): State<AppState>,
    Json(req): Json<OllamaEmbedReq>,
) -> ApiResult<Json<Value>> {
    let total_started = Instant::now();
    let keep_alive_seconds = parse_keep_alive(req.keep_alive.as_ref());

    let load_started = Instant::now();
    let (_resolved, loaded) = state
        .ctx
        .ensure_model_loaded(
            req.model.trim(),
            LoadOptions {
                ctx_size: None,
                embeddings: true,
                keep_alive_seconds,
            },
        )
        .await?;
    let load_duration_ns = load_started.elapsed().as_nanos() as u64;

    let upstream_url = format!("{}/v1/embeddings", loaded.base_url);
    let upstream_resp = state
        .http
        .post(&upstream_url)
        .json(&json!({ "model": req.model, "input": req.input }))
        .send()
        .await?;

    if !upstream_resp.status().is_success() {
        let status = upstream_resp.status();
        let err_text = upstream_resp.text().await.unwrap_or_default();
        return Err(ApiError::new(
            StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            format!("Embeddings engine error: {}", err_text),
        ));
    }

    let val: Value = upstream_resp.json().await?;
    let embeddings: Vec<Value> = val
        .get("data")
        .and_then(|d| d.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("embedding").cloned())
                .collect()
        })
        .unwrap_or_default();

    let prompt_tokens = val
        .get("usage")
        .and_then(|u| u.get("prompt_tokens"))
        .and_then(|v| v.as_u64())
        .unwrap_or(0);

    state.ctx.supervisor.touch().await;

    Ok(Json(json!({
        "model": req.model,
        "embeddings": embeddings,
        "total_duration": total_started.elapsed().as_nanos() as u64,
        "load_duration": load_duration_ns,
        "prompt_eval_count": prompt_tokens,
    })))
}

#[derive(Debug, Deserialize)]
struct OllamaLegacyEmbeddingsReq {
    model: String,
    prompt: String,
    keep_alive: Option<Value>,
}

async fn api_embeddings(
    State(state): State<AppState>,
    Json(req): Json<OllamaLegacyEmbeddingsReq>,
) -> ApiResult<Json<Value>> {
    let keep_alive_seconds = parse_keep_alive(req.keep_alive.as_ref());
    let (_resolved, loaded) = state
        .ctx
        .ensure_model_loaded(
            req.model.trim(),
            LoadOptions {
                ctx_size: None,
                embeddings: true,
                keep_alive_seconds,
            },
        )
        .await?;

    let upstream_url = format!("{}/v1/embeddings", loaded.base_url);
    let upstream_resp = state
        .http
        .post(&upstream_url)
        .json(&json!({ "model": req.model, "input": req.prompt }))
        .send()
        .await?;

    if !upstream_resp.status().is_success() {
        let status = upstream_resp.status();
        let err_text = upstream_resp.text().await.unwrap_or_default();
        return Err(ApiError::new(
            StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY),
            format!("Embeddings engine error: {}", err_text),
        ));
    }

    let val: Value = upstream_resp.json().await?;
    let embedding = val
        .get("data")
        .and_then(|d| d.as_array())
        .and_then(|a| a.first())
        .and_then(|item| item.get("embedding"))
        .cloned()
        .unwrap_or_else(|| json!([]));

    state.ctx.supervisor.touch().await;
    Ok(Json(json!({ "embedding": embedding })))
}

#[derive(Debug, Deserialize)]
struct OllamaPullReq {
    #[serde(alias = "model")]
    name: String,
    #[serde(default = "default_stream_true")]
    stream: bool,
}

async fn api_pull(
    State(state): State<AppState>,
    Json(req): Json<OllamaPullReq>,
) -> ApiResult<Response> {
    let mut events_rx = state.ctx.downloads.subscribe();
    let record = state.ctx.pull_spec(req.name.trim()).await?;
    let download_id = record.id.clone();

    if !req.stream {
        if record.status == DownloadStatus::Completed {
            return Ok(Json(json!({ "status": "success" })).into_response());
        }
        loop {
            match events_rx.recv().await {
                Ok(ev) if ev.download_id == download_id => match ev.status {
                    DownloadStatus::Completed => {
                        return Ok(Json(json!({ "status": "success" })).into_response());
                    }
                    DownloadStatus::Failed => {
                        return Err(ApiError::internal(
                            ev.error.unwrap_or_else(|| "Download failed".to_string()),
                        ));
                    }
                    DownloadStatus::Paused => {
                        return Err(ApiError::bad_request(
                            ev.error.unwrap_or_else(|| "Download paused".to_string()),
                        ));
                    }
                    DownloadStatus::Cancelled => {
                        return Err(ApiError::bad_request("Download cancelled"));
                    }
                    _ => {}
                },
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    return Err(ApiError::internal("Download event stream closed"));
                }
            }
        }
    }

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, Infallible>>();

    tokio::spawn(async move {
        let _ = send_ndjson(&tx, &json!({ "status": "pulling manifest" }));

        if record.status == DownloadStatus::Completed {
            let _ = send_ndjson(&tx, &json!({ "status": "success" }));
            return;
        }

        loop {
            match events_rx.recv().await {
                Ok(ev) if ev.download_id == download_id => match ev.status {
                    DownloadStatus::Queued => {
                        let _ = send_ndjson(&tx, &json!({ "status": "queued" }));
                    }
                    DownloadStatus::Downloading => {
                        let file = ev
                            .current_file
                            .clone()
                            .unwrap_or_else(|| ev.model_id.clone());
                        let _ = send_ndjson(
                            &tx,
                            &json!({
                                "status": format!("pulling {}", file),
                                "digest": file,
                                "total": ev.bytes_total,
                                "completed": ev.bytes_downloaded,
                            }),
                        );
                    }
                    DownloadStatus::Verifying => {
                        let msg = ev
                            .phase_message
                            .unwrap_or_else(|| "verifying sha256 digest".to_string());
                        let _ = send_ndjson(&tx, &json!({ "status": msg }));
                    }
                    DownloadStatus::Paused => {
                        let _ = send_ndjson(
                            &tx,
                            &json!({ "status": "paused", "error": ev.error }),
                        );
                        break;
                    }
                    DownloadStatus::Completed => {
                        let _ = send_ndjson(&tx, &json!({ "status": "success" }));
                        break;
                    }
                    DownloadStatus::Failed => {
                        let _ = send_ndjson(
                            &tx,
                            &json!({
                                "error": ev.error.unwrap_or_else(|| "Download failed".to_string()),
                            }),
                        );
                        break;
                    }
                    DownloadStatus::Cancelled => {
                        let _ = send_ndjson(&tx, &json!({ "error": "Download cancelled" }));
                        break;
                    }
                },
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    Ok(ndjson_response(rx))
}

#[derive(Debug, Deserialize)]
struct OllamaCreateReq {
    #[serde(alias = "model")]
    name: String,
    modelfile: Option<String>,
    from: Option<String>,
    system: Option<String>,
    template: Option<String>,
    parameters: Option<Value>,
    #[serde(default)]
    stream: Option<bool>,
}

async fn api_create(
    State(state): State<AppState>,
    Json(req): Json<OllamaCreateReq>,
) -> ApiResult<Response> {
    let preset_name = req.name.trim();
    if preset_name.is_empty() {
        return Err(ApiError::bad_request("Missing preset name"));
    }

    let preset: PresetRecord = if let Some(mf) = req.modelfile.as_deref() {
        state.ctx.create_preset_from_modelfile(preset_name, mf)?
    } else if let Some(from) = req.from.as_deref() {
        let base_model_id = if let Some(existing) = state.ctx.db.get_preset(from)? {
            existing.base_model_id
        } else if state.ctx.db.get_model(from)?.is_some() {
            from.to_string()
        } else {
            return Err(ApiError::not_found(format!(
                "base model '{}' not found; pull or import it first",
                from
            )));
        };

        let params = parse_ollama_options(req.parameters.as_ref());
        let now = chrono::Utc::now().to_rfc3339();
        let existing = state.ctx.db.get_preset(preset_name)?;

        let mut mf = format!("FROM {}\n", base_model_id);
        if let Some(sys) = &req.system {
            mf.push_str(&format!("SYSTEM \"\"\"{}\"\"\"\n", sys));
        }
        if let Some(tpl) = &req.template {
            mf.push_str(&format!("TEMPLATE \"\"\"{}\"\"\"\n", tpl));
        }
        let params_text = format_parameters_text(&params);
        for line in params_text.lines() {
            mf.push_str(&format!("PARAMETER {}\n", line));
        }

        let record = PresetRecord {
            id: preset_name.to_string(),
            base_model_id,
            system_prompt: req.system,
            template: req.template,
            parameters: params,
            modelfile_raw: Some(mf),
            created_at: existing
                .as_ref()
                .map(|p| p.created_at.clone())
                .unwrap_or_else(|| now.clone()),
            updated_at: now,
        };
        state.ctx.db.upsert_preset(&record)?;
        record
    } else {
        return Err(ApiError::bad_request(
            "Provide either 'modelfile' or 'from' when creating a preset",
        ));
    };

    if req.stream.unwrap_or(true) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Bytes, Infallible>>();
        let _ = send_ndjson(&tx, &json!({ "status": "creating preset" }));
        let _ = send_ndjson(&tx, &json!({ "status": "success" }));
        Ok(ndjson_response(rx))
    } else {
        Ok(Json(json!({
            "status": "success",
            "preset": preset,
        }))
        .into_response())
    }
}

async fn api_delete(
    State(state): State<AppState>,
    Json(req): Json<NameOrModelReq>,
) -> ApiResult<Json<Value>> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request("Missing model name"));
    }
    state.ctx.delete_model_or_preset(name).await?;
    Ok(Json(json!({ "status": "deleted", "name": name })))
}
