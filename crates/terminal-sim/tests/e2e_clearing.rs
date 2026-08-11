//! Phase 5 acceptance: tip-adjust, over-tolerance, partial-capture and
//! hotel-incremental all behave per spec, over real sockets against a real
//! switch with a mock chain behind it.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use alloy::primitives::Address;
use chain::mock::{Call, MockChainClient};
use iso8583::{Currencies, MccTable, Spec};
use std::net::SocketAddr;
use std::sync::Arc;
use switch::clock::MockClock;
use switch::{Context, Server};
use terminal_sim::client::Terminal;

const SALT: &[u8] = b"0123456789abcdef0123456789abcdef";
const ACCOUNT: Address = Address::repeat_byte(0x66);
/// Plenty, so nothing in these tests declines for want of money.
const BALANCE: u128 = 1_000_000_000_000_000;

/// A second cardholder with almost nothing, mirroring what `just dev` sets up.
/// The daily limit would otherwise fire before any balance check could, so
/// without an account this thin the insufficient-funds scenario is unreachable.
const THIN: Address = Address::repeat_byte(0x77);
const THIN_BALANCE: u128 = 10_000_000;

fn spec() -> Spec {
    Spec::load(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/spec-ascii.toml"
    ))
    .unwrap()
}

async fn start() -> (SocketAddr, Arc<MockChainClient>) {
    let chain = Arc::new(
        MockChainClient::new()
            .with_balance(ACCOUNT, BALANCE)
            .with_balance(THIN, THIN_BALANCE),
    );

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
    .with_chain(chain.clone());

    for pan in switch::token::TEST_PANS {
        // Amex is the thin one, same mapping scripts/dev.sh writes.
        let account = if pan == "378282246310005" {
            THIN
        } else {
            ACCOUNT
        };
        ctx = ctx.enrol(pan, account).unwrap();
    }
    ctx.cache.put(ACCOUNT, BALANCE, 100);
    ctx.cache.put(THIN, THIN_BALANCE, 100);
    ctx.set_head(100);

    let server = Server::bind("127.0.0.1:0".parse().unwrap(), Arc::new(ctx))
        .await
        .unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());
    (addr, chain)
}

async fn terminal(addr: SocketAddr) -> Terminal {
    Terminal::connect(addr, spec(), "12345678901")
        .await
        .unwrap()
}

fn captures(chain: &MockChainClient) -> Vec<u128> {
    chain
        .recorded()
        .into_iter()
        .filter_map(|c| match c {
            Call::Capture { amount, .. } => Some(amount),
            _ => None,
        })
        .collect()
}

fn locks(chain: &MockChainClient) -> Vec<u128> {
    chain
        .recorded()
        .into_iter()
        .filter_map(|c| match c {
            Call::Lock { amount, .. } => Some(amount),
            _ => None,
        })
        .collect()
}

/// Settlement runs after the response, so give it a moment to land.
async fn settled(chain: &MockChainClient, want: usize) {
    for _ in 0..200 {
        if chain.recorded().len() >= want {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn tip_adjust_clears_above_the_authorized_amount() {
    let (addr, chain) = start().await;
    let mut term = terminal(addr).await;
    terminal_sim::scenarios::clearing::tip_adjust(&mut term)
        .await
        .unwrap_or_else(|e| panic!("tip-adjust: {e}"));

    settled(&chain, 2).await;
    assert_eq!(locks(&chain), vec![10_000_000], "authorized 10.00");
    assert_eq!(captures(&chain), vec![11_800_000], "cleared 11.80");
}

#[tokio::test]
async fn over_tolerance_settles_nothing_onchain() {
    let (addr, chain) = start().await;
    let mut term = terminal(addr).await;
    terminal_sim::scenarios::clearing::over_tolerance(&mut term)
        .await
        .unwrap_or_else(|e| panic!("over-tolerance: {e}"));

    settled(&chain, 1).await;
    assert_eq!(locks(&chain).len(), 1, "the authorization still happened");
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert!(
        captures(&chain).is_empty(),
        "30 percent over an untoleranced authorization must not settle: {:?}",
        captures(&chain)
    );
}

#[tokio::test]
async fn partial_capture_settles_in_two_pieces_then_closes() {
    let (addr, chain) = start().await;
    let mut term = terminal(addr).await;
    terminal_sim::scenarios::clearing::partial_capture(&mut term)
        .await
        .unwrap_or_else(|e| panic!("partial-capture: {e}"));

    settled(&chain, 3).await;
    assert_eq!(
        captures(&chain),
        vec![4_000_000, 6_000_000],
        "two captures, and the third was refused"
    );
}

#[tokio::test]
async fn hotel_incremental_keeps_its_authorizations_independent() {
    let (addr, chain) = start().await;
    let mut term = terminal(addr).await;
    terminal_sim::scenarios::clearing::hotel_incremental(&mut term)
        .await
        .unwrap_or_else(|e| panic!("hotel-incremental: {e}"));

    settled(&chain, 5).await;
    assert_eq!(locks(&chain).len(), 3, "three nights authorized");
    let c = captures(&chain);
    assert_eq!(c.len(), 2, "two folios cleared: {c:?}");
    assert!(c.contains(&55_000_000), "the 55.00 folio: {c:?}");
    assert!(c.contains(&50_000_000), "the 50.00 folio: {c:?}");
}

#[tokio::test]
async fn a_yen_amount_converts_correctly_all_the_way_to_the_chain() {
    // DE 4 of 1234 with DE 49 of 392 is 1234 whole yen, which is a thousand
    // times more token than 1234 US cents. This is the conversion spec section
    // 4.6 singles out, exercised end to end rather than in a unit test.
    let (addr, chain) = start().await;
    let mut term = terminal(addr).await;
    terminal_sim::scenarios::clearing::yen_purchase(&mut term)
        .await
        .unwrap_or_else(|e| panic!("yen-purchase: {e}"));

    settled(&chain, 2).await;
    assert_eq!(locks(&chain), vec![1_234_000_000]);
    assert_eq!(captures(&chain), vec![1_234_000_000]);
}

#[tokio::test]
async fn clearing_with_no_authorization_settles_nothing() {
    use terminal_sim::builder::{presentment, Sale};
    let (addr, chain) = start().await;
    let mut term = terminal(addr).await;

    let sale = Sale::default();
    let stan = term.next_stan();
    let r = term
        .exchange_matching(
            &presentment(&sale, &stan, "NEVERAUTHED1", 1000, chrono::Utc::now()).unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(r.text(39), Some("12"), "a force post has nothing to settle");
    tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    assert!(chain.recorded().is_empty());
}

#[tokio::test]
async fn every_registered_scenario_runs() {
    // A scenario in the list that does not execute is a gap the CLI would hide.
    let (addr, _chain) = start().await;
    for name in terminal_sim::scenarios::ALL {
        terminal_sim::scenarios::run(name, addr)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}
