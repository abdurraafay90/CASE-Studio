#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use case_core::CaseContext;
use serde::Serialize;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};
use tokio_util::sync::CancellationToken;
use tracing::{error, info, warn};

const TRAY_ID: &str = "case-tray";

struct AppState {
    daemon_url: String,
    embedded_daemon: bool,
    ctx: Option<Arc<CaseContext>>,
    shutdown: CancellationToken,
    minimize_to_tray: AtomicBool,
    tray_status_item: Mutex<Option<MenuItem<tauri::Wry>>>,
}

#[derive(Debug, Clone, Serialize)]
struct AppInfo {
    daemon_url: String,
    embedded_daemon: bool,
    version: String,
    minimize_to_tray: bool,
}

async fn probe_existing_daemon(base_url: &str) -> bool {
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_millis(600))
        .build()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    let url = format!("{}/api/version", base_url.trim_end_matches('/'));
    match client.get(&url).send().await {
        Ok(resp) => resp.status().is_success(),
        Err(_) => false,
    }
}

async fn perform_clean_shutdown(state: &AppState) {
    state.shutdown.cancel();
    if let Some(ctx) = &state.ctx {
        ctx.shutdown().await;
    }
}

async fn unload_active_model_via_state(state: &AppState) {
    if let Some(ctx) = &state.ctx {
        if let Err(err) = ctx.unload_model().await {
            warn!("failed to unload model in-process: {err}");
        }
        return;
    }
    let client = reqwest::Client::new();
    let url = format!("{}/internal/models/unload", state.daemon_url);
    if let Err(err) = client.post(&url).send().await {
        warn!("failed to request daemon model unload: {err}");
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

#[tauri::command]
fn get_daemon_url(state: State<'_, AppState>) -> String {
    state.daemon_url.clone()
}

#[tauri::command]
fn get_app_info(state: State<'_, AppState>) -> AppInfo {
    AppInfo {
        daemon_url: state.daemon_url.clone(),
        embedded_daemon: state.embedded_daemon,
        version: env!("CARGO_PKG_VERSION").to_string(),
        minimize_to_tray: state.minimize_to_tray.load(Ordering::Relaxed),
    }
}

#[tauri::command]
fn set_minimize_to_tray(enabled: bool, state: State<'_, AppState>) {
    state.minimize_to_tray.store(enabled, Ordering::Relaxed);
    if let Some(ctx) = &state.ctx {
        if let Err(err) = ctx.update_config(case_core::AppConfigPatch {
            minimize_to_tray: Some(enabled),
            ..Default::default()
        }) {
            warn!("failed to persist minimize_to_tray setting: {err}");
        }
    }
}

#[tauri::command]
fn sync_tray_status(
    model_name: Option<String>,
    ram_label: Option<String>,
    app: AppHandle,
    state: State<'_, AppState>,
) {
    let label = match (&model_name, &ram_label) {
        (Some(name), Some(ram)) => format!("Loaded: {name} ({ram})"),
        (Some(name), None) => format!("Loaded: {name}"),
        _ => "No model loaded".to_string(),
    };

    if let Ok(guard) = state.tray_status_item.lock() {
        if let Some(item) = guard.as_ref() {
            let _ = item.set_text(&label);
        }
    }

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let tooltip = match (&model_name, &ram_label) {
            (Some(name), Some(ram)) => format!("Case — {name} · {ram}"),
            (Some(name), None) => format!("Case — {name}"),
            _ => "Case — Local LLM Studio".to_string(),
        };
        let _ = tray.set_tooltip(Some(&tooltip));
    }
}

#[tauri::command]
fn window_minimize(window: tauri::WebviewWindow) -> Result<(), String> {
    window.minimize().map_err(|e| e.to_string())
}

#[tauri::command]
fn window_toggle_maximize(window: tauri::WebviewWindow) -> Result<bool, String> {
    if window.is_maximized().map_err(|e| e.to_string())? {
        window.unmaximize().map_err(|e| e.to_string())?;
        Ok(false)
    } else {
        window.maximize().map_err(|e| e.to_string())?;
        Ok(true)
    }
}

#[tauri::command]
fn window_is_maximized(window: tauri::WebviewWindow) -> Result<bool, String> {
    window.is_maximized().map_err(|e| e.to_string())
}

#[tauri::command]
async fn window_close_or_hide(
    window: tauri::WebviewWindow,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let should_hide = state
        .ctx
        .as_ref()
        .map(|ctx| ctx.config().minimize_to_tray)
        .unwrap_or_else(|| state.minimize_to_tray.load(Ordering::Relaxed));

    if should_hide {
        window.hide().map_err(|e| e.to_string())
    } else {
        perform_clean_shutdown(&state).await;
        app.exit(0);
        Ok(())
    }
}

#[tauri::command]
async fn quit_app(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    perform_clean_shutdown(&state).await;
    app.exit(0);
    Ok(())
}

fn setup_tray(app: &tauri::App) -> tauri::Result<MenuItem<tauri::Wry>> {
    let open_item = MenuItem::with_id(app, "open", "Open Case", true, None::<&str>)?;
    let status_item = MenuItem::with_id(app, "status", "No model loaded", false, None::<&str>)?;
    let unload_item =
        MenuItem::with_id(app, "unload", "Unload Active Model", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit_item = MenuItem::with_id(app, "quit", "Quit Case", true, None::<&str>)?;

    let menu = Menu::with_items(
        app,
        &[&open_item, &status_item, &unload_item, &sep, &quit_item],
    )?;

    let icon = Image::from_bytes(include_bytes!("../icons/tray.png"))
        .or_else(|_| Image::from_bytes(include_bytes!("../icons/32x32.png")))?;

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(icon)
        .tooltip("Case — Local LLM Studio")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "open" => {
                show_main_window(app);
            }
            "unload" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    unload_active_model_via_state(&state).await;
                    if let Ok(guard) = state.tray_status_item.lock() {
                        if let Some(item) = guard.as_ref() {
                            let _ = item.set_text("No model loaded");
                        }
                    }
                    if let Some(tray) = handle.tray_by_id(TRAY_ID) {
                        let _ = tray.set_tooltip(Some("Case — Local LLM Studio"));
                    }
                });
            }
            "quit" => {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<AppState>();
                    perform_clean_shutdown(&state).await;
                    handle.exit(0);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(window) = app.get_webview_window("main") {
                    if window.is_visible().unwrap_or(false) {
                        let _ = window.set_focus();
                    } else {
                        show_main_window(app);
                    }
                }
            }
        })
        .build(app)?;

    Ok(status_item)
}

fn main() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info,case_core=info,case_server=info")),
        )
        .try_init();

    // Initialize CaseContext inside the Tokio runtime context so background tasks
    // (e.g. the keep-alive sweeper) can spawn safely without panicking.
    let (ctx_opt, host, port, minimize_to_tray, external_running) =
        tauri::async_runtime::block_on(async {
            let (ctx_opt, host, port, minimize_to_tray) = match CaseContext::new() {
                Ok(ctx) => {
                    let cfg = ctx.config();
                    let host = if cfg.host.trim().is_empty() {
                        "127.0.0.1".to_string()
                    } else {
                        cfg.host.clone()
                    };
                    (Some(ctx), host, cfg.port, cfg.minimize_to_tray)
                }
                Err(err) => {
                    error!("failed to initialize CaseContext: {err}");
                    (None, "127.0.0.1".to_string(), 11435, true)
                }
            };

            let connect_host = if host == "0.0.0.0" || host == "::" {
                "127.0.0.1"
            } else {
                host.as_str()
            };
            let probe_url = format!("http://{connect_host}:{port}");
            let external = probe_existing_daemon(&probe_url).await;
            (ctx_opt, host, port, minimize_to_tray, external)
        });

    let connect_host = if host == "0.0.0.0" || host == "::" {
        "127.0.0.1".to_string()
    } else {
        host.clone()
    };
    let daemon_url = format!("http://{connect_host}:{port}");
    let shutdown = CancellationToken::new();
    let mut embedded_daemon = false;

    if external_running {
        info!("detected running external Case daemon at {daemon_url}; attaching as client");
        if let Some(ctx) = ctx_opt.as_ref() {
            tauri::async_runtime::block_on(ctx.shutdown());
        }
    } else if let Some(ctx) = ctx_opt.clone() {
        let addr: SocketAddr = format!("{host}:{port}")
            .parse()
            .unwrap_or_else(|_| SocketAddr::from(([127, 0, 0, 1], port)));
        let server_shutdown = shutdown.clone();
        embedded_daemon = true;

        tauri::async_runtime::spawn(async move {
            info!("starting embedded Case daemon on http://{addr}");
            if let Err(err) = case_server::start_server(ctx, addr, server_shutdown).await {
                error!("embedded Case daemon stopped with error: {err}");
            }
        });
    }

    let app_state = AppState {
        daemon_url,
        embedded_daemon,
        ctx: if embedded_daemon { ctx_opt } else { None },
        shutdown,
        minimize_to_tray: AtomicBool::new(minimize_to_tray),
        tray_status_item: Mutex::new(None),
    };

    tauri::Builder::default()
        .manage(app_state)
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main_window(app);
        }))
        .setup(|app| {
            let status_item = setup_tray(app)?;
            let state = app.state::<AppState>();
            if let Ok(mut guard) = state.tray_status_item.lock() {
                *guard = Some(status_item);
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                let should_hide = state
                    .ctx
                    .as_ref()
                    .map(|ctx| ctx.config().minimize_to_tray)
                    .unwrap_or_else(|| state.minimize_to_tray.load(Ordering::Relaxed));

                if should_hide {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    api.prevent_close();
                    let handle = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let st = handle.state::<AppState>();
                        perform_clean_shutdown(&st).await;
                        handle.exit(0);
                    });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_daemon_url,
            get_app_info,
            set_minimize_to_tray,
            sync_tray_status,
            window_minimize,
            window_toggle_maximize,
            window_is_maximized,
            window_close_or_hide,
            quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Case desktop application");
}
