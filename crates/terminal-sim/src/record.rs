//! Records a scenario off the live event stream and writes it as a fixture.
//!
//! A fixture is never hand written. It is whatever the switch actually emitted
//! while a real terminal drove it over a real socket, which is the only way the
//! page can claim to be showing the protocol rather than an illustration of it.
//!
//! The chain underneath is the mock rather than Anvil, and that is deliberate:
//! two of the six scenarios need a lock to fail on demand and a hold to reach
//! its expiry, and neither is something you can ask a healthy node for. The ISO
//! stack, the decision engine, the hold book and the settlement path are all the
//! real ones.

use alloy::primitives::Address;
use anyhow::{anyhow, Context as _, Result};
use chain::mock::{Fault, MockChainClient};
use std::sync::Arc;
use std::time::Duration;
use switch::clock::{Clock, MockClock};
use switch::demo::events::{
    AccountView, ChainInfo, Envelope, Fixture, SessionHello, VaultAccount, VaultState,
};
use switch::demo::EventBus;
use switch::{Context, Server};

/// Every scenario the explainer ships with.
///
/// chain-fail leads because it is the one the page opens on: an approval the
/// acquirer already has, with nothing behind it.
pub const FIXTURES: [&str; 6] = [
    "chain-fail",
    "happy-path",
    "tip-adjust",
    "insufficient-funds",
    "duplicate-rrn",
    "expiry",
];

/// Fixed so a re-record differs only where the world genuinely differs.
const RECORDED_AT: i64 = 1_786_451_696;
const SALT: &[u8] = b"fixture-salt-not-a-secret";
/// Two cardholders, mirroring config/accounts.toml. The thin one exists so the
/// insufficient-funds scenario declines on money rather than on a policy limit,
/// which is a different lesson and a different response code.
const ACCOUNT: Address = Address::new([0x11; 20]);
const THIN: Address = Address::new([0x22; 20]);
/// Six decimals, so 5000 USDC and 10 USDC.
const FUNDED: u128 = 5_000_000_000;
const THIN_BALANCE: u128 = 10_000_000;

struct Rig {
    ctx: Arc<Context>,
    chain: Arc<MockChainClient>,
    bus: Arc<EventBus>,
    clock: Arc<MockClock>,
    addr: std::net::SocketAddr,
}

/// Which card belongs to which cardholder. The Amex is the thin one, which is
/// what crates/terminal-sim/src/scenarios/failure.rs assumes.
fn cards() -> Vec<(&'static str, Address)> {
    switch::token::TEST_PANS
        .iter()
        .enumerate()
        .map(|(i, p)| (*p, if i == 2 { THIN } else { ACCOUNT }))
        .collect()
}

fn cfg(name: &str) -> String {
    format!("{}/../../config/{name}", env!("CARGO_MANIFEST_DIR"))
}

async fn rig(scenario: &str) -> Result<Rig> {
    let bus = Arc::new(EventBus::new(scenario));
    let chain = Arc::new(
        MockChainClient::new()
            .with_balance(ACCOUNT, FUNDED)
            .with_balance(THIN, THIN_BALANCE),
    );
    chain.set_block(100);
    let clock = Arc::new(MockClock::at(RECORDED_AT));

    let mut ctx = Context::new(
        iso8583::Spec::load(cfg("spec-ascii.toml"))?,
        iso8583::Currencies::load(cfg("currencies.toml"))?,
        iso8583::MccTable::load(cfg("mcc.toml"))?,
        "12345678901",
    )
    .with_clock(clock.clone())
    .with_salt(SALT)
    .with_chain(chain.clone())
    .with_demo(Arc::clone(&bus));

    for (pan, address) in cards() {
        ctx = ctx
            .enrol(pan, address)
            .map_err(|e| anyhow!("enrolling a test card: {e}"))?;
    }
    ctx.cache.put(ACCOUNT, FUNDED, 100);
    ctx.cache.put(THIN, THIN_BALANCE, 100);
    ctx.set_head(100);

    let (settle_tx, settle_rx) = tokio::sync::mpsc::channel(switch::settle::SETTLE_QUEUE);
    let ctx = Arc::new(ctx.with_settle_queue(settle_tx));
    tokio::spawn(switch::settle::settlement_worker(
        Arc::clone(&ctx),
        settle_rx,
    ));

    // Before anything else, so the page always has its opening frame at seq 0.
    hello(&bus, &ctx, scenario);

    let server = Server::bind("127.0.0.1:0".parse()?, Arc::clone(&ctx)).await?;
    let addr = server.local_addr()?;
    tokio::spawn(server.run());

    Ok(Rig {
        ctx,
        chain,
        bus,
        clock,
        addr,
    })
}

fn hello(bus: &EventBus, ctx: &Context, scenario: &str) {
    // One entry per cardholder, labelled with the first card that maps to them
    // and masked by the same function the wire pane uses.
    let accounts = [ACCOUNT, THIN]
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let available = ctx.cache.read(*a).map(|c| c.available).unwrap_or(0);
            let pan = cards()
                .into_iter()
                .find(|(_, addr)| addr == a)
                .map(|(p, _)| p)
                .unwrap_or_default();
            AccountView {
                id: format!("acct_{:02}", i + 1),
                address: format!("{a:#x}"),
                pan_masked: switch::demo::wire::mask_pan(pan),
                balance_minor: switch::demo::server::token_to_minor(available, 2),
                held_minor: "0".into(),
                available_minor: switch::demo::server::token_to_minor(available, 2),
                currency: 840,
                currency_exponent: 2,
            }
        })
        .collect();
    bus.emit(
        "session.hello",
        &SessionHello {
            mode: "recorded".into(),
            scenario: scenario.to_string(),
            spec_version: "iso8583-1987-ascii".into(),
            chain: ChainInfo {
                chain_id: 31337,
                block: 100,
                vault: format!("{:#x}", Address::new([0x77; 20])),
                delegate: format!("{:#x}", Address::new([0x88; 20])),
                settlement_recipient: format!("{:#x}", Address::new([0x99; 20])),
            },
            accounts,
        },
    );
}

/// The vault as it stands, emitted at the points a viewer would look at it.
fn vault(rig: &Rig) {
    let m = |v: u128| switch::demo::server::token_to_minor(v, 2);
    let mut total = 0u128;
    let accounts = [ACCOUNT, THIN]
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let available = rig.ctx.cache.read(*a).map(|c| c.available).unwrap_or(0);
            let held = rig.ctx.holds.reserved_for(*a).total();
            total = total.saturating_add(held);
            VaultAccount {
                id: format!("acct_{:02}", i + 1),
                balance_minor: m(available.saturating_add(held)),
                held_minor: m(held),
                available_minor: m(available),
            }
        })
        .collect();
    rig.bus.emit(
        "vault.state",
        &VaultState {
            block: rig
                .ctx
                .chain_head
                .load(std::sync::atomic::Ordering::Relaxed),
            accounts,
            settlement_recipient_minor: "0".into(),
            total_held_minor: m(total),
        },
    );
}

/// Settlement runs off the authorization path, so the recording is not finished
/// when the last response lands. Wait for the queue to actually drain.
async fn drain() {
    tokio::time::sleep(Duration::from_millis(250)).await;
}

pub async fn record(scenario: &str) -> Result<Fixture> {
    let rig = rig(scenario).await?;
    let started = std::time::Instant::now();

    match scenario {
        // The one the page opens on. A perfectly ordinary approval, and then the
        // lock does not land.
        "chain-fail" => {
            // The canonical cause: the account's available balance moved between
            // the switch's cached read and the lock landing. The error name is
            // the vault's own; no invented arguments, because the page shows
            // this string and it has to be one the contract could really emit.
            rig.chain
                .fail_next_lock(Fault::Revert("InsufficientAvailable".into()));
            crate::scenarios::run("happy-path", rig.addr).await?;
        }
        // Approve, then let the hold reach its expiry with no clearing behind it.
        "expiry" => {
            crate::scenarios::run("happy-path", rig.addr).await?;
            drain().await;
            expire(&rig).await?;
        }
        other => crate::scenarios::run(other, rig.addr).await?,
    }

    drain().await;
    vault(&rig);

    Ok(Fixture {
        version: 1,
        scenario: scenario.to_string(),
        recorded_at: chrono::DateTime::from_timestamp(RECORDED_AT, 0)
            .map(|t| t.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
            .unwrap_or_default(),
        recorder_version: concat!("interchange ", env!("CARGO_PKG_VERSION")).into(),
        duration_ms: started.elapsed().as_millis() as u64,
        events: rig.bus.history(),
    })
}

/// Walk the clock past the hold's expiry and put the money back.
///
/// The switch does not run a timer for this. Onchain the hold simply stops
/// being enforceable once `expiry` passes, and the reservation the switch was
/// carrying has to go with it, or the account stays starved of room forever.
async fn expire(rig: &Rig) -> Result<()> {
    let Some((auth_id, res)) = oldest_hold(rig) else {
        return Err(anyhow!(
            "expiry needs a hold and the auth did not leave one"
        ));
    };
    let secs = res.expiry - rig.clock.now().timestamp() + 1;
    rig.clock.advance(secs);
    rig.bus.emit(
        "clock.advance",
        &switch::demo::events::ClockAdvance {
            from: res.expiry - secs,
            to: res.expiry + 1,
            reason: "hold_expiry".into(),
            label: "7 days later, still no clearing".into(),
            compress: true,
        },
    );

    rig.bus.emit(
        "hold.state",
        &switch::demo::events::HoldState {
            auth_id: format!("{auth_id:#x}"),
            status: "expired".into(),
            amount_minor: res.amount_minor.to_string(),
            captured_total_minor: res.captured_minor.to_string(),
            expiry: res.expiry,
            mcc: res.mcc,
            tolerance_bps: rig.ctx.mcc.tolerance_bps(res.mcc),
            max_capturable_minor: res.amount_minor.to_string(),
        },
    );

    switch::settle::settle(
        &rig.ctx,
        switch::handler::AfterResponse::SubmitRelease {
            auth_id,
            rrn: res.rrn.clone(),
        },
        &tokio::sync::mpsc::channel(1).0,
    )
    .await;
    rig.ctx.holds.release(auth_id);
    Ok(())
}

fn oldest_hold(rig: &Rig) -> Option<(alloy::primitives::B256, switch::holds::Reservation)> {
    rig.ctx.holds.snapshot().into_iter().next()
}

/// Write one fixture, in both the forms the page can load.
///
/// The JSON is what a served page fetches. The JavaScript is the same bytes
/// wrapped in an assignment, because a page opened straight off the filesystem
/// cannot fetch a sibling file but can still pull in a script tag, and "open
/// the html and it works" is the only distribution this thing has.
pub fn write(dir: &std::path::Path, f: &Fixture) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let body = serde_json::to_string_pretty(f)?;
    let json = dir.join(format!("{}.json", f.scenario));
    std::fs::write(&json, &body).with_context(|| format!("writing {}", json.display()))?;
    let js = dir.join(format!("{}.js", f.scenario));
    std::fs::write(
        &js,
        format!(
            "window.__FIXTURES__=window.__FIXTURES__||{{}};\nwindow.__FIXTURES__[{}]={body};\n",
            serde_json::to_string(&f.scenario)?
        ),
    )
    .with_context(|| format!("writing {}", js.display()))?;
    println!("{} {} events", json.display(), f.events.len());
    Ok(())
}

/// Write every fixture. The directory is created if it is not there.
pub async fn record_all(dir: &std::path::Path) -> Result<()> {
    for name in FIXTURES {
        let f = record(name).await?;
        check(&f)?;
        write(dir, &f)?;
    }
    Ok(())
}

/// What a fixture looks like with everything run-to-run variable taken out.
///
/// A recording carries timings, transaction hashes and randomly seeded RRNs, all
/// of which change every run and none of which the browser's rendering depends
/// on. What it does depend on is the order of the events and the shape of their
/// payloads, so that is what the drift check compares.
pub fn structure(f: &Fixture) -> Vec<String> {
    f.events
        .iter()
        .map(|e| {
            let mut keys = Vec::new();
            walk(&e.payload, "", &mut keys);
            keys.sort();
            format!("{} {}", e.kind, keys.join(","))
        })
        .collect()
}

fn walk(v: &serde_json::Value, prefix: &str, out: &mut Vec<String>) {
    match v {
        serde_json::Value::Object(m) => {
            for (k, val) in m {
                let path = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                walk(val, &path, out);
            }
        }
        // Only the first element: an array of N identical shapes says nothing
        // more than one of them does, and its length is not structure.
        serde_json::Value::Array(a) => {
            if let Some(first) = a.first() {
                walk(first, &format!("{prefix}[]"), out);
            } else {
                out.push(format!("{prefix}[]"));
            }
        }
        _ => out.push(prefix.to_string()),
    }
}

/// Envelope invariants every recording has to satisfy before it is written.
pub fn check(f: &Fixture) -> Result<()> {
    if f.events.is_empty() {
        return Err(anyhow!("{}: recorded nothing", f.scenario));
    }
    let first: &Envelope = f
        .events
        .first()
        .ok_or_else(|| anyhow!("{}: no events", f.scenario))?;
    if first.kind != "session.hello" || first.seq != 0 {
        return Err(anyhow!(
            "{}: the first event is {} at seq {}, not session.hello at 0",
            f.scenario,
            first.kind,
            first.seq
        ));
    }
    for (i, e) in f.events.iter().enumerate() {
        if e.seq != i as u64 {
            return Err(anyhow!(
                "{}: seq {} at position {i}, so an event went missing",
                f.scenario,
                e.seq
            ));
        }
        if !switch::demo::events::EVENT_TYPES.contains(&e.kind.as_str()) {
            return Err(anyhow!("{}: unknown event type {}", f.scenario, e.kind));
        }
    }
    // The one that matters. Everything else here is bookkeeping.
    let json = serde_json::to_string(f)?;
    for pan in switch::token::TEST_PANS {
        if json.contains(pan) {
            return Err(anyhow!("{}: a card number reached the fixture", f.scenario));
        }
    }
    Ok(())
}
