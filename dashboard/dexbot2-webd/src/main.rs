//! dexbot2-webd — local operator panel for DEXBot2.
//!
//! Serves the web frontend and a small JSON API over `dexbot2-core`. Binds to
//! 127.0.0.1 only: this is a sidecar operator tool, like the TUI, not a
//! public service. All core calls are blocking and therefore wrapped in
//! `spawn_blocking`.
//!
//! Usage: `dexbot2-webd [repo_root] [port]`
//! Defaults: repo_root = current directory, port = 8722.

use std::{net::SocketAddr, path::PathBuf, sync::Arc};

use anyhow::Result;
use axum::{
    extract::{Path as UrlPath, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use dexbot2_core::{
    actions::{dashboard_actions, Confirmation, ConfirmationRequired},
    grid, state,
};
use serde::Deserialize;
use serde_json::json;

struct AppState {
    repo_root: PathBuf,
}

type Shared = Arc<AppState>;

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let repo_root = match args.next() {
        Some(p) => PathBuf::from(p),
        None => std::env::current_dir()?,
    };
    let repo_root = repo_root.canonicalize()?;
    let port: u16 = args.next().and_then(|p| p.parse().ok()).unwrap_or(8722);

    if !repo_root.join("profiles").exists() {
        eprintln!(
            "warning: {} has no profiles/ directory — is this a DEXBot2 checkout?",
            repo_root.display()
        );
    }

    let shared: Shared = Arc::new(AppState {
        repo_root: repo_root.clone(),
    });

    let app = Router::new()
        .route("/", get(index_html))
        .route("/assets/style.css", get(style_css))
        .route("/assets/app.js", get(app_js))
        .route("/assets/fonts/{file}", get(font_file))
        .route("/api/overview", get(api_overview))
        .route("/api/snapshot", get(api_snapshot))
        .route("/api/grids", get(api_grids))
        .route("/api/grid/{bot_key}", get(api_grid))
        .route("/api/actions", get(api_actions))
        .route("/api/actions/run", post(api_run))
        .with_state(shared);

    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!(
        "dexbot2-webd on http://{addr} · repo root: {}",
        repo_root.display()
    );
    axum::serve(listener, app).await?;
    Ok(())
}

// --- static assets (embedded so the binary is self-contained) ---

async fn index_html() -> Response {
    (
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        include_str!("../assets/index.html"),
    )
        .into_response()
}

async fn style_css() -> Response {
    (
        [(header::CONTENT_TYPE, "text/css; charset=utf-8")],
        include_str!("../assets/style.css"),
    )
        .into_response()
}

async fn app_js() -> Response {
    (
        [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
        include_str!("../assets/app.js"),
    )
        .into_response()
}

async fn font_file(UrlPath(file): UrlPath<String>) -> Response {
    let body: Option<&'static [u8]> = match file.as_str() {
        "plex-mono-400.woff2" => Some(include_bytes!("../assets/fonts/plex-mono-400.woff2")),
        "plex-mono-600.woff2" => Some(include_bytes!("../assets/fonts/plex-mono-600.woff2")),
        "plex-sans-400.woff2" => Some(include_bytes!("../assets/fonts/plex-sans-400.woff2")),
        _ => None,
    };
    match body {
        Some(bytes) => ([(header::CONTENT_TYPE, "font/woff2")], bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

// --- API ---

async fn api_snapshot(State(app): State<Shared>) -> Response {
    let root = app.repo_root.clone();
    match tokio::task::spawn_blocking(move || state::load_snapshot(&root)).await {
        Ok(Ok(snapshot)) => Json(snapshot).into_response(),
        Ok(Err(err)) => internal_error(err.to_string()),
        Err(err) => internal_error(err.to_string()),
    }
}

async fn api_grids(State(app): State<Shared>) -> Response {
    let root = app.repo_root.clone();
    match tokio::task::spawn_blocking(move || grid::list_grids(&root)).await {
        Ok(Ok(grids)) => Json(grids).into_response(),
        Ok(Err(err)) => internal_error(err.to_string()),
        Err(err) => internal_error(err.to_string()),
    }
}

async fn api_grid(State(app): State<Shared>, UrlPath(bot_key): UrlPath<String>) -> Response {
    let root = app.repo_root.clone();
    match tokio::task::spawn_blocking(move || grid::load_grid(&root, &bot_key)).await {
        Ok(Ok(Some(snapshot))) => Json(snapshot).into_response(),
        Ok(Ok(None)) => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "no persisted grid for this bot key" })),
        )
            .into_response(),
        Ok(Err(err)) => internal_error(err.to_string()),
        Err(err) => internal_error(err.to_string()),
    }
}

/// One poll round-trip for the frontend: runtime snapshot + all grids.
async fn api_overview(State(app): State<Shared>) -> Response {
    let root = app.repo_root.clone();
    let result = tokio::task::spawn_blocking(move || {
        let snapshot = state::load_snapshot(&root)?;
        let grids = grid::list_grids(&root)?;
        anyhow::Ok(json!({ "snapshot": snapshot, "grids": grids }))
    })
    .await;
    match result {
        Ok(Ok(body)) => Json(body).into_response(),
        Ok(Err(err)) => internal_error(err.to_string()),
        Err(err) => internal_error(err.to_string()),
    }
}

async fn api_actions() -> Response {
    Json(dashboard_actions()).into_response()
}

#[derive(Debug, Deserialize)]
struct RunRequest {
    name: String,
    confirmation: Confirmation,
}

async fn api_run(State(app): State<Shared>, Json(req): Json<RunRequest>) -> Response {
    let Some(action) = dashboard_actions()
        .into_iter()
        .find(|action| action.name == req.name)
    else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": format!("unknown action '{}'", req.name) })),
        )
            .into_response();
    };

    let root = app.repo_root.clone();
    let confirmation = req.confirmation;
    let result =
        tokio::task::spawn_blocking(move || action.execute(&root, &confirmation)).await;

    match result {
        Ok(Ok(output)) => Json(json!({ "ok": true, "output": output })).into_response(),
        Ok(Err(err)) => {
            // The library's confirmation gate: surface it as a distinct status
            // so the frontend can tell "blocked" from "script failed".
            if let Some(gate) = err.downcast_ref::<ConfirmationRequired>() {
                return (
                    StatusCode::PRECONDITION_REQUIRED,
                    Json(json!({
                        "ok": false,
                        "kind": "confirmation_required",
                        "risk": gate.risk.label(),
                        "error": gate.to_string(),
                    })),
                )
                    .into_response();
            }
            Json(json!({ "ok": false, "output": err.to_string() })).into_response()
        }
        Err(err) => internal_error(err.to_string()),
    }
}

fn internal_error(message: String) -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(json!({ "error": message })),
    )
        .into_response()
}
