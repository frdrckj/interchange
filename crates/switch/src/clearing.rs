use crate::handler::{AfterResponse, Context, Outcome, ResponseCode};
use crate::holds::Reservation;
use alloy::primitives::B256;
use iso8583::{CodecError, Message};

/// What the switch decided about a presentment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClearingDecision {
    /// Settle this much of the hold onchain.
    Capture {
        auth_id: B256,
        amount_minor: i64,
        amount_token: u128,
        /// Whether this presentment finishes the authorization off.
        closes: bool,
    },
    /// Received, but nothing can be settled against it.
    Reject(ResponseCode),
}

/// Fields a 0220 turns on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPresentment {
    pub rrn: String,
    pub stan: String,
    pub amount_minor: i64,
    pub currency: u16,
    pub mcc: u16,
}

pub fn parse(msg: &Message) -> Result<ParsedPresentment, ResponseCode> {
    let rrn = msg
        .text(37)
        .ok_or(ResponseCode::InvalidTransaction)?
        .to_string();
    let stan = msg
        .text(11)
        .ok_or(ResponseCode::InvalidTransaction)?
        .to_string();
    let amount_minor: i64 = msg
        .text(4)
        .ok_or(ResponseCode::InvalidAmount)?
        .parse()
        .map_err(|_| ResponseCode::InvalidAmount)?;
    if amount_minor <= 0 {
        return Err(ResponseCode::InvalidAmount);
    }
    let currency: u16 = msg
        .text(49)
        .ok_or(ResponseCode::InvalidTransaction)?
        .parse()
        .map_err(|_| ResponseCode::InvalidTransaction)?;
    let mcc: u16 = msg.text(18).and_then(|s| s.parse().ok()).unwrap_or(0);

    Ok(ParsedPresentment {
        rrn,
        stan,
        amount_minor,
        currency,
        mcc,
    })
}

/// Decide what a presentment settles. Pure, like the authorization decision.
///
/// The tolerance that applies is the one from the authorization's own merchant
/// category, not from whatever the presentment claims. A clearing message that
/// says it came from a restaurant does not make it one.
pub fn decide(
    ctx: &Context,
    p: &ParsedPresentment,
    found: Option<(B256, Reservation)>,
) -> ClearingDecision {
    let Some((auth_id, hold)) = found else {
        // Nothing authorized this. A force post or a late presentment against an
        // authorization this process never saw. The reconciler calls it B02.
        return ClearingDecision::Reject(ResponseCode::InvalidTransaction);
    };

    if hold.closed {
        return ClearingDecision::Reject(ResponseCode::InvalidTransaction);
    }

    // Clearing in a different currency from the authorization cannot be compared,
    // let alone settled. The reconciler calls it B07.
    if p.currency != hold.currency {
        return ClearingDecision::Reject(ResponseCode::InvalidTransaction);
    }

    let ceiling = ctx
        .mcc
        .max_capture(hold.mcc, hold.amount_minor.max(0) as u128);
    let Some(ceiling) = ceiling else {
        return ClearingDecision::Reject(ResponseCode::SystemMalfunction);
    };

    let new_total = hold.captured_minor.saturating_add(p.amount_minor);
    if new_total < 0 || (new_total as u128) > ceiling {
        // Beyond what the cardholder's authorization can stretch to. Settling it
        // would take money the cardholder never approved, so nothing is captured
        // and the gap shows up in reconciliation as B03.
        return ClearingDecision::Reject(ResponseCode::InvalidAmount);
    }

    let Some(amount_token) = ctx
        .currencies
        .to_token_minor(p.currency, p.amount_minor.max(0) as u64)
    else {
        return ClearingDecision::Reject(ResponseCode::InvalidTransaction);
    };

    ClearingDecision::Capture {
        auth_id,
        amount_minor: p.amount_minor,
        amount_token,
        closes: new_total >= hold.amount_minor,
    }
}

/// Handle a 0220. Same shape as authorization: answer first, settle after.
pub fn present(ctx: &Context, request: &Message) -> Result<Outcome, CodecError> {
    let parsed = match parse(request) {
        Ok(p) => p,
        Err(code) => {
            return Ok(Outcome::reply(crate::handler::reject(
                ctx,
                request,
                iso8583::Mti::PRESENTMENT_RESPONSE,
                code,
            )?))
        }
    };

    let found = ctx.holds.find_by_rrn(&parsed.rrn);

    match decide(ctx, &parsed, found) {
        ClearingDecision::Reject(code) => Ok(Outcome::reply(crate::handler::reject(
            ctx,
            request,
            iso8583::Mti::PRESENTMENT_RESPONSE,
            code,
        )?)),
        ClearingDecision::Capture {
            auth_id,
            amount_minor,
            amount_token,
            closes,
        } => {
            // Record against the in memory hold before answering, for the same
            // reason the authorization reserves before answering: a second
            // presentment can arrive while this one is still settling.
            ctx.holds.record_capture(auth_id, amount_minor);

            let response = crate::handler::reject(
                ctx,
                request,
                iso8583::Mti::PRESENTMENT_RESPONSE,
                ResponseCode::Approved,
            )?;

            Ok(Outcome {
                response: Some(response),
                after: vec![AfterResponse::SubmitCapture {
                    auth_id,
                    amount_token,
                    amount_minor,
                    rrn: parsed.rrn,
                    stan: parsed.stan,
                    closes,
                }],
            })
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use alloy::primitives::Address;

    fn hold(amount_minor: i64, mcc: u16, currency: u16) -> Reservation {
        Reservation {
            account: Address::repeat_byte(0x77),
            amount: 0,
            amount_minor,
            currency,
            mcc,
            rrn: "622307000042".into(),
            stan: "000042".into(),
            transmission: "0811120000".into(),
            captured_minor: 0,
            expiry: 0,
            confirmed: true,
            confirmed_block: Some(100),
            closed: false,
        }
    }

    fn presentment(amount_minor: i64, currency: u16) -> ParsedPresentment {
        ParsedPresentment {
            rrn: "622307000042".into(),
            stan: "000900".into(),
            amount_minor,
            currency,
            mcc: 5812,
        }
    }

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
    }

    fn id() -> B256 {
        B256::repeat_byte(0xaa)
    }

    #[test]
    fn clearing_the_authorized_amount_settles_and_closes() {
        let c = ctx();
        let d = decide(
            &c,
            &presentment(1234, 840),
            Some((id(), hold(1234, 5812, 840))),
        );
        assert_eq!(
            d,
            ClearingDecision::Capture {
                auth_id: id(),
                amount_minor: 1234,
                amount_token: 12_340_000,
                closes: true
            }
        );
    }

    #[test]
    fn a_tip_inside_the_restaurant_tolerance_settles() {
        // Auth 1000, clearing 1180. Twenty percent is allowed at MCC 5812.
        let c = ctx();
        let d = decide(
            &c,
            &presentment(1180, 840),
            Some((id(), hold(1000, 5812, 840))),
        );
        match d {
            ClearingDecision::Capture {
                amount_minor,
                closes,
                ..
            } => {
                assert_eq!(amount_minor, 1180);
                assert!(closes);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_tip_past_the_tolerance_settles_nothing() {
        // Auth 1000 at MCC 5999, clearing 1300. No tolerance, so no capture and
        // the gap becomes a B03 break rather than money the cardholder never
        // agreed to.
        let c = ctx();
        let d = decide(
            &c,
            &presentment(1300, 840),
            Some((id(), hold(1000, 5999, 840))),
        );
        assert_eq!(d, ClearingDecision::Reject(ResponseCode::InvalidAmount));
    }

    #[test]
    fn the_tolerance_comes_from_the_authorization_not_the_presentment() {
        // A clearing message claiming MCC 5812 must not buy itself a tolerance
        // the authorization did not have.
        let c = ctx();
        let mut p = presentment(1180, 840);
        p.mcc = 5812;
        let d = decide(&c, &p, Some((id(), hold(1000, 5999, 840))));
        assert_eq!(d, ClearingDecision::Reject(ResponseCode::InvalidAmount));
    }

    #[test]
    fn a_fuel_preauth_can_double() {
        let c = ctx();
        let d = decide(
            &c,
            &presentment(2000, 840),
            Some((id(), hold(1000, 5541, 840))),
        );
        assert!(matches!(d, ClearingDecision::Capture { .. }));

        let over = decide(
            &c,
            &presentment(2001, 840),
            Some((id(), hold(1000, 5541, 840))),
        );
        assert_eq!(over, ClearingDecision::Reject(ResponseCode::InvalidAmount));
    }

    #[test]
    fn partial_presentments_accumulate_against_the_ceiling() {
        let c = ctx();
        let mut h = hold(1000, 5812, 840);
        h.captured_minor = 900;

        // 900 already settled, 300 more would be 1200 which is exactly the
        // ceiling.
        assert!(matches!(
            decide(&c, &presentment(300, 840), Some((id(), h.clone()))),
            ClearingDecision::Capture { .. }
        ));
        assert_eq!(
            decide(&c, &presentment(301, 840), Some((id(), h))),
            ClearingDecision::Reject(ResponseCode::InvalidAmount)
        );
    }

    #[test]
    fn a_partial_presentment_does_not_close_the_hold() {
        let c = ctx();
        let d = decide(
            &c,
            &presentment(400, 840),
            Some((id(), hold(1000, 5812, 840))),
        );
        match d {
            ClearingDecision::Capture { closes, .. } => assert!(!closes),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn clearing_with_no_authorization_settles_nothing() {
        let c = ctx();
        assert_eq!(
            decide(&c, &presentment(1234, 840), None),
            ClearingDecision::Reject(ResponseCode::InvalidTransaction)
        );
    }

    #[test]
    fn a_closed_hold_cannot_be_presented_against_again() {
        let c = ctx();
        let mut h = hold(1000, 5812, 840);
        h.closed = true;
        assert_eq!(
            decide(&c, &presentment(100, 840), Some((id(), h))),
            ClearingDecision::Reject(ResponseCode::InvalidTransaction)
        );
    }

    #[test]
    fn a_currency_mismatch_settles_nothing() {
        // Authorized in yen, presented in dollars. Comparing them at all would
        // require an exchange rate this system does not have.
        let c = ctx();
        assert_eq!(
            decide(
                &c,
                &presentment(1234, 840),
                Some((id(), hold(1234, 5812, 392)))
            ),
            ClearingDecision::Reject(ResponseCode::InvalidTransaction)
        );
    }

    #[test]
    fn a_zero_exponent_currency_converts_correctly_on_capture() {
        // 1234 yen is 1234 whole units, which is a thousand times more token than
        // 1234 US cents. Getting this wrong is the bug section 4.6 warns about.
        let c = ctx();
        let d = decide(
            &c,
            &presentment(1234, 392),
            Some((id(), hold(1234, 5812, 392))),
        );
        match d {
            ClearingDecision::Capture { amount_token, .. } => {
                assert_eq!(amount_token, 1_234_000_000)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_three_exponent_currency_converts_correctly_on_capture() {
        let c = ctx();
        let d = decide(
            &c,
            &presentment(1234, 414),
            Some((id(), hold(1234, 5812, 414))),
        );
        match d {
            ClearingDecision::Capture { amount_token, .. } => {
                assert_eq!(amount_token, 1_234_000)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_zero_or_negative_presentment_is_refused() {
        let mut m = Message::new(iso8583::Mti::PRESENTMENT);
        m.set(4, iso8583::FieldValue::text("000000000000")).unwrap();
        m.set(11, iso8583::FieldValue::text("000900")).unwrap();
        m.set(37, iso8583::FieldValue::text("622307000042"))
            .unwrap();
        m.set(49, iso8583::FieldValue::text("840")).unwrap();
        assert_eq!(parse(&m), Err(ResponseCode::InvalidAmount));
    }

    #[test]
    fn an_amount_that_would_overflow_the_total_is_refused() {
        let c = ctx();
        let mut h = hold(1000, 5812, 840);
        h.captured_minor = i64::MAX;
        assert_eq!(
            decide(&c, &presentment(1000, 840), Some((id(), h))),
            ClearingDecision::Reject(ResponseCode::InvalidAmount)
        );
    }
}
