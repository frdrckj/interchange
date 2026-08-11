use crate::builder::{auth_request, network_echo, rrn, Sale};
use crate::client::Terminal;
use anyhow::{bail, Result};
use chrono::Utc;
use iso8583::Mti;
use std::net::SocketAddr;
use std::time::Duration;

const REPLY_WINDOW: Duration = Duration::from_secs(2);

/// Sign on, then one purchase. The 0110 has to come back approved and carry the
/// keys the acquirer will match the clearing record on.
pub async fn run(target: SocketAddr) -> Result<()> {
    let spec = iso8583::Spec::load(crate::paths::config("spec-ascii.toml")?)?;
    let mut term = Terminal::connect(target, spec, "12345678901").await?;
    check(&mut term).await
}

/// Split out so integration tests can drive an already connected terminal.
pub async fn check(term: &mut Terminal) -> Result<()> {
    let now = Utc::now();

    let stan = term.next_stan();
    let echo = network_echo(&stan, now)?;
    term.send(&echo).await?;
    let reply = term.recv_within(REPLY_WINDOW).await?;
    if reply.mti() != Mti::NETWORK_RESPONSE {
        bail!("echo answered with {} not 0810", reply.mti());
    }
    if reply.text(11) != Some(stan.as_str()) {
        bail!("0810 STAN was {:?}, sent {stan}", reply.text(11));
    }

    let sale = Sale::default();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    let request = auth_request(&sale, &stan, &reference, now)?;

    term.send(&request).await?;
    let response = term.recv_within(REPLY_WINDOW).await?;

    if response.mti() != Mti::AUTH_RESPONSE {
        bail!("auth answered with {} not 0110", response.mti());
    }
    match response.text(39) {
        Some("00") => {}
        other => bail!("expected DE 39 00, got {other:?}"),
    }
    if response.text(11) != Some(stan.as_str()) {
        bail!("0110 STAN was {:?}, sent {stan}", response.text(11));
    }
    if response.text(37) != Some(reference.as_str()) {
        bail!("0110 RRN was {:?}, sent {reference}", response.text(37));
    }
    match response.text(38) {
        Some(code) if code.len() == 6 => {}
        other => bail!("expected a six character auth code, got {other:?}"),
    }
    if response.get(2).is_some() {
        bail!("the switch echoed the PAN back");
    }
    Ok(())
}
