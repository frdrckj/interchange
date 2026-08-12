//! The switch writes its own books, and reconciliation can read them.
//!
//! These exist because the ledger and the reconciler were both built, both
//! tested, and connected to nothing: the switch kept holds in memory, the recon
//! binary read three exported files, and the auth leg of the three-way diff had
//! no producer at all. Every test here asserts a posting that the running
//! settlement path is now responsible for making.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use alloy::primitives::{Address, B256};
use chain::mock::{Fault, MockChainClient};
use iso8583::{Currencies, MccTable, Spec};
use ledger::{HoldStatus, LedgerStore};
use std::sync::Arc;
use switch::clock::MockClock;
use switch::handler::{AfterResponse, Context};
use switch::settle::{settle, RetryPolicy};

const SALT: &[u8] = b"books-test-salt-not-a-secret";
const ACCOUNT: Address = Address::new([0x44; 20]);
const NOW: i64 = 1_786_451_696;

fn cfg(name: &str) -> String {
    format!("{}/../../config/{name}", env!("CARGO_MANIFEST_DIR"))
}

async fn rig(chain: Arc<MockChainClient>) -> (Arc<Context>, Arc<LedgerStore>) {
    let books = Arc::new(LedgerStore::in_memory().await.unwrap());
    let mut ctx = Context::new(
        Spec::load(cfg("spec-ascii.toml")).unwrap(),
        Currencies::load(cfg("currencies.toml")).unwrap(),
        MccTable::load(cfg("mcc.toml")).unwrap(),
        "12345678901",
    )
    .with_clock(Arc::new(MockClock::at(NOW)))
    .with_salt(SALT)
    .with_chain(chain)
    .with_ledger(Arc::clone(&books))
    .with_retry(RetryPolicy {
        attempts: 1,
        initial_backoff: std::time::Duration::from_millis(1),
        max_backoff: std::time::Duration::from_millis(1),
    });
    for pan in switch::token::TEST_PANS {
        ctx = ctx.enrol(pan, ACCOUNT).unwrap();
    }
    (Arc::new(ctx), books)
}

fn lock_job(auth_id: B256, amount_minor: i64, mcc: u16) -> AfterResponse {
    AfterResponse::SubmitLock {
        auth_id,
        account: ACCOUNT,
        amount_token: (amount_minor as u128) * 10_000,
        expiry_unix: (NOW + 604_800) as u64,
        mcc,
        rrn: "622307000042".into(),
        stan: "000042".into(),
        auth_code: "A4F91C".into(),
        amount_minor,
        currency: 840,
        transmission: "0811120000".into(),
        pan_token: switch::token::tokenize(switch::token::TEST_PANS[0], SALT).unwrap(),
    }
}

/// A sink for the 0420 the exposure path tries to send.
fn outbound() -> tokio::sync::mpsc::Sender<bytes::Bytes> {
    tokio::sync::mpsc::channel(8).0
}

#[tokio::test]
async fn a_confirmed_lock_leaves_an_active_hold_in_the_books() {
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, 1_000_000_000));
    let (ctx, books) = rig(chain).await;
    let id = B256::repeat_byte(0x11);

    settle(&ctx, lock_job(id, 1234, 5812), &outbound()).await;

    let h = books
        .hold(&format!("{id:#x}"))
        .await
        .unwrap()
        .expect("the settlement path did not write the hold");
    assert_eq!(h.status, HoldStatus::Active, "a confirmed lock is active");
    assert_eq!(h.amount_minor, 1234);
    assert!(
        h.chain_tx.is_some(),
        "the lock transaction was not recorded"
    );
    // MCC 5812 carries a tolerance, so the ceiling is above the authorization.
    assert!(
        h.max_capture_minor > h.amount_minor,
        "the tolerance was not snapshotted: {} vs {}",
        h.max_capture_minor,
        h.amount_minor
    );
}

#[tokio::test]
async fn a_failed_lock_books_the_shortfall_against_the_exposure_account() {
    // The case the whole project is about. The acquirer has the approval, the
    // lock reverted, and the books have to say so or reconciliation is blind.
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, 1_000_000_000));
    chain.fail_next_lock(Fault::Revert("InsufficientAvailable".into()));
    let (ctx, books) = rig(chain).await;
    let id = B256::repeat_byte(0x22);

    settle(&ctx, lock_job(id, 4500, 5999), &outbound()).await;

    let h = books.hold(&format!("{id:#x}")).await.unwrap().unwrap();
    assert_eq!(h.status, HoldStatus::Exposed);
    assert_eq!(h.exposed_minor, 4500, "the shortfall is the whole amount");

    let parked = books
        .account_balance(ledger::LedgerAccount::Exposure, h.currency)
        .await
        .unwrap();
    assert_ne!(parked, 0, "nothing was parked against the exposure account");
}

#[tokio::test]
async fn a_capture_moves_the_money_in_the_books() {
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, 1_000_000_000));
    let (ctx, books) = rig(chain).await;
    let id = B256::repeat_byte(0x33);
    settle(&ctx, lock_job(id, 1000, 5812), &outbound()).await;

    settle(
        &ctx,
        AfterResponse::SubmitCapture {
            auth_id: id,
            amount_token: 11_800_000,
            amount_minor: 1180,
            rrn: "622307000042".into(),
            stan: "000043".into(),
            closes: true,
        },
        &outbound(),
    )
    .await;

    let h = books.hold(&format!("{id:#x}")).await.unwrap().unwrap();
    assert_eq!(h.captured_minor, 1180, "a tip inside tolerance captures");
    assert_eq!(h.status, HoldStatus::Captured);
}

#[tokio::test]
async fn a_release_closes_the_hold_in_the_books() {
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, 1_000_000_000));
    let (ctx, books) = rig(chain).await;
    let id = B256::repeat_byte(0x44);
    settle(&ctx, lock_job(id, 700, 5812), &outbound()).await;

    settle(
        &ctx,
        AfterResponse::SubmitRelease {
            auth_id: id,
            rrn: "622307000042".into(),
        },
        &outbound(),
    )
    .await;

    let h = books.hold(&format!("{id:#x}")).await.unwrap().unwrap();
    assert_eq!(h.status, HoldStatus::Released);
}

#[tokio::test]
async fn the_books_stay_balanced_through_the_whole_life_of_a_hold() {
    // Double entry is only worth having if it holds. This is the invariant the
    // ledger's own suite checks; asserting it here proves the switch's postings
    // obey it too, rather than only hand-written ones.
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, 1_000_000_000));
    let (ctx, books) = rig(chain).await;

    for (i, amount) in [1234i64, 500, 9000].into_iter().enumerate() {
        let id = B256::repeat_byte(0x50 + i as u8);
        settle(&ctx, lock_job(id, amount, 5812), &outbound()).await;
        settle(
            &ctx,
            AfterResponse::SubmitCapture {
                auth_id: id,
                amount_token: (amount as u128) * 10_000,
                amount_minor: amount,
                rrn: "622307000042".into(),
                stan: "000044".into(),
                closes: true,
            },
            &outbound(),
        )
        .await;
    }

    let bad = books.unbalanced_entries().await.unwrap();
    assert!(bad.is_empty(), "postings that do not sum to zero: {bad:?}");
}

#[tokio::test]
async fn reconciliation_can_read_the_leg_the_switch_writes() {
    // The point of the exercise. Before this, recon's auth leg came from a file
    // nothing produced.
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, 1_000_000_000));
    let (ctx, books) = rig(chain).await;
    settle(
        &ctx,
        lock_job(B256::repeat_byte(0x66), 2500, 5812),
        &outbound(),
    )
    .await;

    let auths = recon::sources::auths_from_ledger(&books).await.unwrap();
    assert_eq!(auths.len(), 1, "the reconciler saw nothing");
    assert_eq!(auths[0].rrn, "622307000042");
    assert_eq!(auths[0].amount_minor, 2500);
    assert_eq!(auths[0].status, "active");
}

#[tokio::test]
async fn a_switch_with_no_ledger_still_settles() {
    // The ledger is bookkeeping, not the authority on money. A switch built
    // without one has to keep working, and every posting site has to tolerate
    // that rather than unwrapping a None.
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, 1_000_000_000));
    let mut ctx = Context::new(
        Spec::load(cfg("spec-ascii.toml")).unwrap(),
        Currencies::load(cfg("currencies.toml")).unwrap(),
        MccTable::load(cfg("mcc.toml")).unwrap(),
        "12345678901",
    )
    .with_clock(Arc::new(MockClock::at(NOW)))
    .with_salt(SALT)
    .with_chain(Arc::clone(&chain) as Arc<dyn chain::ChainClient>);
    for pan in switch::token::TEST_PANS {
        ctx = ctx.enrol(pan, ACCOUNT).unwrap();
    }
    let ctx = Arc::new(ctx);

    let id = B256::repeat_byte(0x77);
    settle(&ctx, lock_job(id, 1234, 5812), &outbound()).await;
    assert_eq!(chain.submission_count(), 1, "the lock still went out");
}
