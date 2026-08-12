use anyhow::{Context as _, Result};
use clap::Parser;
use recon::{Reconciler, Report};

#[derive(Parser)]
#[command(about = "three way reconciliation across ledger, clearing file and chain")]
struct Args {
    /// Switch ledger, newline delimited JSON. Ignored when --from-ledger is set.
    #[arg(long, default_value = "run/auths.ndjson")]
    auths: std::path::PathBuf,
    /// Read the authorization leg straight out of the switch's SQLite books
    /// instead of an exported file. This is the leg the switch actually writes,
    /// so it is the one to trust when both exist.
    #[arg(long)]
    from_ledger: Option<String>,
    /// The acquirer's clearing batch.
    #[arg(long, default_value = "run/clearing.ndjson")]
    clearing: std::path::PathBuf,
    /// Events read off the chain.
    #[arg(long, default_value = "run/chain.ndjson")]
    chain: std::path::PathBuf,
    #[arg(long, default_value = "config/currencies.toml")]
    currencies: std::path::PathBuf,
    /// Emit JSON instead of text.
    #[arg(long)]
    json: bool,
    /// Exit non zero when there are breaks, for a nightly job to notice.
    #[arg(long)]
    strict: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();

    let currencies = iso8583::Currencies::load(&args.currencies)
        .with_context(|| format!("loading {}", args.currencies.display()))?;

    let auths = match &args.from_ledger {
        Some(url) => {
            let store = ledger::LedgerStore::open(url)
                .await
                .with_context(|| format!("opening the ledger at {url}"))?;
            recon::sources::auths_from_ledger(&store).await?
        }
        None => recon::sources::read_ndjson(&args.auths)?,
    };
    let clearing = recon::sources::read_ndjson(&args.clearing)?;
    let chain = recon::sources::read_ndjson(&args.chain)?;

    let r = Reconciler::new(currencies, auths, clearing, chain);
    let report = Report::new(r.matched(), r.run());

    if args.json {
        println!("{}", report.to_json());
    } else {
        print!("{}", report.to_text());
    }

    if args.strict && !report.clean() {
        std::process::exit(1);
    }
    Ok(())
}
