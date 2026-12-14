use case_core::config::ConfigStore;
use case_core::db::Database;
use case_core::downloader::{download_file_resumable, part_path_for, TransferPhase};
use case_core::gguf::{extract_quant_from_filename, parse_gguf_reader};
use case_core::hardware::estimate_fit;
use case_core::hub::{
    filter_related_gguf_repos, import_local_gguf, is_valid_hf_repo_id, parse_gguf_siblings,
    parse_non_gguf_siblings, sanitize_path_segment, strip_and_parse_frontmatter, HfSibling,
    HfSiblingLfs, HubClient,
};
use case_core::modelfile::{parse_modelfile, render_modelfile, resolve_model};
use case_core::reasoning::ReasoningParser;
use case_core::types::*;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

// ---------------------------------------------------------------------------
// Synthetic GGUF binary builder helper
// ---------------------------------------------------------------------------

fn push_gguf_str(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(&(s.len() as u64).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
}

fn push_kv_string(buf: &mut Vec<u8>, key: &str, val: &str) {
    push_gguf_str(buf, key);
    buf.extend_from_slice(&8u32.to_le_bytes()); // STRING
    push_gguf_str(buf, val);
}

fn push_kv_u32(buf: &mut Vec<u8>, key: &str, val: u32) {
    push_gguf_str(buf, key);
    buf.extend_from_slice(&4u32.to_le_bytes()); // UINT32
    buf.extend_from_slice(&val.to_le_bytes());
}

fn push_kv_bool(buf: &mut Vec<u8>, key: &str, val: bool) {
    push_gguf_str(buf, key);
    buf.extend_from_slice(&7u32.to_le_bytes()); // BOOL
    buf.push(if val { 1 } else { 0 });
}

fn push_kv_str_array(buf: &mut Vec<u8>, key: &str, items: &[&str]) {
    push_gguf_str(buf, key);
    buf.extend_from_slice(&9u32.to_le_bytes()); // ARRAY
    buf.extend_from_slice(&8u32.to_le_bytes()); // STRING elem type
    buf.extend_from_slice(&(items.len() as u64).to_le_bytes());
    for item in items {
        push_gguf_str(buf, item);
    }
}

fn build_synthetic_gguf(arch: &str, name: &str, file_type: u32, ctx: u32, template: &str) -> Vec<u8> {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"GGUF");
    buf.extend_from_slice(&3u32.to_le_bytes()); // version 3
    buf.extend_from_slice(&42u64.to_le_bytes()); // tensor_count
    buf.extend_from_slice(&7u64.to_le_bytes()); // kv_count

    push_kv_string(&mut buf, "general.architecture", arch);
    push_kv_string(&mut buf, "general.name", name);
    push_kv_u32(&mut buf, "general.file_type", file_type);
    push_kv_string(&mut buf, "general.size_label", "8B");
    push_kv_u32(&mut buf, &format!("{arch}.context_length"), ctx);
    push_kv_str_array(&mut buf, "tokenizer.ggml.tokens", &["<s>", "hello", "world"]);
    push_kv_string(&mut buf, "tokenizer.chat_template", template);
    buf
}

#[test]
fn test_gguf_binary_header_parsing() {
    let raw = build_synthetic_gguf(
        "qwen2",
        "Qwen3-8B-Instruct",
        15, // Q4_K_M
        40960,
        "{% for m in messages %}{% if tools %}tool_call{% endif %}<think>{{ m.content }}</think>{% endfor %}",
    );
    let mut cursor = Cursor::new(raw);
    let meta = parse_gguf_reader(&mut cursor).expect("parse synthetic gguf");

    assert_eq!(meta.version, 3);
    assert_eq!(meta.tensor_count, 42);
    assert_eq!(meta.kv_count, 7);
    assert_eq!(meta.architecture.as_deref(), Some("qwen2"));
    assert_eq!(meta.name.as_deref(), Some("Qwen3-8B-Instruct"));
    assert_eq!(meta.file_type, Some(15));
    assert_eq!(meta.quantization.as_deref(), Some("Q4_K_M"));
    assert_eq!(meta.size_label.as_deref(), Some("8B"));
    assert_eq!(meta.context_length, Some(40960));
    assert!(!meta.is_mmproj);
    assert!(meta.capabilities.contains(&"chat".to_string()));
    assert!(meta.capabilities.contains(&"reasoning".to_string()));
    assert!(meta.capabilities.contains(&"tools".to_string()));
}

#[test]
fn test_gguf_mmproj_detection_and_invalid_magic() {
    let mut buf = Vec::new();
    buf.extend_from_slice(b"GGUF");
    buf.extend_from_slice(&3u32.to_le_bytes());
    buf.extend_from_slice(&10u64.to_le_bytes());
    buf.extend_from_slice(&2u64.to_le_bytes());
    push_kv_string(&mut buf, "general.architecture", "clip");
    push_kv_bool(&mut buf, "clip.has_vision_encoder", true);

    let meta = parse_gguf_reader(&mut Cursor::new(buf)).expect("parse mmproj");
    assert!(meta.is_mmproj);
    assert!(meta.capabilities.is_empty());

    let bad = b"NOTG\x03\x00\x00\x00";
    assert!(parse_gguf_reader(&mut Cursor::new(bad.to_vec())).is_err());

    assert_eq!(
        extract_quant_from_filename("Qwen2.5-7B-Instruct-Q4_K_M.gguf").as_deref(),
        Some("Q4_K_M")
    );
    assert_eq!(
        extract_quant_from_filename("gemma-3-4b-it-UD-Q4_K_XL.gguf").as_deref(),
        Some("UD-Q4_K_XL")
    );
}

// ---------------------------------------------------------------------------
// Modelfile parser & preset resolution tests
// ---------------------------------------------------------------------------

#[test]
fn test_modelfile_parsing_and_roundtrip() {
    let src = r#"
# Custom coding assistant
FROM qwen2.5-coder:7b

SYSTEM """
You are a terse senior Rust engineer.
Always provide minimal idiomatic code.
"""

TEMPLATE "{{ .System }}\n{{ .Prompt }}"
PARAMETER temperature 0.25
PARAMETER top_p 0.9
PARAMETER top_k 40
PARAMETER repeat_penalty 1.1
PARAMETER num_ctx 8192
PARAMETER num_predict 1024
PARAMETER seed 42
PARAMETER stop "<|im_end|>"
PARAMETER stop "</s>"
PARAMETER mirostat 2
LICENSE "MIT"
"#;

    let parsed = parse_modelfile(src).expect("parse modelfile");
    assert_eq!(parsed.from, "qwen2.5-coder:7b");
    assert_eq!(
        parsed.system.as_deref(),
        Some("You are a terse senior Rust engineer.\nAlways provide minimal idiomatic code.")
    );
    assert_eq!(parsed.template.as_deref(), Some("{{ .System }}\n{{ .Prompt }}"));
    assert_eq!(parsed.license.as_deref(), Some("MIT"));
    assert_eq!(parsed.parameters.temperature, Some(0.25));
    assert_eq!(parsed.parameters.top_p, Some(0.9));
    assert_eq!(parsed.parameters.top_k, Some(40));
    assert_eq!(parsed.parameters.repeat_penalty, Some(1.1));
    assert_eq!(parsed.parameters.num_ctx, Some(8192));
    assert_eq!(parsed.parameters.num_predict, Some(1024));
    assert_eq!(parsed.parameters.seed, Some(42));
    assert_eq!(parsed.parameters.mirostat, Some(2));
    assert_eq!(parsed.parameters.stop, vec!["<|im_end|>", "</s>"]);

    let rendered = render_modelfile(
        &parsed.from,
        parsed.system.as_deref(),
        parsed.template.as_deref(),
        &parsed.parameters,
    );
    let reparsed = parse_modelfile(&rendered).expect("reparse rendered modelfile");
    assert_eq!(reparsed.from, parsed.from);
    assert_eq!(reparsed.system, parsed.system);
    assert_eq!(reparsed.parameters.num_ctx, parsed.parameters.num_ctx);
    assert_eq!(reparsed.parameters.stop, parsed.parameters.stop);
}

#[test]
fn test_modelfile_errors() {
    assert!(parse_modelfile("PARAMETER temperature 0.5").is_err()); // missing FROM
    assert!(parse_modelfile("FROM foo\nPARAMETER temperature not_a_float").is_err());
    assert!(parse_modelfile("FROM foo\nSYSTEM \"\"\"\nunclosed").is_err());
}

#[test]
fn test_preset_resolution_in_db() {
    let db = Database::open_in_memory().expect("in-memory db");
    let now = chrono::Utc::now().to_rfc3339();
    let base = ModelRecord {
        id: "qwen3:8b".into(),
        display_name: "Qwen 3 8B".into(),
        source: "huggingface".into(),
        hf_repo: Some("Qwen/Qwen3-8B-GGUF".into()),
        hf_filename: Some("Qwen3-8B-Q4_K_M.gguf".into()),
        file_path: "C:\\models\\qwen3.gguf".into(),
        split_files: vec![],
        mmproj_path: None,
        file_size_bytes: 5_000_000_000,
        sha256: None,
        architecture: Some("qwen3".into()),
        parameter_label: Some("8B".into()),
        quantization: Some("Q4_K_M".into()),
        context_length: Some(32768),
        capabilities: vec!["chat".into(), "reasoning".into()],
        model_card_md: None,
        license: Some("apache-2.0".into()),
        created_at: now.clone(),
    };
    db.upsert_model(&base).unwrap();

    let preset = PresetRecord {
        id: "my-coder:latest".into(),
        base_model_id: "qwen3:8b".into(),
        system_prompt: Some("Write Rust.".into()),
        template: None,
        parameters: ModelParameters {
            temperature: Some(0.1),
            num_ctx: Some(16384),
            ..Default::default()
        },
        modelfile_raw: None,
        created_at: now.clone(),
        updated_at: now,
    };
    db.upsert_preset(&preset).unwrap();

    // Lookup without `:latest` resolves preset cleanly
    let resolved = resolve_model(&db, "my-coder", 4096).expect("resolve preset");
    assert_eq!(resolved.base_model.id, "qwen3:8b");
    assert_eq!(resolved.system_prompt.as_deref(), Some("Write Rust."));
    assert_eq!(resolved.parameters.temperature, Some(0.1));
    assert_eq!(resolved.effective_ctx_size, 16384);
}

// ---------------------------------------------------------------------------
// Reasoning stream parser tests
// ---------------------------------------------------------------------------

#[test]
fn test_reasoning_parser_arbitrary_chunk_splits() {
    let stream = "Intro <think>Step 1: check 2 < 3.\nStep 2: done.</think>\n\nFinal answer: 42 < 100";

    // Feed 1 byte/char at a time to verify every possible tag boundary split
    let mut parser = ReasoningParser::new();
    let mut reasoning_acc = String::new();
    let mut content_acc = String::new();

    for ch in stream.chars() {
        let s = ch.to_string();
        let chunk = parser.feed(Some(&s), None);
        reasoning_acc.push_str(&chunk.reasoning);
        content_acc.push_str(&chunk.content);
    }
    let tail = parser.finish();
    reasoning_acc.push_str(&tail.reasoning);
    content_acc.push_str(&tail.content);

    assert_eq!(reasoning_acc, "Step 1: check 2 < 3.\nStep 2: done.");
    assert_eq!(content_acc, "Intro Final answer: 42 < 100");
}

#[test]
fn test_reasoning_parser_native_delta_and_trailing_angle_bracket() {
    let mut parser = ReasoningParser::new();
    let c1 = parser.feed(None, Some("Thinking natively... "));
    assert_eq!(c1.reasoning, "Thinking natively... ");
    assert_eq!(c1.content, "");

    let c2 = parser.feed(Some("Answer ends with <"), Some("done."));
    assert_eq!(c2.reasoning, "done.");
    assert_eq!(c2.content, "Answer ends with ");

    let fin = parser.finish();
    assert_eq!(fin.content, "<");
    assert_eq!(fin.reasoning, "");
}

// ---------------------------------------------------------------------------
// Hardware FitEstimate tests
// ---------------------------------------------------------------------------

fn sample_hw(ram_gb: u64) -> HardwareProfile {
    let total = ram_gb * 1024 * 1024 * 1024;
    HardwareProfile {
        os: "windows".into(),
        arch: "x86_64".into(),
        total_ram_bytes: total,
        available_ram_bytes: total / 2,
        cpu_brand: "Intel Core i7-1280P".into(),
        cpu_physical_cores: 14,
        cpu_logical_cores: 20,
        has_avx2: true,
        gpus: vec![GpuInfo {
            name: "Intel(R) Iris(R) Xe Graphics".into(),
            vendor: "Intel".into(),
            vram_bytes: None,
            backend: ComputeBackend::Vulkan,
            is_integrated: true,
        }],
        recommended_backend: ComputeBackend::Vulkan,
        summary: format!("{ram_gb}.0 GB RAM · Intel Iris Xe (Vulkan)"),
    }
}

#[test]
fn test_hardware_fit_estimate_tiers() {
    let hw = sample_hw(16);
    let gib = 1024 * 1024 * 1024u64;

    // 4 GB model on 16 GB RAM -> ~5.2 GB (~32%) -> Comfortable
    let comfy = estimate_fit(4 * gib, 4096, &hw);
    assert_eq!(comfy.tier, FitTier::Comfortable);
    assert!(comfy.explanation.contains("Fits comfortably"));

    // 10.5 GB model on 16 GB RAM -> ~12.8 GB (~80%) -> Tight
    let tight = estimate_fit(10 * gib + gib / 2, 4096, &hw);
    assert_eq!(tight.tier, FitTier::Tight);
    assert!(tight.explanation.contains("Tight fit"));

    // 14 GB model on 16 GB RAM -> ~16.8 GB (>100%) -> TooLarge
    let too_large = estimate_fit(14 * gib, 4096, &hw);
    assert_eq!(too_large.tier, FitTier::TooLarge);
    assert!(too_large.explanation.contains("May exceed"));
}

// ---------------------------------------------------------------------------
// Hub sibling grouping, frontmatter, and curated spec resolution tests
// ---------------------------------------------------------------------------

#[test]
fn test_hub_frontmatter_and_split_mmproj_grouping() {
    let readme = "---\nlicense: apache-2.0\ntags:\n  - gguf\n  - vision\n---\n\n# Gemma 3\nHello world.";
    let (fm, body) = strip_and_parse_frontmatter(readme);
    assert_eq!(
        fm.as_ref().and_then(|v| v.get("license")).and_then(|v| v.as_str()),
        Some("apache-2.0")
    );
    assert_eq!(body, "# Gemma 3\nHello world.");

    let hw = sample_hw(32);
    let siblings = vec![
        HfSibling {
            rfilename: "gemma-3-12b-it-Q4_K_M-00002-of-00002.gguf".into(),
            size: Some(3_000_000_000),
            lfs: Some(HfSiblingLfs {
                oid: Some("sha_shard2".into()),
                sha256: None,
                size: Some(3_000_000_000),
            }),
        },
        HfSibling {
            rfilename: "gemma-3-12b-it-Q4_K_M-00001-of-00002.gguf".into(),
            size: Some(4_000_000_000),
            lfs: Some(HfSiblingLfs {
                oid: Some("sha_shard1".into()),
                sha256: None,
                size: Some(4_000_000_000),
            }),
        },
        HfSibling {
            rfilename: "gemma-3-12b-it-Q8_0.gguf".into(),
            size: Some(12_000_000_000),
            lfs: None,
        },
        HfSibling {
            rfilename: "mmproj-model-f16.gguf".into(),
            size: Some(850_000_000),
            lfs: Some(HfSiblingLfs {
                oid: Some("sha_mmproj".into()),
                sha256: None,
                size: Some(850_000_000),
            }),
        },
    ];

    let (quants, mmprojs) = parse_gguf_siblings("ggml-org/gemma-3-12b-it-GGUF", &siblings, 4096, &hw);
    assert_eq!(mmprojs.len(), 1);
    assert_eq!(mmprojs[0].precision, "F16");
    assert_eq!(quants.len(), 2);

    let q4 = quants.iter().find(|q| q.quant == "Q4_K_M").expect("Q4_K_M group");
    assert!(q4.is_split);
    assert!(q4.recommended);
    assert_eq!(q4.files.len(), 2);
    assert!(q4.files[0].filename.ends_with("00001-of-00002.gguf"));
    assert!(q4.files[1].filename.ends_with("00002-of-00002.gguf"));
    assert_eq!(q4.total_size_bytes, 7_000_000_000);
    assert!(q4.mmproj.is_some());
}

#[test]
fn test_curated_catalog_and_pull_spec() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = Arc::new(ConfigStore::load_or_create(dir.path()).unwrap());
    let hw = Arc::new(sample_hw(32));
    let hub = HubClient::new(cfg, hw).unwrap();

    let curated = hub.curated_models();
    assert!(curated.len() >= 10);
    assert!(curated.iter().all(|m| m.fit.is_some()));

    let req1 = hub.resolve_pull_spec("qwen3:4b").unwrap();
    assert_eq!(req1.hf_repo, "Qwen/Qwen3-4B-GGUF");
    assert_eq!(req1.quant.as_deref(), Some("Q4_K_M"));

    let req2 = hub
        .resolve_pull_spec("bartowski/Llama-3.2-3B-Instruct-GGUF:Q5_K_M")
        .unwrap();
    assert_eq!(req2.hf_repo, "bartowski/Llama-3.2-3B-Instruct-GGUF");
    assert_eq!(req2.quant.as_deref(), Some("Q5_K_M"));
}

// ---------------------------------------------------------------------------
// Resumable HTTP Range download + SHA-256 verification mock server test
// ---------------------------------------------------------------------------

async fn spawn_range_mock_server(payload: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let url = format!("http://{addr}/model.gguf");

    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut socket, _)) = listener.accept().await else {
                break;
            };
            let data = payload.clone();
            tokio::spawn(async move {
                let mut req_buf = vec![0u8; 4096];
                let Ok(n) = socket.read(&mut req_buf).await else {
                    return;
                };
                let req_text = String::from_utf8_lossy(&req_buf[..n]);
                let mut range_start: Option<usize> = None;
                for line in req_text.lines() {
                    if let Some(rest) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        if let Some((start_str, _)) = rest.trim().split_once('-') {
                            range_start = start_str.parse::<usize>().ok();
                        }
                    }
                }

                if let Some(start) = range_start {
                    if start >= data.len() {
                        let resp = "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = socket.write_all(resp.as_bytes()).await;
                    } else {
                        let slice = &data[start..];
                        let header = format!(
                            "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {}-{}/{}\r\nConnection: close\r\n\r\n",
                            slice.len(),
                            start,
                            data.len() - 1,
                            data.len()
                        );
                        let _ = socket.write_all(header.as_bytes()).await;
                        let _ = socket.write_all(slice).await;
                    }
                } else {
                    let header = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = socket.write_all(header.as_bytes()).await;
                    let _ = socket.write_all(&data).await;
                }
                let _ = socket.shutdown().await;
            });
        }
    });

    (url, handle)
}

#[tokio::test]
async fn test_resumable_range_download_and_sha256_verification() {
    let payload: Vec<u8> = (0..131_072u32).map(|i| (i % 251) as u8).collect();
    let expected_sha = hex::encode(Sha256::digest(&payload));
    let (url, server) = spawn_range_mock_server(payload.clone()).await;

    let http = reqwest::Client::new();
    let dir = tempfile::tempdir().unwrap();

    // 1. Partial resume: pre-write first 40_000 bytes into `.part`, then resume with Range
    let dest_resumed = dir.path().join("resumed.gguf");
    let part = part_path_for(&dest_resumed);
    tokio::fs::write(&part, &payload[..40_000]).await.unwrap();

    let mut saw_verify = false;
    let verified = download_file_resumable(
        &http,
        &url,
        &dest_resumed,
        Some(&expected_sha),
        Some(payload.len() as u64),
        None,
        CancellationToken::new(),
        |_written, _chunk, phase| {
            if phase == TransferPhase::Verifying {
                saw_verify = true;
            }
        },
    )
    .await
    .expect("resumable range download");

    assert!(saw_verify);
    assert_eq!(verified.as_deref(), Some(expected_sha.as_str()));
    assert!(!part.exists(), ".part file should be atomically renamed");
    let final_bytes = tokio::fs::read(&dest_resumed).await.unwrap();
    assert_eq!(final_bytes, payload);

    // 2. SHA-256 mismatch must fail and delete `.part`
    let dest_bad = dir.path().join("bad_sha.gguf");
    let err = download_file_resumable(
        &http,
        &url,
        &dest_bad,
        Some("0000000000000000000000000000000000000000000000000000000000000000"),
        Some(payload.len() as u64),
        None,
        CancellationToken::new(),
        |_, _, _| {},
    )
    .await;
    assert!(err.is_err());
    assert!(!dest_bad.exists());
    assert!(!part_path_for(&dest_bad).exists());

    server.abort();
}

// ---------------------------------------------------------------------------
// Local GGUF import + ConfigStore + SQLite CRUD tests
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_local_gguf_import_and_config_db() {
    let dir = tempfile::tempdir().unwrap();
    let models_dir = dir.path().join("models");
    let external_dir = dir.path().join("external");
    tokio::fs::create_dir_all(&models_dir).await.unwrap();
    tokio::fs::create_dir_all(&external_dir).await.unwrap();

    let gguf_bytes = build_synthetic_gguf("llama", "Local Test 3B", 15, 8192, "{{ prompt }}");
    let gguf_path = external_dir.join("local-test-3b-Q4_K_M.gguf");
    tokio::fs::write(&gguf_path, &gguf_bytes).await.unwrap();

    // Reference mode
    let rec_ref = import_local_gguf(
        &models_dir,
        ImportModelRequest {
            file_path: gguf_path.to_string_lossy().to_string(),
            name: Some("my-local:q4".into()),
            display_name: None,
            mmproj_path: None,
            copy_to_models_dir: false,
        },
    )
    .await
    .expect("import local gguf reference");
    assert_eq!(rec_ref.id, "my-local:q4");
    assert_eq!(rec_ref.architecture.as_deref(), Some("llama"));
    assert_eq!(rec_ref.quantization.as_deref(), Some("Q4_K_M"));
    assert_eq!(rec_ref.file_path, gguf_path.to_string_lossy());

    // Copy mode
    let rec_copy = import_local_gguf(
        &models_dir,
        ImportModelRequest {
            file_path: gguf_path.to_string_lossy().to_string(),
            name: Some("my-local-copy:q4".into()),
            display_name: Some("Copied Model".into()),
            mmproj_path: None,
            copy_to_models_dir: true,
        },
    )
    .await
    .expect("import local gguf copy");
    assert!(std::path::Path::new(&rec_copy.file_path).starts_with(&models_dir));
    assert!(std::path::Path::new(&rec_copy.file_path).exists());

    // ConfigStore patch persistence
    let store = ConfigStore::load_or_create(dir.path()).unwrap();
    assert_eq!(store.get().port, 11435);
    let updated = store
        .update(AppConfigPatch {
            port: Some(11434),
            hf_token: Some("hf_secret_test".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(updated.port, 11434);
    assert_eq!(updated.hf_token.as_deref(), Some("hf_secret_test"));

    let reloaded = ConfigStore::load_or_create(dir.path()).unwrap();
    assert_eq!(reloaded.get().port, 11434);

    // Chats & messages cascade delete in SQLite
    let db = Database::open(&dir.path().join("case.db")).unwrap();
    let chat = db
        .create_chat(CreateChatRequest {
            title: Some("Test Chat".into()),
            model_id: "my-local:q4".into(),
            system_prompt: None,
            params: None,
        })
        .unwrap();
    db.add_message(&MessageRecord {
        id: "m1".into(),
        chat_id: chat.id.clone(),
        role: "user".into(),
        content: "Hello".into(),
        reasoning: None,
        images: vec![],
        metrics: None,
        created_at: chrono::Utc::now().to_rfc3339(),
    })
    .unwrap();
    assert_eq!(db.list_messages(&chat.id).unwrap().len(), 1);
    db.delete_chat(&chat.id).unwrap();
    assert!(db.list_messages(&chat.id).unwrap().is_empty());
}

#[test]
fn test_filter_related_gguf_repos() {
    let mk = |repo_id: &str, downloads: u64| {
        let (author, name) = repo_id.split_once('/').unwrap();
        HfModelSummary {
            repo_id: repo_id.to_string(),
            author: author.to_string(),
            name: name.to_string(),
            downloads,
            likes: 10,
            last_modified: None,
            tags: vec!["gguf".to_string()],
            pipeline_tag: Some("text-generation".to_string()),
            gated: false,
            capabilities: vec!["chat".to_string()],
        }
    };

    let candidates = vec![
        mk("Nanbeige/Nanbeige4.3-3B", 8899), // same repo -> excluded
        mk("mradermacher/Nanbeige4.3-3B-GGUF", 1200),
        mk("bartowski/Nanbeige_Nanbeige4.3-3B-GGUF", 2500),
        mk("Nanbeige/Nanbeige4.3-3B-GGUF", 400), // official same-author -> promoted first
        mk("someone/Unrelated-Llama-3-8B-GGUF", 99999), // unrelated -> excluded
    ];

    let ranked = filter_related_gguf_repos("Nanbeige/Nanbeige4.3-3B", "Nanbeige4.3-3B", candidates);
    let ids: Vec<&str> = ranked.iter().map(|r| r.repo_id.as_str()).collect();
    assert_eq!(
        ids,
        vec![
            "Nanbeige/Nanbeige4.3-3B-GGUF",
            "bartowski/Nanbeige_Nanbeige4.3-3B-GGUF",
            "mradermacher/Nanbeige4.3-3B-GGUF",
        ]
    );
}

#[test]
fn test_parse_non_gguf_safetensors_siblings() {
    let hw = HardwareProfile {
        os: "windows".into(),
        arch: "x86_64".into(),
        total_ram_bytes: 32 * 1024 * 1024 * 1024,
        available_ram_bytes: 16 * 1024 * 1024 * 1024,
        cpu_brand: "Test CPU".into(),
        cpu_physical_cores: 8,
        cpu_logical_cores: 16,
        has_avx2: true,
        gpus: vec![],
        recommended_backend: ComputeBackend::Cpu,
        summary: "32 GB RAM".into(),
    };
    let siblings = vec![
        HfSibling {
            rfilename: ".gitattributes".into(),
            size: Some(1500),
            lfs: None,
        },
        HfSibling {
            rfilename: "config.json".into(),
            size: Some(800),
            lfs: None,
        },
        HfSibling {
            rfilename: "tokenizer.json".into(),
            size: Some(2_000_000),
            lfs: None,
        },
        HfSibling {
            rfilename: "model-00001-of-00002.safetensors".into(),
            size: None,
            lfs: Some(HfSiblingLfs {
                oid: Some("abc".into()),
                sha256: None,
                size: Some(4_000_000_000),
            }),
        },
        HfSibling {
            rfilename: "model-00002-of-00002.safetensors".into(),
            size: None,
            lfs: Some(HfSiblingLfs {
                oid: Some("def".into()),
                sha256: None,
                size: Some(3_800_000_000),
            }),
        },
    ];

    let (ggufs, _) = parse_gguf_siblings("Nanbeige/Nanbeige4.3-3B", &siblings, 4096, &hw);
    assert!(ggufs.is_empty());

    let non_ggufs = parse_non_gguf_siblings("Nanbeige/Nanbeige4.3-3B", &siblings, 4096, &hw);
    assert_eq!(non_ggufs.len(), 1);
    assert_eq!(non_ggufs[0].quant, "SAFETENSORS");
    assert_eq!(non_ggufs[0].model_id, "nanbeige4.3-3b:safetensors");
    assert_eq!(
        non_ggufs[0].primary_filename,
        "model-00001-of-00002.safetensors"
    );
    assert!(non_ggufs[0].is_split);
    assert!(non_ggufs[0].recommended);
    // 2 safetensors + config.json + tokenizer.json (excludes .gitattributes)
    assert_eq!(non_ggufs[0].files.len(), 4);
    assert_eq!(
        non_ggufs[0].total_size_bytes,
        4_000_000_000 + 3_800_000_000 + 2_000_000 + 800
    );
}

#[test]
fn test_modelfile_utf8_bom() {
    let src = "\u{feff}FROM qwen3:4b\nPARAMETER temperature 0.3\n";
    let parsed = parse_modelfile(src).expect("parse modelfile with leading UTF-8 BOM");
    assert_eq!(parsed.from, "qwen3:4b");
    assert_eq!(parsed.parameters.temperature, Some(0.3));
}

#[test]
fn test_hf_sibling_lfs_sha256_and_oid_deserialization() {
    let from_sha256: HfSiblingLfs =
        serde_json::from_str(r#"{"sha256":"deadbeef","size":1234}"#).unwrap();
    assert_eq!(from_sha256.sha256().as_deref(), Some("deadbeef"));

    let from_oid: HfSiblingLfs =
        serde_json::from_str(r#"{"oid":"cafebabe","size":5678}"#).unwrap();
    assert_eq!(from_oid.sha256().as_deref(), Some("cafebabe"));

    let both: HfSiblingLfs =
        serde_json::from_str(r#"{"oid":"old_oid","sha256":"new_sha","size":99}"#).unwrap();
    assert_eq!(both.sha256().as_deref(), Some("new_sha"));

    let hw = sample_hw(16);
    let siblings = vec![
        HfSibling {
            rfilename: "m-Q4_K_M.gguf".into(),
            size: Some(1000),
            lfs: Some(from_sha256),
        },
        HfSibling {
            rfilename: "weights.safetensors".into(),
            size: Some(2000),
            lfs: Some(from_oid),
        },
    ];
    let (quants, _) = parse_gguf_siblings("org/repo", &siblings, 4096, &hw);
    assert_eq!(quants[0].files[0].sha256.as_deref(), Some("deadbeef"));

    let non_ggufs = parse_non_gguf_siblings("org/repo", &siblings, 4096, &hw);
    let st_file = non_ggufs[0]
        .files
        .iter()
        .find(|f| f.filename == "weights.safetensors")
        .unwrap();
    assert_eq!(st_file.sha256.as_deref(), Some("cafebabe"));
}

#[tokio::test]
async fn test_import_local_gguf_rejects_invalid_mmproj_without_panicking() {
    let dir = tempfile::tempdir().unwrap();
    let models_dir = dir.path().join("models");
    let external_dir = dir.path().join("external");
    tokio::fs::create_dir_all(&models_dir).await.unwrap();
    tokio::fs::create_dir_all(&external_dir).await.unwrap();

    let gguf_bytes = build_synthetic_gguf("llama", "Base 3B", 15, 8192, "{{ prompt }}");
    let gguf_path = external_dir.join("base-3b-Q4_K_M.gguf");
    tokio::fs::write(&gguf_path, &gguf_bytes).await.unwrap();

    // 1. Directory path (including "." or an actual directory) must return Err, never panic
    for bad_dir in [external_dir.to_string_lossy().to_string(), ".".to_string()] {
        let res = import_local_gguf(
            &models_dir,
            ImportModelRequest {
                file_path: gguf_path.to_string_lossy().to_string(),
                name: Some("test-dir-mmproj:q4".into()),
                display_name: None,
                mmproj_path: Some(bad_dir),
                copy_to_models_dir: true,
            },
        )
        .await;
        assert!(res.is_err());
    }

    // 2. Non-GGUF file extension must return Err
    let txt_path = external_dir.join("not_gguf.txt");
    tokio::fs::write(&txt_path, b"hello").await.unwrap();
    let res_ext = import_local_gguf(
        &models_dir,
        ImportModelRequest {
            file_path: gguf_path.to_string_lossy().to_string(),
            name: Some("test-ext-mmproj:q4".into()),
            display_name: None,
            mmproj_path: Some(txt_path.to_string_lossy().to_string()),
            copy_to_models_dir: true,
        },
    )
    .await;
    assert!(matches!(res_ext, Err(CaseError::InvalidInput(_))));

    // 3. .gguf file with invalid GGUF magic bytes must return Err
    let bad_gguf = external_dir.join("corrupt-mmproj.gguf");
    tokio::fs::write(&bad_gguf, b"NOTGGUF").await.unwrap();
    let res_magic = import_local_gguf(
        &models_dir,
        ImportModelRequest {
            file_path: gguf_path.to_string_lossy().to_string(),
            name: Some("test-bad-mmproj:q4".into()),
            display_name: None,
            mmproj_path: Some(bad_gguf.to_string_lossy().to_string()),
            copy_to_models_dir: true,
        },
    )
    .await;
    assert!(matches!(res_magic, Err(CaseError::Gguf(_))));
}

#[test]
fn test_sanitize_path_segment_and_hf_repo_id_validation() {
    for dangerous in ["..", ".", "", "...", "./", "../"] {
        let out = sanitize_path_segment(dangerous);
        assert!(!out.is_empty() && out != "." && out != "..");
    }
    assert_eq!(sanitize_path_segment(".."), "model");
    assert_eq!(sanitize_path_segment("."), "model");
    assert_eq!(sanitize_path_segment(""), "model");
    assert_eq!(sanitize_path_segment(".hidden"), "hidden");
    assert!(!sanitize_path_segment("../etc/passwd").contains(".."));
    assert_eq!(sanitize_path_segment("Qwen_Qwen3-4B.gguf"), "Qwen_Qwen3-4B.gguf");

    assert!(is_valid_hf_repo_id("Qwen/Qwen3-8B-GGUF"));
    assert!(is_valid_hf_repo_id("ggml-org/gemma-3-12b-it_GGUF"));
    assert!(!is_valid_hf_repo_id(""));
    assert!(!is_valid_hf_repo_id("owner"));
    assert!(!is_valid_hf_repo_id("owner/"));
    assert!(!is_valid_hf_repo_id("/repo"));
    assert!(!is_valid_hf_repo_id("owner/repo/extra"));
    assert!(!is_valid_hf_repo_id("owner/.."));
    assert!(!is_valid_hf_repo_id("./repo"));
    assert!(!is_valid_hf_repo_id("owner/repo?foo=bar"));
}

#[test]
fn test_config_store_host_validation() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::load_or_create(dir.path()).unwrap();

    assert!(store
        .update(AppConfigPatch {
            host: Some("localhost".into()),
            ..Default::default()
        })
        .is_ok());
    assert!(store
        .update(AppConfigPatch {
            host: Some("127.0.0.1".into()),
            ..Default::default()
        })
        .is_ok());
    assert!(store
        .update(AppConfigPatch {
            host: Some("::1".into()),
            ..Default::default()
        })
        .is_ok());

    for invalid in ["bad host", "example.com", "127.0.0.1:8080"] {
        let res = store.update(AppConfigPatch {
            host: Some(invalid.into()),
            ..Default::default()
        });
        assert!(
            matches!(res, Err(CaseError::Config(_))),
            "expected Config error for host '{invalid}', got {res:?}"
        );
    }
}
