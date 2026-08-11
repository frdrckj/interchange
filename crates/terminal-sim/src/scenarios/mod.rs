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
/// chain-fail and race are absent on purpose: both need the switch's chain
/// client put into a specific state, which a terminal on the other end of a
/// socket cannot do. They live in the integration tests, which can.
pub const ALL: [&str; 9] = [
    "happy-path",
    "tip-adjust",
    "over-tolerance",
    "partial-capture",
    "hotel-incremental",
    "yen-purchase",
    "reversal",
    "orphan-reversal",
    "flood",
];

pub async fn run(name: &str, target: std::net::SocketAddr) -> Result<()> {
    match name {
        "happy-path" => happy_path::run(target).await,
        "tip-adjust" | "over-tolerance" | "partial-capture" | "hotel-incremental"
        | "yen-purchase" => clearing::run(name, target).await,
        "reversal" | "orphan-reversal" => {
            let spec = iso8583::Spec::load(crate::paths::config("spec-ascii.toml")?)?;
            let mut term = crate::Terminal::connect(target, spec, "12345678901").await?;
            match name {
                "reversal" => failure::reversal(&mut term).await,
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
