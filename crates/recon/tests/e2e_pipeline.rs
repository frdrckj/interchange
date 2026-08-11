//! The whole thing, end to end.
//!
//! Real scenarios through a real switch over real sockets, the three views
//! exported to three files, and reconciliation run over them. This is the test
//! that says the system works, because every other test only checks one view at
//! a time and the entire point of reconciliation is that a view can be
//! internally consistent and still wrong.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use alloy::primitives::Address;
use chain::mock::{Call, Fault, MockChainClient};
use iso8583::{Currencies, MccTable, Spec};
use recon::breaks::{BreakCode, Reconciler};
use recon::sources::{AuthRecord, ChainEvent, ChainEventKind};
use recon::Report;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use switch::clock::MockClock;
use switch::settle::RetryPolicy;
use switch::{Context, Server};
use terminal_sim::builder::{auth_request, clearing_line, presentment, rrn, Sale};
use terminal_sim::clearing_file::ClearingFile;
use terminal_sim::client::Terminal;

const SALT: &[u8] = b"0123456789abcdef0123456789abcdef";
const ACCOUNT: Address = Address::repeat_byte(0x66);
const ACQ: &str = "12345678901";

fn cfg(name: &str) -> String {
    format!("{}/../../config/{name}", env!("CARGO_MANIFEST_DIR"))
}

fn spec() -> Spec {
    Spec::load(cfg("spec-ascii.toml")).unwrap()
}

struct Harness {
    addr: SocketAddr,
    chain: Arc<MockChainClient>,
    ctx: Arc<Context>,
}

async fn start() -> Harness {
    let chain = Arc::new(MockChainClient::new().with_balance(ACCOUNT, 10_000_000_000_000));
    let mut ctx = Context::new(
        spec(),
        Currencies::load(cfg("currencies.toml")).unwrap(),
        MccTable::load(cfg("mcc.toml")).unwrap(),
        ACQ,
    )
    .with_clock(Arc::new(MockClock::at(1786451696)))
    .with_salt(SALT)
    .with_chain(chain.clone())
    .with_retry(RetryPolicy {
        attempts: 2,
        initial_backoff: Duration::from_millis(2),
        max_backoff: Duration::from_millis(4),
    });
    for pan in switch::token::TEST_PANS {
        ctx = ctx.enrol(pan, ACCOUNT).unwrap();
    }
    ctx.cache.put(ACCOUNT, 10_000_000_000_000, 100);
    ctx.set_head(100);

    let ctx = Arc::new(ctx);
    let server = Server::bind("127.0.0.1:0".parse().unwrap(), ctx.clone())
        .await
        .unwrap();
    let addr = server.local_addr().unwrap();
    tokio::spawn(server.run());
    Harness { addr, chain, ctx }
}

/// Turn what the switch and the mock chain remember into the three views a
/// reconciler reads. In a deployment these come from the ledger, the acquirer's
/// batch and a log subscription; here they come from the same places, only
/// closer to hand.
fn export_chain(chain: &MockChainClient) -> Vec<ChainEvent> {
    chain
        .recorded()
        .into_iter()
        .map(|c| match c {
            Call::Lock {
                auth_id, amount, ..
            } => ChainEvent {
                auth_id: format!("{auth_id:x}"),
                kind: ChainEventKind::Locked,
                amount_token: amount,
                block: 100,
            },
            Call::Capture { auth_id, amount } => ChainEvent {
                auth_id: format!("{auth_id:x}"),
                kind: ChainEventKind::Captured,
                amount_token: amount,
                block: 101,
            },
            Call::Release { auth_id } => ChainEvent {
                auth_id: format!("{auth_id:x}"),
                kind: ChainEventKind::Released,
                amount_token: 0,
                block: 102,
            },
        })
        .collect()
}

/// What the switch knows about each authorization it answered.
fn export_auths(ctx: &Context, refs: &[(String, String, Sale, &str)]) -> Vec<AuthRecord> {
    refs.iter()
        .map(|(reference, stan, sale, status)| {
            let id = chain::auth_id(reference, stan, ACQ);
            let res = ctx.holds.get(id);
            let exposed = ctx.exposure.find(id);
            AuthRecord {
                rrn: reference.clone(),
                stan: stan.clone(),
                acquirer_id: ACQ.into(),
                transmission: "0811120000".into(),
                amount_minor: sale.amount_minor as i64,
                max_capture_minor: ctx
                    .mcc
                    .max_capture(sale.mcc, sale.amount_minor as u128)
                    .and_then(|v| i64::try_from(v).ok())
                    .unwrap_or(sale.amount_minor as i64),
                currency: sale.currency,
                mcc: sale.mcc,
                status: if exposed.is_some() {
                    "exposed".into()
                } else {
                    (*status).to_string()
                },
                captured_minor: res.as_ref().map(|r| r.captured_minor).unwrap_or(0),
                exposed_minor: exposed
                    .map(|e| i64::try_from(e.shortfall / 10_000).unwrap_or(0))
                    .unwrap_or(0),
            }
        })
        .collect()
}

async fn settled(chain: &MockChainClient, want: usize) {
    for _ in 0..300 {
        if chain.recorded().len() >= want {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn a_clean_day_of_real_traffic_reconciles_with_no_breaks() {
    let h = start().await;
    let mut term = Terminal::connect(h.addr, spec(), ACQ).await.unwrap();
    let now = chrono::Utc::now();

    let sale = Sale {
        mcc: 5999,
        amount_minor: 1000,
        ..Sale::default()
    };
    let mut refs = Vec::new();
    let mut batch = ClearingFile::new();

    for _ in 0..8 {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        let approval = term
            .exchange_matching(&auth_request(&sale, &stan, &reference, now).unwrap())
            .await
            .unwrap();
        assert_eq!(approval.text(39), Some("00"));

        let cs = term.next_stan();
        let cleared = term
            .exchange_matching(&presentment(&sale, &cs, &reference, 1000, now).unwrap())
            .await
            .unwrap();
        assert_eq!(cleared.text(39), Some("00"));

        batch.push(clearing_line(&sale, &cs, &reference, 1000, ACQ, now));
        refs.push((reference, stan, sale.clone(), "captured"));
    }

    settled(&h.chain, 16).await;

    let r = Reconciler::new(
        Currencies::load(cfg("currencies.toml")).unwrap(),
        export_auths(&h.ctx, &refs),
        batch.lines().to_vec(),
        export_chain(&h.chain),
    );
    let report = Report::new(r.matched(), r.run());
    assert!(report.clean(), "{}", report.to_text());
    assert_eq!(report.matched, 8);
}

#[tokio::test]
async fn the_scenarios_that_break_things_show_up_in_the_report() {
    let h = start().await;
    let mut term = Terminal::connect(h.addr, spec(), ACQ).await.unwrap();
    let now = chrono::Utc::now();

    let plain = Sale {
        mcc: 5999,
        amount_minor: 1000,
        ..Sale::default()
    };
    let mut refs = Vec::new();
    let mut batch = ClearingFile::new();
    let mut expect_chain_calls = 0;

    // B08: an approval the chain refuses. Also produces no capture, which the
    // report should not restate as a separate break.
    {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        h.chain.fail_lock(
            chain::auth_id(&reference, &stan, ACQ),
            Fault::Revert("InsufficientAvailable".into()),
        );
        term.exchange_matching(&auth_request(&plain, &stan, &reference, now).unwrap())
            .await
            .unwrap();
        // Drain the 0420.
        let _ = tokio::time::timeout(Duration::from_secs(5), term.recv()).await;
        refs.push((reference, stan, plain.clone(), "exposed"));
    }

    // B03: the acquirer's batch claims more than the authorization allows. The
    // switch refused the online presentment, and the batch says otherwise, which
    // is exactly the disagreement recon exists to catch.
    {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        term.exchange_matching(&auth_request(&plain, &stan, &reference, now).unwrap())
            .await
            .unwrap();
        expect_chain_calls += 1;
        let cs = term.next_stan();
        let refused = term
            .exchange_matching(&presentment(&plain, &cs, &reference, 1300, now).unwrap())
            .await
            .unwrap();
        assert_eq!(
            refused.text(39),
            Some("13"),
            "the switch declined it online"
        );
        batch.push(clearing_line(&plain, &cs, &reference, 1300, ACQ, now));
        refs.push((reference, stan, plain.clone(), "active"));
    }

    // B02: a batch line for something nobody authorized.
    batch.push(clearing_line(
        &plain,
        "000999",
        "FORCEPOST001",
        777,
        ACQ,
        now,
    ));

    // B05: authorized and cleared in the batch, but never settled onchain.
    {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        term.exchange_matching(&auth_request(&plain, &stan, &reference, now).unwrap())
            .await
            .unwrap();
        expect_chain_calls += 1;
        batch.push(clearing_line(&plain, "000998", &reference, 1000, ACQ, now));
        refs.push((reference, stan, plain.clone(), "active"));
    }

    // B04: settled onchain with nothing in the batch.
    {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        term.exchange_matching(&auth_request(&plain, &stan, &reference, now).unwrap())
            .await
            .unwrap();
        let cs = term.next_stan();
        term.exchange_matching(&presentment(&plain, &cs, &reference, 1000, now).unwrap())
            .await
            .unwrap();
        expect_chain_calls += 2;
        refs.push((reference, stan, plain.clone(), "captured"));
    }

    settled(&h.chain, expect_chain_calls).await;

    let r = Reconciler::new(
        Currencies::load(cfg("currencies.toml")).unwrap(),
        export_auths(&h.ctx, &refs),
        batch.lines().to_vec(),
        export_chain(&h.chain),
    );
    let report = Report::new(r.matched(), r.run());

    for code in [
        BreakCode::B02,
        BreakCode::B03,
        BreakCode::B04,
        BreakCode::B05,
        BreakCode::B08,
    ] {
        assert!(report.has(code), "{code} missing\n{}", report.to_text());
    }
}

#[tokio::test]
async fn the_three_views_survive_a_round_trip_through_files() {
    // The CLI reads three files. If the exported shapes and the read shapes ever
    // drift, everything above would still pass and the actual tool would not.
    let h = start().await;
    let mut term = Terminal::connect(h.addr, spec(), ACQ).await.unwrap();
    let now = chrono::Utc::now();
    let sale = Sale {
        mcc: 5999,
        amount_minor: 1000,
        ..Sale::default()
    };

    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    term.exchange_matching(&auth_request(&sale, &stan, &reference, now).unwrap())
        .await
        .unwrap();
    let cs = term.next_stan();
    term.exchange_matching(&presentment(&sale, &cs, &reference, 1000, now).unwrap())
        .await
        .unwrap();
    settled(&h.chain, 2).await;

    let dir = tempfile::tempdir().unwrap();
    let auths_path = dir.path().join("auths.ndjson");
    let clearing_path = dir.path().join("clearing.ndjson");
    let chain_path = dir.path().join("chain.ndjson");

    let refs = vec![(reference.clone(), stan.clone(), sale.clone(), "captured")];
    recon::sources::write_ndjson(&auths_path, &export_auths(&h.ctx, &refs)).unwrap();
    recon::sources::write_ndjson(&chain_path, &export_chain(&h.chain)).unwrap();

    let mut batch = ClearingFile::new();
    batch.push(clearing_line(&sale, &cs, &reference, 1000, ACQ, now));
    batch.write(&clearing_path).unwrap();

    let auths: Vec<AuthRecord> = recon::sources::read_ndjson(&auths_path).unwrap();
    let clearings: Vec<recon::sources::ClearingRecord> =
        recon::sources::read_ndjson(&clearing_path).unwrap();
    let events: Vec<ChainEvent> = recon::sources::read_ndjson(&chain_path).unwrap();

    assert_eq!(auths.len(), 1);
    assert_eq!(clearings.len(), 1);
    assert_eq!(events.len(), 2, "a lock and a capture");

    let r = Reconciler::new(
        Currencies::load(cfg("currencies.toml")).unwrap(),
        auths,
        clearings,
        events,
    );
    let report = Report::new(r.matched(), r.run());
    assert!(report.clean(), "{}", report.to_text());
}
