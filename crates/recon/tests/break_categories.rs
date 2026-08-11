//! Phase 7 acceptance: each of the eight break categories is detectable, and
//! none of them fires on traffic that is fine.
//!
//! The false positive half matters as much as the other. A report that cries
//! wolf on a normal day is a report nobody reads on the day it matters.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use recon::breaks::{BreakCode, Reconciler};
use recon::sources::{AuthRecord, ChainEvent, ChainEventKind, ClearingRecord};
use recon::Report;

const ACQ: &str = "12345678901";

fn currencies() -> iso8583::Currencies {
    iso8583::Currencies::load(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/currencies.toml"
    ))
    .unwrap()
}

fn auth(rrn: &str, amount: i64, tolerance_bps: i64) -> AuthRecord {
    AuthRecord {
        rrn: rrn.into(),
        stan: "000042".into(),
        acquirer_id: ACQ.into(),
        transmission: "0811120000".into(),
        amount_minor: amount,
        max_capture_minor: amount + amount * tolerance_bps / 10_000,
        currency: 840,
        mcc: 5812,
        status: "active".into(),
        captured_minor: 0,
        exposed_minor: 0,
    }
}

fn clearing(rrn: &str, amount: i64) -> ClearingRecord {
    ClearingRecord {
        rrn: rrn.into(),
        stan: "000900".into(),
        acquirer_id: ACQ.into(),
        mti: "0220".into(),
        amount_minor: amount,
        currency: 840,
        mcc: 5812,
        local_date: "0811".into(),
        local_time: "120000".into(),
        terminal_id: "TERM0001".into(),
    }
}

fn event(rrn: &str, kind: ChainEventKind, token: u128) -> ChainEvent {
    let id = chain::auth_id(rrn, "000042", ACQ);
    ChainEvent {
        auth_id: format!("{id:x}"),
        kind,
        amount_token: token,
        block: 100,
    }
}

fn run(auths: Vec<AuthRecord>, clearings: Vec<ClearingRecord>, chain: Vec<ChainEvent>) -> Report {
    let r = Reconciler::new(currencies(), auths, clearings, chain);
    Report::new(r.matched(), r.run())
}

// ---------------------------------------------------------------- the clean day

#[test]
fn a_transaction_that_went_right_produces_no_breaks() {
    let report = run(
        vec![auth("RRN000000001", 1000, 2000)],
        vec![clearing("RRN000000001", 1000)],
        vec![
            event("RRN000000001", ChainEventKind::Locked, 10_000_000),
            event("RRN000000001", ChainEventKind::Captured, 10_000_000),
        ],
    );
    assert!(report.clean(), "{}", report.to_text());
    assert_eq!(report.matched, 1);
}

#[test]
fn a_tip_inside_tolerance_is_not_a_break() {
    let report = run(
        vec![auth("RRN000000002", 1000, 2000)],
        vec![clearing("RRN000000002", 1180)],
        vec![event("RRN000000002", ChainEventKind::Captured, 11_800_000)],
    );
    assert!(report.clean(), "{}", report.to_text());
}

#[test]
fn a_split_shipment_is_not_a_duplicate() {
    // Two presentments for one authorization with different amounts summing
    // inside the authorized total. Legitimate, and must not read as B06 or B03.
    let report = run(
        vec![auth("RRN000000003", 1000, 0)],
        vec![clearing("RRN000000003", 400), clearing("RRN000000003", 600)],
        vec![
            event("RRN000000003", ChainEventKind::Captured, 4_000_000),
            event("RRN000000003", ChainEventKind::Captured, 6_000_000),
        ],
    );
    assert!(report.clean(), "{}", report.to_text());
}

#[test]
fn a_released_hold_with_no_clearing_is_not_a_break() {
    // A reversal. Nobody cleared it because nobody was going to.
    let mut a = auth("RRN000000004", 1000, 0);
    a.status = "released".into();
    let report = run(
        vec![a],
        vec![],
        vec![event("RRN000000004", ChainEventKind::Released, 0)],
    );
    assert!(report.clean(), "{}", report.to_text());
}

// ------------------------------------------------------------- each break code

#[test]
fn b01_authorized_never_cleared_and_expired() {
    let mut a = auth("RRN000000010", 5000, 0);
    a.status = "expired".into();
    let report = run(
        vec![a],
        vec![],
        vec![event("RRN000000010", ChainEventKind::Expired, 0)],
    );
    assert!(report.has(BreakCode::B01), "{}", report.to_text());
    let b = report
        .breaks
        .iter()
        .find(|b| b.code == BreakCode::B01)
        .unwrap();
    assert_eq!(b.amount_minor, 5000);
}

#[test]
fn b02_cleared_with_no_authorization() {
    let report = run(vec![], vec![clearing("RRN000000011", 2500)], vec![]);
    assert!(report.has(BreakCode::B02), "{}", report.to_text());
    assert!(
        !report.has(BreakCode::B05),
        "an unauthorized clearing is B02, not also B05: {}",
        report.to_text()
    );
}

#[test]
fn b03_cleared_beyond_the_tolerance() {
    // No tolerance at this category, so 1300 against 1000 is 300 over.
    let report = run(
        vec![auth("RRN000000012", 1000, 0)],
        vec![clearing("RRN000000012", 1300)],
        vec![event("RRN000000012", ChainEventKind::Captured, 13_000_000)],
    );
    assert!(report.has(BreakCode::B03), "{}", report.to_text());
    let b = report
        .breaks
        .iter()
        .find(|b| b.code == BreakCode::B03)
        .unwrap();
    assert_eq!(b.amount_minor, 300, "the report says how far over");
}

#[test]
fn b04_settled_onchain_with_no_clearing_record() {
    let report = run(
        vec![auth("RRN000000013", 1000, 0)],
        vec![],
        vec![event("RRN000000013", ChainEventKind::Captured, 10_000_000)],
    );
    assert!(report.has(BreakCode::B04), "{}", report.to_text());
    let b = report
        .breaks
        .iter()
        .find(|b| b.code == BreakCode::B04)
        .unwrap();
    assert_eq!(
        b.amount_minor, 1000,
        "token units are converted back for the reader"
    );
}

#[test]
fn b05_cleared_with_nothing_settled_onchain() {
    let report = run(
        vec![auth("RRN000000014", 1000, 0)],
        vec![clearing("RRN000000014", 1000)],
        vec![event("RRN000000014", ChainEventKind::Locked, 10_000_000)],
    );
    assert!(report.has(BreakCode::B05), "{}", report.to_text());
}

#[test]
fn b06_the_same_presentment_twice() {
    let report = run(
        vec![auth("RRN000000015", 1000, 2000)],
        vec![clearing("RRN000000015", 600), clearing("RRN000000015", 600)],
        vec![event("RRN000000015", ChainEventKind::Captured, 12_000_000)],
    );
    assert!(report.has(BreakCode::B06), "{}", report.to_text());
    let b = report
        .breaks
        .iter()
        .find(|b| b.code == BreakCode::B06)
        .unwrap();
    assert_eq!(b.amount_minor, 600, "the duplicate is worth one of the two");
}

#[test]
fn b07_authorized_and_cleared_in_different_currencies() {
    let mut c = clearing("RRN000000016", 1000);
    c.currency = 392;
    let report = run(
        vec![auth("RRN000000016", 1000, 0)],
        vec![c],
        vec![event("RRN000000016", ChainEventKind::Captured, 10_000_000)],
    );
    assert!(report.has(BreakCode::B07), "{}", report.to_text());
}

#[test]
fn b08_approved_and_never_backed() {
    let mut a = auth("RRN000000017", 1234, 0);
    a.status = "exposed".into();
    a.exposed_minor = 1234;
    let report = run(vec![a], vec![], vec![]);
    assert!(report.has(BreakCode::B08), "{}", report.to_text());
    let b = report
        .breaks
        .iter()
        .find(|b| b.code == BreakCode::B08)
        .unwrap();
    assert_eq!(b.amount_minor, 1234);
}

#[test]
fn an_exposure_does_not_also_report_every_downstream_symptom() {
    // A lock that never landed means there is no capture, and saying so three
    // more ways buries the one line that matters.
    let mut a = auth("RRN000000018", 1234, 0);
    a.status = "exposed".into();
    a.exposed_minor = 1234;
    let report = run(vec![a], vec![clearing("RRN000000018", 1234)], vec![]);
    assert!(report.has(BreakCode::B08));
    assert!(!report.has(BreakCode::B05), "{}", report.to_text());
    assert_eq!(report.breaks.len(), 1, "{}", report.to_text());
}

// ------------------------------------------------------------------ completeness

#[test]
fn every_break_category_in_the_spec_is_reachable() {
    // If a code exists and nothing can produce it, the report is lying about its
    // own coverage.
    let mut a01 = auth("R01", 1000, 0);
    a01.status = "expired".into();
    let mut a08 = auth("R08", 1000, 0);
    a08.status = "exposed".into();
    a08.exposed_minor = 1000;
    let mut c07 = clearing("R07", 1000);
    c07.currency = 392;

    let report = run(
        vec![
            a01,
            auth("R03", 1000, 0),
            auth("R04", 1000, 0),
            auth("R05", 1000, 0),
            auth("R06", 1000, 2000),
            auth("R07", 1000, 0),
            a08,
        ],
        vec![
            clearing("R02", 1000),
            clearing("R03", 1300),
            clearing("R05", 1000),
            clearing("R06", 500),
            clearing("R06", 500),
            c07,
        ],
        vec![
            event("R03", ChainEventKind::Captured, 13_000_000),
            event("R04", ChainEventKind::Captured, 10_000_000),
            event("R06", ChainEventKind::Captured, 10_000_000),
            event("R07", ChainEventKind::Captured, 10_000_000),
        ],
    );

    for code in BreakCode::ALL {
        assert!(
            report.has(code),
            "{code} was never produced\n{}",
            report.to_text()
        );
    }
}

#[test]
fn a_day_of_clean_traffic_produces_nothing_at_all() {
    // Fifty ordinary transactions. Any break here is a false positive, and a
    // report that cries wolf is a report nobody reads.
    let mut auths = Vec::new();
    let mut clearings = Vec::new();
    let mut events = Vec::new();
    for n in 0..50i64 {
        let rrn = format!("RRN{n:09}");
        let amount = 100 + n * 37;
        auths.push(AuthRecord {
            rrn: rrn.clone(),
            ..auth(&rrn, amount, 2000)
        });
        clearings.push(clearing(&rrn, amount));
        let token = (amount as u128) * 10_000;
        events.push(event(&rrn, ChainEventKind::Locked, token));
        events.push(event(&rrn, ChainEventKind::Captured, token));
    }

    let report = run(auths, clearings, events);
    assert!(report.clean(), "{}", report.to_text());
    assert_eq!(report.matched, 50);
}

#[test]
fn the_fallback_key_matches_when_a_clearing_record_has_no_rrn() {
    // RRN is the primary key. When one is missing the acquirer's own reference
    // has to carry it, or the record looks like a force post.
    let mut a = auth("", 1000, 0);
    a.stan = "000777".into();
    a.transmission = "120000".into();
    let mut c = clearing("", 1000);
    c.stan = "000777".into();
    c.local_time = "120000".into();

    let report = run(vec![a], vec![c], vec![]);
    assert!(
        !report.has(BreakCode::B02),
        "the fallback key failed to match: {}",
        report.to_text()
    );
    assert_eq!(report.matched, 1);
}

#[test]
fn a_chain_event_for_an_authorization_nobody_has_is_still_reported() {
    // Money left the vault and the switch has no record of why. That has to
    // surface rather than being silently unmatched.
    let stray = ChainEvent {
        auth_id: "ff".repeat(32),
        kind: ChainEventKind::Captured,
        amount_token: 5_000_000,
        block: 99,
    };
    let report = run(vec![], vec![], vec![stray]);
    assert!(report.has(BreakCode::B04), "{}", report.to_text());
}
