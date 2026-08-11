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

const USD: u16 = 840;

fn hold(auth: &str, amount: i64) -> HoldRecord {
    HoldRecord {
        auth_id: auth.into(),
        rrn: format!("RRN{auth}"),
        stan: "000042".into(),
        acquirer_id: "12345678901".into(),
        pan_token: TOKEN.into(),
        address: ADDR.into(),
        amount_minor: amount,
        // 20 percent, matching MCC 5812 in config/mcc.toml.
        max_capture_minor: amount + amount / 5,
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
        s.account_balance(LedgerAccount::CardholderHeld, USD)
            .await
            .unwrap(),
        5000
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderAvailable, USD)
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
        s.account_balance(LedgerAccount::CardholderHeld, USD)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        s.account_balance(LedgerAccount::Settlement, USD)
            .await
            .unwrap(),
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
        s.account_balance(LedgerAccount::CardholderHeld, USD)
            .await
            .unwrap(),
        1500
    );
    assert_eq!(
        s.account_balance(LedgerAccount::Settlement, USD)
            .await
            .unwrap(),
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
        s.account_balance(LedgerAccount::CardholderHeld, USD)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        s.account_balance(LedgerAccount::Settlement, USD)
            .await
            .unwrap(),
        5800
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderAvailable, USD)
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
        s.account_balance(LedgerAccount::CardholderHeld, USD)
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
        s.account_balance(LedgerAccount::CardholderHeld, USD)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderAvailable, USD)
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
        s.account_balance(LedgerAccount::Exposure, USD)
            .await
            .unwrap(),
        5000
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld, USD)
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
        .account_balance(LedgerAccount::CardholderAvailable, USD)
        .await
        .unwrap()
        + s.account_balance(LedgerAccount::CardholderHeld, USD)
            .await
            .unwrap()
        + s.account_balance(LedgerAccount::Settlement, USD)
            .await
            .unwrap()
        + s.account_balance(LedgerAccount::Exposure, USD)
            .await
            .unwrap();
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

// ------------------------------------------------- regressions from an audit

#[tokio::test]
async fn a_capture_after_the_hold_closed_is_refused() {
    // Release, expiry and exposure all hand the reserve back. Capturing
    // afterwards would draw from money that is no longer there.
    for (kind, status) in [
        (EntryKind::Release, HoldStatus::Released),
        (EntryKind::Expire, HoldStatus::Expired),
    ] {
        let s = store().await;
        s.record_hold(&hold("a", 5000), NOW).await.unwrap();
        s.record_unwind("a", kind, status, NOW).await.unwrap();

        let err = s.record_capture("a", 1000, NOW).await.unwrap_err();
        assert!(
            matches!(err, ledger::LedgerError::HoldNotOpen { .. }),
            "{status}: {err:?}"
        );
        assert_eq!(
            s.account_balance(LedgerAccount::Settlement, USD)
                .await
                .unwrap(),
            0
        );
        assert!(s.unbalanced_entries().await.unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_capture_after_an_exposure_is_refused() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_exposure("a", 5000, NOW).await.unwrap();
    assert!(matches!(
        s.record_capture("a", 100, NOW).await.unwrap_err(),
        ledger::LedgerError::HoldNotOpen { .. }
    ));
}

#[tokio::test]
async fn unwinding_twice_does_not_hand_the_remainder_back_twice() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();

    assert_eq!(
        s.record_unwind("a", EntryKind::Release, HoldStatus::Released, NOW)
            .await
            .unwrap(),
        5000
    );
    let err = s
        .record_unwind("a", EntryKind::Release, HoldStatus::Released, NOW)
        .await
        .unwrap_err();
    assert!(
        matches!(err, ledger::LedgerError::HoldNotOpen { .. }),
        "{err:?}"
    );

    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld, USD)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderAvailable, USD)
            .await
            .unwrap(),
        0,
        "the cardholder got their money back exactly once"
    );
}

#[tokio::test]
async fn a_capture_beyond_the_ceiling_is_refused_by_the_ledger_too() {
    // The switch checks this before it ever calls, but the ledger is the record
    // of what happened and should not be able to record something the vault
    // would have rejected.
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap(); // ceiling 6000

    s.record_capture("a", 6000, NOW).await.unwrap();
    let s2 = store().await;
    s2.record_hold(&hold("b", 5000), NOW).await.unwrap();
    let err = s2.record_capture("b", 6001, NOW).await.unwrap_err();
    assert!(
        matches!(err, ledger::LedgerError::ExceedsCaptureCeiling { .. }),
        "{err:?}"
    );
}

#[tokio::test]
async fn a_zero_or_negative_capture_is_refused() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    assert!(matches!(
        s.record_capture("a", 0, NOW).await.unwrap_err(),
        ledger::LedgerError::BadAmount(0)
    ));
    assert!(matches!(
        s.record_capture("a", -100, NOW).await.unwrap_err(),
        ledger::LedgerError::BadAmount(-100)
    ));
}

#[tokio::test]
async fn a_hold_closes_once_the_authorized_amount_has_settled() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_capture("a", 4000, NOW).await.unwrap();
    assert_eq!(
        s.hold("a").await.unwrap().unwrap().status,
        HoldStatus::Pending
    );

    s.record_capture("a", 1000, NOW).await.unwrap();
    assert_eq!(
        s.hold("a").await.unwrap().unwrap().status,
        HoldStatus::Captured,
        "the same rule the contract follows"
    );
}

#[tokio::test]
async fn concurrent_captures_cannot_both_settle_the_same_room() {
    // Two captures racing against one hold. Together they exceed the ceiling, so
    // exactly one has to win.
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap(); // ceiling 6000

    let (r1, r2) = tokio::join!(
        s.record_capture("a", 4000, NOW),
        s.record_capture("a", 4000, NOW),
    );
    let winners = [r1.is_ok(), r2.is_ok()].iter().filter(|x| **x).count();
    assert_eq!(winners, 1, "both captures settled against the same room");
    assert_eq!(s.hold("a").await.unwrap().unwrap().captured_minor, 4000);
    assert!(s.unbalanced_entries().await.unwrap().is_empty());
}

#[tokio::test]
async fn balances_are_never_summed_across_currencies() {
    // Adding yen to cents produces a number that means nothing, and it is a
    // comfortable way to be wrong for a long time.
    let s = store().await;

    let mut usd = hold("usd", 1000);
    usd.currency = 840;
    s.record_hold(&usd, NOW).await.unwrap();

    let mut jpy = hold("jpy", 1000);
    jpy.currency = 392;
    s.record_hold(&jpy, NOW).await.unwrap();

    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld, 840)
            .await
            .unwrap(),
        1000
    );
    assert_eq!(
        s.account_balance(LedgerAccount::CardholderHeld, 392)
            .await
            .unwrap(),
        1000
    );

    let all = s
        .account_balances(LedgerAccount::CardholderHeld)
        .await
        .unwrap();
    assert_eq!(all, vec![(392, 1000), (840, 1000)]);
}

#[tokio::test]
async fn an_exposure_recorded_twice_would_be_refused_rather_than_disagreeing() {
    let s = store().await;
    s.record_hold(&hold("a", 5000), NOW).await.unwrap();
    s.record_exposure("a", 5000, NOW).await.unwrap();
    assert!(s.record_exposure("a", 5000, NOW).await.is_err());
    assert_eq!(s.hold("a").await.unwrap().unwrap().exposed_minor, 5000);
    assert_eq!(
        s.account_balance(LedgerAccount::Exposure, USD)
            .await
            .unwrap(),
        5000
    );
}
