//! One module per scenario in spec section 5.6. Each is a script, not random
//! traffic, so a failure names the behaviour that broke.

pub mod clearing;
pub mod happy_path;

use anyhow::{anyhow, Result};

/// Every scenario this build knows, so the CLI and the test harness cannot
/// drift apart from each other.
pub const ALL: [&str; 6] = [
    "happy-path",
    "tip-adjust",
    "over-tolerance",
    "partial-capture",
    "hotel-incremental",
    "yen-purchase",
];

pub async fn run(name: &str, target: std::net::SocketAddr) -> Result<()> {
    match name {
        "happy-path" => happy_path::run(target).await,
        "tip-adjust" | "over-tolerance" | "partial-capture" | "hotel-incremental"
        | "yen-purchase" => clearing::run(name, target).await,
        other => Err(anyhow!(
            "unknown scenario {other}. known: {}",
            ALL.join(", ")
        )),
    }
}
