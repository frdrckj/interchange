//! Phase 9 acceptance for the event stream.
//!
//! Two of the criteria are about not lying to the visitor: no event payload may
//! contain a card number, and a decline must show exactly the check that caused
//! it. A checklist that says everything passed next to a declined transaction
//! teaches the opposite of the truth.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use alloy::primitives::Address;
use chrono::{TimeZone, Utc};
use iso8583::{Currencies, FieldValue, Message, Mti, Spec};
use switch::auth::{decide_explained, AccountView, AuthPolicy, CheckRecord, Decision};
use switch::cache::{CacheConfig, CachedBalance};
use switch::demo::wire;
use switch::handler::ResponseCode;
use switch::policy::{Limits, RecentActivity};

fn cfg(name: &str) -> String {
    format!("{}/../../config/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn spec() -> Spec {
    Spec::load(cfg("spec-ascii.toml")).unwrap()
}

fn currencies() -> Currencies {
    Currencies::load(cfg("currencies.toml")).unwrap()
}

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 8, 11, 12, 0, 0)
        .single()
        .unwrap_or_default()
}

fn request(amount: &str, currency: &str) -> Message {
    let mut m = Message::new(Mti::AUTH_REQUEST);
    m.set(2, FieldValue::text("4111111111111111")).unwrap();
    m.set(3, FieldValue::text("000000")).unwrap();
    m.set(4, FieldValue::text(amount)).unwrap();
    m.set(7, FieldValue::text("0811120000")).unwrap();
    m.set(11, FieldValue::text("000042")).unwrap();
    m.set(14, FieldValue::text("3012")).unwrap();
    m.set(18, FieldValue::text("5812")).unwrap();
    m.set(22, FieldValue::text("051")).unwrap();
    m.set(37, FieldValue::text("622307000042")).unwrap();
    m.set(49, FieldValue::text(currency)).unwrap();
    m
}

fn account(balance: u128) -> AccountView {
    AccountView {
        address: Address::repeat_byte(0x33),
        cached: Some(CachedBalance {
            available: balance,
            block: 100,
        }),
        active_holds: 0,
        inflight_locks: 0,
        activity: RecentActivity::default(),
    }
}

struct Env {
    currencies: Currencies,
    limits: Limits,
    cache: CacheConfig,
}

impl Env {
    fn new() -> Self {
        Env {
            currencies: currencies(),
            limits: Limits::default(),
            cache: CacheConfig::default(),
        }
    }
    fn policy(&self) -> AuthPolicy<'_> {
        AuthPolicy {
            currencies: &self.currencies,
            limits: &self.limits,
            cache: &self.cache,
            acquirer_id: "12345678901",
            hold_duration_secs: 604_800,
        }
    }
}

fn run(env: &Env, m: &Message, acc: &AccountView, head: u64) -> (Decision, Vec<CheckRecord>) {
    let parsed = switch::auth::parse(m).unwrap();
    let mut checks = Vec::new();
    let d = decide_explained(
        &env.policy(),
        &parsed,
        acc,
        now(),
        head,
        || "A4F91C".into(),
        Some(&mut checks),
    );
    (d, checks)
}

/// Which check is supposed to be blamed for which response code.
fn expected_blame(code: ResponseCode) -> &'static str {
    match code {
        ResponseCode::ExpiredCard => "card_expiry",
        ResponseCode::InsufficientFunds => "sufficient_funds",
        ResponseCode::ExceedsWithdrawalLimit => "daily_limit",
        ResponseCode::Inoperative => "cache_freshness",
        ResponseCode::InvalidTransaction => "currency_known",
        ResponseCode::NotPermitted => "mcc_or_velocity",
        other => panic!("no blame mapping for {other:?}"),
    }
}

#[test]
fn a_decline_blames_exactly_one_check_and_it_matches_the_response_code() {
    let env = Env::new();
    let plenty = account(1_000_000_000);

    let mut expired = request("000000001234", "840");
    expired.set(14, FieldValue::text("2501")).unwrap();

    let mut blocked = request("000000001234", "840");
    blocked.set(18, FieldValue::text("7995")).unwrap();

    let mut maxed = plenty;
    maxed.activity.spend_today_minor = env.limits.daily_amount_minor;

    let mut fast = plenty;
    fast.activity.count_in_window = env.limits.velocity_count;

    let mut unknown_cache = plenty;
    unknown_cache.cached = None;

    let cases: Vec<(&str, Message, AccountView, u64)> = vec![
        ("expired card", expired, plenty, 100),
        ("blocked mcc", blocked, plenty, 100),
        ("daily limit", request("000000001234", "840"), maxed, 100),
        ("velocity", request("000000001234", "840"), fast, 100),
        (
            "unknown currency",
            request("000000001234", "999"),
            plenty,
            100,
        ),
        (
            "insufficient",
            request("000000001234", "840"),
            account(1),
            100,
        ),
        (
            "stale cache",
            request("000000001234", "840"),
            plenty,
            100_000,
        ),
        (
            "no cache",
            request("000000001234", "840"),
            unknown_cache,
            100,
        ),
    ];

    for (name, msg, acc, head) in cases {
        let (d, checks) = run(&env, &msg, &acc, head);
        let Decision::Decline(code) = d else {
            panic!("{name} should decline, got {d:?}");
        };

        let failed: Vec<&CheckRecord> = checks.iter().filter(|c| !c.passed).collect();
        assert_eq!(
            failed.len(),
            1,
            "{name}: expected exactly one failed check, got {:?}",
            checks
        );

        let blamed = failed[0].name;
        let want = expected_blame(code);
        let ok = if want == "mcc_or_velocity" {
            blamed == "mcc_allowed" || blamed == "velocity"
        } else {
            blamed == want
        };
        assert!(
            ok,
            "{name}: response {} blamed {blamed}, expected {want}",
            code.as_de39()
        );

        // And the failure is the last thing recorded, because the decision stops
        // there. A check after the failure would mean the list is reconstructed
        // rather than observed.
        assert_eq!(
            checks.last().map(|c| c.name),
            Some(blamed),
            "{name}: the failed check is not the last one"
        );
    }
}

#[test]
fn an_approval_has_no_failed_checks_and_shows_its_reasoning() {
    let env = Env::new();
    let (d, checks) = run(
        &env,
        &request("000000001234", "840"),
        &account(1_000_000_000),
        100,
    );
    assert!(matches!(d, Decision::Approve(_)), "{d:?}");
    assert!(checks.iter().all(|c| c.passed), "{checks:?}");

    // The checklist is the point: it should name every gate, not just say yes.
    let names: Vec<&str> = checks.iter().map(|c| c.name).collect();
    for want in [
        "card_expiry",
        "mcc_allowed",
        "velocity",
        "daily_limit",
        "currency_known",
        "sufficient_funds",
        "cache_freshness",
    ] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
}

#[test]
fn checks_carry_numbers_a_reader_can_check_for_themselves() {
    let env = Env::new();
    let (_, checks) = run(
        &env,
        &request("000000001234", "840"),
        &account(1_000_000_000),
        100,
    );
    let funds = checks
        .iter()
        .find(|c| c.name == "sufficient_funds")
        .unwrap();
    let detail = funds.detail.clone().unwrap_or_default();
    assert!(detail.contains("12340000"), "{detail}");
    assert!(detail.contains(">="), "{detail}");

    let fresh = checks.iter().find(|c| c.name == "cache_freshness").unwrap();
    assert!(
        fresh
            .detail
            .clone()
            .unwrap_or_default()
            .contains("limit 50"),
        "{fresh:?}"
    );
}

#[test]
fn recording_checks_does_not_change_the_decision() {
    // The explainer must not be able to alter what the switch decided.
    let env = Env::new();
    for (amount, acc, head) in [
        ("000000001234", account(1_000_000_000), 100u64),
        ("000000001234", account(1), 100),
        ("000000001234", account(1_000_000_000), 100_000),
    ] {
        let m = request(amount, "840");
        let parsed = switch::auth::parse(&m).unwrap();
        let plain = switch::auth::decide(&env.policy(), &parsed, &acc, now(), head, || {
            "A4F91C".into()
        });
        let (explained, _) = run(&env, &m, &acc, head);
        assert_eq!(plain, explained);
    }
}

// ------------------------------------------------------------------ redaction

#[test]
fn no_event_payload_ever_contains_a_test_pan() {
    // Acceptance criterion, asserted against the real constants rather than a
    // lookalike, and over every message shape the explainer will show.
    let spec = spec();
    let currencies = currencies();

    let mut with_pin = request("000000004500", "840");
    with_pin
        .set(
            52,
            FieldValue::binary(vec![0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4]),
        )
        .unwrap();

    let mut amex = request("000000004500", "840");
    amex.set(2, FieldValue::text("378282246310005")).unwrap();

    let mut mastercard = request("000000004500", "840");
    mastercard
        .set(2, FieldValue::text("5555555555554444"))
        .unwrap();

    for (name, m) in [
        ("visa", request("000000004500", "840")),
        ("with pin", with_pin),
        ("amex", amex),
        ("mastercard", mastercard),
    ] {
        let e = wire::describe(&m, &spec, &currencies, "rx").unwrap();
        let json = serde_json::to_string(&e).unwrap();

        for pan in switch::token::TEST_PANS {
            assert!(!json.contains(pan), "{name}: {pan} is in the payload");
            let as_hex: String = pan
                .bytes()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join("");
            assert!(!json.contains(&as_hex), "{name}: {pan} is in the hex");
        }
        assert!(
            !json.to_lowercase().contains("deadbeef"),
            "{name}: PIN block"
        );
    }
}

#[test]
fn the_masked_form_is_still_recognisable_to_a_cardholder() {
    // Redaction that hides everything teaches nothing. First six and last four
    // is what a receipt shows and what a visitor expects to see.
    assert_eq!(
        wire::mask_pan("4111111111111111"),
        "411111\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}1111"
    );
}

#[test]
fn the_hex_the_browser_gets_is_the_masked_hex() {
    // The pane draws from `hex`. If that were the unmasked bytes, the field
    // table could show dots while the grid showed the card number.
    let e = wire::describe(
        &request("000000004500", "840"),
        &spec(),
        &currencies(),
        "rx",
    )
    .unwrap();
    let pan_seg = e.segments.iter().find(|s| s.de == Some(2)).unwrap();
    let reassembled: String = e.segments.iter().map(|s| s.hex.as_str()).collect();
    assert_eq!(reassembled, e.hex, "the grid and the segments disagree");
    // 2e is '.', the mask byte.
    assert!(pan_seg.hex.contains("2e2e2e"), "{}", pan_seg.hex);
}
