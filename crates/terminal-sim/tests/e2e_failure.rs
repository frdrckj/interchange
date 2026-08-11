//! Phase 6 acceptance.
//!
//! chain-fail deterministically produces a 0420 and an exposure entry, and the
//! withdrawal race never leaves a hold larger than the money behind it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use alloy::primitives::Address;
use chain::mock::{Call, Fault, MockChainClient};
use iso8583::{Currencies, MccTable, Mti, Spec};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use switch::clock::MockClock;
use switch::settle::RetryPolicy;
use switch::{Context, Server};
use terminal_sim::builder::{auth_request, rrn, Sale};
use terminal_sim::client::Terminal;

const SALT: &[u8] = b"0123456789abcdef0123456789abcdef";
const ACCOUNT: Address = Address::repeat_byte(0x66);
const BALANCE: u128 = 1_000_000_000;

fn spec() -> Spec {
    Spec::load(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/spec-ascii.toml"
    ))
    .unwrap()
}

struct Harness {
    addr: SocketAddr,
    chain: Arc<MockChainClient>,
    ctx: Arc<Context>,
}

async fn start(chain_balance: u128) -> Harness {
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, chain_balance));

    let mut ctx = Context::new(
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
    .with_clock(Arc::new(MockClock::at(1786451696)))
    .with_salt(SALT)
    .with_chain(chain.clone())
    .with_retry(RetryPolicy {
        attempts: 3,
        initial_backoff: Duration::from_millis(2),
        max_backoff: Duration::from_millis(8),
    });

    for pan in switch::token::TEST_PANS {
        ctx = ctx.enrol(pan, ACCOUNT).unwrap();
    }
    // The cache says the money is there, which is the whole setup for a race:
    // the switch believes one thing and the chain knows another.
    ctx.cache.put(ACCOUNT, BALANCE, 100);
    ctx.set_head(100);

    let ctx = Arc::new(ctx);
    let server = Server::bind("127.0.0.1:0".parse().unwrap(), ctx.clone())
        .await
        .unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());
    Harness { addr, chain, ctx }
}

async fn terminal(addr: SocketAddr) -> Terminal {
    Terminal::connect(addr, spec(), "12345678901")
        .await
        .unwrap()
}

// ----------------------------------------------------------- approved, unbacked

#[tokio::test]
async fn a_reverted_lock_produces_a_0420_and_an_exposure() {
    let h = start(BALANCE).await;
    let mut term = terminal(h.addr).await;

    // Arm the failure against the exact authorization this scenario will make.
    let now = chrono::Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    let auth_id = chain::auth_id(&reference, &stan, "12345678901");
    h.chain
        .fail_lock(auth_id, Fault::Revert("InsufficientAvailable".into()));

    let sale = Sale::default();
    let approval = term
        .exchange_matching(&auth_request(&sale, &stan, &reference, now).unwrap())
        .await
        .unwrap();
    assert_eq!(approval.text(39), Some("00"), "the acquirer was told yes");

    let advice = tokio::time::timeout(Duration::from_secs(10), term.recv())
        .await
        .expect("no 0420 arrived, so the acquirer never learned the approval was empty")
        .unwrap();

    assert_eq!(advice.mti(), Mti::REVERSAL_ADVICE);
    assert_eq!(advice.text(39), Some("91"));
    assert_eq!(advice.text(37), Some(reference.as_str()));

    let ode = iso8583::OriginalDataElements::parse(advice.text(90).unwrap()).unwrap();
    assert_eq!(ode.stan, stan, "DE 90 must name the original");
    assert_eq!(ode.mti, Mti::AUTH_REQUEST);

    // And the exposure is on the books with the amount at risk.
    assert_eq!(h.ctx.exposure.count(), 1);
    assert_eq!(h.ctx.exposure.total(), 12_340_000);
    let e = h.ctx.exposure.find(auth_id).unwrap();
    assert_eq!(e.rrn, reference);
    assert!(e.reason.contains("InsufficientAvailable"), "{}", e.reason);
}

#[tokio::test]
async fn a_revert_is_tried_once_and_not_retried() {
    let h = start(BALANCE).await;
    let mut term = terminal(h.addr).await;
    let now = chrono::Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    h.chain.fail_lock(
        chain::auth_id(&reference, &stan, "12345678901"),
        Fault::Revert("nope".into()),
    );

    term.exchange_matching(&auth_request(&Sale::default(), &stan, &reference, now).unwrap())
        .await
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(10), term.recv()).await;

    assert_eq!(
        h.chain.submission_count(),
        1,
        "a revert will say the same thing again, so retrying only burns time"
    );
}

#[tokio::test]
async fn a_transient_failure_recovers_without_telling_the_acquirer_anything() {
    let h = start(BALANCE).await;
    let mut term = terminal(h.addr).await;
    let now = chrono::Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    h.chain.fail_lock(
        chain::auth_id(&reference, &stan, "12345678901"),
        Fault::TransientTimes(2),
    );

    let approval = term
        .exchange_matching(&auth_request(&Sale::default(), &stan, &reference, now).unwrap())
        .await
        .unwrap();
    assert_eq!(approval.text(39), Some("00"));

    // It should recover, so no advice, and no exposure.
    let advice = tokio::time::timeout(Duration::from_millis(600), term.recv()).await;
    assert!(
        advice.is_err(),
        "a recoverable blip must not raise an advice"
    );
    assert_eq!(h.ctx.exposure.count(), 0);
    assert_eq!(h.chain.submission_count(), 3, "two failures then success");
}

#[tokio::test]
async fn a_failed_lock_gives_the_spending_room_back() {
    // The reservation was speculative and it lost. Keeping it would starve the
    // account for a transaction that never happened.
    let h = start(BALANCE).await;
    let mut term = terminal(h.addr).await;
    let now = chrono::Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    h.chain.fail_lock(
        chain::auth_id(&reference, &stan, "12345678901"),
        Fault::Revert("nope".into()),
    );

    term.exchange_matching(&auth_request(&Sale::default(), &stan, &reference, now).unwrap())
        .await
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(10), term.recv()).await;

    assert_eq!(
        h.ctx.holds.reserved_for(ACCOUNT).total(),
        0,
        "the room is back"
    );
    // But the authorization is still remembered, so it cannot be approved again.
    let repeat = term
        .exchange_matching(&auth_request(&Sale::default(), &stan, &reference, now).unwrap())
        .await
        .unwrap();
    assert_ne!(
        repeat.text(39),
        Some("00"),
        "a failed authorization was approved a second time"
    );
}

// ------------------------------------------------------------ withdrawal race

#[tokio::test]
async fn the_withdrawal_race_never_over_commits_the_account() {
    // The user moves their money between the switch reading the balance and the
    // lock landing. The chain is the truth and it says no. What must not happen
    // is a hold larger than the money behind it.
    let h = start(BALANCE).await;
    let mut term = terminal(h.addr).await;

    // The chain has almost nothing. The cache still says otherwise, which is
    // exactly the state a withdrawal in flight produces.
    h.chain.set_balance(ACCOUNT, 1);

    let sale = Sale::default();
    let mut approved = 0usize;
    for _ in 0..5 {
        let now = chrono::Utc::now();
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        let r = term
            .exchange_matching(&auth_request(&sale, &stan, &reference, now).unwrap())
            .await
            .unwrap();
        if r.text(39) == Some("00") {
            approved += 1;
        }
    }
    assert!(
        approved > 0,
        "the setup needs at least one approval to race"
    );

    // Drain the advices.
    for _ in 0..approved {
        let _ = tokio::time::timeout(Duration::from_secs(5), term.recv()).await;
    }

    let locked: u128 = h
        .chain
        .recorded()
        .iter()
        .filter_map(|c| match c {
            Call::Lock { amount, .. } => Some(*amount),
            _ => None,
        })
        .sum();
    assert_eq!(locked, 0, "nothing locked against money that was not there");

    // Every approval that could not be backed is on the books as an exposure,
    // and the reservations are all released.
    assert_eq!(h.ctx.exposure.count() as usize, approved);
    assert_eq!(h.ctx.holds.reserved_for(ACCOUNT).total(), 0);
}

#[tokio::test]
async fn concurrent_authorizations_cannot_reserve_more_than_the_balance() {
    // The switch racing itself. Several authorizations arrive before any lock
    // confirms, and together they must never reserve more than there is.
    let h = start(BALANCE).await;
    // 30.00 of room, and each transaction is 12.34, so two fit and three do not.
    h.ctx.cache.put(ACCOUNT, 30_000_000, 100);

    let mut term = terminal(h.addr).await;
    let sale = Sale::default();

    let now = chrono::Utc::now();
    let mut sent = 0;
    for _ in 0..6 {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        term.send(&auth_request(&sale, &stan, &reference, now).unwrap())
            .await
            .unwrap();
        sent += 1;
    }

    let mut approved = 0u128;
    for _ in 0..sent {
        let r = tokio::time::timeout(Duration::from_secs(5), term.recv())
            .await
            .unwrap()
            .unwrap();
        if r.text(39) == Some("00") {
            approved += 12_340_000;
        }
    }

    assert!(
        approved <= 30_000_000,
        "approved {approved} against a balance of 30_000_000"
    );
    assert_eq!(approved, 24_680_000, "exactly two should fit");
}

// ------------------------------------------------------------------ reversals

#[tokio::test]
async fn a_reversal_frees_the_money_immediately() {
    let h = start(BALANCE).await;
    let mut term = terminal(h.addr).await;

    terminal_sim::scenarios::failure::reversal(&mut term)
        .await
        .unwrap_or_else(|e| panic!("reversal: {e}"));

    for _ in 0..200 {
        if h.ctx.holds.reserved_for(ACCOUNT).total() == 0 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        h.ctx.holds.reserved_for(ACCOUNT).total(),
        0,
        "a reversal has to give the money back now, not at expiry"
    );

    // And the release reached the chain.
    for _ in 0..200 {
        if h.chain
            .recorded()
            .iter()
            .any(|c| matches!(c, Call::Release { .. }))
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!(
        "the release never reached the chain: {:?}",
        h.chain.recorded()
    );
}

#[tokio::test]
async fn a_reversal_after_clearing_is_refused() {
    use terminal_sim::builder::presentment;
    let h = start(BALANCE).await;
    let mut term = terminal(h.addr).await;

    let sale = Sale::default();
    let now = chrono::Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    let request = auth_request(&sale, &stan, &reference, now).unwrap();
    let transmission = request.text(7).unwrap().to_string();

    term.exchange_matching(&request).await.unwrap();

    let cs = term.next_stan();
    let cleared = term
        .exchange_matching(&presentment(&sale, &cs, &reference, 1234, now).unwrap())
        .await
        .unwrap();
    assert_eq!(cleared.text(39), Some("00"));

    // The money has gone to the merchant. A reversal cannot claw it back; that
    // is what a refund is for.
    let rs = term.next_stan();
    let r = term
        .exchange_matching(
            &terminal_sim::scenarios::failure::reversal_for(
                &rs,
                &stan,
                &transmission,
                "12345678901",
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert_ne!(r.text(39), Some("00"), "a settled transaction was reversed");
}

#[tokio::test]
async fn an_orphan_reversal_is_refused() {
    let h = start(BALANCE).await;
    let mut term = terminal(h.addr).await;
    terminal_sim::scenarios::failure::orphan_reversal(&mut term)
        .await
        .unwrap_or_else(|e| panic!("orphan-reversal: {e}"));
    assert!(h.chain.recorded().is_empty());
}
