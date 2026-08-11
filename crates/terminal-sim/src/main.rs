use anyhow::Result;
use clap::{Parser, Subcommand};
use std::net::SocketAddr;

#[derive(Parser)]
#[command(about = "ISO 8583 terminal simulator")]
struct Args {
    #[arg(long, default_value = "127.0.0.1:8583")]
    target: SocketAddr,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run a named scenario from spec section 5.6.
    Scenario { name: String },
    /// List the scenarios this build knows about.
    List,
    /// Sustained traffic, reporting round trip latency at the socket.
    Flood {
        #[arg(long, default_value_t = 2000)]
        count: usize,
    },
    /// Record a scenario off a private switch and write it as an explainer
    /// fixture. Ignores --target: the recorder runs its own switch so it can
    /// fail a lock and move the clock, neither of which a socket can ask for.
    Record {
        /// One name, or every fixture if omitted.
        name: Option<String>,
        #[arg(long, default_value = "web/fixtures")]
        out: std::path::PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    match args.cmd {
        Cmd::List => {
            for s in terminal_sim::scenarios::ALL {
                println!("{s}");
            }
            Ok(())
        }
        Cmd::Flood { count } => {
            terminal_sim::scenarios::flood::run(args.target, count).await?;
            Ok(())
        }
        Cmd::Record { name, out } => {
            match name {
                Some(n) => {
                    let f = terminal_sim::record::record(&n).await?;
                    terminal_sim::record::check(&f)?;
                    terminal_sim::record::write(&out, &f)?;
                }
                None => terminal_sim::record::record_all(&out).await?,
            }
            Ok(())
        }
        Cmd::Scenario { name } => {
            terminal_sim::scenarios::run(&name, args.target).await?;
            println!("{name}: ok");
            Ok(())
        }
    }
}
