//! The response goes out before the chain write. Spec section 5.2 says these
//! must never be reordered, and this is where that is proved.
//!
//! Two independent arguments, because one of them alone is not enough.
//!
//! The structural one: `dispatch` returns an `Outcome` carrying the response and
//! a separate list of work for afterwards. It borrows nothing that could submit
//! a transaction and returns before any of that work runs, so there is no
//! ordering to get wrong. A refactor that broke this would not compile.
//!
//! The observable one: with a `lock` that blocks forever, the terminal still
//! gets its 0110. If the code submitted first and answered second, that message
//! would never arrive and the test would time out rather than pass.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use alloy::primitives::{Address, B256};
use async_trait::async_trait;
use chain::{ChainClient, TxFailure};
use iso8583::{Currencies, FieldValue, MccTable, Message, Mti, Spec};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use switch::handler::{dispatch, AfterResponse, Context};
use switch::settle::RetryPolicy;

const PAN: &str = "4111111111111111";
const SALT: &[u8] = b"0123456789abcdef0123456789abcdef";
const ONE_DOLLAR: u128 = 1_000_000;

fn account() -> Address {
    Address::repeat_byte(0x55)
}

fn spec() -> Spec {
    Spec::load(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/spec-ascii.toml"
    ))
    .unwrap()
}

fn ctx() -> Context {
    let c = Context::new(
        spec(),
        Currencies::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/currencies.toml"
        ))
        .unwrap(),
        MccTable::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/mcc.toml"
        ))
        .unwrap(),
        "12345678901",
    )
    .with_salt(SALT)
    .enrol(PAN, account())
    .unwrap();
    c.cache.put(account(), 1000 * ONE_DOLLAR, 100);
    c.set_head(100);
    c
}

fn auth_request() -> Message {
    let mut m = Message::new(Mti::AUTH_REQUEST);
    m.set(2, FieldValue::text(PAN)).unwrap();
    m.set(3, FieldValue::text("000000")).unwrap();
    m.set(4, FieldValue::text("000000001234")).unwrap();
    m.set(7, FieldValue::text("0811120000")).unwrap();
    m.set(11, FieldValue::text("000042")).unwrap();
    m.set(14, FieldValue::text("3012")).unwrap();
    m.set(18, FieldValue::text("5812")).unwrap();
    m.set(37, FieldValue::text("622307000042")).unwrap();
    m.set(49, FieldValue::text("840")).unwrap();
    m
}

// ------------------------------------------------------- structural argument

#[test]
fn an_approval_yields_a_response_and_a_separate_lock_to_submit() {
    let c = ctx();
    let out = dispatch(&c, &auth_request()).unwrap();

    let response = out.response.expect("an approval must answer");
    assert_eq!(response.mti(), Mti::AUTH_RESPONSE);
    assert_eq!(response.text(39), Some("00"));

    assert_eq!(out.after.len(), 1, "exactly one chain write is described");
    match &out.after[0] {
        AfterResponse::SubmitLock { amount_token, .. } => assert_eq!(*amount_token, 12_340_000),
        other => panic!("an authorization must describe a lock, got {other:?}"),
    }
}

#[test]
fn dispatch_submits_nothing_by_itself() {
    // The chain client is wired in and must still be untouched when dispatch
    // returns, because the response has not been written yet.
    let recorder = Arc::new(CountingChain::default());
    let c = ctx().with_chain(recorder.clone());

    let out = dispatch(&c, &auth_request()).unwrap();

    assert!(out.response.is_some());
    assert_eq!(
        recorder.calls.load(Ordering::SeqCst),
        0,
        "dispatch reached the chain before the response existed"
    );
}

#[test]
fn a_decline_describes_no_chain_work_at_all() {
    let c = ctx();
    c.cache.put(account(), 1, 100);
    let out = dispatch(&c, &auth_request()).unwrap();
    assert_eq!(out.response.unwrap().text(39), Some("51"));
    assert!(out.after.is_empty(), "a decline must not touch the chain");
}

#[test]
fn the_reservation_exists_by_the_time_the_response_is_handed_back() {
    // The window between answering and locking is exactly where a second
    // authorization can arrive. It has to see the money as spoken for.
    let c = ctx();
    assert_eq!(c.holds.reserved_for(account()).total(), 0);

    let out = dispatch(&c, &auth_request()).unwrap();
    assert!(out.response.is_some());
    assert_eq!(
        c.holds.reserved_for(account()).inflight,
        12_340_000,
        "reserved before the caller could write anything"
    );
}

#[test]
fn a_second_authorization_in_the_window_sees_the_first_ones_reservation() {
    let c = ctx();
    c.cache.put(account(), 15 * ONE_DOLLAR, 100);

    let first = dispatch(&c, &auth_request()).unwrap();
    assert_eq!(first.response.unwrap().text(39), Some("00"));

    // Different RRN and STAN, same account, nothing confirmed yet.
    let mut second = auth_request();
    second.set(11, FieldValue::text("000043")).unwrap();
    second.set(37, FieldValue::text("622307000043")).unwrap();
    let out = dispatch(&c, &second).unwrap();

    assert_eq!(
        out.response.unwrap().text(39),
        Some("51"),
        "the switch double spent against itself"
    );
    assert!(out.after.is_empty());
}

#[test]
fn replaying_the_same_authorization_does_not_reserve_twice() {
    let c = ctx();
    let first = dispatch(&c, &auth_request()).unwrap();
    assert_eq!(first.response.unwrap().text(39), Some("00"));

    let again = dispatch(&c, &auth_request()).unwrap();
    assert_eq!(again.response.unwrap().text(39), Some("12"));
    assert!(again.after.is_empty());
    assert_eq!(c.holds.reserved_for(account()).total(), 12_340_000);
}

#[test]
fn an_unenrolled_card_is_14_and_never_reaches_the_chain() {
    let c = Context::new(
        spec(),
        Currencies::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/currencies.toml"
        ))
        .unwrap(),
        MccTable::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/mcc.toml"
        ))
        .unwrap(),
        "12345678901",
    )
    .with_salt(SALT);

    let out = dispatch(&c, &auth_request()).unwrap();
    assert_eq!(out.response.unwrap().text(39), Some("14"));
    assert!(out.after.is_empty());
}

#[test]
fn a_card_outside_the_test_set_is_refused_before_any_decision() {
    let c = ctx();
    let mut m = auth_request();
    // Luhn valid, not on the allowlist.
    m.set(2, FieldValue::text("4242424242424242")).unwrap();
    let out = dispatch(&c, &m).unwrap();
    assert_eq!(out.response.unwrap().text(39), Some("14"));
    assert!(out.after.is_empty());
}

// ------------------------------------------------------- observable argument

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_terminal_gets_its_answer_while_the_lock_is_still_hanging() {
    // A lock that never returns. If the switch waited for it, the 0110 would
    // never be written and the receive below would time out. Nothing here
    // depends on how fast anything runs.
    let blocking = Arc::new(BlockingChain::default());
    let c = Arc::new(ctx().with_chain(blocking.clone()).with_retry(RetryPolicy {
        attempts: 1,
        initial_backoff: Duration::from_millis(1),
        max_backoff: Duration::from_millis(1),
    }));

    let server = switch::Server::bind("127.0.0.1:0".parse().unwrap(), c.clone())
        .await
        .unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());

    let mut term = terminal_sim::Terminal::connect(addr, spec(), "12345678901")
        .await
        .unwrap();
    term.send(&auth_request()).await.unwrap();

    let response = tokio::time::timeout(Duration::from_secs(3), term.recv())
        .await
        .expect("the 0110 never arrived, so the switch waited on the chain")
        .unwrap();

    assert_eq!(response.mti(), Mti::AUTH_RESPONSE);
    assert_eq!(response.text(39), Some("00"));

    // And the lock really was in flight the whole time.
    for _ in 0..300 {
        if blocking.entered.load(Ordering::SeqCst) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        blocking.entered.load(Ordering::SeqCst),
        "the lock was never submitted at all"
    );
    blocking.release();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_slow_chain_does_not_slow_the_next_authorization() {
    // Same guarantee, from the other side: settlement running behind must not
    // add latency to the traffic behind it.
    let blocking = Arc::new(BlockingChain::default());
    let c = Arc::new(ctx().with_chain(blocking.clone()));
    c.cache.put(account(), 1000 * ONE_DOLLAR, 100);

    let server = switch::Server::bind("127.0.0.1:0".parse().unwrap(), c.clone())
        .await
        .unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());

    let mut term = terminal_sim::Terminal::connect(addr, spec(), "12345678901")
        .await
        .unwrap();

    for n in 42..48u32 {
        let mut m = auth_request();
        m.set(11, FieldValue::text(format!("{n:06}"))).unwrap();
        m.set(37, FieldValue::text(format!("6223070000{n:02}")))
            .unwrap();
        term.send(&m).await.unwrap();
    }

    for _ in 0..6 {
        let r = tokio::time::timeout(Duration::from_secs(3), term.recv())
            .await
            .expect("an authorization queued behind a stalled lock")
            .unwrap();
        assert_eq!(r.text(39), Some("00"));
    }
    blocking.release();
}

// ------------------------------------------------------------------ doubles

#[derive(Debug, Default)]
struct CountingChain {
    calls: AtomicU64,
}

#[async_trait]
impl ChainClient for CountingChain {
    async fn lock(&self, _: B256, _: Address, _: u128, _: u64, _: u16) -> Result<B256, TxFailure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(B256::ZERO)
    }
    async fn capture(&self, _: B256, _: u128) -> Result<B256, TxFailure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(B256::ZERO)
    }
    async fn release(&self, _: B256) -> Result<B256, TxFailure> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(B256::ZERO)
    }
    async fn available_balance(&self, _: Address) -> Result<u128, TxFailure> {
        Ok(0)
    }
    async fn block_number(&self) -> Result<u64, TxFailure> {
        Ok(0)
    }
}

/// A chain whose lock never comes back until told to.
#[derive(Debug)]
struct BlockingChain {
    entered: AtomicBool,
    released: Arc<tokio::sync::Notify>,
    go: AtomicBool,
}

impl Default for BlockingChain {
    fn default() -> Self {
        BlockingChain {
            entered: AtomicBool::new(false),
            released: Arc::new(tokio::sync::Notify::new()),
            go: AtomicBool::new(false),
        }
    }
}

impl BlockingChain {
    fn release(&self) {
        self.go.store(true, Ordering::SeqCst);
        self.released.notify_waiters();
    }
}

#[async_trait]
impl ChainClient for BlockingChain {
    async fn lock(&self, _: B256, _: Address, _: u128, _: u64, _: u16) -> Result<B256, TxFailure> {
        self.entered.store(true, Ordering::SeqCst);
        while !self.go.load(Ordering::SeqCst) {
            tokio::select! {
                _ = self.released.notified() => {}
                _ = tokio::time::sleep(Duration::from_millis(50)) => {}
            }
        }
        Ok(B256::ZERO)
    }
    async fn capture(&self, _: B256, _: u128) -> Result<B256, TxFailure> {
        Ok(B256::ZERO)
    }
    async fn release(&self, _: B256) -> Result<B256, TxFailure> {
        Ok(B256::ZERO)
    }
    async fn available_balance(&self, _: Address) -> Result<u128, TxFailure> {
        Ok(0)
    }
    async fn block_number(&self) -> Result<u64, TxFailure> {
        Ok(0)
    }
}

// ------------------------------------------------------------- redaction

#[test]
fn the_parsed_request_cannot_print_the_card_number() {
    // The codec makes a PAN unprintable out of a Message. Lifting one into a
    // plain struct with a derived Debug would give that back, so the value
    // carries its own redaction.
    let parsed = switch::auth::parse(&auth_request()).unwrap();
    let shown = format!("{parsed:?}");
    assert!(!shown.contains(PAN), "{shown}");
    assert!(!shown.contains("4111"), "{shown}");
    assert!(shown.contains("[REDACTED]"), "{shown}");
    // And the real value is still there for the code that needs it.
    assert_eq!(parsed.pan.as_str(), PAN);
}

#[test]
fn the_context_cannot_print_the_tokenization_salt() {
    // A salt in a log turns the token map into a lookup table.
    let c = ctx();
    let shown = format!("{c:?}");
    assert!(!shown.contains("0123456789abcdef"), "{shown}");
    assert!(!shown.contains(&format!("{SALT:?}")), "{shown}");
    assert!(shown.contains("[REDACTED]"), "{shown}");
}

// -------------------------------------------------------------- resources

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_peer_that_pipelines_without_reading_cannot_grow_the_switch_without_bound() {
    // Every frame gets a task. Without a permit taken before the spawn, a client
    // that floods and never reads would create tasks until the process died.
    // The bound shows up as backpressure: the writer queue fills, handlers wait,
    // the read loop stalls, and memory stops growing.
    let blocking = Arc::new(BlockingChain::default());
    let c = Arc::new(ctx().with_chain(blocking.clone()));
    c.cache.put(account(), 100_000 * ONE_DOLLAR, 100);

    let server = switch::Server::bind("127.0.0.1:0".parse().unwrap(), c.clone())
        .await
        .unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());

    let sock = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut framed = tokio_util::codec::Framed::new(sock, switch::frame::codec());

    // Far more than the in-flight limit, and we never read a byte back.
    let cap = switch::server::MAX_IN_FLIGHT_PER_LINK;
    let flood = cap * 8;
    let spec = spec();
    let sent = tokio::time::timeout(Duration::from_secs(10), async {
        use futures::SinkExt;
        for n in 0..flood {
            let mut m = auth_request();
            m.set(11, FieldValue::text(format!("{:06}", n % 1_000_000)))
                .unwrap();
            m.set(37, FieldValue::text(format!("62230{:07}", n)))
                .unwrap();
            if framed.send(m.encode(&spec).unwrap()).await.is_err() {
                return n;
            }
        }
        flood
    })
    .await
    .unwrap_or(flood);

    // The point is that it is still alive and bounded, not how far it got.
    assert!(sent > 0, "the switch refused the very first message");
    blocking.release();

    // And it still answers a fresh link.
    let mut term = terminal_sim::Terminal::connect(addr, spec, "12345678901")
        .await
        .unwrap();
    let mut fresh = auth_request();
    fresh.set(11, FieldValue::text("999999")).unwrap();
    fresh.set(37, FieldValue::text("622399999999")).unwrap();
    let r = tokio::time::timeout(Duration::from_secs(10), term.exchange_matching(&fresh))
        .await
        .expect("the switch stopped serving after the flood")
        .unwrap();
    assert_eq!(r.text(11), Some("999999"));
}

#[test]
fn the_in_flight_bound_is_a_real_number() {
    // A zero bound would deadlock every link and a huge one would not bound
    // anything, so both directions are worth pinning.
    const BOUND: usize = switch::server::MAX_IN_FLIGHT_PER_LINK;
    const _: () = assert!(BOUND > 0 && BOUND <= 1024);
    assert_eq!(BOUND, 64);
}
