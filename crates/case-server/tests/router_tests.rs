use case_core::{CaseContext, ModelRecord};
use reqwest::Client;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;

struct TestServer {
    base_url: String,
    ctx: Arc<CaseContext>,
    shutdown: CancellationToken,
    temp_dir: PathBuf,
}

impl TestServer {
    async fn start() -> Self {
        let temp_dir =
            std::env::temp_dir().join(format!("case-server-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("create temp test dir");
        let ctx = CaseContext::with_data_dir(temp_dir.clone()).expect("init CaseContext");

        let router = case_server::build_router(ctx.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let addr: SocketAddr = listener.local_addr().expect("local addr");
        let shutdown = CancellationToken::new();
        let stop = shutdown.clone();

        tokio::spawn(async move {
            let _ = axum::serve(listener, router)
                .with_graceful_shutdown(async move {
                    stop.cancelled().await;
                })
                .await;
        });

        Self {
            base_url: format!("http://{}", addr),
            ctx,
            shutdown,
            temp_dir,
        }
    }

    fn seed_dummy_model(&self, id: &str) -> ModelRecord {
        let model_path = self.ctx.config().models_dir.join(format!("{}.gguf", id.replace(':', "_")));
        std::fs::write(&model_path, b"GGUF_DUMMY_TEST_DATA").expect("write dummy gguf");
        let record = ModelRecord {
            id: id.to_string(),
            display_name: "Test Qwen 4B".to_string(),
            source: "local".to_string(),
            hf_repo: Some("test/qwen-gguf".to_string()),
            hf_filename: Some("qwen-q4_k_m.gguf".to_string()),
            file_path: model_path.to_string_lossy().to_string(),
            split_files: Vec::new(),
            mmproj_path: None,
            file_size_bytes: 20,
            sha256: Some("deadbeef".to_string()),
            architecture: Some("qwen2".to_string()),
            parameter_label: Some("4B".to_string()),
            quantization: Some("Q4_K_M".to_string()),
            context_length: Some(8192),
            capabilities: vec!["chat".to_string(), "reasoning".to_string()],
            model_card_md: Some("# Test Model".to_string()),
            license: Some("apache-2.0".to_string()),
            created_at: chrono::Utc::now().to_rfc3339(),
        };
        self.ctx.db.upsert_model(&record).expect("upsert model");
        record
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        self.shutdown.cancel();
        let _ = std::fs::remove_dir_all(&self.temp_dir);
    }
}

#[tokio::test]
async fn ollama_and_openai_model_lifecycle_routes() {
    let srv = TestServer::start().await;
    let http = Client::new();

    // 1. GET /api/version
    let resp = http
        .get(format!("{}/api/version", srv.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
    let ver: Value = resp.json().await.unwrap();
    assert!(ver.get("version").and_then(|v| v.as_str()).is_some());

    // 2. GET /api/tags & GET /v1/models initially empty
    let tags: Value = http
        .get(format!("{}/api/tags", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tags["models"].as_array().unwrap().len(), 0);

    let oai_models: Value = http
        .get(format!("{}/v1/models", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(oai_models["object"], "list");
    assert_eq!(oai_models["data"].as_array().unwrap().len(), 0);

    // 3. GET /api/ps initially empty
    let ps: Value = http
        .get(format!("{}/api/ps", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(ps["models"].as_array().unwrap().len(), 0);

    // 4. Seed a model, then verify /api/tags and /v1/models list it
    srv.seed_dummy_model("qwen-test:q4_k_m");

    let tags: Value = http
        .get(format!("{}/api/tags", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tags["models"].as_array().unwrap().len(), 1);
    assert_eq!(tags["models"][0]["name"], "qwen-test:q4_k_m");
    assert_eq!(tags["models"][0]["details"]["family"], "qwen2");

    let oai_models: Value = http
        .get(format!("{}/v1/models", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(oai_models["data"].as_array().unwrap().len(), 1);
    assert_eq!(oai_models["data"][0]["id"], "qwen-test:q4_k_m");

    // 5. POST /api/create with Modelfile
    let create_resp = http
        .post(format!("{}/api/create", srv.base_url))
        .json(&json!({
            "name": "my-coder:latest",
            "modelfile": "FROM qwen-test:q4_k_m\nSYSTEM \"\"\"You are a concise Rust engineer.\"\"\"\nPARAMETER temperature 0.2\nPARAMETER num_ctx 4096\n",
            "stream": false
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_resp.status(), 200);
    let created_body: Value = create_resp.json().await.unwrap();
    assert_eq!(created_body["status"], "success");
    assert_eq!(created_body["preset"]["id"], "my-coder:latest");

    // 6. POST /api/show on created preset
    let show_resp = http
        .post(format!("{}/api/show", srv.base_url))
        .json(&json!({ "name": "my-coder:latest" }))
        .send()
        .await
        .unwrap();
    assert_eq!(show_resp.status(), 200);
    let show_body: Value = show_resp.json().await.unwrap();
    assert_eq!(show_body["system"], "You are a concise Rust engineer.");
    assert_eq!(show_body["details"]["parent_model"], "qwen-test:q4_k_m");
    assert!(show_body["parameters"]
        .as_str()
        .unwrap()
        .contains("temperature 0.2"));

    // 7. /v1/models should now include both base model and preset
    let oai_models: Value = http
        .get(format!("{}/v1/models", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(oai_models["data"].as_array().unwrap().len(), 2);

    // 8. DELETE /api/delete preset, then base model
    let del_preset = http
        .delete(format!("{}/api/delete", srv.base_url))
        .json(&json!({ "name": "my-coder:latest" }))
        .send()
        .await
        .unwrap();
    assert_eq!(del_preset.status(), 200);

    let del_model = http
        .delete(format!("{}/api/delete", srv.base_url))
        .json(&json!({ "name": "qwen-test:q4_k_m" }))
        .send()
        .await
        .unwrap();
    assert_eq!(del_model.status(), 200);

    let tags_after: Value = http
        .get(format!("{}/api/tags", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(tags_after["models"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn internal_chats_settings_and_cors_routes() {
    let srv = TestServer::start().await;
    let http = Client::new();

    // 1. CORS check for Tauri & localhost origins
    let cors_resp = http
        .get(format!("{}/internal/system/hardware", srv.base_url))
        .header("Origin", "tauri://localhost")
        .send()
        .await
        .unwrap();
    assert_eq!(cors_resp.status(), 200);
    assert_eq!(
        cors_resp
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("tauri://localhost")
    );
    let hw: Value = cors_resp.json().await.unwrap();
    assert!(hw["total_ram_bytes"].as_u64().unwrap() > 0);

    // 2. GET /internal/hub/curated
    let curated: Value = http
        .get(format!("{}/internal/hub/curated", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(!curated["models"].as_array().unwrap().is_empty());

    // 3. GET & PATCH /internal/settings
    let settings: Value = http
        .get(format!("{}/internal/settings", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(settings["config"]["port"], 11435);

    let patched: Value = http
        .patch(format!("{}/internal/settings", srv.base_url))
        .json(&json!({ "default_ctx_size": 8192, "keep_alive_seconds": 600 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["config"]["default_ctx_size"], 8192);
    assert_eq!(patched["config"]["keep_alive_seconds"], 600);
    assert_eq!(patched["restart_required"], false);

    // 4. Chats CRUD: POST -> GET list -> GET detail -> PATCH -> DELETE
    let create_chat = http
        .post(format!("{}/internal/chats", srv.base_url))
        .json(&json!({
            "title": "Architecture Review",
            "model_id": "qwen3:4b",
            "system_prompt": "Be direct."
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_chat.status(), 201);
    let chat: Value = create_chat.json().await.unwrap();
    let chat_id = chat["id"].as_str().unwrap().to_string();
    assert_eq!(chat["title"], "Architecture Review");

    let list_chats: Value = http
        .get(format!("{}/internal/chats", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_chats["chats"].as_array().unwrap().len(), 1);

    let detail: Value = http
        .get(format!("{}/internal/chats/{}", srv.base_url, chat_id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail["chat"]["id"], chat_id);
    assert_eq!(detail["messages"].as_array().unwrap().len(), 0);

    let updated: Value = http
        .patch(format!("{}/internal/chats/{}", srv.base_url, chat_id))
        .json(&json!({ "title": "Renamed Review" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(updated["title"], "Renamed Review");

    let deleted = http
        .delete(format!("{}/internal/chats/{}", srv.base_url, chat_id))
        .send()
        .await
        .unwrap();
    assert_eq!(deleted.status(), 200);

    let missing = http
        .get(format!("{}/internal/chats/{}", srv.base_url, chat_id))
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), 404);

    // 5. Presets CRUD via /internal/presets
    srv.seed_dummy_model("base-preset-test:q4_k_m");
    let create_preset = http
        .post(format!("{}/internal/presets", srv.base_url))
        .json(&json!({
            "id": "studio-helper:latest",
            "base_model_id": "base-preset-test:q4_k_m",
            "system_prompt": "Always respond in JSON.",
            "parameters": { "temperature": 0.1, "num_ctx": 4096 }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_preset.status(), 201);

    let update_preset = http
        .put(format!(
            "{}/internal/presets/studio-helper:latest",
            srv.base_url
        ))
        .json(&json!({
            "system_prompt": "Always respond in concise YAML."
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_preset.status(), 200);
    let updated_preset: Value = update_preset.json().await.unwrap();
    assert_eq!(
        updated_preset["system_prompt"],
        "Always respond in concise YAML."
    );

    let list_presets: Value = http
        .get(format!("{}/internal/presets", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_presets["presets"].as_array().unwrap().len(), 1);

    let del_preset = http
        .delete(format!(
            "{}/internal/presets/studio-helper:latest",
            srv.base_url
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(del_preset.status(), 200);

    // 6. Untrusted CORS origin does not receive access-control-allow-origin
    let untrusted = http
        .get(format!("{}/internal/downloads", srv.base_url))
        .header("Origin", "https://untrusted.example.com")
        .send()
        .await
        .unwrap();
    assert_eq!(untrusted.status(), 200);
    assert!(untrusted
        .headers()
        .get("access-control-allow-origin")
        .is_none());
}

#[tokio::test]
async fn security_cors_image_path_settings_redaction_and_auth() {
    let srv = TestServer::start().await;
    let http = Client::new();

    // 1. CORS prefix bypass origins must be rejected while exact localhost origin succeeds
    for bad_origin in [
        "http://localhost.evil.com",
        "https://127.0.0.1.nip.io",
        "http://tauri.localhost.evil.com",
        "tauri://evil.com",
    ] {
        let resp = http
            .get(format!("{}/internal/settings", srv.base_url))
            .header("Origin", bad_origin)
            .send()
            .await
            .unwrap();
        assert!(
            resp.headers().get("access-control-allow-origin").is_none(),
            "unexpected CORS allow-origin for {bad_origin}"
        );
    }
    let good_cors = http
        .get(format!("{}/internal/settings", srv.base_url))
        .header("Origin", "http://localhost:1420")
        .send()
        .await
        .unwrap();
    assert_eq!(
        good_cors
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("http://localhost:1420")
    );

    // 2. Local file path in chat images must be rejected with 400 and not persisted
    let chat: Value = http
        .post(format!("{}/internal/chats", srv.base_url))
        .json(&json!({ "title": "Security Check", "model_id": "qwen3:4b" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let chat_id = chat["id"].as_str().unwrap();
    let cfg_path = srv.ctx.config_store.path().to_string_lossy().to_string();

    let img_resp = http
        .post(format!("{}/internal/chats/{}/messages", srv.base_url, chat_id))
        .json(&json!({
            "content": "read this",
            "images": [cfg_path],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(img_resp.status(), 400);
    let detail: Value = http
        .get(format!("{}/internal/chats/{}", srv.base_url, chat_id))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(detail["messages"].as_array().unwrap().len(), 0);

    // 3. PATCH / GET /internal/settings redacts hf_token while exposing hf_token_configured
    let patched: Value = http
        .patch(format!("{}/internal/settings", srv.base_url))
        .json(&json!({ "hf_token": "hf_test_secret_token_123" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(patched["config"]["hf_token"].is_null());
    assert_eq!(patched["hf_token_configured"], true);
    assert_eq!(
        srv.ctx.config().hf_token.as_deref(),
        Some("hf_test_secret_token_123")
    );

    let fetched: Value = http
        .get(format!("{}/internal/settings", srv.base_url))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(fetched["config"]["hf_token"].is_null());
    assert_eq!(fetched["hf_token_configured"], true);

    let cleared: Value = http
        .patch(format!("{}/internal/settings", srv.base_url))
        .json(&json!({ "hf_token": "" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(cleared["config"]["hf_token"].is_null());
    assert_eq!(cleared["hf_token_configured"], false);

    // 4. PATCH /internal/settings rejects non-loopback host 0.0.0.0
    let bad_host = http
        .patch(format!("{}/internal/settings", srv.base_url))
        .json(&json!({ "host": "0.0.0.0" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad_host.status(), 400);
    assert_eq!(srv.ctx.config().host, "127.0.0.1");

    // 5. build_router_with_auth enforces Bearer / x-api-key and allows CORS preflight
    let auth_router = case_server::build_router_with_auth(
        srv.ctx.clone(),
        Some("super-secret-key".to_string()),
    );
    let auth_listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind auth listener");
    let auth_addr = auth_listener.local_addr().expect("auth local addr");
    let auth_stop = CancellationToken::new();
    let auth_stop_clone = auth_stop.clone();
    tokio::spawn(async move {
        let _ = axum::serve(auth_listener, auth_router)
            .with_graceful_shutdown(async move {
                auth_stop_clone.cancelled().await;
            })
            .await;
    });
    let auth_url = format!("http://{}", auth_addr);

    let unauth = http
        .get(format!("{}/internal/settings", auth_url))
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status(), 401);

    let wrong = http
        .get(format!("{}/internal/settings", auth_url))
        .header("Authorization", "Bearer wrong-key")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), 401);

    let bearer_ok = http
        .get(format!("{}/internal/settings", auth_url))
        .header("Authorization", "Bearer super-secret-key")
        .send()
        .await
        .unwrap();
    assert_eq!(bearer_ok.status(), 200);

    let x_api_key_ok = http
        .get(format!("{}/internal/settings", auth_url))
        .header("x-api-key", "super-secret-key")
        .send()
        .await
        .unwrap();
    assert_eq!(x_api_key_ok.status(), 200);

    let preflight = http
        .request(
            reqwest::Method::OPTIONS,
            format!("{}/internal/settings", auth_url),
        )
        .header("Origin", "http://localhost:1420")
        .header("Access-Control-Request-Method", "GET")
        .send()
        .await
        .unwrap();
    assert_eq!(preflight.status(), 200);
    assert_eq!(
        preflight
            .headers()
            .get("access-control-allow-origin")
            .and_then(|v| v.to_str().ok()),
        Some("http://localhost:1420")
    );
    auth_stop.cancel();

    // 6. Non-loopback bind without API key is refused
    let any_addr: SocketAddr = "0.0.0.0:11435".parse().unwrap();
    let lo_addr: SocketAddr = "127.0.0.1:11435".parse().unwrap();
    assert!(case_server::validate_bind_addr_auth(any_addr, None).is_err());
    assert!(case_server::validate_bind_addr_auth(any_addr, Some("")).is_err());
    assert!(case_server::validate_bind_addr_auth(any_addr, Some("secret")).is_ok());
    assert!(case_server::validate_bind_addr_auth(lo_addr, None).is_ok());
}

#[tokio::test]
async fn offline_mode_blocks_all_network_routes_and_allows_local_images() {
    let srv = TestServer::start().await;
    let http = Client::new();

    // 1. Enable offline_mode via PATCH /internal/settings
    let enable_resp = http
        .patch(format!("{}/internal/settings", srv.base_url))
        .json(&json!({ "offline_mode": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(enable_resp.status(), 200);
    let enable_body: Value = enable_resp.json().await.unwrap();
    assert_eq!(enable_body["config"]["offline_mode"], true);
    assert!(enable_body["paused_downloads"].is_array());
    assert!(srv.ctx.config().offline_mode);

    // 2. Hub search, model card, download start, and engine install must return 403 + offline_mode
    let search_resp = http
        .get(format!("{}/internal/hub/search?q=qwen", srv.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(search_resp.status(), 403);
    let search_body: Value = search_resp.json().await.unwrap();
    assert_eq!(search_body["code"], "offline_mode");

    let card_resp = http
        .get(format!("{}/internal/hub/card/Qwen/Qwen3-0.6B-GGUF", srv.base_url))
        .send()
        .await
        .unwrap();
    assert_eq!(card_resp.status(), 403);
    let card_body: Value = card_resp.json().await.unwrap();
    assert_eq!(card_body["code"], "offline_mode");

    let dl_resp = http
        .post(format!("{}/internal/downloads", srv.base_url))
        .json(&json!({ "hf_repo": "Qwen/Qwen3-0.6B-GGUF" }))
        .send()
        .await
        .unwrap();
    assert_eq!(dl_resp.status(), 403);
    let dl_body: Value = dl_resp.json().await.unwrap();
    assert_eq!(dl_body["code"], "offline_mode");

    for stream_flag in [false, true] {
        let eng_resp = http
            .post(format!("{}/internal/engine/install", srv.base_url))
            .json(&json!({ "force": false, "stream": stream_flag }))
            .send()
            .await
            .unwrap();
        assert_eq!(eng_resp.status(), 403);
        let eng_body: Value = eng_resp.json().await.unwrap();
        assert_eq!(eng_body["code"], "offline_mode");
    }

    // 3. Remote http(s) image URLs in chat messages are blocked in offline mode,
    //    while local data:image/png;base64,... attachments still succeed.
    let chat: Value = http
        .post(format!("{}/internal/chats", srv.base_url))
        .json(&json!({ "title": "Offline Chat", "model_id": "qwen3:4b" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let chat_id = chat["id"].as_str().unwrap();

    let remote_img_resp = http
        .post(format!("{}/internal/chats/{}/messages", srv.base_url, chat_id))
        .json(&json!({
            "content": "describe this",
            "images": ["https://example.com/a.png"],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(remote_img_resp.status(), 403);
    let remote_img_body: Value = remote_img_resp.json().await.unwrap();
    assert_eq!(remote_img_body["code"], "offline_mode");

    let local_img_resp = http
        .post(format!("{}/internal/chats/{}/messages", srv.base_url, chat_id))
        .json(&json!({
            "content": "describe local png",
            "images": ["data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="],
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(local_img_resp.status(), 200);

    // 4. Disabling offline_mode restores config state
    let disable_resp = http
        .patch(format!("{}/internal/settings", srv.base_url))
        .json(&json!({ "offline_mode": false }))
        .send()
        .await
        .unwrap();
    assert_eq!(disable_resp.status(), 200);
    let disable_body: Value = disable_resp.json().await.unwrap();
    assert_eq!(disable_body["config"]["offline_mode"], false);
    assert!(!srv.ctx.config().offline_mode);
}

#[tokio::test]
async fn preset_put_clears_system_prompt_and_renders_parameters() {
    let srv = TestServer::start().await;
    let http = Client::new();

    srv.seed_dummy_model("preset-clear-base:q4_k_m");
    let create_resp = http
        .post(format!("{}/internal/presets", srv.base_url))
        .json(&json!({
            "id": "clear-test:latest",
            "base_model_id": "preset-clear-base:q4_k_m",
            "system_prompt": "Initial prompt",
            "parameters": { "temperature": 0.25, "num_ctx": 4096 }
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(create_resp.status(), 201);
    let created: Value = create_resp.json().await.unwrap();
    let created_mf = created["modelfile_raw"].as_str().unwrap();
    assert!(created_mf.contains("PARAMETER temperature 0.25"));
    assert!(created_mf.contains("PARAMETER num_ctx 4096"));
    assert!(created_mf.contains("SYSTEM"));

    // Sending "" clears the existing system_prompt and preserves PARAMETER lines in modelfile_raw
    let update_resp = http
        .put(format!("{}/internal/presets/clear-test:latest", srv.base_url))
        .json(&json!({ "system_prompt": "" }))
        .send()
        .await
        .unwrap();
    assert_eq!(update_resp.status(), 200);
    let updated: Value = update_resp.json().await.unwrap();
    assert!(updated["system_prompt"].is_null());
    let updated_mf = updated["modelfile_raw"].as_str().unwrap();
    assert!(!updated_mf.contains("SYSTEM"));
    assert!(updated_mf.contains("PARAMETER temperature 0.25"));
    assert!(updated_mf.contains("PARAMETER num_ctx 4096"));
}

#[tokio::test]
async fn internal_mutating_routes_enforce_csrf_origin_and_content_type_guard() {
    let srv = TestServer::start().await;
    let http = Client::new();

    // 1. Disallowed Origin is rejected with 403
    let bad_origin = http
        .post(format!("{}/internal/models/unload", srv.base_url))
        .header("Origin", "http://localhost.evil.com")
        .header("Content-Type", "application/json")
        .send()
        .await
        .unwrap();
    assert_eq!(bad_origin.status(), 403);

    // 2. Sec-Fetch-Site: cross-site without an allowed Origin is rejected with 403
    let cross_site = http
        .post(format!("{}/internal/models/unload", srv.base_url))
        .header("Sec-Fetch-Site", "Cross-Site")
        .header("Content-Type", "application/json")
        .send()
        .await
        .unwrap();
    assert_eq!(cross_site.status(), 403);

    let evil_cross_site = http
        .post(format!("{}/internal/models/unload", srv.base_url))
        .header("Origin", "https://evil.com")
        .header("Sec-Fetch-Site", "cross-site")
        .header("Content-Type", "application/json")
        .send()
        .await
        .unwrap();
    assert_eq!(evil_cross_site.status(), 403);

    // 3. Allowed Origin without JSON Content-Type (simple-request CSRF vector) is rejected
    let no_json_ct = http
        .post(format!("{}/internal/models/unload", srv.base_url))
        .header("Origin", "http://localhost:1420")
        .header("Content-Type", "text/plain")
        .send()
        .await
        .unwrap();
    assert!(no_json_ct.status() == 415 || no_json_ct.status() == 403);

    let missing_ct = http
        .post(format!("{}/internal/models/unload", srv.base_url))
        .header("Origin", "http://tauri.localhost")
        .header("Sec-Fetch-Site", "cross-site")
        .send()
        .await
        .unwrap();
    assert_eq!(missing_ct.status(), 415);

    // 4. Allowed Tauri/localhost Origins with application/json Content-Type succeed
    //    even when WebView2/Chromium sets Sec-Fetch-Site: cross-site toward 127.0.0.1
    for origin in ["http://tauri.localhost", "http://localhost:1420"] {
        let valid = http
            .post(format!("{}/internal/models/unload", srv.base_url))
            .header("Origin", origin)
            .header("Sec-Fetch-Site", "cross-site")
            .header("Content-Type", "application/json")
            .send()
            .await
            .unwrap();
        assert_eq!(valid.status(), 200, "expected 200 for origin {origin}");
    }
}


