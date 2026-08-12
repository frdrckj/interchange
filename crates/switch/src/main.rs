use alloy::primitives::Address;
use anyhow::{bail, Context as _};
use clap::Parser;
use std::sync::Arc;
use std::time::Duration;
use switch::config::Accounts;
use switch::watcher::BalanceWatcher;
use switch::{Config, Context, Server};

#[derive(Parser)]
#[command(about = "ISO 8583 authorization switch")]
struct Args {
    #[arg(long, default_value = "config/switch.toml")]
    config: std::path::PathBuf,
    /// Card to vault account mapping. `just dev` writes run/accounts.toml.
    #[arg(long, default_value = "config/accounts.toml")]
    accounts: std::path::PathBuf,
    /// Overrides the vault address in the config. Falls back to
    /// INTERCHANGE_VAULT, which is what `just dev` exports.
    #[arg(long)]
    vault: Option<String>,
    /// How often the balance cache is refreshed from the chain.
    #[arg(long, default_value_t = 500)]
    refresh_ms: u64,
    /// Serve the protocol explainer and stream internal state to it.
    ///
    /// Off by default, and off means off: no HTTP listener, no event bus, no
    /// trace decoding. See the warning this prints when it is on.
    #[arg(long)]
    demo: bool,
    #[arg(long, default_value = "127.0.0.1:8081")]
    demo_addr: std::net::SocketAddr,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let cfg = Config::load(&args.config)?;

    // Spec section 1: Anvil only. A public endpoint here is not a configuration
    // choice, it is a mistake, and the switch refuses rather than proceeding.
    if !cfg.chain.is_loopback() {
        bail!(
            "chain.rpc_url must be loopback, got {}. This is a simulation and has no business \
             talking to a real network.",
            cfg.chain.rpc_url
        );
    }

    let spec = iso8583::Spec::load(&cfg.spec.fields)
        .with_context(|| format!("loading {}", cfg.spec.fields.display()))?;
    let currencies = iso8583::Currencies::load(&cfg.spec.currencies)
        .with_context(|| format!("loading {}", cfg.spec.currencies.display()))?;
    let mcc = iso8583::MccTable::load(&cfg.spec.mcc)
        .with_context(|| format!("loading {}", cfg.spec.mcc.display()))?;

    // Environment only, never a config file. Spec section 9.2 and 9.3.
    let salt = std::env::var("INTERCHANGE_PAN_SALT")
        .context("INTERCHANGE_PAN_SALT is not set. See .env.example.")?;
    let salt =
        hex::decode(salt.trim_start_matches("0x")).context("INTERCHANGE_PAN_SALT must be hex")?;

    let vault: Address = args
        .vault
        .clone()
        .or_else(|| std::env::var("INTERCHANGE_VAULT").ok())
        .unwrap_or_else(|| cfg.chain.vault.clone())
        .parse()
        .context("vault is not an address")?;
    if vault == Address::ZERO {
        bail!("no vault address. Set INTERCHANGE_VAULT or chain.vault in the config.");
    }

    let demo = args.demo.then(|| {
        // Loud, plain, and before anything else this mode does. Same words as
        // the README.
        tracing::warn!(
            addr = %args.demo_addr,
            "DEMO MODE IS ON. The switch will publish its internal state, including \
             decoded card traffic, and will accept control commands over HTTP with no \
             authentication. Run it against Anvil and nothing else."
        );
        Arc::new(switch::demo::EventBus::new("live"))
    });

    let mut ctx = Context::new(spec, currencies, mcc, cfg.acquirer_id.clone())
        .with_salt(salt)
        .with_limits(cfg.limits.clone());
    if let Some(bus) = &demo {
        ctx = ctx.with_demo(Arc::clone(bus));
    }

    let enrolled = Accounts::load(&args.accounts)
        .with_context(|| format!("loading {}", args.accounts.display()))?;
    if enrolled.accounts.is_empty() {
        bail!(
            "{} enrols no cards, so every authorization would answer 14",
            args.accounts.display()
        );
    }
    let mut addresses = Vec::new();
    for a in &enrolled.accounts {
        let address: Address = a
            .address
            .parse()
            .with_context(|| format!("account address {} is not an address", a.address))?;
        // Never log the PAN, only that one more card is enrolled.
        ctx = ctx
            .enrol(&a.pan, address)
            .context("a configured card is not in the accepted test set")?;
        if !addresses.contains(&address) {
            addresses.push(address);
        }
    }

    let chain = Arc::new(
        chain::AlloyChainClient::connect(&cfg.chain.rpc_url, vault)
            .await
            .context("connecting to the chain")?,
    );
    let delegate_address = chain.delegate_address();
    tracing::info!(
        vault = %vault,
        delegate = %delegate_address,
        cards = enrolled.accounts.len(),
        accounts = addresses.len(),
        "chain connected"
    );

    // The switch's own books. Opened before serving so a failure here is a
    // startup error rather than a silent gap discovered at reconciliation.
    std::fs::create_dir_all("run").ok();
    let books = Arc::new(
        ledger::LedgerStore::open(&cfg.ledger.url)
            .await
            .with_context(|| format!("opening the ledger at {}", cfg.ledger.url))?,
    );
    tracing::info!(url = %cfg.ledger.url, "ledger open");
    ctx = ctx.with_ledger(Arc::clone(&books));

    let (settle_tx, settle_rx) = tokio::sync::mpsc::channel(switch::settle::SETTLE_QUEUE);
    let ctx = Arc::new(ctx.with_chain(chain.clone()).with_settle_queue(settle_tx));
    tokio::spawn(switch::settle::settlement_worker(
        Arc::clone(&ctx),
        settle_rx,
    ));

    // Fill the cache before serving. A switch that starts by declining every
    // transaction with 91 for a second is a switch that looks broken.
    let mut watcher = BalanceWatcher::new(
        chain,
        Arc::clone(&ctx.cache),
        Arc::clone(&ctx.chain_head),
        addresses,
        Duration::from_millis(args.refresh_ms),
    );
    if let Some(bus) = &demo {
        watcher = watcher.reporting_to(switch::watcher::VaultReporter {
            bus: Arc::clone(bus),
            holds: Arc::clone(&ctx.holds),
            exponent: 2,
        });
    }
    if let Some(bus) = demo {
        serve_explainer(
            args.demo_addr,
            bus,
            Arc::clone(&ctx),
            cfg.listen,
            vault,
            Some(delegate_address),
        )
        .await?;
    }

    let block = watcher
        .refresh()
        .await
        .map_err(|e| anyhow::anyhow!("first balance read failed: {e}"))?;
    tracing::info!(block, "balance cache primed");
    tokio::spawn(watcher.run());

    let server = Server::bind(cfg.listen, ctx).await?;
    tracing::info!(listen = %cfg.listen, "interchange switch up");
    tokio::select! {
        _ = server.run() => {}
        _ = tokio::signal::ctrl_c() => tracing::info!("shutting down"),
    }
    Ok(())
}

/// Bind the explainer and wire its buttons to a terminal on the ISO port.
///
/// The HTTP layer posts an intent and this drives it, rather than the routes
/// reaching into the switch themselves. Card traffic arrives over a socket in
/// this design, and the demo button should not get a private back door that the
/// real path does not have.
async fn serve_explainer(
    addr: std::net::SocketAddr,
    bus: Arc<switch::demo::EventBus>,
    ctx: Arc<Context>,
    iso: std::net::SocketAddr,
    vault: Address,
    delegate: Option<Address>,
) -> anyhow::Result<()> {
    use switch::demo::events::ChainInfo;
    use switch::demo::server::{DemoCommand, DemoState};

    const PAGE: &str = "web/explainer.html";
    let page = std::fs::read_to_string(PAGE)
        .unwrap_or_else(|_| format!("<h1>{PAGE} is not where the switch is running from.</h1>"));

    let spec_for_taps = ctx.spec.clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel::<DemoCommand>(16);
    let state = DemoState {
        bus: Arc::clone(&bus),
        ctx,
        commands: tx,
        page_path: Some(std::path::PathBuf::from(PAGE)),
        page: Arc::new(page),
        fixtures_dir: Some(std::path::PathBuf::from("web/fixtures")),
        chain: ChainInfo {
            chain_id: 31337,
            block: 0,
            vault: format!("{vault:#x}"),
            delegate: delegate.map(|d| format!("{d:#x}")).unwrap_or_default(),
            settlement_recipient: String::new(),
        },
    };

    switch::demo::server::open_session(&state, "live");

    let for_reset = state.clone();
    tokio::spawn(async move {
        while let Some(cmd) = rx.recv().await {
            match cmd {
                DemoCommand::Tap { scenario } => {
                    if let Err(e) = terminal_scenario(&scenario, iso, &spec_for_taps).await {
                        tracing::warn!(%scenario, error = %e, "demo tap failed");
                    }
                }
                // Both of these need the chain client swapped for one that can
                // be told to misbehave, and the live switch talks to Anvil. The
                // chain-fail and expiry fixtures are recorded against a mock for
                // exactly this reason.
                DemoCommand::FailNextLock | DemoCommand::AdvanceClearing => {
                    tracing::info!("not available live, the recorded fixture covers it");
                }
                DemoCommand::Reset => {
                    bus.reset("live");
                    switch::demo::server::open_session(&for_reset, "live");
                }
            }
        }
    });

    tracing::info!(%vault, "explainer at http://{addr}/");
    tokio::spawn(async move {
        if let Err(e) = switch::demo::server::serve(addr, state).await {
            tracing::error!(error = %e, "the explainer could not bind");
        }
    });
    Ok(())
}

/// One card tap, over the switch's own ISO socket.
///
/// Deliberately not a call into the handler. The tap button should exercise the
/// same path an acquirer does, framing and all, or the page is showing something
/// the acquirer would never see. The richer scripted scenarios stay in
/// terminal-sim, which the switch cannot depend on without a cycle.
async fn terminal_scenario(
    scenario: &str,
    iso: std::net::SocketAddr,
    spec: &iso8583::Spec,
) -> anyhow::Result<()> {
    use chrono::{Datelike, Timelike};
    use futures::{SinkExt, StreamExt};
    use iso8583::{FieldValue, Message, Mti};
    use tokio_util::codec::Framed;

    let now = chrono::Utc::now();
    let stan: u32 = (now.timestamp() % 1_000_000) as u32;
    let stan = format!("{stan:06}");
    // DE 37 is an12: last year digit, day of year, hour, then the STAN. The
    // same shape crates/terminal-sim/src/builder.rs builds, so a tap and a
    // scripted scenario produce references that sort together.
    let rrn = format!(
        "{:01}{:03}{:02}{stan}",
        now.year() % 10,
        now.ordinal(),
        now.hour()
    );

    // The insufficient-funds story needs the thin cardholder; everything else
    // uses the funded one.
    let (pan, amount) = match scenario {
        "insufficient-funds" => ("378282246310005", "000000005000"),
        _ => ("4111111111111111", "000000004500"),
    };

    let mut m = Message::new(Mti::AUTH_REQUEST);
    m.set(2, FieldValue::text(pan))?;
    m.set(3, FieldValue::text("000000"))?;
    m.set(4, FieldValue::text(amount))?;
    m.set(7, FieldValue::text(now.format("%m%d%H%M%S").to_string()))?;
    m.set(11, FieldValue::text(&stan))?;
    m.set(12, FieldValue::text(now.format("%H%M%S").to_string()))?;
    m.set(13, FieldValue::text(now.format("%m%d").to_string()))?;
    m.set(14, FieldValue::text("3012"))?;
    m.set(18, FieldValue::text("5812"))?;
    m.set(22, FieldValue::text("051"))?;
    m.set(37, FieldValue::text(&rrn))?;
    m.set(41, FieldValue::text("TERM0001"))?;
    m.set(42, FieldValue::text("MERCHANT0000001"))?;
    m.set(
        43,
        FieldValue::text(format!("{:<40}", "CAFE ON MAIN          JAKARTA  ID")),
    )?;
    m.set(49, FieldValue::text("840"))?;

    let sock = tokio::net::TcpStream::connect(iso).await?;
    let mut framed = Framed::new(sock, switch::frame::codec());
    framed.send(m.encode(spec)?).await?;
    match tokio::time::timeout(Duration::from_secs(5), framed.next()).await {
        Ok(Some(Ok(_))) => Ok(()),
        Ok(Some(Err(e))) => bail!("reading the response: {e}"),
        Ok(None) => bail!("the switch closed the connection"),
        Err(_) => bail!("no response inside five seconds"),
    }
}
