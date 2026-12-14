pub mod error;
pub mod proxy;
pub mod routes;

use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{header, HeaderName, HeaderValue, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use case_core::CaseContext;
use serde_json::json;
use std::net::SocketAddr;
use std::sync::Arc;
use tokio_util::sync::CancellationToken;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::trace::TraceLayer;

#[derive(Clone)]
pub struct AppState {
    pub ctx: Arc<CaseContext>,
    pub http: reqwest::Client,
}

impl AppState {
    pub fn new(ctx: Arc<CaseContext>) -> Self {
        let http = reqwest::Client::builder()
            .pool_idle_timeout(std::time::Duration::from_secs(90))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self { ctx, http }
    }
}

/// Read an optional API key from `CASE_API_KEY` (empty/whitespace values are treated as unset).
pub fn env_api_key() -> Option<String> {
    std::env::var("CASE_API_KEY")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Validate that non-loopback binds (e.g. `0.0.0.0`, `::`, LAN IPs) have a non-empty API key.
pub fn validate_bind_addr_auth(addr: SocketAddr, api_key: Option<&str>) -> anyhow::Result<()> {
    let has_key = api_key.map(|s| !s.trim().is_empty()).unwrap_or(false);
    if !addr.ip().is_loopback() && !has_key {
        anyhow::bail!(
            "Refusing to bind non-loopback address {} without CASE_API_KEY set. Set CASE_API_KEY=<secret> to protect API access when exposing Case beyond localhost.",
            addr
        );
    }
    Ok(())
}

/// Resolve `CASE_API_KEY` from the environment and enforce non-loopback bind authentication.
pub fn resolve_server_api_key(addr: SocketAddr) -> anyhow::Result<Option<String>> {
    let key = env_api_key();
    validate_bind_addr_auth(addr, key.as_deref())?;
    Ok(key)
}

pub(crate) fn is_allowed_origin(origin: &str) -> bool {
    if origin.contains('?') || origin.contains('#') || origin.matches('/').count() > 2 {
        return false;
    }
    let Ok(url) = url::Url::parse(origin) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if url.path() != "" && url.path() != "/" {
        return false;
    }
    matches!(
        (url.scheme(), url.host_str()),
        (
            "http" | "https",
            Some("localhost" | "127.0.0.1" | "[::1]" | "tauri.localhost")
        ) | ("tauri", Some("localhost"))
    )
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn extract_request_api_key(req: &Request) -> Option<&str> {
    if let Some(auth) = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    {
        let trimmed = auth.trim();
        if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
            let token = trimmed[7..].trim();
            if !token.is_empty() {
                return Some(token);
            }
        }
    }
    req.headers()
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

async fn csrf_origin_guard_middleware(req: Request, next: Next) -> Response {
    let is_mutating = matches!(
        *req.method(),
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    );
    if is_mutating && req.uri().path().starts_with("/internal/") {
        if let Some(origin_val) = req.headers().get(header::ORIGIN) {
            let allowed = origin_val.to_str().map(is_allowed_origin).unwrap_or(false);
            if !allowed {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "Forbidden: disallowed Origin header" })),
                )
                    .into_response();
            }

            let is_json = req
                .headers()
                .get(header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|ct| {
                    ct.trim()
                        .to_ascii_lowercase()
                        .starts_with("application/json")
                })
                .unwrap_or(false);
            if !is_json {
                return (
                    StatusCode::UNSUPPORTED_MEDIA_TYPE,
                    Json(json!({ "error": "Unsupported Media Type: expected application/json" })),
                )
                    .into_response();
            }
        } else if let Some(sec_fetch_site) = req
            .headers()
            .get("sec-fetch-site")
            .and_then(|v| v.to_str().ok())
        {
            if sec_fetch_site.trim().eq_ignore_ascii_case("cross-site") {
                return (
                    StatusCode::FORBIDDEN,
                    Json(json!({ "error": "Forbidden: cross-site request rejected" })),
                )
                    .into_response();
            }
        }
    }

    next.run(req).await
}

async fn api_key_auth_middleware(
    expected_key: Option<Arc<String>>,
    req: Request,
    next: Next,
) -> Response {
    let Some(expected) = expected_key else {
        return next.run(req).await;
    };
    if req.method() == Method::OPTIONS {
        return next.run(req).await;
    }
    let valid = extract_request_api_key(&req)
        .map(|provided| constant_time_eq(provided.as_bytes(), expected.as_bytes()))
        .unwrap_or(false);
    if !valid {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "Unauthorized: missing or invalid API key" })),
        )
            .into_response();
    }
    next.run(req).await
}

/// Build the full Case Axum HTTP router (`/v1/*`, `/api/*`, `/internal/*`)
/// with localhost & Tauri CORS middleware and optional `CASE_API_KEY` auth.
pub fn build_router(ctx: Arc<CaseContext>) -> Router {
    build_router_with_auth(ctx, env_api_key())
}

/// Build the full Case Axum HTTP router with an explicit optional API key.
pub fn build_router_with_auth(ctx: Arc<CaseContext>, api_key: Option<String>) -> Router {
    let state = AppState::new(ctx);
    let expected_key = api_key
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .map(Arc::new);

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin: &HeaderValue, _| {
            origin.to_str().map(is_allowed_origin).unwrap_or(false)
        }))
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
            Method::OPTIONS,
        ])
        .allow_headers([
            header::CONTENT_TYPE,
            header::AUTHORIZATION,
            HeaderName::from_static("x-api-key"),
            header::ACCEPT,
            header::ORIGIN,
            header::CACHE_CONTROL,
        ])
        .allow_credentials(false);

    Router::new()
        .route("/", get(root_health))
        .merge(routes::openai::router())
        .merge(routes::ollama::router())
        .merge(routes::internal::router())
        // 64 MB body limit so high-resolution base64 vision attachments pass through cleanly.
        .layer(DefaultBodyLimit::max(64 * 1024 * 1024))
        .layer(middleware::from_fn(csrf_origin_guard_middleware))
        .layer(middleware::from_fn(move |req, next| {
            api_key_auth_middleware(expected_key.clone(), req, next)
        }))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

async fn root_health() -> Json<serde_json::Value> {
    Json(json!({
        "name": "Case",
        "status": "ok",
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

/// Bind and serve the Case HTTP daemon until `shutdown` is cancelled.
pub async fn start_server(
    ctx: Arc<CaseContext>,
    addr: SocketAddr,
    shutdown: CancellationToken,
) -> anyhow::Result<()> {
    let api_key = resolve_server_api_key(addr)?;
    if !addr.ip().is_loopback() {
        tracing::warn!(
            "Case daemon binding non-loopback address {} with API key authentication enabled",
            addr
        );
    }

    let router = build_router_with_auth(ctx.clone(), api_key);
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tracing::info!("Case daemon listening on http://{}", listener.local_addr()?);

    axum::serve(listener, router)
        .with_graceful_shutdown(async move {
            shutdown.cancelled().await;
            tracing::info!("Shutdown signal received; stopping Case HTTP daemon");
        })
        .await?;

    ctx.shutdown().await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_allowed_origin_boundaries() {
        assert!(is_allowed_origin("http://localhost"));
        assert!(is_allowed_origin("http://localhost:1420"));
        assert!(is_allowed_origin("https://localhost:3000"));
        assert!(is_allowed_origin("http://127.0.0.1:1420"));
        assert!(is_allowed_origin("https://127.0.0.1"));
        assert!(is_allowed_origin("http://[::1]:1420"));
        assert!(is_allowed_origin("tauri://localhost"));
        assert!(is_allowed_origin("http://tauri.localhost"));
        assert!(is_allowed_origin("https://tauri.localhost"));

        assert!(!is_allowed_origin("http://localhost.evil.com"));
        assert!(!is_allowed_origin("https://127.0.0.1.nip.io"));
        assert!(!is_allowed_origin("http://tauri.localhost.evil.com"));
        assert!(!is_allowed_origin("http://localhost@evil.com"));
        assert!(!is_allowed_origin("tauri://evil.com"));
        assert!(!is_allowed_origin("http://localhost:1420/path"));
        assert!(!is_allowed_origin("https://untrusted.example.com"));
        assert!(!is_allowed_origin("null"));
    }

    #[test]
    fn test_validate_bind_addr_auth() {
        let non_loopback: SocketAddr = "0.0.0.0:11435".parse().unwrap();
        let loopback: SocketAddr = "127.0.0.1:11435".parse().unwrap();

        assert!(validate_bind_addr_auth(non_loopback, None).is_err());
        assert!(validate_bind_addr_auth(non_loopback, Some("   ")).is_err());
        assert!(validate_bind_addr_auth(non_loopback, Some("secret")).is_ok());
        assert!(validate_bind_addr_auth(loopback, None).is_ok());
    }
}
