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

    let mut ctx = Context::new(spec, currencies, mcc, cfg.acquirer_id.clone())
        .with_salt(salt)
        .with_limits(cfg.limits.clone());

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
    tracing::info!(
        vault = %vault,
        delegate = %chain.delegate_address(),
        cards = enrolled.accounts.len(),
        accounts = addresses.len(),
        "chain connected"
    );

    let (settle_tx, settle_rx) = tokio::sync::mpsc::channel(switch::settle::SETTLE_QUEUE);
    let ctx = Arc::new(ctx.with_chain(chain.clone()).with_settle_queue(settle_tx));
    tokio::spawn(switch::settle::settlement_worker(
        Arc::clone(&ctx),
        settle_rx,
    ));

    // Fill the cache before serving. A switch that starts by declining every
    // transaction with 91 for a second is a switch that looks broken.
    let watcher = BalanceWatcher::new(
        chain,
        Arc::clone(&ctx.cache),
        Arc::clone(&ctx.chain_head),
        addresses,
        Duration::from_millis(args.refresh_ms),
    );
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
