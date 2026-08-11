//! One module per scenario in spec section 5.6. Each is a script, not random
//! traffic, so a failure names the behaviour that broke.

pub mod happy_path;

use anyhow::{anyhow, Result};

/// Every scenario, so the CLI and the test harness cannot drift apart.
pub const ALL: [&str; 1] = ["happy-path"];

pub async fn run(name: &str, target: std::net::SocketAddr) -> Result<()> {
    match name {
        "happy-path" => happy_path::run(target).await,
        other => Err(anyhow!(
            "unknown scenario {other}. known: {}",
            ALL.join(", ")
        )),
    }
}
