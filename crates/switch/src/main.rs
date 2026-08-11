use anyhow::{bail, Context as _};
use clap::Parser;
use std::sync::Arc;
use switch::{Config, Context, Server};

#[derive(Parser)]
#[command(about = "ISO 8583 authorization switch")]
struct Args {
    #[arg(long, default_value = "config/switch.toml")]
    config: std::path::PathBuf,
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

    let ctx = Arc::new(
        Context::new(spec, currencies, mcc, cfg.acquirer_id.clone())
            .with_salt(salt)
            .with_limits(cfg.limits.clone()),
    );

    let server = Server::bind(cfg.listen, ctx).await?;
    tracing::info!(listen = %cfg.listen, "interchange switch up");
    tokio::select! {
        _ = server.run() => {}
        _ = tokio::signal::ctrl_c() => tracing::info!("shutting down"),
    }
    Ok(())
}
