use crate::builder::{auth_request, presentment, rrn, Sale};
use crate::client::Terminal;
use crate::pans::Card;
use anyhow::{bail, Result};
use chrono::Utc;
use iso8583::{Message, Mti};
use std::time::Duration;

const REPLY_WINDOW: Duration = Duration::from_secs(2);

/// Authorize, then present for clearing. Returns both responses.
async fn auth_then_clear(
    term: &mut Terminal,
    sale: &Sale,
    clearing_minor: u64,
) -> Result<(Message, Message)> {
    let now = Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);

    let approval = term
        .exchange_matching(&auth_request(sale, &stan, &reference, now)?)
        .await?;
    if approval.text(39) != Some("00") {
        bail!("authorization was declined with {:?}", approval.text(39));
    }

    let clearing_stan = term.next_stan();
    let cleared = term
        .exchange_matching(&presentment(
            sale,
            &clearing_stan,
            &reference,
            clearing_minor,
            now,
        )?)
        .await?;
    if cleared.mti() != Mti::PRESENTMENT_RESPONSE {
        bail!("clearing answered with {} not 0230", cleared.mti());
    }
    Ok((approval, cleared))
}

/// A restaurant clears 18 percent above the authorized amount. Inside the 20
/// percent tolerance for MCC 5812, so it settles.
pub async fn tip_adjust(term: &mut Terminal) -> Result<()> {
    let sale = Sale {
        mcc: 5812,
        amount_minor: 1000,
        ..Sale::default()
    };
    let (_, cleared) = auth_then_clear(term, &sale, 1180).await?;
    match cleared.text(39) {
        Some("00") => Ok(()),
        other => bail!("a tip inside tolerance should clear, got {other:?}"),
    }
}

/// A merchant with no tolerance clears 30 percent above. Nothing settles, and
/// the gap becomes a B03 break in reconciliation.
pub async fn over_tolerance(term: &mut Terminal) -> Result<()> {
    let sale = Sale {
        mcc: 5999,
        amount_minor: 1000,
        ..Sale::default()
    };
    let (_, cleared) = auth_then_clear(term, &sale, 1300).await?;
    match cleared.text(39) {
        Some("13") => Ok(()),
        Some("00") => {
            bail!("the switch settled 30 percent above an authorization with no tolerance")
        }
        other => bail!("expected DE 39 13, got {other:?}"),
    }
}

/// One authorization, two presentments. A split shipment.
pub async fn partial_capture(term: &mut Terminal) -> Result<()> {
    let sale = Sale {
        mcc: 5999,
        amount_minor: 1000,
        ..Sale::default()
    };
    let now = Utc::now();
    let stan = term.next_stan();
    let reference = rrn(&stan, now);

    let approval = term
        .exchange_matching(&auth_request(&sale, &stan, &reference, now)?)
        .await?;
    if approval.text(39) != Some("00") {
        bail!("authorization declined with {:?}", approval.text(39));
    }

    for (n, part) in [400u64, 600].into_iter().enumerate() {
        let s = term.next_stan();
        let r = term
            .exchange_matching(&presentment(&sale, &s, &reference, part, now)?)
            .await?;
        if r.text(39) != Some("00") {
            bail!(
                "part {} of the clearing was refused: {:?}",
                n + 1,
                r.text(39)
            );
        }
    }

    // The authorization is settled in full, so a third presentment has nothing
    // left to draw on.
    let s = term.next_stan();
    let extra = term
        .exchange_matching(&presentment(&sale, &s, &reference, 100, now)?)
        .await?;
    if extra.text(39) == Some("00") {
        bail!("a fully settled authorization accepted more clearing");
    }
    Ok(())
}

/// A hotel takes several authorizations across a stay and clears one of them.
/// Each capture names its own authorization, so there is no ordering question.
pub async fn hotel_incremental(term: &mut Terminal) -> Result<()> {
    let sale = Sale {
        mcc: 7011,
        amount_minor: 5000,
        card: Card::Mastercard,
        merchant_name: "HARBOUR HOTEL         JAKARTA  ID",
        ..Sale::default()
    };
    let now = Utc::now();

    let mut nights = Vec::new();
    for _ in 0..3 {
        let stan = term.next_stan();
        let reference = rrn(&stan, now);
        let approval = term
            .exchange_matching(&auth_request(&sale, &stan, &reference, now)?)
            .await?;
        if approval.text(39) != Some("00") {
            bail!("night authorization declined with {:?}", approval.text(39));
        }
        nights.push(reference);
    }

    // Check out. The folio clears against the second night only, and the other
    // two authorizations must be untouched by it.
    let Some(second) = nights.get(1) else {
        bail!("no second authorization to clear against");
    };
    let s = term.next_stan();
    let cleared = term
        .exchange_matching(&presentment(&sale, &s, second, 5500, now)?)
        .await?;
    if cleared.text(39) != Some("00") {
        bail!(
            "the folio should clear inside the 15 percent hotel tolerance, got {:?}",
            cleared.text(39)
        );
    }

    // The first night is still open and can still be cleared independently.
    let Some(first) = nights.first() else {
        bail!("no first authorization");
    };
    let s = term.next_stan();
    let other = term
        .exchange_matching(&presentment(&sale, &s, first, 5000, now)?)
        .await?;
    if other.text(39) != Some("00") {
        bail!(
            "clearing one authorization closed another: {:?}",
            other.text(39)
        );
    }
    Ok(())
}

/// A zero exponent currency, so the amount conversion is exercised for real
/// rather than only in a unit test.
pub async fn yen_purchase(term: &mut Terminal) -> Result<()> {
    let sale = Sale {
        currency: 392,
        amount_minor: 1234,
        mcc: 5999,
        card: Card::Amex,
        ..Sale::default()
    };
    let (_, cleared) = auth_then_clear(term, &sale, 1234).await?;
    match cleared.text(39) {
        Some("00") => Ok(()),
        other => bail!("a yen purchase should clear, got {other:?}"),
    }
}

pub async fn run(name: &str, target: std::net::SocketAddr) -> Result<()> {
    let spec = iso8583::Spec::load(crate::paths::config("spec-ascii.toml")?)?;
    let mut term = Terminal::connect(target, spec, "12345678901").await?;
    let _ = REPLY_WINDOW;
    match name {
        "tip-adjust" => tip_adjust(&mut term).await,
        "over-tolerance" => over_tolerance(&mut term).await,
        "partial-capture" => partial_capture(&mut term).await,
        "hotel-incremental" => hotel_incremental(&mut term).await,
        "yen-purchase" => yen_purchase(&mut term).await,
        other => bail!("clearing scenario {other} does not exist"),
    }
}
