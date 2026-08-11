//! The number the whole project exists to show: what a chain write actually
//! costs, measured through the client the switch would really use.
//!
//! Ignored by default. Run it deliberately, with Anvil already listening:
//!
//!     anvil --silent &
//!     cargo test --release -p chain --test measure_anvil -- --ignored --nocapture

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use alloy::primitives::{Address, B256};
use chain::{AlloyChainClient, ChainClient};
use std::time::{Duration, Instant};

const RPC: &str = "http://127.0.0.1:8545";

fn env_addr(name: &str) -> Address {
    std::env::var(name)
        .unwrap_or_else(|_| panic!("{name} must be set to the deployed address"))
        .parse()
        .unwrap_or_else(|_| panic!("{name} is not an address"))
}

fn percentiles(mut xs: Vec<Duration>) -> String {
    xs.sort();
    let n = xs.len();
    let at = |p: f64| -> Duration {
        let rank = ((p / 100.0) * n as f64).ceil() as usize;
        xs.get(rank.clamp(1, n) - 1).copied().unwrap_or_default()
    };
    format!(
        "n={n}  min {:?}  p50 {:?}  p95 {:?}  p99 {:?}  max {:?}",
        xs.first().copied().unwrap_or_default(),
        at(50.0),
        at(95.0),
        at(99.0),
        xs.last().copied().unwrap_or_default()
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "measurement, needs a running Anvil and a deployed vault"]
async fn a_lock_round_trip_against_anvil() {
    let vault = env_addr("INTERCHANGE_VAULT");
    let account = env_addr("INTERCHANGE_USER");

    let client = AlloyChainClient::connect(RPC, vault)
        .await
        .expect("set INTERCHANGE_DELEGATE_KEY");

    let head = client.block_number().await.unwrap();
    println!(
        "connected at block {head}, delegate {}",
        client.delegate_address()
    );

    // A read, for comparison. This is what the balance cache would cost if the
    // switch were foolish enough to do it on the authorization path.
    let mut reads = Vec::new();
    for _ in 0..50 {
        let at = Instant::now();
        client.available_balance(account).await.unwrap();
        reads.push(at.elapsed());
    }
    println!("eth_call availableBalance   {}", percentiles(reads));

    // And the write, submit to receipt. The expiry has to sit inside the
    // vault's MAX_HOLD_DURATION, so it is derived from the chain's own clock
    // rather than picked out of the air.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let expiry = now + 7 * 24 * 3600;
    let mut writes = Vec::new();
    for i in 0..30u32 {
        let auth_id = B256::from(alloy::primitives::keccak256(
            format!("measure-lock-{i}-{head}").as_bytes(),
        ));
        let at = Instant::now();
        client
            .lock(auth_id, account, 1_000, expiry, 5812)
            .await
            .unwrap_or_else(|e| panic!("lock {i} failed: {e}"));
        writes.push(at.elapsed());
    }
    println!(
        "lock() submit to receipt    {}",
        percentiles(writes.clone())
    );

    writes.sort();
    let p50 = writes.get(writes.len() / 2).copied().unwrap_or_default();
    println!(
        "\nA lock costs {:?}. The issuer window is about 2s, so one write is \
         roughly {:.1}% of it, on a chain that mines instantly with no network \
         in the way.",
        p50,
        p50.as_secs_f64() / 2.0 * 100.0
    );
}
