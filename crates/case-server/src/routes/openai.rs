use crate::error::{ApiError, ApiResult};
use crate::proxy::{
    apply_params_to_llama_payload, extract_chat_chunk_delta, extract_sse_data,
    inject_system_prompt, normalize_openai_messages_with_policy,
};
use crate::AppState;
use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use case_core::{LoadOptions, ReasoningParser};
use chrono::DateTime;
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::convert::Infallible;
use std::time::Duration;
use tokio_stream::wrappers::UnboundedReceiverStream;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/v1/models", get(list_models))
        .route("/v1/chat/completions", post(chat_completions))
        .route("/v1/embeddings", post(embeddings))
}

fn parse_unix_timestamp(iso: &str) -> i64 {
    DateTime::parse_from_rfc3339(iso)
        .map(|dt| dt.timestamp())
        .unwrap_or_else(|_| chrono::Utc::now().timestamp())
}

async fn list_models(State(state): State<AppState>) -> ApiResult<Json<Value>> {
    let models = state.ctx.db.list_models()?;
    let presets = state.ctx.db.list_presets()?;

    let mut data: Vec<Value> = Vec::with_capacity(models.len() + presets.len());
    for m in models {
        data.push(json!({
            "id": m.id,
            "object": "model",
            "created": parse_unix_timestamp(&m.created_at),
            "owned_by": "case",
        }));
    }
    for p in presets {
        data.push(json!({
            "id": p.id,
            "object": "model",
            "created": parse_unix_timestamp(&p.created_at),
            "owned_by": "case-preset",
        }));
    }

    Ok(Json(json!({
        "object": "list",
        "data": data,
    })))
}

async fn chat_completions(
    State(state): State<AppState>,
    Json(mut body): Json<Value>,
) -> ApiResult<Response> {
    let obj = body
        .as_object_mut()
        .ok_or_else(|| ApiError::bad_request("Request body must be a JSON object"))?;

    let model_id = obj
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("Missing required field 'model'"))?
        .to_string();

    let stream = obj
        .get("stream")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let ctx_override = obj
        .get("num_ctx")
        .and_then(|v| v.as_u64())
        .map(|n| n as u32);

    let mut messages: Vec<Value> = obj
        .get("messages")
        .and_then(|v| v.as_array())
        .cloned()
        .ok_or_else(|| ApiError::bad_request("Missing required array field 'messages'"))?;

    let (resolved, loaded) = state
        .ctx
        .ensure_model_loaded(
            &model_id,
            LoadOptions {
                ctx_size: ctx_override,
                embeddings: false,
                keep_alive_seconds: None,
            },
        )
        .await?;

    inject_system_prompt(&mut messages, resolved.system_prompt.as_deref());
    normalize_openai_messages_with_policy(&mut messages, !state.ctx.config().offline_mode)?;

    obj.insert("messages".to_string(), Value::Array(messages));
    apply_params_to_llama_payload(obj, &resolved.parameters);
    obj.remove("num_ctx");

    if stream && !obj.contains_key("stream_options") {
        obj.insert(
            "stream_options".to_string(),
            json!({ "include_usage": true }),
        );
    }

    let upstream_url = format!("{}/v1/chat/completions", loaded.base_url);
    let upstream_resp = state
        .http
        .post(&upstream_url)
        .json(&body)
        .send()
        .await?;

    if !upstream_resp.status().is_success() {
        let status = upstream_resp.status();
        let err_text = upstream_resp.text().await.unwrap_or_default();
        return Err(ApiError::new(
            axum::http::StatusCode::from_u16(status.as_u16())
                .unwrap_or(axum::http::StatusCode::BAD_GATEWAY),
            format!("Inference engine error: {}", err_text),
        ));
    }

    if !stream {
        let mut resp_json: Value = upstream_resp.json().await?;
        if let Some(obj_resp) = resp_json.as_object_mut() {
            obj_resp.insert("model".to_string(), Value::String(model_id));
            if let Some(choices) = obj_resp.get_mut("choices").and_then(|c| c.as_array_mut()) {
                for choice in choices.iter_mut() {
                    if let Some(msg) = choice.get_mut("message").and_then(|m| m.as_object_mut()) {
                        let raw_content = msg
                            .get("content")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        let raw_reasoning = msg
                            .get("reasoning_content")
                            .or_else(|| msg.get("reasoning"))
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());

                        if raw_content.is_some() || raw_reasoning.is_some() {
                            let mut parser = ReasoningParser::new();
                            let mut c1 =
                                parser.feed(raw_content.as_deref(), raw_reasoning.as_deref());
                            let c2 = parser.finish();
                            c1.reasoning.push_str(&c2.reasoning);
                            c1.content.push_str(&c2.content);
                            msg.insert("content".to_string(), Value::String(c1.content));
                            if !c1.reasoning.is_empty() {
                                msg.insert(
                                    "reasoning_content".to_string(),
                                    Value::String(c1.reasoning),
                                );
                            }
                        }
                    }
                }
            }
        }
        state.ctx.supervisor.touch().await;
        return Ok(Json(resp_json).into_response());
    }

    // Streaming SSE response.
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Result<Event, Infallible>>();
    let supervisor = state.ctx.supervisor.clone();

    tokio::spawn(async move {
        let mut byte_stream = upstream_resp.bytes_stream();
        let mut line_buf = Vec::<u8>::new();
        let mut parser = ReasoningParser::new();
        let mut last_id = format!("chatcmpl-{}", uuid::Uuid::new_v4().simple());
        let mut created = chrono::Utc::now().timestamp();
        let mut sent_done = false;

        let send_chunk = |tx: &tokio::sync::mpsc::UnboundedSender<Result<Event, Infallible>>,
                          val: Value| {
            let _ = tx.send(Ok(Event::default().data(val.to_string())));
        };

        while let Some(chunk_res) = byte_stream.next().await {
            let Ok(chunk) = chunk_res else {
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
                    let tail = parser.finish();
                    if !tail.reasoning.is_empty() || !tail.content.is_empty() {
                        let mut delta = serde_json::Map::new();
                        if !tail.reasoning.is_empty() {
                            delta.insert(
                                "reasoning_content".to_string(),
                                Value::String(tail.reasoning),
                            );
                        }
                        if !tail.content.is_empty() {
                            delta.insert("content".to_string(), Value::String(tail.content));
                        }
                        send_chunk(
                            &tx,
                            json!({
                                "id": last_id,
                                "object": "chat.completion.chunk",
                                "created": created,
                                "model": model_id,
                                "choices": [{ "index": 0, "delta": delta, "finish_reason": Value::Null }],
                            }),
                        );
                    }
                    let _ = tx.send(Ok(Event::default().data("[DONE]")));
                    sent_done = true;
                    break;
                }

                let Ok(mut val) = serde_json::from_str::<Value>(data) else {
                    continue;
                };
                if let Some(id) = val.get("id").and_then(|v| v.as_str()) {
                    last_id = id.to_string();
                }
                if let Some(c) = val.get("created").and_then(|v| v.as_i64()) {
                    created = c;
                }

                let (content_d, reasoning_d, tool_calls, finish_reason) = {
                    let (c, r, tc, fr) = extract_chat_chunk_delta(&val);
                    (
                        c.map(str::to_string),
                        r.map(str::to_string),
                        tc.cloned(),
                        fr.map(str::to_string),
                    )
                };

                let parsed = parser.feed(content_d.as_deref(), reasoning_d.as_deref());
                let usage = val.get("usage").cloned();

                if let Some(obj) = val.as_object_mut() {
                    obj.insert("model".to_string(), Value::String(model_id.clone()));
                }

                // Rebuild delta cleanly with extracted reasoning_content & content.
                if let Some(choice) = val
                    .get_mut("choices")
                    .and_then(|c| c.as_array_mut())
                    .and_then(|a| a.first_mut())
                {
                    let mut delta = serde_json::Map::new();
                    if let Some(role) = choice
                        .get("delta")
                        .and_then(|d| d.get("role"))
                        .and_then(|r| r.as_str())
                    {
                        delta.insert("role".to_string(), Value::String(role.to_string()));
                    }
                    if !parsed.reasoning.is_empty() {
                        delta.insert(
                            "reasoning_content".to_string(),
                            Value::String(parsed.reasoning),
                        );
                    }
                    if !parsed.content.is_empty() {
                        delta.insert("content".to_string(), Value::String(parsed.content));
                    }
                    if let Some(tc) = tool_calls {
                        delta.insert("tool_calls".to_string(), tc);
                    }

                    // If nothing in delta and no finish_reason and no usage, skip emitting an empty chunk.
                    if delta.is_empty() && finish_reason.is_none() && usage.is_none() {
                        continue;
                    }

                    if let Some(c_obj) = choice.as_object_mut() {
                        c_obj.insert("delta".to_string(), Value::Object(delta));
                    }
                }

                send_chunk(&tx, val);
            }
            if sent_done {
                break;
            }
        }

        if !sent_done {
            let tail = parser.finish();
            if !tail.reasoning.is_empty() || !tail.content.is_empty() {
                let mut delta = serde_json::Map::new();
                if !tail.reasoning.is_empty() {
                    delta.insert(
                        "reasoning_content".to_string(),
                        Value::String(tail.reasoning),
                    );
                }
                if !tail.content.is_empty() {
                    delta.insert("content".to_string(), Value::String(tail.content));
                }
                send_chunk(
                    &tx,
                    json!({
                        "id": last_id,
                        "object": "chat.completion.chunk",
                        "created": created,
                        "model": model_id,
                        "choices": [{ "index": 0, "delta": delta, "finish_reason": "stop" }],
                    }),
                );
            }
            let _ = tx.send(Ok(Event::default().data("[DONE]")));
        }

        supervisor.touch().await;
    });

    let stream = UnboundedReceiverStream::new(rx);
    Ok(Sse::new(stream)
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15)))
        .into_response())
}

async fn embeddings(
    State(state): State<AppState>,
    Json(mut body): Json<Value>,
) -> ApiResult<Json<Value>> {
    let obj = body
        .as_object_mut()
        .ok_or_else(|| ApiError::bad_request("Request body must be a JSON object"))?;

    let model_id = obj
        .get("model")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::bad_request("Missing required field 'model'"))?
        .to_string();

    if !obj.contains_key("input") {
        return Err(ApiError::bad_request("Missing required field 'input'"));
    }

    let (_resolved, loaded) = state
        .ctx
        .ensure_model_loaded(
            &model_id,
            LoadOptions {
                ctx_size: None,
                embeddings: true,
                keep_alive_seconds: None,
            },
        )
        .await?;

    let upstream_url = format!("{}/v1/embeddings", loaded.base_url);
    let upstream_resp = state.http.post(&upstream_url).json(&body).send().await?;

    if !upstream_resp.status().is_success() {
        let status = upstream_resp.status();
        let err_text = upstream_resp.text().await.unwrap_or_default();
        return Err(ApiError::new(
            axum::http::StatusCode::from_u16(status.as_u16())
                .unwrap_or(axum::http::StatusCode::BAD_GATEWAY),
            format!("Embeddings engine error: {}", err_text),
        ));
    }

    let mut resp_json: Value = upstream_resp.json().await?;
    if let Some(o) = resp_json.as_object_mut() {
        o.insert("model".to_string(), Value::String(model_id));
    }
    state.ctx.supervisor.touch().await;
    Ok(Json(resp_json))
}
