use crate::builder::{auth_request, rrn, Sale};
use crate::client::Terminal;
use anyhow::{bail, Result};
use chrono::Utc;
use iso8583::{FieldValue, Message, Mti, OriginalDataElements};
use std::time::Duration;

/// Build the 0400 that reverses a given authorization.
///
/// The acquirer does not resend the RRN, so DE 90 carries the original MTI,
/// STAN and transmission time. That concatenation is the whole matching key.
pub fn reversal_for(
    stan: &str,
    original_stan: &str,
    original_transmission: &str,
    acquirer_id: &str,
) -> Result<Message> {
    let ode = OriginalDataElements {
        mti: Mti::AUTH_REQUEST,
        stan: original_stan.to_string(),
        transmission: original_transmission.to_string(),
        acquirer_id: acquirer_id.to_string(),
        forwarding_id: String::new(),
    };
    let mut m = Message::new(Mti::REVERSAL_REQUEST);
    m.set(7, FieldValue::text(crate::builder::de7(Utc::now())))?;
    m.set(11, FieldValue::text(stan))?;
    m.set(90, FieldValue::text(ode.encode()?))?;
    Ok(m)
}

/// Authorize, then reverse before anything clears. The money should be
/// spendable again immediately, not after the hold expires.
pub async fn reversal(term: &mut Terminal) -> Result<()> {
    let sale = Sale::default();
    let now = Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    let request = auth_request(&sale, &stan, &reference, now)?;
    let transmission = request
        .text(7)
        .ok_or_else(|| anyhow::anyhow!("the request has no DE 7"))?
        .to_string();

    let approval = term.exchange_matching(&request).await?;
    if approval.text(39) != Some("00") {
        bail!("authorization declined with {:?}", approval.text(39));
    }

    let rev_stan = term.next_stan();
    let acquirer = term.acquirer_id.clone();
    let response = term
        .exchange_matching(&reversal_for(&rev_stan, &stan, &transmission, &acquirer)?)
        .await?;

    if response.mti() != Mti::REVERSAL_RESPONSE {
        bail!("reversal answered with {} not 0410", response.mti());
    }
    if response.text(39) != Some("00") {
        bail!("reversal was refused with {:?}", response.text(39));
    }
    if response.text(37) != Some(reference.as_str()) {
        bail!(
            "the 0410 named RRN {:?}, expected {reference}",
            response.text(37)
        );
    }
    if response.get(90).is_none() {
        bail!("the 0410 must carry DE 90 back");
    }

    // Reversing something that has already been reversed has nothing to undo.
    let again_stan = term.next_stan();
    let again = term
        .exchange_matching(&reversal_for(&again_stan, &stan, &transmission, &acquirer)?)
        .await?;
    if again.text(39) == Some("00") {
        bail!("the same authorization was reversed twice");
    }
    Ok(())
}

/// A reversal pointing at an authorization that never happened.
pub async fn orphan_reversal(term: &mut Terminal) -> Result<()> {
    let stan = term.next_stan();
    let acquirer = term.acquirer_id.clone();
    let r = term
        .exchange_matching(&reversal_for(&stan, "999998", "0101000000", &acquirer)?)
        .await?;
    if r.text(39) == Some("00") {
        bail!("the switch reversed an authorization it never made");
    }
    Ok(())
}

/// The marquee case. The switch approves, the lock fails, and the acquirer is
/// holding a code for a transaction nothing backs.
///
/// The switch cannot take the approval back, so what it owes the acquirer is a
/// 0420 saying so. Returns the advice, so the caller can check it.
pub async fn chain_fail(term: &mut Terminal, sale: &Sale) -> Result<Message> {
    let now = Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);

    let approval = term
        .exchange_matching(&auth_request(sale, &stan, &reference, now)?)
        .await?;
    if approval.text(39) != Some("00") {
        bail!(
            "the scenario needs an approval to fail after, got {:?}",
            approval.text(39)
        );
    }

    // The 0420 is unprompted, so it arrives on its own rather than as a reply.
    let advice = tokio::time::timeout(Duration::from_secs(10), term.recv())
        .await
        .map_err(|_| anyhow::anyhow!("no 0420 arrived after the lock failed"))??;

    if advice.mti() != Mti::REVERSAL_ADVICE {
        bail!("expected a 0420, got {}", advice.mti());
    }
    if advice.text(37) != Some(reference.as_str()) {
        bail!(
            "the advice named RRN {:?}, expected {reference}",
            advice.text(37)
        );
    }
    let Some(de90) = advice.text(90) else {
        bail!("the advice must point at the original through DE 90");
    };
    let ode = OriginalDataElements::parse(de90)?;
    if ode.stan != stan {
        bail!("DE 90 named STAN {}, the original was {stan}", ode.stan);
    }
    if ode.mti != Mti::AUTH_REQUEST {
        bail!("DE 90 named MTI {}, the original was 0100", ode.mti);
    }
    Ok(advice)
}

/// More than the cardholder has. The switch should say 51 and mean it.
pub async fn insufficient_funds(term: &mut Terminal) -> Result<()> {
    // The Amex test card maps to the thinly funded account. Fifty dollars is
    // well inside the daily limit and well outside its balance, so the decline
    // is about money rather than policy.
    let sale = Sale {
        mcc: 5999,
        amount_minor: 5_000,
        card: crate::pans::Card::Amex,
        ..Sale::default()
    };
    let now = Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    let r = term
        .exchange_matching(&auth_request(&sale, &stan, &reference, now)?)
        .await?;
    match r.text(39) {
        Some("51") => Ok(()),
        Some("00") => bail!("the switch approved more money than exists"),
        other => bail!("expected DE 39 51, got {other:?}"),
    }
}

/// The same RRN presented twice. The second must not be approved again.
pub async fn duplicate_rrn(term: &mut Terminal) -> Result<()> {
    let sale = Sale {
        mcc: 5999,
        amount_minor: 100,
        ..Sale::default()
    };
    let now = Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);
    let request = auth_request(&sale, &stan, &reference, now)?;

    let first = term.exchange_matching(&request).await?;
    if first.text(39) != Some("00") {
        bail!("the first should be approved, got {:?}", first.text(39));
    }

    let second = term.exchange_matching(&request).await?;
    if second.text(39) == Some("00") {
        bail!("the same authorization was approved twice");
    }
    Ok(())
}

/// Bytes that are not a message. The switch has to survive them and keep
/// answering, which is the only thing worth asserting.
pub async fn malformed(target: std::net::SocketAddr, spec: iso8583::Spec) -> Result<()> {
    use futures::SinkExt;

    for junk in [
        b"not an iso message at all".to_vec(),
        vec![0xff, 0xfe, 0xfd],
        b"0100".to_vec(),
        b"0100ZZZZZZZZZZZZZZZZ".to_vec(),
        // Bit 1 set, no secondary bitmap behind it.
        b"01008000000000000000".to_vec(),
        // A length prefix claiming far more than follows.
        b"01004000000000000000194111".to_vec(),
        Vec::new(),
    ] {
        let sock = tokio::net::TcpStream::connect(target).await?;
        let mut framed = tokio_util::codec::Framed::new(sock, switch::frame::codec());
        framed.send(bytes::Bytes::from(junk)).await?;
    }

    // Still serving.
    let mut term = Terminal::connect(target, spec, "12345678901").await?;
    let sale = Sale {
        mcc: 5999,
        amount_minor: 100,
        ..Sale::default()
    };
    let now = Utc::now();
    let stan = term.next_stan();
    let r = term
        .exchange_matching(&auth_request(&sale, &stan, &rrn(&stan, now), now)?)
        .await?;
    if r.text(39) != Some("00") {
        bail!("the switch stopped working after junk: {:?}", r.text(39));
    }
    Ok(())
}
