use crate::error::{ApiError, ApiResult};
use crate::proxy::{
    apply_params_to_llama_payload, build_openai_message_with_policy, extract_chat_chunk_delta,
    extract_sse_data, inject_system_prompt, normalize_image_to_data_url_with_policy,
    parse_ollama_options, LlamaStats,
};
use crate::AppState;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use case_core::{
    AppConfig, AppConfigPatch, ChatWithMessages, CreateChatRequest, ImportModelRequest, LoadOptions,
    MessageMetrics, MessageRecord, ModelParameters, PresetRecord, ReasoningParser,
    StartDownloadRequest, UpdateChatRequest,
};
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::convert::Infallible;
use std::time::{Duration, Instant};
use tokio_stream::wrappers::UnboundedReceiverStream;

pub fn router() -> Router<AppState> {
    Router::new()
        // System & Engine
        .route("/internal/system/hardware", get(get_hardware))
        .route("/internal/engine/status", get(get_engine_status))
        .route("/internal/engine/install", post(install_engine))
        // Hub & Model Cards
        .route("/internal/hub/curated", get(get_hub_curated))
        .route("/internal/hub/search", get(search_hub))
        .route("/internal/hub/card/{*repo}", get(get_hub_card))
        // Models & Runtime
        .route("/internal/models", get(list_models))
        .route("/internal/models/import", post(import_model))
        .route("/internal/models/unload", post(unload_model))
        .route("/internal/models/{*id}", delete(delete_model))
        // Downloads
        .route("/internal/downloads", get(list_downloads).post(start_download))
        .route("/internal/downloads/events", get(downloads_events))
        .route("/internal/downloads/{id}/pause", post(pause_download))
        .route("/internal/downloads/{id}/resume", post(resume_download))
        .route("/internal/downloads/{id}/cancel", post(cancel_download))
        // Presets
        .route("/internal/presets", get(list_presets).post(create_preset))
        .route(
            "/internal/presets/{*id}",
            put(update_preset).delete(delete_preset),
        )
        // Chats & Streaming Messages
        .route("/internal/chats", get(list_chats).post(create_chat))
        .route(
            "/internal/chats/{id}",
            get(get_chat).patch(update_chat).delete(delete_chat),
        )
        .route("/internal/chats/{id}/messages", post(send_chat_message))
        .route(
            "/internal/chats/{id}/generate-title",
            post(generate_chat_title),
        )
        // Settings
        .route("/internal/settings", get(get_settings).patch(patch_settings))
}

// ---------------------------------------------------------------------------
// System & Engine
// ---------------------------------------------------------------------------

async fn get_hardware(State(state): State<AppState>) -> Json<Value> {
    Json(serde_json::to_value(state.ctx.hardware.as_ref()).unwrap_or_else(|_| json!({})))
}

async fn get_engine_status(State(state): State<AppState>) -> Json<Value> {
    let status = state.ctx.engine.status();
    Json(serde_json::to_value(status).unwrap_or_else(|_| json!({})))
}

#[derive(Debug, Default, Deserialize)]
struct EngineInstallBody {
    #[serde(default)]
    force: bool,
    #[serde(default = "default_true")]
    stream: bool,
}

fn default_true() -> bool {
    true
}

async fn install_engine(
    State(state): State<AppState>,
    body: Option<Json<EngineInstallBody>>,
) -> ApiResult<Response> {
    let opts = body.map(|b| b.0).unwrap_or(EngineInstallBody {
        force: false,
        stream: true,
    });

    if state.ctx.config().offline_mode && (opts.force || !state.ctx.engine.status().installed) {
        return Err(case_core::CaseError::Offline(
            "Internet access is turned off (download llama.cpp inference engine). Turn off Offline Mode in Settings to allow network connections."
                .into(),
        )
        .into());
    }

    if !opts.stream {
        let status = state.ctx.engine.install(opts.force, None).await?;
        return Ok(Json(status).into_response());
    }

    let (sse_tx, sse_rx) = tokio::sync::mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let engine = state.ctx.engine.clone();
    let force = opts.force;

    tokio::spawn(async move {
        let (prog_tx, mut prog_rx) =
            tokio::sync::mpsc::unbounded_channel::<case_core::EngineInstallProgress>();

        let forward_tx = sse_tx.clone();
        let forwarder = tokio::spawn(async move {
            while let Some(p) = prog_rx.recv().await {
                let percent = if p.percent > 0.0 {
                    p.percent.min(100.0)
                } else if p.bytes_total > 0 {
                    ((p.bytes_downloaded as f64 / p.bytes_total as f64) * 100.0).min(100.0)
                } else {
                    0.0
                };
                let payload = json!({
                    "stage": p.stage,
                    "phase": p.stage,
                    "version": p.version,
                    "backend": p.backend,
                    "bytes_downloaded": p.bytes_downloaded,
                    "bytes_total": p.bytes_total,
                    "percent": percent,
                    "message": p.message,
                });
                let _ = forward_tx.send(Ok(Event::default()
                    .event("progress")
                    .data(payload.to_string())));
            }
        });

        let result = engine.install(force, Some(prog_tx)).await;
        let _ = forwarder.await;

        match result {
            Ok(status) => {
                let data = serde_json::to_string(&status).unwrap_or_else(|_| "{}".into());
                let _ = sse_tx.send(Ok(Event::default().event("done").data(data)));
            }
            Err(err) => {
                let mut payload = json!({ "message": err.to_string() });
                if matches!(err, case_core::CaseError::Offline(_)) {
                    payload["code"] = json!("offline_mode");
                }
                let _ = sse_tx.send(Ok(Event::default()
                    .event("error")
                    .data(payload.to_string())));
            }
        }
    });

    let stream = UnboundedReceiverStream::new(sse_rx);
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(10)))
        .into_response())
}

// ---------------------------------------------------------------------------
// Hub & Model Cards
// ---------------------------------------------------------------------------

async fn get_hub_curated(State(state): State<AppState>) -> Json<Value> {
    let models = state.ctx.hub.curated_models();
    Json(json!({ "models": models }))
}

#[derive(Debug, Deserialize)]
struct HubSearchQuery {
    #[serde(default)]
    q: String,
    sort: Option<String>,
    limit: Option<usize>,
}

async fn search_hub(
    State(state): State<AppState>,
    Query(query): Query<HubSearchQuery>,
) -> ApiResult<Json<Value>> {
    let limit = query.limit.unwrap_or(24).clamp(1, 50);
    let models = state
        .ctx
        .hub
        .search_models(&query.q, query.sort.as_deref(), Some(limit))
        .await?;
    Ok(Json(json!({ "models": models })))
}

async fn get_hub_card(
    State(state): State<AppState>,
    Path(repo): Path<String>,
) -> ApiResult<Json<Value>> {
    let clean_repo = repo.trim_start_matches('/').trim();
    if clean_repo.is_empty() {
        return Err(ApiError::bad_request("Missing Hugging Face repository ID"));
    }
    let card = state.ctx.hub.get_model_card(clean_repo).await?;
    Ok(Json(
        serde_json::to_value(card).map_err(|e| ApiError::internal(e.to_string()))?,
    ))
}

// ---------------------------------------------------------------------------
// Models & Runtime
// ---------------------------------------------------------------------------

async fn list_models(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let models = state.ctx.db.list_models()?;
    let presets = state.ctx.db.list_presets()?;
    let active = state.ctx.loaded_model().await;
    Ok(Json(json!({
        "models": models,
        "presets": presets,
        "active": active,
    })))
}

#[derive(Debug, Deserialize)]
struct ImportModelBody {
    file_path: String,
    name: Option<String>,
    display_name: Option<String>,
    mmproj_path: Option<String>,
    copy: Option<bool>,
    copy_to_models_dir: Option<bool>,
}

async fn import_model(
    State(state): State<AppState>,
    Json(body): Json<ImportModelBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let req = ImportModelRequest {
        file_path: body.file_path,
        name: body.name,
        display_name: body.display_name,
        mmproj_path: body.mmproj_path,
        copy_to_models_dir: body.copy_to_models_dir.or(body.copy).unwrap_or(false),
    };
    let record = state.ctx.import_local_model(req).await?;
    Ok((
        StatusCode::CREATED,
        Json(serde_json::to_value(record).map_err(|e| ApiError::internal(e.to_string()))?),
    ))
}

async fn unload_model(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let was_loaded = state.ctx.loaded_model().await.is_some();
    state.ctx.unload_model().await?;
    Ok(Json(json!({ "unloaded": was_loaded })))
}

async fn delete_model(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let clean_id = id.trim_start_matches('/').trim().to_string();
    state.ctx.delete_model_or_preset(&clean_id).await?;
    Ok(Json(json!({ "deleted": true, "id": clean_id })))
}

// ---------------------------------------------------------------------------
// Downloads
// ---------------------------------------------------------------------------

async fn list_downloads(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let downloads = state.ctx.downloads.list_downloads().await?;
    Ok(Json(json!({ "downloads": downloads })))
}

#[derive(Debug, Deserialize)]
struct StartDownloadBody {
    hf_repo: Option<String>,
    repo: Option<String>,
    quant: Option<String>,
    model_id: Option<String>,
    filename: Option<String>,
    mmproj_filename: Option<String>,
    include_mmproj: Option<bool>,
}

async fn start_download(
    State(state): State<AppState>,
    Json(body): Json<StartDownloadBody>,
) -> ApiResult<(StatusCode, Json<Value>)> {
    let hf_repo = body
        .hf_repo
        .or(body.repo)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("Missing required field 'repo' or 'hf_repo'"))?;
    let req = StartDownloadRequest {
        hf_repo,
        quant: body.quant,
        model_id: body.model_id,
        filename: body.filename,
        mmproj_filename: body.mmproj_filename,
        include_mmproj: body.include_mmproj,
    };
    let record = state.ctx.start_download(req).await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(serde_json::to_value(record).map_err(|e| ApiError::internal(e.to_string()))?),
    ))
}

async fn pause_download(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.ctx.downloads.pause(&id).await?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

async fn resume_download(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.ctx.downloads.resume(&id).await?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

async fn cancel_download(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    state.ctx.downloads.cancel(&id).await?;
    Ok(Json(json!({ "ok": true, "id": id })))
}

async fn downloads_events(State(state): State<AppState>) -> ApiResult<Response> {
    let snapshot = state.ctx.downloads.list_downloads().await?;
    let mut rx = state.ctx.downloads.subscribe();
    let (tx, out_rx) = tokio::sync::mpsc::unbounded_channel::<Result<Event, Infallible>>();

    let _ = tx.send(Ok(Event::default()
        .event("snapshot")
        .data(json!({ "downloads": snapshot }).to_string())));

    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(ev) => {
                    let Ok(data) = serde_json::to_string(&ev) else {
                        continue;
                    };
                    if tx
                        .send(Ok(Event::default().event("download").data(data)))
                        .is_err()
                    {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    let stream = UnboundedReceiverStream::new(out_rx);
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}

// ---------------------------------------------------------------------------
// Presets
// ---------------------------------------------------------------------------

async fn list_presets(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let presets = state.ctx.db.list_presets()?;
    Ok(Json(json!({ "presets": presets })))
}

#[derive(Debug, Deserialize)]
struct CreatePresetBody {
    id: String,
    base_model_id: Option<String>,
    system_prompt: Option<String>,
    template: Option<String>,
    parameters: Option<Value>,
    modelfile: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UpdatePresetBody {
    base_model_id: Option<String>,
    system_prompt: Option<String>,
    template: Option<String>,
    parameters: Option<Value>,
    modelfile: Option<String>,
}

fn upsert_structured_preset(
    state: &AppState,
    id: &str,
    base_model_id: Option<String>,
    system_prompt: Option<String>,
    template: Option<String>,
    parameters: Option<Value>,
    modelfile: Option<String>,
) -> ApiResult<PresetRecord> {
    if let Some(mf) = modelfile.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return Ok(state.ctx.create_preset_from_modelfile(id, mf)?);
    }

    let existing = state.ctx.db.get_preset(id)?;
    let requested_base = base_model_id
        .or_else(|| existing.as_ref().map(|p| p.base_model_id.clone()))
        .ok_or_else(|| ApiError::bad_request("Missing 'base_model_id' or 'modelfile'"))?;

    let resolved_base_id = if let Some(base_preset) = state.ctx.db.get_preset(&requested_base)? {
        base_preset.base_model_id
    } else if state.ctx.db.get_model(&requested_base)?.is_some() {
        requested_base
    } else {
        return Err(ApiError::not_found(format!(
            "base model '{}' not found",
            requested_base
        )));
    };

    let parsed_params = match parameters {
        Some(v) => serde_json::from_value::<ModelParameters>(v.clone())
            .unwrap_or_else(|_| parse_ollama_options(Some(&v))),
        None => existing
            .as_ref()
            .map(|p| p.parameters.clone())
            .unwrap_or_default(),
    };

    let final_system = match system_prompt {
        Some(s) => {
            if s.trim().is_empty() {
                None
            } else {
                Some(s)
            }
        }
        None => existing.as_ref().and_then(|p| p.system_prompt.clone()),
    };
    let final_template = match template {
        Some(t) => {
            if t.trim().is_empty() {
                None
            } else {
                Some(t)
            }
        }
        None => existing.as_ref().and_then(|p| p.template.clone()),
    };

    let mf = case_core::modelfile::render_modelfile(
        &resolved_base_id,
        final_system.as_deref(),
        final_template.as_deref(),
        &parsed_params,
    );

    let now = chrono::Utc::now().to_rfc3339();
    let record = PresetRecord {
        id: id.to_string(),
        base_model_id: resolved_base_id,
        system_prompt: final_system,
        template: final_template,
        parameters: parsed_params,
        modelfile_raw: Some(mf),
        created_at: existing
            .as_ref()
            .map(|p| p.created_at.clone())
            .unwrap_or_else(|| now.clone()),
        updated_at: now,
    };
    state.ctx.db.upsert_preset(&record)?;
    Ok(record)
}

async fn create_preset(
    State(state): State<AppState>,
    Json(body): Json<CreatePresetBody>,
) -> ApiResult<(StatusCode, Json<PresetRecord>)> {
    let id = body.id.trim();
    if id.is_empty() {
        return Err(ApiError::bad_request("Preset 'id' must not be empty"));
    }
    let record = upsert_structured_preset(
        &state,
        id,
        body.base_model_id,
        body.system_prompt,
        body.template,
        body.parameters,
        body.modelfile,
    )?;
    Ok((StatusCode::CREATED, Json(record)))
}

async fn update_preset(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(body): Json<UpdatePresetBody>,
) -> ApiResult<Json<PresetRecord>> {
    let clean_id = id.trim_start_matches('/').trim();
    if clean_id.is_empty() {
        return Err(ApiError::bad_request("Missing preset id"));
    }
    let record = upsert_structured_preset(
        &state,
        clean_id,
        body.base_model_id,
        body.system_prompt,
        body.template,
        body.parameters,
        body.modelfile,
    )?;
    Ok(Json(record))
}

async fn delete_preset(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let clean_id = id.trim_start_matches('/').trim().to_string();
    let deleted = state.ctx.db.delete_preset(&clean_id)?;
    if !deleted {
        return Err(ApiError::not_found(format!("preset '{}' not found", clean_id)));
    }
    Ok(Json(json!({ "deleted": true, "id": clean_id })))
}

// ---------------------------------------------------------------------------
// Chats & Streaming Messages
// ---------------------------------------------------------------------------

async fn list_chats(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let chats = state.ctx.db.list_chats()?;
    Ok(Json(json!({ "chats": chats })))
}

async fn create_chat(
    State(state): State<AppState>,
    Json(req): Json<CreateChatRequest>,
) -> ApiResult<(StatusCode, Json<case_core::ChatRecord>)> {
    let chat = state.ctx.db.create_chat(req)?;
    Ok((StatusCode::CREATED, Json(chat)))
}

async fn get_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<ChatWithMessages>> {
    let chat = state
        .ctx
        .db
        .get_chat(&id)?
        .ok_or_else(|| ApiError::not_found(format!("chat '{}' not found", id)))?;
    let messages = state.ctx.db.list_messages(&id)?;
    Ok(Json(ChatWithMessages { chat, messages }))
}

async fn update_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateChatRequest>,
) -> ApiResult<Json<case_core::ChatRecord>> {
    let chat = state.ctx.db.update_chat(&id, req)?;
    Ok(Json(chat))
}

async fn delete_chat(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<Value>> {
    let deleted = state.ctx.db.delete_chat(&id)?;
    if !deleted {
        return Err(ApiError::not_found(format!("chat '{}' not found", id)));
    }
    Ok(Json(json!({ "deleted": true, "id": id })))
}

#[derive(Debug, Deserialize)]
struct SendMessageBody {
    #[serde(default)]
    content: String,
    model_id: Option<String>,
    #[serde(default)]
    images: Vec<String>,
    system_prompt: Option<String>,
    params: Option<Value>,
    #[serde(default)]
    regenerate: bool,
}

fn auto_title_from_prompt(prompt: &str) -> String {
    let single_line: String = prompt
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = single_line.chars();
    let truncated: String = chars.by_ref().take(54).collect();
    if chars.next().is_some() {
        format!("{}...", truncated.trim_end())
    } else if truncated.is_empty() {
        "New Chat".to_string()
    } else {
        truncated
    }
}

fn is_default_chat_title(title: &str) -> bool {
    let t = title.trim();
    t.is_empty()
        || t.eq_ignore_ascii_case("unnamed chat")
        || t.eq_ignore_ascii_case("new chat")
}

fn is_trivial_greeting(text: &str) -> bool {
    let cleaned: String = text
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    matches!(
        cleaned.as_str(),
        "" | "hi"
            | "hello"
            | "hey"
            | "yo"
            | "sup"
            | "hiya"
            | "howdy"
            | "good morning"
            | "good afternoon"
            | "good evening"
            | "test"
            | "ping"
    )
}

fn clean_generated_title(raw: &str) -> Option<String> {
    // Strip any `<think>...</think>` blocks if a reasoning model emitted them.
    let mut parser = ReasoningParser::new();
    let mut content = String::new();
    let c1 = parser.feed(Some(raw), None);
    content.push_str(&c1.content);
    let c2 = parser.finish();
    content.push_str(&c2.content);

    for line in content.lines() {
        let mut s = line.trim();
        if s.is_empty() {
            continue;
        }
        // Strip leading markdown headings or list markers
        s = s.trim_start_matches(['#', '-', '*', '>', '•']).trim();
        // Strip common LLM prefixes like "Title:" / "Chat Title:"
        let lower = s.to_ascii_lowercase();
        for prefix in ["chat title:", "conversation title:", "title:", "topic:", "subject:"] {
            if lower.starts_with(prefix) {
                s = s[prefix.len()..].trim();
                break;
            }
        }
        // Iteratively strip wrapping quotes/markdown emphasis and trailing sentence punctuation
        loop {
            let next = s
                .trim()
                .trim_matches(|c: char| {
                    matches!(c, '"' | '\'' | '`' | '*' | '_' | '“' | '”' | '‘' | '’')
                })
                .trim_end_matches(['.', ':', '!', '?', ';', ','])
                .trim();
            if next == s {
                break;
            }
            s = next;
        }
        let collapsed: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() || is_default_chat_title(&collapsed) {
            continue;
        }
        let mut chars = collapsed.chars();
        let truncated: String = chars.by_ref().take(60).collect();
        let final_title = if chars.next().is_some() {
            format!("{}...", truncated.trim_end())
        } else {
            truncated
        };
        if !final_title.is_empty() {
            return Some(final_title);
        }
    }
    None
}

fn fallback_title_from_messages(messages: &[MessageRecord]) -> String {
    let user_msgs: Vec<&str> = messages
        .iter()
        .filter(|m| m.role == "user" && !m.content.trim().is_empty())
        .map(|m| m.content.trim())
        .collect();
    if let Some(substantive) = user_msgs.iter().find(|m| !is_trivial_greeting(m)) {
        return auto_title_from_prompt(substantive);
    }
    if let Some(first) = user_msgs.first() {
        return auto_title_from_prompt(first);
    }
    if messages.iter().any(|m| !m.images.is_empty()) {
        return "Image Conversation".to_string();
    }
    "New Chat".to_string()
}

fn truncate_for_title_prompt(text: &str, max_chars: usize) -> String {
    let single: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = single.chars();
    let out: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{out}...")
    } else {
        out
    }
}

async fn generate_chat_title(
    State(state): State<AppState>,
    Path(chat_id): Path<String>,
) -> ApiResult<Json<case_core::ChatRecord>> {
    let chat = state
        .ctx
        .db
        .get_chat(&chat_id)?
        .ok_or_else(|| ApiError::not_found(format!("chat '{}' not found", chat_id)))?;
    let messages = state.ctx.db.list_messages(&chat_id)?;
    if messages.is_empty() {
        return Ok(Json(chat));
    }

    // Build a compact snippet from the first few turns of the conversation.
    let mut snippet_lines = Vec::new();
    for m in messages.iter().filter(|m| m.role == "user" || m.role == "assistant").take(4) {
        let content = m.content.trim();
        if content.is_empty() {
            continue;
        }
        let role_label = if m.role == "user" { "User" } else { "Assistant" };
        snippet_lines.push(format!("{role_label}: {}", truncate_for_title_prompt(content, 360)));
    }
    let snippet = snippet_lines.join("\n");

    // Prefer the currently loaded model ("the same opened model plugged in") so titling is instant.
    let loaded = match state.ctx.loaded_model().await {
        Some(info) if !info.embeddings_mode => Some(info),
        _ => state
            .ctx
            .ensure_model_loaded(&chat.model_id, LoadOptions::default())
            .await
            .ok()
            .map(|(_, info)| info),
    };

    let mut generated: Option<String> = None;
    if let (Some(loaded), false) = (loaded, snippet.is_empty()) {
        let url = format!("{}/v1/chat/completions", loaded.base_url);
        let req_body = json!({
            "model": loaded.model_id,
            "stream": false,
            "temperature": 0.2,
            "max_tokens": 160,
            "chat_template_kwargs": { "enable_thinking": false },
            "messages": [
                {
                    "role": "system",
                    "content": "You generate concise chat titles like ChatGPT or Gemini. Given a conversation excerpt, respond with ONLY a clear 2 to 5 word title in Title Case describing the main topic. Do not wrap in quotes, do not use markdown or prefixes like 'Title:', and do not add trailing punctuation."
                },
                {
                    "role": "user",
                    "content": format!("Conversation:\n{snippet}\n\nTitle:")
                }
            ]
        });

        if let Ok(resp) = state
            .http
            .post(&url)
            .timeout(Duration::from_secs(20))
            .json(&req_body)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(val) = resp.json::<Value>().await {
                    let raw = val
                        .pointer("/choices/0/message/content")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    generated = clean_generated_title(raw);
                }
            }
        }
        state.ctx.supervisor.touch().await;
    }

    let final_title = generated.unwrap_or_else(|| fallback_title_from_messages(&messages));
    let updated = state.ctx.db.update_chat(
        &chat_id,
        UpdateChatRequest {
            title: Some(final_title),
            ..Default::default()
        },
    )?;

    Ok(Json(updated))
}

async fn send_chat_message(
    State(state): State<AppState>,
    Path(chat_id): Path<String>,
    Json(body): Json<SendMessageBody>,
) -> ApiResult<Response> {
    let mut chat = state
        .ctx
        .db
        .get_chat(&chat_id)?
        .ok_or_else(|| ApiError::not_found(format!("chat '{}' not found", chat_id)))?;

    let effective_model = body
        .model_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| chat.model_id.clone());

    if effective_model != chat.model_id {
        chat = state.ctx.db.update_chat(
            &chat_id,
            UpdateChatRequest {
                model_id: Some(effective_model.clone()),
                ..Default::default()
            },
        )?;
    }

    let user_msg_record: Option<MessageRecord> = if body.regenerate {
        let _ = state.ctx.db.delete_last_assistant_message(&chat_id)?;
        None
    } else {
        if body.content.trim().is_empty() && body.images.is_empty() {
            return Err(ApiError::bad_request(
                "Message must contain text content or at least one image",
            ));
        }

        // Normalize all attached images (image data URLs, http(s) URLs, or raw base64).
        let allow_remote_urls = !state.ctx.config().offline_mode;
        let mut normalized_images = Vec::with_capacity(body.images.len());
        for img in &body.images {
            normalized_images.push(normalize_image_to_data_url_with_policy(
                img,
                allow_remote_urls,
            )?);
        }

        let user_msg = MessageRecord {
            id: uuid::Uuid::new_v4().to_string(),
            chat_id: chat_id.clone(),
            role: "user".to_string(),
            content: body.content.clone(),
            reasoning: None,
            images: normalized_images,
            metrics: None,
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        state.ctx.db.add_message(&user_msg)?;

        Some(user_msg)
    };

    let history = state.ctx.db.list_messages(&chat_id)?;
    let req_params: Option<ModelParameters> = body.params.as_ref().map(|v| {
        serde_json::from_value::<ModelParameters>(v.clone())
            .unwrap_or_else(|_| parse_ollama_options(Some(v)))
    });

    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let ctx = state.ctx.clone();
    let http = state.http.clone();
    let chat_system = body.system_prompt.or(chat.system_prompt.clone());
    let chat_params = chat.params.clone();

    tokio::spawn(async move {
        let send_ev = |event_name: &str, data: &Value| -> bool {
            tx.send(Ok(Event::default()
                .event(event_name)
                .data(data.to_string())))
                .is_ok()
        };

        if let Some(umsg) = user_msg_record {
            if let Ok(v) = serde_json::to_value(&umsg) {
                let _ = send_ev("user_message", &v);
            }
        }

        let _ = send_ev(
            "status",
            &json!({ "stage": "loading_model", "model_id": effective_model }),
        );

        let merged_override_ctx = req_params
            .as_ref()
            .and_then(|p| p.num_ctx)
            .or_else(|| chat_params.as_ref().and_then(|p| p.num_ctx));

        let (resolved, loaded) = match ctx
            .ensure_model_loaded(
                &effective_model,
                LoadOptions {
                    ctx_size: merged_override_ctx,
                    embeddings: false,
                    keep_alive_seconds: None,
                },
            )
            .await
        {
            Ok(pair) => pair,
            Err(err) => {
                let _ = send_ev("error", &json!({ "message": err.to_string() }));
                return;
            }
        };

        let _ = send_ev(
            "status",
            &json!({ "stage": "generating", "model_id": effective_model }),
        );

        // Merge parameters: preset -> chat -> per-message override.
        let mut final_params = resolved.parameters.clone();
        if let Some(cp) = &chat_params {
            final_params = final_params.merge_with(cp);
        }
        if let Some(rp) = &req_params {
            final_params = final_params.merge_with(rp);
        }

        // Build OpenAI message history.
        let allow_remote_urls = !ctx.config().offline_mode;
        let mut wire_messages = Vec::with_capacity(history.len() + 1);
        for m in &history {
            match build_openai_message_with_policy(
                &m.role,
                &m.content,
                &m.images,
                allow_remote_urls,
            ) {
                Ok(v) => wire_messages.push(v),
                Err(e) => {
                    let mut payload = json!({ "message": e.message });
                    if let Some(code) = e.code {
                        payload["code"] = json!(code);
                    }
                    let _ = send_ev("error", &payload);
                    return;
                }
            }
        }
        let effective_sys = chat_system
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or(resolved.system_prompt.as_deref());
        inject_system_prompt(&mut wire_messages, effective_sys);

        let mut payload = Map::new();
        payload.insert("model".to_string(), json!(effective_model));
        payload.insert("messages".to_string(), Value::Array(wire_messages));
        payload.insert("stream".to_string(), json!(true));
        payload.insert(
            "stream_options".to_string(),
            json!({ "include_usage": true }),
        );
        apply_params_to_llama_payload(&mut payload, &final_params);

        let started = Instant::now();
        let upstream_url = format!("{}/v1/chat/completions", loaded.base_url);
        let upstream_resp = match http
            .post(&upstream_url)
            .json(&Value::Object(payload))
            .send()
            .await
        {
            Ok(r) => r,
            Err(err) => {
                let _ = send_ev(
                    "error",
                    &json!({ "message": format!("Inference engine request failed: {}", err) }),
                );
                return;
            }
        };

        if !upstream_resp.status().is_success() {
            let status = upstream_resp.status();
            let err_text = upstream_resp.text().await.unwrap_or_default();
            let _ = send_ev(
                "error",
                &json!({ "message": format!("Engine HTTP {}: {}", status.as_u16(), err_text) }),
            );
            return;
        }

        let mut byte_stream = upstream_resp.bytes_stream();
        let mut line_buf = Vec::<u8>::new();
        let mut parser = ReasoningParser::new();
        let mut stats = LlamaStats::default();
        let mut full_content = String::new();
        let mut full_reasoning = String::new();
        let mut first_token_at: Option<Instant> = None;
        let mut chunk_tokens: u32 = 0;

        let mut aborted_by_client = false;
        'stream: while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
                let _ = send_ev(
                    "error",
                    &json!({ "message": "Stream interrupted while reading from engine" }),
                );
                break 'stream;
            };
            line_buf.extend_from_slice(&chunk);

            while let Some(pos) = line_buf.iter().position(|&b| b == b'\n') {
                let raw_line: Vec<u8> = line_buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&raw_line);
                let Some(data) = extract_sse_data(&line) else {
                    continue;
                };
                if data == "[DONE]" {
                    break 'stream;
                }
                let Ok(val) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                stats.update_from_json(&val);

                let (content_d, reasoning_d, _, _) = extract_chat_chunk_delta(&val);
                let parsed = parser.feed(content_d, reasoning_d);

                if !parsed.reasoning.is_empty() {
                    if first_token_at.is_none() {
                        first_token_at = Some(Instant::now());
                    }
                    chunk_tokens = chunk_tokens.saturating_add(1);
                    full_reasoning.push_str(&parsed.reasoning);
                    if !send_ev("thinking", &json!({ "delta": parsed.reasoning })) {
                        aborted_by_client = true;
                        break 'stream;
                    }
                }
                if !parsed.content.is_empty() {
                    if first_token_at.is_none() {
                        first_token_at = Some(Instant::now());
                    }
                    chunk_tokens = chunk_tokens.saturating_add(1);
                    full_content.push_str(&parsed.content);
                    if !send_ev("content", &json!({ "delta": parsed.content })) {
                        aborted_by_client = true;
                        break 'stream;
                    }
                }
            }
        }

        if !aborted_by_client {
            let tail = parser.finish();
            if !tail.reasoning.is_empty() {
                full_reasoning.push_str(&tail.reasoning);
                let _ = send_ev("thinking", &json!({ "delta": tail.reasoning }));
            }
            if !tail.content.is_empty() {
                full_content.push_str(&tail.content);
                let _ = send_ev("content", &json!({ "delta": tail.content }));
            }
        }

        if full_content.is_empty() && full_reasoning.is_empty() {
            if !aborted_by_client {
                let _ = send_ev(
                    "error",
                    &json!({ "message": "Model returned an empty response." }),
                );
            }
            return;
        }

        let total_ms = started.elapsed().as_millis() as u64;
        let ttft_ms = first_token_at
            .map(|t| t.duration_since(started).as_millis() as u64)
            .unwrap_or(total_ms);
        let eval_tokens = stats.completion_tokens.unwrap_or(chunk_tokens);
        let tok_per_sec = stats.predicted_per_second.unwrap_or_else(|| {
            let gen_secs = first_token_at
                .map(|t| t.elapsed().as_secs_f64())
                .unwrap_or_else(|| started.elapsed().as_secs_f64());
            if gen_secs > 0.001 && eval_tokens > 0 {
                eval_tokens as f64 / gen_secs
            } else {
                0.0
            }
        });

        let metrics = MessageMetrics {
            ttft_ms: Some(ttft_ms),
            tok_per_sec: Some((tok_per_sec * 10.0).round() / 10.0),
            prompt_tokens: stats.prompt_tokens,
            eval_tokens: Some(eval_tokens),
            total_duration_ms: Some(total_ms),
        };

        let _ = send_ev(
            "metrics",
            &json!({
                "ttft_ms": metrics.ttft_ms,
                "tok_per_sec": metrics.tok_per_sec,
                "prompt_tokens": metrics.prompt_tokens.unwrap_or(0),
                "eval_tokens": eval_tokens,
                "total_duration_ms": total_ms,
                "total_ms": total_ms,
            }),
        );

        let assistant_msg = MessageRecord {
            id: uuid::Uuid::new_v4().to_string(),
            chat_id: chat_id.clone(),
            role: "assistant".to_string(),
            content: full_content,
            reasoning: if full_reasoning.is_empty() {
                None
            } else {
                Some(full_reasoning)
            },
            images: Vec::new(),
            metrics: Some(metrics),
            created_at: chrono::Utc::now().to_rfc3339(),
        };

        if let Err(err) = ctx.db.add_message(&assistant_msg) {
            let _ = send_ev("error", &json!({ "message": err.to_string() }));
            return;
        }
        ctx.supervisor.touch().await;

        let updated_chat = ctx.db.get_chat(&chat_id).ok().flatten();
        let _ = send_ev(
            "done",
            &json!({
                "message": assistant_msg,
                "chat": updated_chat,
            }),
        );
    });

    let stream = UnboundedReceiverStream::new(rx);
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}

// ---------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------

fn redact_config_for_api(config: &AppConfig) -> (AppConfig, bool) {
    let hf_token_configured = config
        .hf_token
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    let mut safe = config.clone();
    safe.hf_token = None;
    (safe, hf_token_configured)
}

async fn get_settings(State(state): State<AppState>) -> Json<Value> {
    let (safe_config, hf_token_configured) = redact_config_for_api(&state.ctx.config());
    let storage = state.ctx.storage_info();
    Json(json!({
        "config": safe_config,
        "hf_token_configured": hf_token_configured,
        "storage": storage,
        "disk_free_bytes": storage.free_bytes.unwrap_or(0),
        "data_dir": state.ctx.data_dir.to_string_lossy(),
    }))
}

async fn patch_settings(
    State(state): State<AppState>,
    Json(patch): Json<AppConfigPatch>,
) -> ApiResult<Json<Value>> {
    if let Some(ref host) = patch.host {
        if !host.trim().is_empty() && !case_core::config::is_loopback_host(host) {
            return Err(ApiError::bad_request(
                "Non-loopback bind hosts cannot be configured via HTTP settings. Start the daemon with `case serve --host <ip>` and CASE_API_KEY set.",
            ));
        }
    }
    let prev = state.ctx.config();
    let updated = state.ctx.update_config(patch)?;
    let paused_downloads = if updated.offline_mode && !prev.offline_mode {
        let paused = state.ctx.downloads.pause_all_for_offline().await;
        state.ctx.engine.cancel_active_install();
        paused
    } else {
        Vec::new()
    };
    let restart_required = prev.host != updated.host || prev.port != updated.port;
    let (safe_config, hf_token_configured) = redact_config_for_api(&updated);
    let storage = state.ctx.storage_info();

    Ok(Json(json!({
        "config": safe_config,
        "hf_token_configured": hf_token_configured,
        "storage": storage,
        "disk_free_bytes": storage.free_bytes.unwrap_or(0),
        "data_dir": state.ctx.data_dir.to_string_lossy(),
        "restart_required": restart_required,
        "paused_downloads": paused_downloads,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_generated_title_strips_think_quotes_and_prefixes() {
        assert_eq!(
            clean_generated_title("<think>User wants to learn Rust</think>\nTitle: \"Learning Rust Basics\"."),
            Some("Learning Rust Basics".to_string())
        );
        assert_eq!(
            clean_generated_title("## **Rust Ownership Guide!**\nExtra explanation"),
            Some("Rust Ownership Guide".to_string())
        );
        assert_eq!(clean_generated_title("Unnamed Chat"), None);
        assert_eq!(clean_generated_title("<think>only thinking</think>"), None);
    }

    #[test]
    fn test_fallback_title_skips_trivial_greeting() {
        let mk = |role: &str, content: &str| MessageRecord {
            id: "1".into(),
            chat_id: "c1".into(),
            role: role.into(),
            content: content.into(),
            reasoning: None,
            images: vec![],
            metrics: None,
            created_at: "".into(),
        };
        let msgs = vec![
            mk("user", "hi"),
            mk("assistant", "Hi! How can I help you today?"),
            mk("user", "can you teach me rust ?"),
        ];
        assert_eq!(fallback_title_from_messages(&msgs), "can you teach me rust ?");
    }
}
