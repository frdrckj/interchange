use anyhow::Context as _;
use clap::Parser;
use std::sync::Arc;
use switch::authcode::OsRngAuthCodes;
use switch::clock::SystemClock;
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
    let spec = iso8583::Spec::load(&cfg.spec.fields)
        .with_context(|| format!("loading {}", cfg.spec.fields.display()))?;

    let ctx = Arc::new(Context {
        spec,
        clock: Arc::new(SystemClock),
        auth_codes: Arc::new(OsRngAuthCodes),
        acquirer_id: cfg.acquirer_id.clone(),
    });

    let server = Server::bind(cfg.listen, ctx).await?;
    tokio::select! {
        _ = server.run() => {}
        _ = tokio::signal::ctrl_c() => tracing::info!("shutting down"),
    }
    Ok(())
}
