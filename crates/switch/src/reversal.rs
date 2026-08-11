use crate::handler::{Context, Outcome, ResponseCode};
use iso8583::{CodecError, FieldValue, Message, Mti, OriginalDataElements};

/// Everything needed to point at the authorization being reversed.
///
/// The acquirer does not resend the RRN on a 0400, so DE 90 is the whole
/// matching key: the original MTI, its STAN, its transmission time and the two
/// institution codes, concatenated into forty two digits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedReversal {
    pub stan: String,
    pub original: OriginalDataElements,
}

pub fn parse(msg: &Message) -> Result<ParsedReversal, ResponseCode> {
    let stan = msg
        .text(11)
        .ok_or(ResponseCode::InvalidTransaction)?
        .to_string();
    let de90 = msg.text(90).ok_or(ResponseCode::InvalidTransaction)?;
    let original =
        OriginalDataElements::parse(de90).map_err(|_| ResponseCode::InvalidTransaction)?;
    Ok(ParsedReversal { stan, original })
}

/// Handle a 0400.
///
/// A reversal undoes an authorization that has not settled. The reserve goes
/// back to the cardholder immediately, in memory, because that is what makes the
/// money spendable again inside the next issuer window. The onchain release
/// follows, after the response, the same way a lock does.
pub fn reverse(ctx: &Context, request: &Message) -> Result<Outcome, CodecError> {
    let parsed = match parse(request) {
        Ok(p) => p,
        Err(code) => {
            return Ok(Outcome::reply(crate::handler::reject(
                ctx,
                request,
                Mti::REVERSAL_RESPONSE,
                code,
            )?))
        }
    };

    // The original's STAN and the acquirer id reconstruct the authId, but not
    // the RRN, so the hold is found by walking the STAN back to its reservation.
    let Some((auth_id, hold)) = ctx.holds.find_by_original(&parsed.original) else {
        // Nothing to reverse. Answering 12 rather than pretending.
        return Ok(Outcome::reply(crate::handler::reject(
            ctx,
            request,
            Mti::REVERSAL_RESPONSE,
            ResponseCode::InvalidTransaction,
        )?));
    };

    if hold.closed || hold.captured_minor > 0 {
        // Already settled in whole or in part. A reversal cannot claw back money
        // that has gone to the merchant; that is what a refund is for.
        return Ok(Outcome::reply(crate::handler::reject(
            ctx,
            request,
            Mti::REVERSAL_RESPONSE,
            ResponseCode::InvalidTransaction,
        )?));
    }

    ctx.holds.close(auth_id);

    let mut m = Message::new(Mti::REVERSAL_RESPONSE);
    m.set(7, FieldValue::text(ctx.clock.de7()))?;
    m.set(11, FieldValue::text(&parsed.stan))?;
    m.set(37, FieldValue::text(&hold.rrn))?;
    m.set(39, FieldValue::text(ResponseCode::Approved.as_de39()))?;
    m.set(90, FieldValue::text(parsed.original.encode()?))?;

    Ok(Outcome {
        response: Some(m),
        after: vec![crate::handler::AfterResponse::SubmitRelease {
            auth_id,
            rrn: hold.rrn.clone(),
        }],
    })
}

/// What the advice has to say about the authorization that failed.
#[derive(Debug, Clone, Copy)]
pub struct Advice<'a> {
    pub original_mti: Mti,
    pub original_stan: &'a str,
    pub original_transmission: &'a str,
    pub rrn: &'a str,
    pub amount_minor: i64,
    pub currency: u16,
}

/// Build the 0420 the switch sends when an approval it already gave turns out
/// not to be backed by anything.
///
/// This is the only message the switch originates rather than answers. The
/// acquirer has an approval code in hand and no way to know it is worthless
/// unless we tell them, so the advice goes back down the same link the
/// authorization came in on.
pub fn chain_failed_advice(
    ctx: &Context,
    a: &Advice<'_>,
    advice_stan: &str,
) -> Result<Message, CodecError> {
    let ode = OriginalDataElements {
        mti: a.original_mti,
        stan: a.original_stan.to_string(),
        transmission: a.original_transmission.to_string(),
        acquirer_id: ctx.acquirer_id.clone(),
        // Nothing forwards on our behalf, so the field is zero filled, which is
        // what the spec says unused institution positions carry.
        forwarding_id: String::new(),
    };

    let mut m = Message::new(Mti::REVERSAL_ADVICE);
    m.set(3, FieldValue::text("000000"))?;
    m.set(
        4,
        FieldValue::text(format!("{:012}", a.amount_minor.max(0))),
    )?;
    m.set(7, FieldValue::text(ctx.clock.de7()))?;
    m.set(11, FieldValue::text(advice_stan))?;
    m.set(37, FieldValue::text(a.rrn))?;
    m.set(39, FieldValue::text(ResponseCode::Inoperative.as_de39()))?;
    m.set(49, FieldValue::text(format!("{:03}", a.currency)))?;
    m.set(90, FieldValue::text(ode.encode()?))?;
    Ok(m)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn ctx() -> Context {
        Context::new(
            iso8583::Spec::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../config/spec-ascii.toml"
            ))
            .unwrap(),
            iso8583::Currencies::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../config/currencies.toml"
            ))
            .unwrap(),
            iso8583::MccTable::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../config/mcc.toml"
            ))
            .unwrap(),
            "12345678901",
        )
        .with_clock(std::sync::Arc::new(crate::clock::MockClock::at(1786451696)))
    }

    fn sample_advice() -> Advice<'static> {
        Advice {
            original_mti: Mti::AUTH_REQUEST,
            original_stan: "000042",
            original_transmission: "0811120000",
            rrn: "622307000042",
            amount_minor: 1234,
            currency: 840,
        }
    }

    #[test]
    fn the_advice_carries_a_de_90_pointing_at_the_original() {
        let c = ctx();
        let m = chain_failed_advice(&c, &sample_advice(), "000900").unwrap();

        assert_eq!(m.mti(), Mti::REVERSAL_ADVICE);
        assert_eq!(m.text(39), Some("91"), "the approval was not backed");
        assert_eq!(m.text(37), Some("622307000042"));

        let ode = OriginalDataElements::parse(m.text(90).unwrap()).unwrap();
        assert_eq!(ode.mti, Mti::AUTH_REQUEST);
        assert_eq!(ode.stan, "000042");
        assert_eq!(ode.transmission, "0811120000");
        assert_eq!(ode.acquirer_id, "12345678901");
        assert_eq!(ode.forwarding_id, "00000000000", "zero filled when unused");
    }

    #[test]
    fn the_advice_survives_a_wire_round_trip() {
        // DE 90 is above 64, so this is the secondary bitmap path in anger.
        let c = ctx();
        let m = chain_failed_advice(&c, &sample_advice(), "000900").unwrap();
        let wire = m.encode(&c.spec).unwrap();
        assert_eq!(Message::decode(&wire, &c.spec).unwrap(), m);

        let body = String::from_utf8_lossy(&wire);
        assert!(
            body.get(4..36).is_some_and(|b| b.starts_with('8')
                || b.starts_with('9')
                || b.starts_with('A')
                || b.starts_with('B')
                || b.starts_with('C')
                || b.starts_with('D')
                || b.starts_with('E')
                || b.starts_with('F')),
            "DE 90 needs a secondary bitmap"
        );
    }

    #[test]
    fn a_reversal_with_no_de_90_is_refused() {
        let mut m = Message::new(Mti::REVERSAL_REQUEST);
        m.set(11, FieldValue::text("000900")).unwrap();
        assert_eq!(parse(&m), Err(ResponseCode::InvalidTransaction));
    }

    #[test]
    fn a_reversal_with_a_malformed_de_90_is_refused() {
        let mut m = Message::new(Mti::REVERSAL_REQUEST);
        m.set(11, FieldValue::text("000900")).unwrap();
        m.set(90, FieldValue::text("x".repeat(42))).unwrap();
        assert_eq!(parse(&m), Err(ResponseCode::InvalidTransaction));
    }

    #[test]
    fn a_well_formed_reversal_parses_back_to_its_original() {
        let ode = OriginalDataElements {
            mti: Mti::AUTH_REQUEST,
            stan: "000042".into(),
            transmission: "0811120000".into(),
            acquirer_id: "12345678901".into(),
            forwarding_id: String::new(),
        };
        let mut m = Message::new(Mti::REVERSAL_REQUEST);
        m.set(11, FieldValue::text("000900")).unwrap();
        m.set(90, FieldValue::text(ode.encode().unwrap())).unwrap();

        let p = parse(&m).unwrap();
        assert_eq!(p.stan, "000900");
        assert_eq!(p.original.stan, "000042");
        assert_eq!(p.original.mti, Mti::AUTH_REQUEST);
    }
}
