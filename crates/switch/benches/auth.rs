//! Where the issuer window goes.
//!
//! Each stage of the authorization path is measured on its own, so the budget in
//! docs/02-latency-budget.md is a breakdown rather than an apportionment. The
//! whole path is measured too, because the sum of the parts is not automatically
//! the cost of the whole.
//!
//! Nothing here touches a socket, a database or an RPC. That is the point: the
//! decision is reachable without any of them, which is what makes the two second
//! window survivable.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use alloy::primitives::Address;
use criterion::{criterion_group, criterion_main, BatchSize, Criterion};
use iso8583::{Currencies, FieldValue, MccTable, Message, Mti, Spec};
use std::hint::black_box;
use std::sync::Arc;
use switch::auth::{decide, parse, AccountView, AuthPolicy};
use switch::cache::{CacheConfig, CachedBalance};
use switch::clock::MockClock;
use switch::handler::{dispatch, Context};
use switch::policy::{Limits, RecentActivity};

const PAN: &str = "4111111111111111";
const SALT: &[u8] = b"0123456789abcdef0123456789abcdef";

fn cfg(name: &str) -> String {
    format!("{}/../../config/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn account() -> Address {
    Address::repeat_byte(0x55)
}

fn spec() -> Spec {
    Spec::load(cfg("spec-ascii.toml")).unwrap()
}

/// A realistic chip purchase, fifteen fields, the shape the switch actually sees.
fn auth_request() -> Message {
    let mut m = Message::new(Mti::AUTH_REQUEST);
    m.set(2, FieldValue::text(PAN)).unwrap();
    m.set(3, FieldValue::text("000000")).unwrap();
    m.set(4, FieldValue::text("000000001234")).unwrap();
    m.set(7, FieldValue::text("0811120000")).unwrap();
    m.set(11, FieldValue::text("000042")).unwrap();
    m.set(12, FieldValue::text("120000")).unwrap();
    m.set(13, FieldValue::text("0811")).unwrap();
    m.set(14, FieldValue::text("3012")).unwrap();
    m.set(18, FieldValue::text("5812")).unwrap();
    m.set(22, FieldValue::text("051")).unwrap();
    m.set(37, FieldValue::text("622307000042")).unwrap();
    m.set(41, FieldValue::text("TERM0001")).unwrap();
    m.set(42, FieldValue::text("MERCHANT0000001")).unwrap();
    m.set(43, FieldValue::text("CAFE ON MAIN          JAKARTA  ID"))
        .unwrap();
    m.set(49, FieldValue::text("840")).unwrap();
    m
}

fn context() -> Context {
    let c = Context::new(
        spec(),
        Currencies::load(cfg("currencies.toml")).unwrap(),
        MccTable::load(cfg("mcc.toml")).unwrap(),
        "12345678901",
    )
    .with_clock(Arc::new(MockClock::at(1786451696)))
    .with_salt(SALT)
    .enrol(PAN, account())
    .unwrap();
    c.cache.put(account(), 1_000_000_000, 100);
    c.set_head(100);
    c
}

fn stages(cr: &mut Criterion) {
    let spec = spec();
    let currencies = Currencies::load(cfg("currencies.toml")).unwrap();
    let limits = Limits::default();
    let cache_cfg = CacheConfig::default();
    let request = auth_request();
    let wire = request.encode(&spec).unwrap();
    let parsed = parse(&request).unwrap();
    let now = MockClock::at(1786451696);
    let view = AccountView {
        address: account(),
        cached: Some(CachedBalance {
            available: 1_000_000_000,
            block: 100,
        }),
        active_holds: 0,
        inflight_locks: 0,
        activity: RecentActivity::default(),
    };
    let policy = AuthPolicy {
        currencies: &currencies,
        limits: &limits,
        cache: &cache_cfg,
        acquirer_id: "12345678901",
        hold_duration_secs: 604_800,
    };

    let mut g = cr.benchmark_group("auth-stage");

    g.bench_function("decode", |b| {
        b.iter(|| Message::decode(black_box(&wire), black_box(&spec)).unwrap())
    });

    g.bench_function("parse", |b| b.iter(|| parse(black_box(&request)).unwrap()));

    g.bench_function("decide", |b| {
        b.iter(|| {
            decide(
                black_box(&policy),
                black_box(&parsed),
                black_box(&view),
                switch::clock::Clock::now(&now),
                100,
                || "A1B2C3".to_string(),
            )
        })
    });

    let response = {
        let mut m = Message::new(Mti::AUTH_RESPONSE);
        m.set(7, FieldValue::text("0811120000")).unwrap();
        m.set(11, FieldValue::text("000042")).unwrap();
        m.set(37, FieldValue::text("622307000042")).unwrap();
        m.set(38, FieldValue::text("A1B2C3")).unwrap();
        m.set(39, FieldValue::text("00")).unwrap();
        m.set(49, FieldValue::text("840")).unwrap();
        m
    };
    g.bench_function("encode-response", |b| {
        b.iter(|| black_box(&response).encode(black_box(&spec)).unwrap())
    });

    g.bench_function("tokenize-pan", |b| {
        b.iter(|| switch::token::tokenize(black_box(PAN), black_box(SALT)).unwrap())
    });

    g.bench_function("reserve-hold", |b| {
        let book = switch::holds::HoldBook::new();
        let mut n = 0u8;
        b.iter(|| {
            n = n.wrapping_add(1);
            book.reserve(
                alloy::primitives::B256::repeat_byte(n),
                switch::holds::Reservation {
                    account: account(),
                    amount: 12_340_000,
                    amount_minor: 1234,
                    currency: 840,
                    mcc: 5812,
                    rrn: "622307000042".into(),
                    stan: "000042".into(),
                    transmission: "0811120000".into(),
                    captured_minor: 0,
                    expiry: 0,
                    confirmed: false,
                    confirmed_block: None,
                    closed: false,
                },
            )
        })
    });

    g.finish();
}

/// Decode, decide, encode. Everything between the bytes arriving and the reply
/// being ready to write.
fn whole_path(cr: &mut Criterion) {
    let wire = auth_request().encode(&spec()).unwrap();

    let mut g = cr.benchmark_group("auth-path");
    g.bench_function("decode-decide-encode", |b| {
        b.iter_batched(
            // A fresh context each iteration, because an approval reserves and a
            // reservation makes the next one a replay. Measuring the same
            // decision repeatedly would otherwise measure the decline path.
            context,
            |ctx| {
                let request = Message::decode(black_box(&wire), &ctx.spec).unwrap();
                let outcome = dispatch(&ctx, &request).unwrap();
                let response = outcome.response.expect("this input approves");
                response.encode(&ctx.spec).unwrap()
            },
            BatchSize::SmallInput,
        )
    });
    g.finish();
}

/// The decline paths, because a switch spends a lot of its day saying no and a
/// slow no is as bad as a slow yes.
fn declines(cr: &mut Criterion) {
    let currencies = Currencies::load(cfg("currencies.toml")).unwrap();
    let limits = Limits::default();
    let cache_cfg = CacheConfig::default();
    let policy = AuthPolicy {
        currencies: &currencies,
        limits: &limits,
        cache: &cache_cfg,
        acquirer_id: "12345678901",
        hold_duration_secs: 604_800,
    };
    let parsed = parse(&auth_request()).unwrap();
    let now = MockClock::at(1786451696);

    let broke = AccountView {
        address: account(),
        cached: Some(CachedBalance {
            available: 1,
            block: 100,
        }),
        active_holds: 0,
        inflight_locks: 0,
        activity: RecentActivity::default(),
    };
    let stale = AccountView {
        cached: Some(CachedBalance {
            available: 1_000_000_000,
            block: 1,
        }),
        ..broke
    };

    let mut g = cr.benchmark_group("auth-decline");
    g.bench_function("insufficient-funds", |b| {
        b.iter(|| {
            decide(
                black_box(&policy),
                black_box(&parsed),
                black_box(&broke),
                switch::clock::Clock::now(&now),
                100,
                || "A1B2C3".to_string(),
            )
        })
    });
    g.bench_function("stale-cache", |b| {
        b.iter(|| {
            decide(
                black_box(&policy),
                black_box(&parsed),
                black_box(&stale),
                switch::clock::Clock::now(&now),
                10_000,
                || "A1B2C3".to_string(),
            )
        })
    });
    g.finish();
}

criterion_group!(benches, stages, whole_path, declines);
criterion_main!(benches);
