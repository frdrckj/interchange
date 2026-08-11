//! One module per scenario in spec section 5.6. Each is a script, not random
//! traffic, so a failure names the behaviour that broke.

pub mod clearing;
pub mod failure;
pub mod flood;
pub mod happy_path;

use anyhow::{anyhow, Result};

/// Every scenario this build knows, so the CLI and the test harness cannot
/// drift apart from each other.
///
/// chain-fail, race and expiry are absent on purpose. The first two need the
/// switch's chain client put into a specific state and the third needs somebody
/// to call expire() onchain, and a terminal on the other end of a socket can do
/// none of those. chain-fail and race live in crates/terminal-sim/tests, expiry
/// in the vault's own suite and in scripts/demo.sh.
pub const ALL: [&str; 12] = [
    "happy-path",
    "tip-adjust",
    "over-tolerance",
    "partial-capture",
    "hotel-incremental",
    "yen-purchase",
    "reversal",
    "orphan-reversal",
    "insufficient-funds",
    "duplicate-rrn",
    "malformed",
    "flood",
];

pub async fn run(name: &str, target: std::net::SocketAddr) -> Result<()> {
    match name {
        "happy-path" => happy_path::run(target).await,
        "tip-adjust" | "over-tolerance" | "partial-capture" | "hotel-incremental"
        | "yen-purchase" => clearing::run(name, target).await,
        "malformed" => {
            let spec = iso8583::Spec::load(crate::paths::config("spec-ascii.toml")?)?;
            failure::malformed(target, spec).await
        }
        "reversal" | "orphan-reversal" | "insufficient-funds" | "duplicate-rrn" => {
            let spec = iso8583::Spec::load(crate::paths::config("spec-ascii.toml")?)?;
            let mut term = crate::Terminal::connect(target, spec, "12345678901").await?;
            match name {
                "reversal" => failure::reversal(&mut term).await,
                "insufficient-funds" => failure::insufficient_funds(&mut term).await,
                "duplicate-rrn" => failure::duplicate_rrn(&mut term).await,
                _ => failure::orphan_reversal(&mut term).await,
            }
        }
        // A short burst by default. `terminal-sim flood --count N` for the real
        // measurement.
        "flood" => flood::run(target, 200).await,
        other => Err(anyhow!(
            "unknown scenario {other}. known: {}",
            ALL.join(", ")
        )),
    }
}
