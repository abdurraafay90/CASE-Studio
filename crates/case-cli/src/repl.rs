use crate::client::{check_daemon, extract_error, format_ns, is_model_installed, pull_model};
use anyhow::{bail, Context, Result};
use futures_util::StreamExt;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::io::{self, BufRead, IsTerminal, Read, Write};
use std::time::Instant;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatMessage {
    role: String,
    content: String,
}

#[derive(Debug, Default)]
struct TurnTelemetry {
    total_duration_ns: u64,
    load_duration_ns: u64,
    prompt_eval_count: u64,
    prompt_eval_duration_ns: u64,
    eval_count: u64,
    eval_duration_ns: u64,
    ttft_ms: Option<u64>,
}

/// Entry point for `case run <model> [prompt]`.
pub async fn run_command(
    client: &Client,
    base_url: &str,
    model: &str,
    initial_prompt: Option<String>,
    mut verbose: bool,
) -> Result<()> {
    check_daemon(client, base_url).await?;

    // Auto-pull if the model is not yet installed.
    if !is_model_installed(client, base_url, model).await? {
        eprintln!("Model '{}' not found locally. Pulling...", model);
        pull_model(client, base_url, model).await?;
    }

    // Check piped stdin.
    let piped_input = if !io::stdin().is_terminal() {
        let mut buf = String::new();
        io::stdin().read_to_string(&mut buf)?;
        let trimmed = buf.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    } else {
        None
    };

    // Single-shot mode if either a CLI prompt argument or piped stdin was supplied.
    let single_shot = match (initial_prompt, piped_input) {
        (Some(p), Some(stdin)) => Some(format!("{}\n\n{}", p, stdin)),
        (Some(p), None) => Some(p),
        (None, Some(stdin)) => Some(stdin),
        (None, None) => None,
    };

    let mut messages: Vec<ChatMessage> = Vec::new();
    let mut system_prompt: Option<String> = None;
    let mut options: Map<String, Value> = Map::new();

    if let Some(prompt) = single_shot {
        messages.push(ChatMessage {
            role: "user".to_string(),
            content: prompt,
        });
        let (_reply, stats) = stream_chat_turn(
            client,
            base_url,
            model,
            &messages,
            system_prompt.as_deref(),
            &options,
        )
        .await?;
        if verbose {
            print_telemetry(&stats);
        }
        return Ok(());
    }

    // Interactive REPL mode.
    eprintln!(
        "\x1b[2mCase REPL ({}) — type /help for commands, /bye to exit, \"\"\" for multiline\x1b[0m",
        model
    );

    let stdin = io::stdin();
    let mut reader = stdin.lock();

    loop {
        let input = match read_repl_input(&mut reader)? {
            Some(s) => s,
            None => break, // EOF
        };
        let trimmed = input.trim();
        if trimmed.is_empty() {
            continue;
        }

        if trimmed.starts_with('/') {
            match handle_slash_command(
                trimmed,
                client,
                base_url,
                model,
                &mut messages,
                &mut system_prompt,
                &mut options,
                &mut verbose,
            )
            .await?
            {
                SlashAction::Continue => continue,
                SlashAction::Exit => break,
            }
        }

        messages.push(ChatMessage {
            role: "user".to_string(),
            content: input,
        });

        match stream_chat_turn(
            client,
            base_url,
            model,
            &messages,
            system_prompt.as_deref(),
            &options,
        )
        .await
        {
            Ok((reply, stats)) => {
                if !reply.is_empty() {
                    messages.push(ChatMessage {
                        role: "assistant".to_string(),
                        content: reply,
                    });
                }
                if verbose {
                    print_telemetry(&stats);
                }
            }
            Err(e) => {
                eprintln!("\n\x1b[31mError: {}\x1b[0m", e);
                // Remove the failed user turn so the user can retry cleanly.
                messages.pop();
            }
        }
    }

    Ok(())
}

enum SlashAction {
    Continue,
    Exit,
}

#[allow(clippy::too_many_arguments)]
async fn handle_slash_command(
    line: &str,
    client: &Client,
    base_url: &str,
    model: &str,
    messages: &mut Vec<ChatMessage>,
    system_prompt: &mut Option<String>,
    options: &mut Map<String, Value>,
    verbose: &mut bool,
) -> Result<SlashAction> {
    let mut parts = line.splitn(2, char::is_whitespace);
    let cmd = parts.next().unwrap_or("");
    let rest = parts.next().unwrap_or("").trim();

    match cmd {
        "/bye" | "/exit" | "/quit" => return Ok(SlashAction::Exit),
        "/clear" => {
            messages.clear();
            eprintln!("Cleared session context.");
        }
        "/verbose" => {
            *verbose = !*verbose;
            eprintln!(
                "Verbose telemetry: {}",
                if *verbose { "on" } else { "off" }
            );
        }
        "/info" | "/show" => {
            show_model_brief(client, base_url, model).await?;
        }
        "/set" => {
            let mut sub = rest.splitn(2, char::is_whitespace);
            let target = sub.next().unwrap_or("");
            let val_str = sub.next().unwrap_or("").trim();
            match target {
                "verbose" => {
                    *verbose = true;
                    eprintln!("Verbose telemetry: on");
                }
                "quiet" => {
                    *verbose = false;
                    eprintln!("Verbose telemetry: off");
                }
                "system" => {
                    if val_str.is_empty() {
                        *system_prompt = None;
                        eprintln!("Cleared session system prompt.");
                    } else {
                        *system_prompt = Some(val_str.to_string());
                        eprintln!("Set system prompt.");
                    }
                }
                "parameter" => {
                    let mut kv = val_str.splitn(2, char::is_whitespace);
                    let key = kv.next().unwrap_or("").trim();
                    let raw = kv.next().unwrap_or("").trim();
                    if key.is_empty() || raw.is_empty() {
                        eprintln!("Usage: /set parameter <name> <value>");
                    } else {
                        let parsed = parse_param_value(raw);
                        options.insert(key.to_string(), parsed.clone());
                        eprintln!("Set parameter {} = {}", key, parsed);
                    }
                }
                _ => {
                    eprintln!(
                        "Usage: /set parameter <name> <value> | /set system <prompt> | /set verbose | /set quiet"
                    );
                }
            }
        }
        "/help" | "/?" => {
            eprintln!("Available commands:");
            eprintln!("  /bye                          Exit the session");
            eprintln!("  /clear                        Clear conversation history");
            eprintln!("  /info                         Show model details");
            eprintln!("  /verbose                      Toggle response telemetry");
            eprintln!("  /set parameter <k> <v>        Set a generation parameter (e.g. temperature 0.2)");
            eprintln!("  /set system <prompt>          Set a session system prompt");
            eprintln!("  \"\"\"                           Begin/end multi-line input");
        }
        _ => {
            eprintln!("Unknown command '{}'. Type /help for available commands.", cmd);
        }
    }

    Ok(SlashAction::Continue)
}

fn parse_param_value(raw: &str) -> Value {
    if raw.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if raw.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    if let Ok(i) = raw.parse::<i64>() {
        return Value::Number(i.into());
    }
    if let Ok(f) = raw.parse::<f64>() {
        if let Some(n) = serde_json::Number::from_f64(f) {
            return Value::Number(n);
        }
    }
    Value::String(raw.to_string())
}

async fn show_model_brief(client: &Client, base_url: &str, model: &str) -> Result<()> {
    let url = format!("{}/api/show", base_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .json(&json!({ "name": model }))
        .send()
        .await?;
    if !resp.status().is_success() {
        eprintln!("Could not fetch model info: {}", extract_error(resp).await);
        return Ok(());
    }
    let val: Value = resp.json().await?;
    let details = val.get("details");
    eprintln!("Model: {}", model);
    if let Some(d) = details {
        if let Some(fam) = d.get("family").and_then(|v| v.as_str()) {
            eprintln!("  Architecture: {}", fam);
        }
        if let Some(ps) = d.get("parameter_size").and_then(|v| v.as_str()) {
            eprintln!("  Parameters:   {}", ps);
        }
        if let Some(q) = d.get("quantization_level").and_then(|v| v.as_str()) {
            eprintln!("  Quantization: {}", q);
        }
    }
    if let Some(sys) = val.get("system").and_then(|v| v.as_str()) {
        if !sys.is_empty() {
            eprintln!("  System:       {}", sys);
        }
    }
    if let Some(params) = val.get("parameters").and_then(|v| v.as_str()) {
        if !params.is_empty() {
            eprintln!("  Parameters:\n{}", params);
        }
    }
    Ok(())
}

/// Read a prompt from stdin supporting multiline `""" ... """` blocks.
fn read_repl_input<R: BufRead>(reader: &mut R) -> Result<Option<String>> {
    print!(">>> ");
    io::stdout().flush()?;

    let mut line = String::new();
    let n = reader.read_line(&mut line)?;
    if n == 0 {
        return Ok(None);
    }

    let trimmed_start = line.trim_start();
    if let Some(after_open) = trimmed_start.strip_prefix("\"\"\"") {
        // Check if closing """ is on the same line (e.g. """hello""")
        let after_open_trimmed = after_open.trim_end_matches(['\r', '\n']);
        if let Some(body) = after_open_trimmed.strip_suffix("\"\"\"") {
            return Ok(Some(body.to_string()));
        }

        let mut buf = String::new();
        if !after_open_trimmed.is_empty() {
            buf.push_str(after_open_trimmed);
            buf.push('\n');
        }

        loop {
            print!("... ");
            io::stdout().flush()?;
            let mut next = String::new();
            let read = reader.read_line(&mut next)?;
            if read == 0 {
                break;
            }
            let next_clean = next.trim_end_matches(['\r', '\n']);
            if let Some(before_close) = next_clean.strip_suffix("\"\"\"") {
                if !before_close.is_empty() {
                    buf.push_str(before_close);
                }
                break;
            }
            buf.push_str(next_clean);
            buf.push('\n');
        }

        return Ok(Some(buf.trim_end_matches('\n').to_string()));
    }

    Ok(Some(line.trim_end_matches(['\r', '\n']).to_string()))
}

async fn stream_chat_turn(
    client: &Client,
    base_url: &str,
    model: &str,
    messages: &[ChatMessage],
    system_prompt: Option<&str>,
    options: &Map<String, Value>,
) -> Result<(String, TurnTelemetry)> {
    let url = format!("{}/api/chat", base_url.trim_end_matches('/'));

    let mut wire_messages: Vec<Value> = Vec::with_capacity(messages.len() + 1);
    if let Some(sys) = system_prompt {
        if !sys.is_empty() {
            wire_messages.push(json!({ "role": "system", "content": sys }));
        }
    }
    for m in messages {
        wire_messages.push(json!({ "role": m.role, "content": m.content }));
    }

    let mut payload = json!({
        "model": model,
        "messages": wire_messages,
        "stream": true,
    });
    if !options.is_empty() {
        payload
            .as_object_mut()
            .unwrap()
            .insert("options".to_string(), Value::Object(options.clone()));
    }

    let started = Instant::now();
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .with_context(|| format!("Failed to send chat request to {}", url))?;

    if !resp.status().is_success() {
        return Err(extract_error(resp).await);
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = Vec::new();
    let mut full_content = String::new();
    let mut in_thinking = false;
    let mut stats = TurnTelemetry::default();
    let mut stdout = io::stdout();

    let ctrl_c = tokio::signal::ctrl_c();
    tokio::pin!(ctrl_c);

    loop {
        let next_chunk = tokio::select! {
            _ = &mut ctrl_c => {
                if in_thinking {
                    let _ = write!(stdout, "\x1b[0m");
                }
                let _ = writeln!(stdout, "\n\x1b[2m[interrupted]\x1b[0m");
                let _ = stdout.flush();
                return Ok((full_content, stats));
            }
            item = stream.next() => item,
        };

        let Some(chunk) = next_chunk else {
            break;
        };
        let chunk = chunk.context("Error reading chat stream")?;
        buffer.extend_from_slice(&chunk);

        while let Some(pos) = buffer.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = buffer.drain(..=pos).collect();
            let line = String::from_utf8_lossy(&line_bytes).trim().to_string();
            if line.is_empty() {
                continue;
            }
            let val: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };

            if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
                if in_thinking {
                    let _ = write!(stdout, "\x1b[0m");
                }
                let _ = stdout.flush();
                bail!("{}", err);
            }

            if let Some(msg) = val.get("message") {
                if let Some(think) = msg.get("thinking").and_then(|v| v.as_str()) {
                    if !think.is_empty() {
                        if stats.ttft_ms.is_none() {
                            stats.ttft_ms = Some(started.elapsed().as_millis() as u64);
                        }
                        if !in_thinking {
                            in_thinking = true;
                            writeln!(stdout, "\x1b[2mThinking...")?;
                        }
                        write!(stdout, "{}", think)?;
                        stdout.flush()?;
                    }
                }
                if let Some(content) = msg.get("content").and_then(|v| v.as_str()) {
                    if !content.is_empty() {
                        if stats.ttft_ms.is_none() {
                            stats.ttft_ms = Some(started.elapsed().as_millis() as u64);
                        }
                        if in_thinking {
                            in_thinking = false;
                            write!(stdout, "\n...done thinking.\x1b[0m\n\n")?;
                        }
                        write!(stdout, "{}", content)?;
                        stdout.flush()?;
                        full_content.push_str(content);
                    }
                }
            }

            if val.get("done").and_then(|v| v.as_bool()).unwrap_or(false) {
                stats.total_duration_ns = val
                    .get("total_duration")
                    .and_then(|v| v.as_u64())
                    .unwrap_or_else(|| started.elapsed().as_nanos() as u64);
                stats.load_duration_ns = val
                    .get("load_duration")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                stats.prompt_eval_count = val
                    .get("prompt_eval_count")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                stats.prompt_eval_duration_ns = val
                    .get("prompt_eval_duration")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                stats.eval_count = val.get("eval_count").and_then(|v| v.as_u64()).unwrap_or(0);
                stats.eval_duration_ns = val
                    .get("eval_duration")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
            }
        }
    }

    if in_thinking {
        write!(stdout, "\x1b[0m")?;
    }
    writeln!(stdout)?;
    stdout.flush()?;

    Ok((full_content, stats))
}

fn print_telemetry(stats: &TurnTelemetry) {
    eprintln!("\x1b[2m");
    eprintln!("total duration:       {}", format_ns(stats.total_duration_ns));
    if stats.load_duration_ns > 0 {
        eprintln!("load duration:        {}", format_ns(stats.load_duration_ns));
    }
    if let Some(ttft) = stats.ttft_ms {
        eprintln!("time to first token:  {}ms", ttft);
    }
    if stats.prompt_eval_count > 0 {
        eprintln!("prompt eval count:    {} token(s)", stats.prompt_eval_count);
    }
    if stats.eval_count > 0 {
        eprintln!("eval count:           {} token(s)", stats.eval_count);
        if stats.eval_duration_ns > 0 {
            let secs = stats.eval_duration_ns as f64 / 1_000_000_000.0;
            let tps = stats.eval_count as f64 / secs;
            eprintln!("eval rate:            {:.2} tokens/s", tps);
        }
    }
    eprintln!("\x1b[0m");
}
