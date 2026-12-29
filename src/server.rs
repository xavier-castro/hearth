//! The HTTP server itself: axum on loopback, with /health and one example route.

use crate::state::{self, Status};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// Longest name the example greeting echoes back.
pub const MAX_NAME_CHARS: usize = 80;

#[derive(Clone)]
pub struct AppState {
    started: Instant,
    requests: Arc<AtomicU64>,
}

impl AppState {
    pub fn new() -> Self {
        AppState {
            started: Instant::now(),
            requests: Arc::new(AtomicU64::new(0)),
        }
    }

    fn hit(&self) -> u64 {
        self.requests.fetch_add(1, Ordering::Relaxed) + 1
    }

    pub fn uptime_seconds(&self) -> u64 {
        self.started.elapsed().as_secs()
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/health", get(health))
        .route("/hello", get(hello))
        .fallback(not_found)
        .with_state(state)
}

async fn index(State(st): State<AppState>) -> Json<Value> {
    st.hit();
    Json(json!({
        "service": state::SERVICE_NAME,
        "version": state::VERSION,
        "endpoints": ["/health", "/hello"],
    }))
}

async fn health(State(st): State<AppState>) -> Json<Value> {
    let requests = st.hit();
    Json(json!({
        "status": "ok",
        "service": state::SERVICE_NAME,
        "version": state::VERSION,
        "uptimeSeconds": st.uptime_seconds(),
        "requests": requests,
    }))
}

#[derive(Debug, Deserialize)]
struct HelloQuery {
    name: Option<String>,
}

/// The example greeting, pure so it is tested without a socket. Blank names get
/// "World"; long ones are cut at 80 characters, not bytes.
pub fn greeting(name: Option<&str>) -> String {
    let trimmed = name.map(|n| n.trim()).unwrap_or("");
    let short: String = if trimmed.is_empty() {
        "World".to_string()
    } else {
        trimmed.chars().take(MAX_NAME_CHARS).collect()
    };
    format!("Hello, {short}!")
}

async fn hello(State(st): State<AppState>, Query(q): Query<HelloQuery>) -> Json<Value> {
    st.hit();
    Json(json!({ "message": greeting(q.name.as_deref()) }))
}

async fn not_found() -> impl IntoResponse {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not_found" })))
}

/// Binds, announces itself in the status file, and serves until SIGTERM or
/// Ctrl-C, then records that it is stopped. Port 0 picks a free port, which is
/// what the tests and the install smoke check use.
pub async fn serve(bind: &str, port: u16) -> Result<(), String> {
    let status_path = state::status_path()?;
    // IPv6 literals need brackets before a port: "::1" -> "[::1]:47800".
    let addr = if bind.contains(':') && !bind.starts_with('[') {
        format!("[{bind}]:{port}")
    } else {
        format!("{bind}:{port}")
    };
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("cannot read the bound address: {e}"))?
        .port();
    let status: Status = state::write_running(&status_path, bind, port)?;
    println!("hearth {} listening on {}", state::VERSION, status.url);

    let result = axum::serve(listener, router(AppState::new()))
        .with_graceful_shutdown(shutdown_signal())
        .await
        .map_err(|e| format!("server error: {e}"));

    // Whether serving ended cleanly or not, the server is gone now. Passing our
    // pid means a newer server that already took over the status file is left alone.
    let stopped = state::mark_stopped(&status_path, Some(std::process::id()));
    result?;
    stopped
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut stream) => {
                stream.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn greeting_defaults_blank_names_to_world() {
        assert_eq!(greeting(None), "Hello, World!");
        assert_eq!(greeting(Some("")), "Hello, World!");
        assert_eq!(greeting(Some("   ")), "Hello, World!");
        assert_eq!(greeting(Some("  Ada  ")), "Hello, Ada!");
    }

    #[test]
    fn greeting_cuts_long_names_at_80_chars_not_bytes() {
        let long = "é".repeat(120);
        let message = greeting(Some(&long));
        let inner = message.trim_start_matches("Hello, ").trim_end_matches('!');
        assert_eq!(inner.chars().count(), MAX_NAME_CHARS);
    }
}
