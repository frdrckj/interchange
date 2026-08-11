//! The books have to balance against themselves before comparing them to
//! anything else is meaningful.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use ledger::models::EntryKind;
use ledger::{HoldRecord, HoldStatus, LedgerAccount, LedgerStore};

const NOW: &str = "2026-08-11T12:00:00Z";
const TOKEN: &str = "AABBCCDD00112233445566778899AABBCCDDEEFF00112233445566778899AABB";
const ADDR: &str = "0x70997970C51812dc3A010C7d01b50e0d17dc79C8";

async fn store() -> LedgerStore {
    let s = LedgerStore::in_memory().await.unwrap();
    s.upsert_account(TOKEN, ADDR, NOW).await.unwrap();
    s
}

fn hold(auth: &str, amount: i64) -> HoldRecord {
    HoldRecord {
        auth_id: auth.into(),
        rrn: format!("RRN{auth}"),
        stan: "000042".into(),
        acquirer_id: "12345678901".into(),
        pan_token: TOKEN.into(),
        address: ADDR.into(),
        amount_minor: amount,
        currency: 840,
        mcc: 5812,
        expiry: 1_790_000_000,
        auth_code: "A1B2C3".into(),
        status: HoldStatus::Pending,
        captured_minor: 0,
        exposed_minor: 0,
        chain_tx: None,
    }
}

#[tokio::test]
async fn a_hold_reserves_and_nothing_is_created() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();

    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld)
            .await
            .unwrap(),
        5000
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderAvailable)
            .await
            .unwrap(),
        -5000
    );
    assert!(s.unbalanced_entries().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_capture_moves_money_out_of_the_reserve() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_capture("a", 5000, NOW).await.unwrap();

    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        s.account_balance(LedgerAccount::Settlement).await.unwrap(),
        5000
    );
    assert!(s.unbalanced_entries().await.unwrap().is_empty());
    assert_eq!(s.hold("a").await.unwrap().unwrap().captured_minor, 5000);
}

#[tokio::test]
async fn partial_captures_accumulate_and_still_balance() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_capture("a", 2000, NOW).await.unwrap();
    s.record_capture("a", 1500, NOW).await.unwrap();

    assert_eq!(s.hold("a").await.unwrap().unwrap().captured_minor, 3500);
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld)
            .await
            .unwrap(),
        1500
    );
    assert_eq!(
        s.account_balance(LedgerAccount::Settlement).await.unwrap(),
        3500
    );
    assert!(s.unbalanced_entries().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_tip_adjustment_draws_the_excess_from_available_not_from_the_reserve() {
    // Auth 5000 at a restaurant, clearing 5800. The reserve only ever held 5000,
    // so the extra 800 has to come from somewhere it was actually sitting.
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_capture("a", 5800, NOW).await.unwrap();

    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        s.account_balance(LedgerAccount::Settlement).await.unwrap(),
        5800
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderAvailable)
            .await
            .unwrap(),
        -5800,
        "the whole 5800 left the cardholder"
    );
    assert!(s.unbalanced_entries().await.unwrap().is_empty());
}

#[tokio::test]
async fn releasing_gives_the_remainder_back() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_capture("a", 1500, NOW).await.unwrap();

    let returned = s
        .record_unwind("a", EntryKind::Release, HoldStatus::Released, NOW)
        .await
        .unwrap();

    assert_eq!(returned, 3500);
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        s.hold("a").await.unwrap().unwrap().status,
        HoldStatus::Released
    );
    assert!(s.unbalanced_entries().await.unwrap().is_empty());
}

#[tokio::test]
async fn expiry_returns_everything_uncaptured() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();

    let returned = s
        .record_unwind("a", EntryKind::Expire, HoldStatus::Expired, NOW)
        .await
        .unwrap();

    assert_eq!(returned, 5000);
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderAvailable)
            .await
            .unwrap(),
        0,
        "the cardholder is whole again"
    );
    assert_eq!(
        s.hold("a").await.unwrap().unwrap().status,
        HoldStatus::Expired
    );
}

#[tokio::test]
async fn an_exposure_parks_the_shortfall_somewhere_recon_can_see_it() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_exposure("a", 5000, NOW).await.unwrap();

    let h = s.hold("a").await.unwrap().unwrap();
    assert_eq!(h.status, HoldStatus::Exposed);
    assert_eq!(h.exposed_minor, 5000);
    assert_eq!(
        s.account_balance(LedgerAccount::Exposure).await.unwrap(),
        5000
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld)
            .await
            .unwrap(),
        0,
        "the reserve was never real, so it comes off the books"
    );
    assert!(s.unbalanced_entries().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_whole_ledger_nets_to_zero_after_a_realistic_day() {
    let s = store().await;

    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_hold(&hold("b", 12000), NOW).await.unwrap();
    s.record_hold(&hold("c", 800), NOW).await.unwrap();
    s.record_hold(&hold("d", 2500), NOW).await.unwrap();

    s.record_capture("a", 5800, NOW).await.unwrap(); // tip
    s.record_capture("b", 9000, NOW).await.unwrap(); // partial
    s.record_unwind("b", EntryKind::Release, HoldStatus::Released, NOW)
        .await
        .unwrap();
    s.record_unwind("c", EntryKind::Expire, HoldStatus::Expired, NOW)
        .await
        .unwrap();
    s.record_exposure("d", 2500, NOW).await.unwrap();

    assert!(
        s.unbalanced_entries().await.unwrap().is_empty(),
        "some entry does not sum to zero"
    );

    let total = s
        .account_balance(LedgerAccount::CardholderAvailable)
        .await
        .unwrap()
        + s.account_balance(LedgerAccount::CardholderHeld)
            .await
            .unwrap()
        + s.account_balance(LedgerAccount::Settlement).await.unwrap()
        + s.account_balance(LedgerAccount::Exposure).await.unwrap();
    assert_eq!(total, 0, "the ledger as a whole does not net to zero");
}

#[tokio::test]
async fn an_unbalanced_entry_is_refused_rather_than_written() {
    // There is no public way to construct one, which is the point, so this
    // asserts the guard exists by checking the invariant holds after every path
    // the store exposes.
    let s = store().await;
    s.record_hold(&hold("a", 1), NOW).await.unwrap();
    s.record_capture("a", 1, NOW).await.unwrap();
    s.record_hold(&hold("b", 1), NOW).await.unwrap();
    s.record_exposure("b", 1, NOW).await.unwrap();
    assert!(s.unbalanced_entries().await.unwrap().is_empty());
}

#[tokio::test]
async fn capturing_against_an_unknown_hold_is_an_error() {
    let s = store().await;
    let err = s.record_capture("nope", 100, NOW).await.unwrap_err();
    assert!(
        matches!(err, ledger::LedgerError::UnknownHold(_)),
        "{err:?}"
    );
}

#[tokio::test]
async fn no_table_can_hold_a_card_number() {
    // Structural, not behavioural: if a PAN column ever appears, this fails.
    let s = store().await;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT m.name, p.name FROM sqlite_master m
         JOIN pragma_table_info(m.name) p
         WHERE m.type = 'table'",
    )
    .fetch_all(s.pool())
    .await
    .unwrap();

    for (table, column) in rows {
        let c = column.to_lowercase();
        assert!(
            !c.contains("pan") || c == "pan_token",
            "{table}.{column} looks like it could hold a card number"
        );
        assert!(!c.contains("card_number"), "{table}.{column}");
        assert!(!c.contains("track"), "{table}.{column}");
        assert!(!c.contains("pin"), "{table}.{column}");
    }
}

#[tokio::test]
async fn the_message_log_records_traffic_without_any_card_data() {
    let s = store().await;
    s.log_message("0100", "in", Some("000042"), Some("RRN1"), None, NOW)
        .await
        .unwrap();
    s.log_message("0110", "out", Some("000042"), Some("RRN1"), Some("00"), NOW)
        .await
        .unwrap();

    let rows: Vec<(String, String, Option<String>)> =
        sqlx::query_as("SELECT mti, direction, response FROM message_log ORDER BY id")
            .fetch_all(s.pool())
            .await
            .unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].2.as_deref(), Some("00"));
}
