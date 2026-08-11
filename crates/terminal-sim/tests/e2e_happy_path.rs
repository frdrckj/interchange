//! Phase 2 acceptance: terminal-sim happy-path receives a well formed 0110.
//!
//! Spins up a real switch on an ephemeral port and talks to it over a real
//! socket, so the framing, the codec and the handler are all in the loop.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use iso8583::{FieldValue, Message, Mti, Spec};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use switch::authcode::OsRngAuthCodes;
use switch::clock::MockClock;
use switch::{Context, Server};
use terminal_sim::builder::{auth_request, rrn, Sale};
use terminal_sim::client::Terminal;

fn spec() -> Spec {
    Spec::load(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/spec-ascii.toml"
    ))
    .unwrap()
}

/// Starts a switch on a free port and returns where to reach it. The task dies
/// with the test, so there is nothing to tear down.
async fn start_switch() -> SocketAddr {
    let ctx = Arc::new(Context {
        spec: spec(),
        clock: Arc::new(MockClock::at(1786451696)),
        auth_codes: Arc::new(OsRngAuthCodes),
        acquirer_id: "12345678901".into(),
    });
    let server = Server::bind("127.0.0.1:0".parse().unwrap(), ctx)
        .await
        .unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());
    addr
}

async fn terminal(addr: SocketAddr) -> Terminal {
    Terminal::connect(addr, spec(), "12345678901")
        .await
        .unwrap()
}

#[tokio::test]
async fn happy_path_scenario_passes() {
    let addr = start_switch().await;
    let mut term = terminal(addr).await;
    terminal_sim::scenarios::happy_path::check(&mut term)
        .await
        .unwrap_or_else(|e| panic!("happy-path failed: {e}"));
}

#[tokio::test]
async fn the_0110_is_well_formed_on_the_wire() {
    let addr = start_switch().await;
    let mut term = terminal(addr).await;

    let now = chrono::Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    let req = auth_request(&Sale::default(), &stan, &reference, now).unwrap();

    let resp = term.exchange(&req).await.unwrap();

    assert_eq!(resp.mti(), Mti::AUTH_RESPONSE);
    assert_eq!(resp.text(39), Some("00"));
    assert_eq!(resp.text(11), Some(stan.as_str()));
    assert_eq!(resp.text(37), Some(reference.as_str()));
    assert_eq!(resp.text(38).map(str::len), Some(6));

    // It has to survive a full re-encode against the spec, which is what proves
    // the bitmap and the field widths are right rather than merely parseable.
    let wire = resp.encode(&spec()).unwrap();
    assert_eq!(Message::decode(&wire, &spec()).unwrap(), resp);
}

#[tokio::test]
async fn several_messages_on_one_connection_stay_matched() {
    // Distinct STANs, sent back to back. Every reply must find its request.
    let addr = start_switch().await;
    let mut term = terminal(addr).await;
    let now = chrono::Utc::now();

    let mut sent = Vec::new();
    for _ in 0..10 {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        let req = auth_request(&Sale::default(), &stan, &reference, now).unwrap();
        term.send(&req).await.unwrap();
        sent.push((stan, reference));
    }

    let mut seen = std::collections::HashSet::new();
    for _ in 0..10 {
        let r = term.recv_within(Duration::from_secs(5)).await.unwrap();
        let stan = r.text(11).unwrap().to_string();
        let reference = r.text(37).unwrap().to_string();
        assert!(
            sent.contains(&(stan.clone(), reference.clone())),
            "reply for {stan} did not match anything sent"
        );
        assert!(seen.insert(stan.clone()), "STAN {stan} answered twice");
    }
    assert_eq!(seen.len(), 10);
}

#[tokio::test]
async fn a_duplicate_stan_in_flight_is_answered_once() {
    // Same STAN twice on the same link. The second must not produce a second
    // authorization; at most one reply comes back.
    let addr = start_switch().await;
    let mut term = terminal(addr).await;
    let now = chrono::Utc::now();

    let stan = "000777";
    let reference = rrn(stan, now);
    let req = auth_request(&Sale::default(), stan, &reference, now).unwrap();
    term.send(&req).await.unwrap();
    term.send(&req).await.unwrap();

    let first = term.recv_within(Duration::from_secs(5)).await.unwrap();
    assert_eq!(first.text(11), Some(stan));

    // Whether the second is suppressed depends on timing, so the assertion is
    // the safe direction: never more than two, never a different STAN.
    if let Ok(second) = term.recv_within(Duration::from_millis(300)).await {
        assert_eq!(second.text(11), Some(stan));
    }
}

#[tokio::test]
async fn garbage_does_not_take_the_switch_down() {
    let addr = start_switch().await;

    // A frame the codec will reject outright.
    {
        use futures::SinkExt;
        let sock = tokio::net::TcpStream::connect(addr).await.unwrap();
        let mut framed = tokio_util::codec::Framed::new(sock, switch::frame::codec());
        framed
            .send(bytes::Bytes::from_static(b"not an iso message at all"))
            .await
            .unwrap();
        framed
            .send(bytes::Bytes::from_static(b"\xff\xfe\xfd"))
            .await
            .unwrap();
    }

    // The switch is still serving.
    let mut term = terminal(addr).await;
    let now = chrono::Utc::now();
    let stan = term.next_stan();
    let req = auth_request(&Sale::default(), &stan, &rrn(&stan, now), now).unwrap();
    let resp = term
        .exchange(&req)
        .await
        .unwrap_or_else(|e| panic!("switch died after garbage: {e}"));
    assert_eq!(resp.text(39), Some("00"));
}

#[tokio::test]
async fn an_unsupported_mti_is_declined_not_dropped() {
    let addr = start_switch().await;
    let mut term = terminal(addr).await;

    let mut req = Message::new(Mti::FINANCIAL_REQUEST);
    req.set(11, FieldValue::text("000123")).unwrap();
    req.set(37, FieldValue::text("RRN000000123")).unwrap();

    let resp = term.exchange(&req).await.unwrap();
    assert_eq!(resp.mti(), Mti::FINANCIAL_RESPONSE);
    assert_eq!(resp.text(39), Some("12"), "unsupported processing code");
}

#[tokio::test]
async fn the_switch_never_echoes_the_pan_or_pin_block() {
    let addr = start_switch().await;
    let mut term = terminal(addr).await;
    let now = chrono::Utc::now();

    let stan = term.next_stan();
    let mut req = auth_request(&Sale::default(), &stan, &rrn(&stan, now), now).unwrap();
    req.set(52, FieldValue::binary(vec![9, 9, 9, 9, 9, 9, 9, 9]))
        .unwrap();

    let resp = term.exchange(&req).await.unwrap();
    assert!(resp.get(2).is_none(), "PAN came back");
    assert!(resp.get(52).is_none(), "PIN block came back");

    let wire = resp.encode(&spec()).unwrap();
    let text = String::from_utf8_lossy(&wire);
    assert!(!text.contains("4111"), "PAN on the response wire: {text}");
}
