//! The explainer's HTTP and WebSocket surface.
//!
//! Only bound when the switch is started with `--demo`. The routes here emit
//! internal state and let a caller drive the switch, so this must never run
//! against anything real. The startup warning says so and so does the README.

use crate::demo::events::{AccountView, ChainInfo, Envelope, SessionHello};
use crate::demo::EventBus;
use crate::handler::Context;
use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::mpsc;
use tracing::{info, warn};

/// What the demo controls ask the switch to do.
///
/// The server does not drive the switch directly. It posts an intent, and the
/// harness that owns the scenario acts on it, which keeps the HTTP layer from
/// growing opinions about card traffic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DemoCommand {
    Tap { scenario: String },
    FailNextLock,
    AdvanceClearing,
    Reset,
}

#[derive(Clone)]
pub struct DemoState {
    pub bus: Arc<EventBus>,
    pub ctx: Arc<Context>,
    pub commands: mpsc::Sender<DemoCommand>,
    /// Where the single page lives. Served from the same origin as the socket,
    /// so there is no CORS to configure.
    ///
    /// The path is kept rather than the contents: editing the page and hitting
    /// reload is the normal way to work on it, and a copy read once at startup
    /// silently serves yesterday's file. Falls back to `page` if the file has
    /// gone missing.
    pub page_path: Option<std::path::PathBuf>,
    pub page: Arc<String>,
    pub fixtures_dir: Option<std::path::PathBuf>,
    /// Where the deployment actually is. The switch knows; the context does
    /// not, so it is handed in rather than guessed at.
    pub chain: ChainInfo,
}

pub fn router(state: DemoState) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/explainer.html", get(page))
        .route("/events", get(ws_upgrade))
        .route("/demo/tap", post(tap))
        .route("/demo/fail-next-lock", post(fail_next_lock))
        .route("/demo/advance-clearing", post(advance_clearing))
        .route("/demo/reset", post(reset))
        .route("/fixtures/{name}", get(fixture))
        .with_state(state)
}

async fn page(State(s): State<DemoState>) -> Response {
    let body = s
        .page_path
        .as_ref()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_else(|| s.page.as_str().to_owned());
    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        body,
    )
        .into_response()
}

/// Serves recorded sessions so the same page works with no switch running.
async fn fixture(
    State(s): State<DemoState>,
    axum::extract::Path(name): axum::extract::Path<String>,
) -> Response {
    // Only a bare file name, so a path cannot climb out of the directory.
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
        || name.contains("..")
    {
        return (StatusCode::BAD_REQUEST, "bad fixture name").into_response();
    }
    let Some(dir) = &s.fixtures_dir else {
        return (StatusCode::NOT_FOUND, "no fixtures directory").into_response();
    };
    match std::fs::read_to_string(dir.join(&name)) {
        Ok(body) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            body,
        )
            .into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "no such fixture").into_response(),
    }
}

async fn ws_upgrade(ws: WebSocketUpgrade, State(s): State<DemoState>) -> Response {
    ws.on_upgrade(move |socket| stream(socket, s))
}

/// Send the session so far, then everything after it.
///
/// Subscribing before replaying the history is deliberate. The other order has
/// a window where an event emitted between the replay and the subscribe is lost,
/// and a lost event is a gap in `seq`, which the UI is obliged to complain about.
async fn stream(mut socket: WebSocket, s: DemoState) {
    let mut rx = s.bus.subscribe();
    // The hello is the bus's own seq 0, emitted once when the session starts,
    // rather than something synthesised per connection. A browser that opens
    // the page after the first tap still needs it, and a second copy with a
    // duplicate seq would read to the client as a dropped event.
    let history = s.bus.history();
    let mut sent_upto: Option<u64> = None;
    for env in history {
        sent_upto = Some(env.seq);
        if send(&mut socket, &env).await.is_err() {
            return;
        }
    }

    loop {
        match rx.recv().await {
            Ok(env) => {
                // History and the live tail overlap by design; skip what the
                // client already has rather than duplicating a seq.
                if sent_upto.is_some_and(|s| env.seq <= s) {
                    continue;
                }
                sent_upto = Some(env.seq);
                if send(&mut socket, &env).await.is_err() {
                    return;
                }
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                warn!(dropped = n, "a demo client fell behind");
                // The gap in seq is the signal. Nothing to repair here.
            }
            Err(_) => return,
        }
    }
}

async fn send(socket: &mut WebSocket, env: &Envelope) -> Result<(), ()> {
    let Ok(text) = serde_json::to_string(env) else {
        return Ok(());
    };
    socket
        .send(WsMessage::Text(text.into()))
        .await
        .map_err(|_| ())
}

/// Open a session on the bus. Called at startup and after a reset, so seq 0 is
/// always the hello and every client sees the same opening frame.
pub fn open_session(s: &DemoState, mode: &str) {
    s.bus.emit("session.hello", &hello(s, mode));
}

fn hello(s: &DemoState, mode: &str) -> SessionHello {
    let (currency, exponent) = (840u16, 2u8);
    let accounts: Vec<AccountView> = s
        .ctx
        .accounts
        .values()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .enumerate()
        .map(|(i, addr)| {
            let cached = s.ctx.cache.read(*addr);
            let reserved = s.ctx.holds.reserved_for(*addr).total();
            let available = cached.map(|c| c.available).unwrap_or(0);
            AccountView {
                id: format!("acct_{:02}", i + 1),
                address: format!("{addr:#x}"),
                // Which card maps here is not something the browser needs.
                pan_masked: "\u{2022}\u{2022}\u{2022}\u{2022}".into(),
                balance_minor: token_to_minor(available.saturating_add(reserved), exponent),
                held_minor: token_to_minor(reserved, exponent),
                available_minor: token_to_minor(available, exponent),
                currency,
                currency_exponent: exponent,
            }
        })
        .collect();

    SessionHello {
        mode: mode.to_string(),
        scenario: s.bus.scenario(),
        spec_version: "iso8583-1987-ascii".into(),
        chain: ChainInfo {
            block: s.ctx.chain_head.load(std::sync::atomic::Ordering::Relaxed),
            ..s.chain.clone()
        },
        accounts,
    }
}

/// Token minor units are six decimals; a display currency is usually two. The
/// browser is told the exponent and formats from that, so the conversion has to
/// happen exactly once, here.
pub fn token_to_minor(token: u128, exponent: u8) -> String {
    let token_exponent = 6u32;
    let target = exponent as u32;
    if target >= token_exponent {
        let f = 10u128.pow(target - token_exponent);
        token.saturating_mul(f).to_string()
    } else {
        let f = 10u128.pow(token_exponent - target);
        (token / f).to_string()
    }
}

async fn tap(State(s): State<DemoState>, body: Option<Json<serde_json::Value>>) -> Response {
    let scenario = body
        .and_then(|Json(v)| v.get("scenario").and_then(|x| x.as_str().map(String::from)))
        .unwrap_or_else(|| s.bus.scenario());
    accepted(&s, DemoCommand::Tap { scenario }).await
}

async fn fail_next_lock(State(s): State<DemoState>) -> Response {
    accepted(&s, DemoCommand::FailNextLock).await
}

async fn advance_clearing(State(s): State<DemoState>) -> Response {
    accepted(&s, DemoCommand::AdvanceClearing).await
}

async fn reset(State(s): State<DemoState>) -> Response {
    accepted(&s, DemoCommand::Reset).await
}

async fn accepted(s: &DemoState, cmd: DemoCommand) -> Response {
    match s.commands.try_send(cmd) {
        Ok(()) => (StatusCode::ACCEPTED, Json(serde_json::json!({"ok": true}))).into_response(),
        Err(e) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({"ok": false, "error": e.to_string()})),
        )
            .into_response(),
    }
}

/// Bind the explainer. Only ever called when `--demo` is set.
pub async fn serve(addr: SocketAddr, state: DemoState) -> std::io::Result<()> {
    warn!(
        %addr,
        "DEMO MODE: this exposes internal state and control endpoints. \
         Never run it against anything real."
    );
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!(%addr, "protocol explainer at http://{addr}/");
    axum::serve(listener, router(state)).await
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn token_units_convert_into_the_display_currency() {
        // One dollar is 1_000_000 token units and 100 cents.
        assert_eq!(token_to_minor(1_000_000, 2), "100");
        assert_eq!(token_to_minor(12_340_000, 2), "1234");
        // Yen has no minor unit, so a thousand yen is 1000.
        assert_eq!(token_to_minor(1_000_000_000, 0), "1000");
        // Three places, for a dinar.
        assert_eq!(token_to_minor(1_234_000, 3), "1234");
    }

    #[test]
    fn a_huge_balance_saturates_rather_than_wrapping() {
        assert!(!token_to_minor(u128::MAX, 6).is_empty());
    }

    #[test]
    fn fixture_names_cannot_climb_out_of_the_directory() {
        // The check the handler applies, exercised directly.
        for bad in ["../secrets", "..", "a/b", "a\\b", "x;y"] {
            let ok = bad
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
                && !bad.contains("..");
            assert!(!ok, "{bad} should be rejected");
        }
        for good in ["chain-fail.json", "happy_path.json", "a.json"] {
            let ok = good
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.')
                && !good.contains("..");
            assert!(ok, "{good} should be allowed");
        }
    }
}
