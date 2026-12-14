use anyhow::{anyhow, bail, Context, Result};
use futures_util::StreamExt;
use indicatif::{ProgressBar, ProgressStyle};
use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;

/// Format byte counts into human-readable units (B, KB, MB, GB, TB).
pub fn format_bytes(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut size = bytes as f64;
    let mut unit = 0usize;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[unit])
    } else {
        format!("{:.1} {}", size, UNITS[unit])
    }
}

/// Format a duration in nanoseconds (Ollama style) into human-readable text.
pub fn format_ns(ns: u64) -> String {
    if ns >= 1_000_000_000 {
        format!("{:.2}s", ns as f64 / 1_000_000_000.0)
    } else if ns >= 1_000_000 {
        format!("{:.0}ms", ns as f64 / 1_000_000.0)
    } else {
        format!("{}us", ns / 1_000)
    }
}

/// Check if the Case daemon is reachable at `base_url`.
pub async fn check_daemon(client: &Client, base_url: &str) -> Result<Value> {
    let url = format!("{}/api/version", base_url.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .timeout(Duration::from_secs(3))
        .send()
        .await
        .with_context(|| {
            format!(
                "Could not connect to Case daemon at {}. Start it with `case serve` or open the Case desktop app.",
                base_url
            )
        })?;
    if !resp.status().is_success() {
        bail!("Case daemon returned HTTP {}", resp.status());
    }
    Ok(resp.json().await?)
}

/// Extract an error message from a non-2xx HTTP response.
pub async fn extract_error(resp: reqwest::Response) -> anyhow::Error {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if let Ok(val) = serde_json::from_str::<Value>(&text) {
        if let Some(err) = val.get("error").and_then(|v| v.as_str()) {
            return anyhow!("HTTP {}: {}", status.as_u16(), err);
        }
        if let Some(msg) = val
            .get("error")
            .and_then(|v| v.get("message"))
            .and_then(|v| v.as_str())
        {
            return anyhow!("HTTP {}: {}", status.as_u16(), msg);
        }
    }
    if text.trim().is_empty() {
        anyhow!("HTTP {}", status)
    } else {
        anyhow!("HTTP {}: {}", status.as_u16(), text.trim())
    }
}

/// Pull a model via `POST /api/pull` NDJSON stream with an `indicatif` progress bar,
/// speed (MB/s), ETA, and SHA-256 verification status.
pub async fn pull_model(client: &Client, base_url: &str, name: &str) -> Result<()> {
    let url = format!("{}/api/pull", base_url.trim_end_matches('/'));
    let resp = client
        .post(&url)
        .json(&json!({ "name": name, "stream": true }))
        .send()
        .await
        .with_context(|| format!("Failed to reach Case daemon at {}", base_url))?;

    if !resp.status().is_success() {
        return Err(extract_error(resp).await);
    }

    let mut stream = resp.bytes_stream();
    let mut buffer = Vec::new();
    let mut pb: Option<ProgressBar> = None;
    let mut last_status = String::new();

    while let Some(chunk) = stream.next().await {
        let chunk = chunk.context("Stream error while pulling model")?;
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
                if let Some(bar) = pb.take() {
                    bar.abandon();
                }
                bail!("Pull failed: {}", err);
            }

            let status = val
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let total = val.get("total").and_then(|v| v.as_u64()).unwrap_or(0);
            let completed = val.get("completed").and_then(|v| v.as_u64()).unwrap_or(0);
            let digest = val.get("digest").and_then(|v| v.as_str()).unwrap_or("");

            if total > 0 && status.to_lowercase().contains("pull") {
                let bar = pb.get_or_insert_with(|| {
                    let b = ProgressBar::new(total);
                    b.set_style(
                        ProgressStyle::with_template(
                            "{msg:<24} [{bar:32.cyan/blue}] {percent:>3}% {bytes}/{total_bytes} ({bytes_per_sec}, ETA {eta})",
                        )
                        .unwrap_or_else(|_| ProgressStyle::default_bar())
                        .progress_chars("=> "),
                    );
                    b
                });
                if bar.length() != Some(total) {
                    bar.set_length(total);
                }
                let label = if digest.is_empty() {
                    status.clone()
                } else {
                    let short = if digest.len() > 19 {
                        &digest[..19]
                    } else {
                        digest
                    };
                    format!("pulling {}", short)
                };
                bar.set_message(label);
                bar.set_position(completed.min(total));
            } else {
                if let Some(bar) = pb.take() {
                    bar.finish_and_clear();
                }
                if !status.is_empty() && status != last_status {
                    println!("{}", status);
                    last_status = status;
                }
            }
        }
    }

    if let Some(bar) = pb.take() {
        bar.finish();
    }

    Ok(())
}

/// Check whether `model` is already installed on the daemon via `GET /api/tags`.
pub async fn is_model_installed(client: &Client, base_url: &str, model: &str) -> Result<bool> {
    let url = format!("{}/api/tags", base_url.trim_end_matches('/'));
    let resp = client.get(&url).send().await?;
    if !resp.status().is_success() {
        return Err(extract_error(resp).await);
    }
    let body: Value = resp.json().await?;
    let target = model.to_lowercase();
    if let Some(models) = body.get("models").and_then(|v| v.as_array()) {
        for m in models {
            let name = m
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            let model_field = m
                .get("model")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_lowercase();
            if name == target
                || model_field == target
                || format!("{}:latest", target) == name
                || name.strip_suffix(":latest") == Some(target.as_str())
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
