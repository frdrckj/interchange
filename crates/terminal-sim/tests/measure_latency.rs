//! Produces the socket level numbers that go into docs/02-latency-budget.md.
//!
//! Ignored by default because it is a measurement rather than an assertion, and
//! a measurement that fails CI on a busy runner teaches nobody anything. Run it
//! deliberately:
//!
//!     cargo test --release -p terminal-sim --test measure_latency -- --ignored --nocapture

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use alloy::primitives::Address;
use chain::mock::MockChainClient;
use iso8583::{Currencies, MccTable, Spec};
use std::sync::Arc;
use switch::clock::SystemClock;
use switch::{Context, Server};
use terminal_sim::client::Terminal;

const SALT: &[u8] = b"0123456789abcdef0123456789abcdef";
const ACCOUNT: Address = Address::repeat_byte(0x66);

fn cfg(name: &str) -> String {
    format!("{}/../../config/{name}", env!("CARGO_MANIFEST_DIR"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "measurement, not an assertion"]
async fn socket_level_latency() {
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, u128::MAX / 2));
    let mut ctx = Context::new(
        Spec::load(cfg("spec-ascii.toml")).unwrap(),
        Currencies::load(cfg("currencies.toml")).unwrap(),
        MccTable::load(cfg("mcc.toml")).unwrap(),
        "12345678901",
    )
    .with_clock(Arc::new(SystemClock))
    .with_salt(SALT)
    .with_chain(chain);
    for pan in switch::token::TEST_PANS {
        ctx = ctx.enrol(pan, ACCOUNT).unwrap();
    }
    ctx.cache.put(ACCOUNT, u128::MAX / 2, 100);
    ctx.set_head(100);

    let server = Server::bind("127.0.0.1:0".parse().unwrap(), Arc::new(ctx))
        .await
        .unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());

    let spec = Spec::load(cfg("spec-ascii.toml")).unwrap();
    let mut term = Terminal::connect(addr, spec, "12345678901").await.unwrap();

    // Warm the allocator and the scheduler before measuring anything.
    terminal_sim::scenarios::flood::measure(&mut term, 500)
        .await
        .unwrap();

    let l = terminal_sim::scenarios::flood::measure(&mut term, 5000)
        .await
        .unwrap();
    println!("\n{}\n", l.report());

    // The only assertion is a sanity floor. The numbers are the output.
    assert_eq!(l.received, 5000);
    assert!(
        l.p99() < std::time::Duration::from_millis(150),
        "p99 was {:?}, the spec's switch-internal budget is 150ms",
        l.p99()
    );
}
