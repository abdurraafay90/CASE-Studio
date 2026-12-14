mod client;
mod repl;

use anyhow::{bail, Context, Result};
use case_core::{CaseContext, ConfigStore};
use clap::{Parser, Subcommand};
use comfy_table::{presets::UTF8_FULL_CONDENSED, Cell, Color, ContentArrangement, Table};
use futures_util::StreamExt;
use indicatif::{ProgressBar, ProgressStyle};
use reqwest::Client;
use serde_json::{json, Value};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use tokio_util::sync::CancellationToken;

#[derive(Parser, Debug)]
#[command(
    name = "case",
    version,
    about = "Case — Minimalist Local LLM Runner, Daemon & CLI"
)]
struct Cli {
    /// Override daemon base URL (e.g. http://127.0.0.1:11435)
    #[arg(long, global = true, env = "CASE_HOST")]
    url: Option<String>,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Start the local Case HTTP API daemon (OpenAI /v1/*, Ollama /api/*, Studio /internal/*)
    Serve {
        /// Host address to bind (defaults to config host or 127.0.0.1)
        #[arg(long)]
        host: Option<String>,

        /// TCP port to listen on (defaults to config port or 11435)
        #[arg(long)]
        port: Option<u16>,
    },

    /// Run a model interactively or with a single prompt (auto-pulls if missing)
    Run {
        /// Model or custom preset ID (e.g. qwen3:4b)
        model: String,

        /// Optional single-shot prompt (if omitted and stdin is a TTY, launches interactive REPL)
        prompt: Vec<String>,

        /// Print response telemetry (tok/s, TTFT, token counts) after each turn
        #[arg(long, short)]
        verbose: bool,
    },

    /// Pull a model from the curated catalog or Hugging Face (`owner/repo[:quant]`)
    Pull {
        /// Curated alias (e.g. qwen3:4b) or HF repo spec (e.g. bartowski/Qwen2.5-7B-Instruct-GGUF:Q4_K_M)
        model: String,
    },

    /// List installed models and custom presets
    #[command(alias = "ls")]
    List,

    /// Show currently loaded model, memory usage, and idle timeout
    Ps,

    /// Show metadata, parameters, system prompt, and Modelfile for a model
    Show {
        /// Model or preset ID
        model: String,
    },

    /// Create a custom model preset from an Ollama-compatible Modelfile
    Create {
        /// Name for the new custom model preset (e.g. my-coder:latest)
        name: String,

        /// Path to Modelfile
        #[arg(short = 'f', long = "file")]
        file: PathBuf,
    },

    /// Import a local .gguf model file into Case
    Import {
        /// Path to local .gguf file
        path: PathBuf,

        /// Optional model ID (defaults to derived filename)
        #[arg(long)]
        name: Option<String>,

        /// Optional companion vision projector (.gguf) file
        #[arg(long)]
        mmproj: Option<PathBuf>,

        /// Copy the file into Case's models directory instead of referencing it in place
        #[arg(long)]
        copy: bool,
    },

    /// Unload the currently active model from memory
    Stop {
        /// Optional model name (for CLI parity; unloads active model)
        model: Option<String>,
    },

    /// Remove an installed model or custom preset
    #[command(alias = "remove")]
    Rm {
        /// Model or preset ID to delete
        model: String,
    },

    /// Manage the local llama.cpp inference sidecar binary
    Engine {
        #[command(subcommand)]
        action: EngineAction,
    },
}

#[derive(Subcommand, Debug)]
enum EngineAction {
    /// Inspect installed llama-server version, backend, and available updates
    Status,
    /// Download and install the optimal prebuilt llama.cpp runtime for this machine
    Install {
        /// Reinstall even if already present
        #[arg(long)]
        force: bool,
    },
    /// Force-update llama-server to the latest release
    Update,
}

fn format_client_base_url(host: &str, port: u16) -> String {
    let trimmed = host.trim();
    let connect_host =
        if trimmed.is_empty() || trimmed == "0.0.0.0" || trimmed == "::" || trimmed == "[::]" {
            "127.0.0.1"
        } else {
            trimmed
        };
    if connect_host.contains(':') && !connect_host.starts_with('[') {
        format!("http://[{}]:{}", connect_host, port)
    } else {
        format!("http://{}:{}", connect_host, port)
    }
}

fn default_base_url() -> String {
    if let Ok(data_dir) = case_core::config::default_data_dir() {
        if let Ok(store) = ConfigStore::load_or_create(&data_dir) {
            let cfg = store.get();
            return format_client_base_url(&cfg.host, cfg.port);
        }
    }
    "http://127.0.0.1:11435".to_string()
}

fn build_http_client() -> Result<Client> {
    let mut headers = reqwest::header::HeaderMap::new();
    if let Ok(key) = std::env::var("CASE_API_KEY") {
        let trimmed = key.trim();
        if !trimmed.is_empty() {
            let value = reqwest::header::HeaderValue::from_str(&format!("Bearer {}", trimmed))
                .context("CASE_API_KEY contains invalid HTTP header characters")?;
            headers.insert(reqwest::header::AUTHORIZATION, value);
        }
    }
    Ok(Client::builder()
        .user_agent(format!("case-cli/{}", env!("CARGO_PKG_VERSION")))
        .default_headers(headers)
        .build()?)
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let base_url = cli
        .url
        .map(|u| {
            if u.starts_with("http://") || u.starts_with("https://") {
                u
            } else {
                format!("http://{}", u)
            }
        })
        .unwrap_or_else(default_base_url);

    let http = build_http_client()?;

    match cli.command {
        Commands::Serve { host, port } => cmd_serve(host, port).await,
        Commands::Run {
            model,
            prompt,
            verbose,
        } => {
            let initial = if prompt.is_empty() {
                None
            } else {
                Some(prompt.join(" "))
            };
            repl::run_command(&http, &base_url, &model, initial, verbose).await
        }
        Commands::Pull { model } => {
            client::check_daemon(&http, &base_url).await?;
            client::pull_model(&http, &base_url, &model).await
        }
        Commands::List => cmd_list(&http, &base_url).await,
        Commands::Ps => cmd_ps(&http, &base_url).await,
        Commands::Show { model } => cmd_show(&http, &base_url, &model).await,
        Commands::Create { name, file } => cmd_create(&http, &base_url, &name, &file).await,
        Commands::Import {
            path,
            name,
            mmproj,
            copy,
        } => cmd_import(&http, &base_url, &path, name, mmproj, copy).await,
        Commands::Stop { model: _ } => cmd_stop(&http, &base_url).await,
        Commands::Rm { model } => cmd_rm(&http, &base_url, &model).await,
        Commands::Engine { action } => cmd_engine(&http, &base_url, action).await,
    }
}

async fn cmd_serve(host: Option<String>, port: Option<u16>) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,case_server=info,case_core=info")),
        )
        .init();

    let ctx = CaseContext::new().context("Failed to initialize Case context")?;
    let cfg = ctx.config();

    let bind_host = host.unwrap_or(cfg.host);
    let bind_port = port.unwrap_or(cfg.port);
    let normalized_host = if bind_host.trim().eq_ignore_ascii_case("localhost") {
        "127.0.0.1".to_string()
    } else {
        bind_host
            .trim()
            .trim_matches(|c| c == '[' || c == ']')
            .to_string()
    };
    let ip: IpAddr = normalized_host
        .parse()
        .with_context(|| format!("Invalid bind host IP '{}'", bind_host))?;
    let addr = SocketAddr::new(ip, bind_port);
    let api_key = case_server::resolve_server_api_key(addr)?;

    let shutdown = CancellationToken::new();
    let shutdown_signal = shutdown.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            eprintln!("\nShutting down Case daemon...");
            shutdown_signal.cancel();
        }
    });

    println!(
        "Case daemon v{} starting on http://{}",
        env!("CARGO_PKG_VERSION"),
        addr
    );
    println!("  OpenAI API:  http://{}/v1", addr);
    println!("  Ollama API:  http://{}/api", addr);
    if api_key.is_some() {
        println!("  API Auth:    enabled (CASE_API_KEY)");
    }
    println!("  Press Ctrl+C to stop.");

    case_server::start_server(ctx, addr, shutdown).await
}

async fn cmd_list(http: &Client, base_url: &str) -> Result<()> {
    client::check_daemon(http, base_url).await?;
    let url = format!("{}/internal/models", base_url.trim_end_matches('/'));
    let resp = http.get(&url).send().await?;
    if !resp.status().is_success() {
        return Err(client::extract_error(resp).await);
    }
    let body: Value = resp.json().await?;
    let models = body
        .get("models")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let presets = body
        .get("presets")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    if models.is_empty() && presets.is_empty() {
        println!("No models installed yet. Pull one with `case pull qwen3:4b` or import a local file with `case import <path.gguf>`.");
        return Ok(());
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["NAME", "TYPE", "QUANT", "SIZE", "CONTEXT", "CAPABILITIES"]);

    for m in &models {
        let id = m.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let quant = m
            .get("quantization")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let size = m
            .get("file_size_bytes")
            .and_then(|v| v.as_u64())
            .map(client::format_bytes)
            .unwrap_or_else(|| "-".to_string());
        let ctx = m
            .get("context_length")
            .and_then(|v| v.as_u64())
            .map(|c| c.to_string())
            .unwrap_or_else(|| "-".to_string());
        let caps = m
            .get("capabilities")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        table.add_row(vec![id, "model", quant, &size, &ctx, &caps]);
    }

    for p in &presets {
        let id = p.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let base = p
            .get("base_model_id")
            .and_then(|v| v.as_str())
            .unwrap_or("-");
        let base_label = format!("preset ({})", base);
        table.add_row(vec![id, &base_label, "-", "-", "-", "custom"]);
    }

    println!("{}", table);
    Ok(())
}

async fn cmd_ps(http: &Client, base_url: &str) -> Result<()> {
    client::check_daemon(http, base_url).await?;
    let url = format!("{}/api/ps", base_url.trim_end_matches('/'));
    let resp = http.get(&url).send().await?;
    if !resp.status().is_success() {
        return Err(client::extract_error(resp).await);
    }
    let body: Value = resp.json().await?;
    let models = body
        .get("models")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    if models.is_empty() {
        println!("No model is currently loaded.");
        return Ok(());
    }

    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL_CONDENSED)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["NAME", "SIZE", "BACKEND", "CONTEXT", "UNTIL"]);

    for m in &models {
        let name = m.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let size = m
            .get("size")
            .and_then(|v| v.as_u64())
            .map(client::format_bytes)
            .unwrap_or_else(|| "-".to_string());
        let backend = m
            .get("backend")
            .and_then(|v| v.as_str())
            .unwrap_or("auto");
        let ctx = m
            .get("context_length")
            .and_then(|v| v.as_u64())
            .map(|c| c.to_string())
            .unwrap_or_else(|| "-".to_string());
        let until = m
            .get("expires_at")
            .and_then(|v| v.as_str())
            .map(format_expiry)
            .unwrap_or_else(|| "-".to_string());
        table.add_row(vec![name, &size, backend, &ctx, &until]);
    }

    println!("{}", table);
    Ok(())
}

fn format_expiry(expires_at: &str) -> String {
    if expires_at == "never" {
        return "Forever".to_string();
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(expires_at) {
        let secs = (dt.with_timezone(&chrono::Utc) - chrono::Utc::now()).num_seconds();
        if secs <= 0 {
            return "Expiring".to_string();
        }
        let mins = secs / 60;
        let rem = secs % 60;
        if mins > 0 {
            return format!("{}m {}s from now", mins, rem);
        }
        return format!("{}s from now", rem);
    }
    expires_at.to_string()
}

async fn cmd_show(http: &Client, base_url: &str, model: &str) -> Result<()> {
    client::check_daemon(http, base_url).await?;
    let url = format!("{}/api/show", base_url.trim_end_matches('/'));
    let resp = http
        .post(&url)
        .json(&json!({ "name": model }))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(client::extract_error(resp).await);
    }
    let body: Value = resp.json().await?;

    println!("Model: {}", model);
    if let Some(d) = body.get("details") {
        let fam = d.get("family").and_then(|v| v.as_str()).unwrap_or("-");
        let ps = d
            .get("parameter_size")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("-");
        let q = d
            .get("quantization_level")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("-");
        let parent = d
            .get("parent_model")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        println!("  Architecture:  {}", fam);
        println!("  Parameters:    {}", ps);
        println!("  Quantization:  {}", q);
        if !parent.is_empty() {
            println!("  Base Model:    {}", parent);
        }
    }
    if let Some(info) = body.get("model_info") {
        if let Some(ctx) = info.get("context_length").and_then(|v| v.as_u64()) {
            println!("  Context Len:   {}", ctx);
        }
        if let Some(sz) = info.get("file_size_bytes").and_then(|v| v.as_u64()) {
            println!("  File Size:     {}", client::format_bytes(sz));
        }
        if let Some(fp) = info.get("file_path").and_then(|v| v.as_str()) {
            println!("  Path:          {}", fp);
        }
    }
    if let Some(caps) = body.get("capabilities").and_then(|v| v.as_array()) {
        let joined: Vec<&str> = caps.iter().filter_map(|v| v.as_str()).collect();
        if !joined.is_empty() {
            println!("  Capabilities:  {}", joined.join(", "));
        }
    }
    if let Some(sys) = body
        .get("system")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        println!("\nSystem Prompt:\n  {}", sys);
    }
    if let Some(params) = body
        .get("parameters")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        println!("\nParameters:");
        for line in params.lines() {
            println!("  {}", line);
        }
    }
    if let Some(mf) = body
        .get("modelfile")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
    {
        println!("\nModelfile:\n{}", mf);
    }
    Ok(())
}

async fn cmd_create(http: &Client, base_url: &str, name: &str, file: &PathBuf) -> Result<()> {
    client::check_daemon(http, base_url).await?;
    let modelfile = std::fs::read_to_string(file)
        .with_context(|| format!("Could not read Modelfile at '{}'", file.display()))?;

    let url = format!("{}/api/create", base_url.trim_end_matches('/'));
    let resp = http
        .post(&url)
        .json(&json!({
            "name": name,
            "modelfile": modelfile,
            "stream": false,
        }))
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(client::extract_error(resp).await);
    }

    println!("Created custom model preset '{}'.", name);
    Ok(())
}

async fn cmd_import(
    http: &Client,
    base_url: &str,
    path: &PathBuf,
    name: Option<String>,
    mmproj: Option<PathBuf>,
    copy: bool,
) -> Result<()> {
    client::check_daemon(http, base_url).await?;
    let abs_path = std::fs::canonicalize(path)
        .with_context(|| format!("Model file not found: '{}'", path.display()))?;
    let abs_mmproj = match mmproj {
        Some(p) => Some(
            std::fs::canonicalize(&p)
                .with_context(|| format!("mmproj file not found: '{}'", p.display()))?
                .to_string_lossy()
                .to_string(),
        ),
        None => None,
    };

    let url = format!("{}/internal/models/import", base_url.trim_end_matches('/'));
    let resp = http
        .post(&url)
        .json(&json!({
            "file_path": abs_path.to_string_lossy(),
            "name": name,
            "mmproj_path": abs_mmproj,
            "copy": copy,
        }))
        .send()
        .await?;

    if !resp.status().is_success() {
        return Err(client::extract_error(resp).await);
    }

    let record: Value = resp.json().await?;
    let id = record.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let quant = record
        .get("quantization")
        .and_then(|v| v.as_str())
        .unwrap_or("unknown");
    let size = record
        .get("file_size_bytes")
        .and_then(|v| v.as_u64())
        .map(client::format_bytes)
        .unwrap_or_default();

    println!("Imported '{}' ({}, {}).", id, quant, size);
    Ok(())
}

async fn cmd_stop(http: &Client, base_url: &str) -> Result<()> {
    client::check_daemon(http, base_url).await?;
    let url = format!("{}/internal/models/unload", base_url.trim_end_matches('/'));
    let resp = http
        .post(&url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(client::extract_error(resp).await);
    }
    let body: Value = resp.json().await?;
    if body
        .get("unloaded")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        println!("Unloaded active model.");
    } else {
        println!("No model was currently loaded.");
    }
    Ok(())
}

async fn cmd_rm(http: &Client, base_url: &str, model: &str) -> Result<()> {
    client::check_daemon(http, base_url).await?;
    let url = format!("{}/api/delete", base_url.trim_end_matches('/'));
    let resp = http
        .delete(&url)
        .json(&json!({ "name": model }))
        .send()
        .await?;
    if !resp.status().is_success() {
        return Err(client::extract_error(resp).await);
    }
    println!("Deleted '{}'.", model);
    Ok(())
}

async fn cmd_engine(http: &Client, base_url: &str, action: EngineAction) -> Result<()> {
    let daemon_online = client::check_daemon(http, base_url).await.is_ok();

    match action {
        EngineAction::Status => {
            let status: Value = if daemon_online {
                let url = format!("{}/internal/engine/status", base_url.trim_end_matches('/'));
                let resp = http.get(&url).send().await?;
                if !resp.status().is_success() {
                    return Err(client::extract_error(resp).await);
                }
                resp.json().await?
            } else {
                let ctx = CaseContext::new()?;
                serde_json::to_value(ctx.engine.status())?
            };

            let mut table = Table::new();
            table
                .load_preset(UTF8_FULL_CONDENSED)
                .set_content_arrangement(ContentArrangement::Dynamic)
                .set_header(vec!["FIELD", "VALUE"]);

            let installed = status
                .get("installed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let status_cell = if installed {
                Cell::new("Installed").fg(Color::Green)
            } else {
                Cell::new("Not installed").fg(Color::Yellow)
            };
            table.add_row(vec![Cell::new("Status"), status_cell]);
            table.add_row(vec![
                "Version",
                status
                    .get("version")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
            ]);
            table.add_row(vec![
                "Active Backend",
                status
                    .get("backend")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
            ]);
            table.add_row(vec![
                "Recommended Backend",
                status
                    .get("recommended_backend")
                    .and_then(|v| v.as_str())
                    .unwrap_or("cpu"),
            ]);
            table.add_row(vec![
                "Binary Path",
                status
                    .get("binary_path")
                    .and_then(|v| v.as_str())
                    .unwrap_or("-"),
            ]);
            if let Some(upd) = status.get("update_available").and_then(|v| v.as_str()) {
                table.add_row(vec!["Update Available", upd]);
            }
            println!("{}", table);
            Ok(())
        }
        EngineAction::Install { force } => {
            install_engine_with_progress(http, base_url, daemon_online, force).await
        }
        EngineAction::Update => {
            install_engine_with_progress(http, base_url, daemon_online, true).await
        }
    }
}

async fn install_engine_with_progress(
    http: &Client,
    base_url: &str,
    daemon_online: bool,
    force: bool,
) -> Result<()> {
    if daemon_online {
        let url = format!("{}/internal/engine/install", base_url.trim_end_matches('/'));
        let resp = http
            .post(&url)
            .json(&json!({ "force": force, "stream": true }))
            .send()
            .await?;
        if !resp.status().is_success() {
            return Err(client::extract_error(resp).await);
        }

        let mut stream = resp.bytes_stream();
        let mut buf = Vec::<u8>::new();
        let mut current_event = String::new();
        let mut pb: Option<ProgressBar> = None;

        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            buf.extend_from_slice(&chunk);
            while let Some(pos) = buf.iter().position(|&b| b == b'\n') {
                let raw: Vec<u8> = buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&raw).trim().to_string();
                if let Some(ev) = line.strip_prefix("event:") {
                    current_event = ev.trim().to_string();
                } else if let Some(data) = line.strip_prefix("data:") {
                    let payload: Value = match serde_json::from_str(data.trim()) {
                        Ok(v) => v,
                        Err(_) => continue,
                    };
                    match current_event.as_str() {
                        "progress" => {
                            let total = payload
                                .get("bytes_total")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0);
                            let done = payload
                                .get("bytes_downloaded")
                                .and_then(|v| v.as_u64())
                                .unwrap_or(0);
                            let msg = payload
                                .get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Installing engine...");
                            if total > 0 {
                                let bar = pb.get_or_insert_with(|| {
                                    let b = ProgressBar::new(total);
                                    b.set_style(
                                        ProgressStyle::with_template(
                                            "{msg} [{bar:32.cyan/blue}] {percent:>3}% {bytes}/{total_bytes} ({bytes_per_sec})",
                                        )
                                        .unwrap_or_else(|_| ProgressStyle::default_bar())
                                        .progress_chars("=> "),
                                    );
                                    b
                                });
                                bar.set_length(total);
                                bar.set_message(msg.to_string());
                                bar.set_position(done.min(total));
                            } else {
                                if let Some(bar) = pb.take() {
                                    bar.finish_and_clear();
                                }
                                println!("{}", msg);
                            }
                        }
                        "done" => {
                            if let Some(bar) = pb.take() {
                                bar.finish_and_clear();
                            }
                            let ver = payload
                                .get("version")
                                .and_then(|v| v.as_str())
                                .unwrap_or("unknown");
                            let backend = payload
                                .get("backend")
                                .and_then(|v| v.as_str())
                                .unwrap_or("auto");
                            println!("Engine installed: llama.cpp {} ({})", ver, backend);
                            return Ok(());
                        }
                        "error" => {
                            if let Some(bar) = pb.take() {
                                bar.abandon();
                            }
                            let msg = payload
                                .get("message")
                                .and_then(|v| v.as_str())
                                .unwrap_or("Engine install failed");
                            bail!("{}", msg);
                        }
                        _ => {}
                    }
                }
            }
        }
        return Ok(());
    }

    // Direct local install fallback when daemon is not running.
    let ctx = CaseContext::new()?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<case_core::EngineInstallProgress>();
    let printer = tokio::spawn(async move {
        let mut pb: Option<ProgressBar> = None;
        while let Some(p) = rx.recv().await {
            if p.bytes_total > 0 {
                let bar = pb.get_or_insert_with(|| {
                    let b = ProgressBar::new(p.bytes_total);
                    b.set_style(
                        ProgressStyle::with_template(
                            "{msg} [{bar:32.cyan/blue}] {percent:>3}% {bytes}/{total_bytes} ({bytes_per_sec})",
                        )
                        .unwrap_or_else(|_| ProgressStyle::default_bar())
                        .progress_chars("=> "),
                    );
                    b
                });
                bar.set_length(p.bytes_total);
                bar.set_message(p.message);
                bar.set_position(p.bytes_downloaded.min(p.bytes_total));
            } else {
                if let Some(bar) = pb.take() {
                    bar.finish_and_clear();
                }
                println!("{}", p.message);
            }
        }
        if let Some(bar) = pb.take() {
            bar.finish_and_clear();
        }
    });

    let status = ctx.engine.install(force, Some(tx)).await?;
    let _ = printer.await;
    println!(
        "Engine installed: llama.cpp {} ({})",
        status.version.as_deref().unwrap_or("unknown"),
        status
            .backend
            .map(|b| b.as_str())
            .unwrap_or("auto")
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_all_subcommands() {
        let parsed = Cli::try_parse_from(["case", "serve", "--host", "127.0.0.1", "--port", "11434"])
            .expect("parse serve");
        match parsed.command {
            Commands::Serve { host, port } => {
                assert_eq!(host.as_deref(), Some("127.0.0.1"));
                assert_eq!(port, Some(11434));
            }
            _ => panic!("expected Serve"),
        }

        let parsed = Cli::try_parse_from(["case", "ls"]).expect("parse ls alias");
        assert!(matches!(parsed.command, Commands::List));

        let parsed = Cli::try_parse_from([
            "case",
            "run",
            "qwen3:4b",
            "--verbose",
            "Say",
            "hello",
        ])
        .expect("parse run");
        match parsed.command {
            Commands::Run {
                model,
                prompt,
                verbose,
            } => {
                assert_eq!(model, "qwen3:4b");
                assert_eq!(prompt, vec!["Say", "hello"]);
                assert!(verbose);
            }
            _ => panic!("expected Run"),
        }

        let parsed = Cli::try_parse_from([
            "case",
            "import",
            "model.gguf",
            "--name",
            "custom:q4",
            "--copy",
        ])
        .expect("parse import");
        match parsed.command {
            Commands::Import { name, copy, .. } => {
                assert_eq!(name.as_deref(), Some("custom:q4"));
                assert!(copy);
            }
            _ => panic!("expected Import"),
        }

        let parsed =
            Cli::try_parse_from(["case", "engine", "status"]).expect("parse engine status");
        assert!(matches!(
            parsed.command,
            Commands::Engine {
                action: EngineAction::Status
            }
        ));
    }

    #[test]
    fn format_helpers_work() {
        assert_eq!(client::format_bytes(0), "0 B");
        assert_eq!(client::format_bytes(1024 * 1024), "1.0 MB");
        assert_eq!(client::format_ns(1_500_000_000), "1.50s");
        assert_eq!(format_expiry("never"), "Forever");
    }

    #[test]
    fn format_client_base_url_normalizes_wildcard_and_ipv6() {
        assert_eq!(
            format_client_base_url("0.0.0.0", 11435),
            "http://127.0.0.1:11435"
        );
        assert_eq!(
            format_client_base_url("::", 11435),
            "http://127.0.0.1:11435"
        );
        assert_eq!(
            format_client_base_url("::1", 11435),
            "http://[::1]:11435"
        );
        assert_eq!(
            format_client_base_url("127.0.0.1", 11435),
            "http://127.0.0.1:11435"
        );
        assert_eq!(
            format_client_base_url("localhost", 11435),
            "http://localhost:11435"
        );
    }
}

