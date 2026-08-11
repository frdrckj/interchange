use crate::authcode::AuthCodeGen;
use crate::clock::Clock;
use iso8583::{CodecError, FieldValue, Message, Mti, Spec};
use std::sync::Arc;

/// DE 39 response codes. Only the approve arm may ever produce 00, and there is
/// a test that walks every variant to prove it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseCode {
    Approved,
    DoNotHonor,
    InvalidTransaction,
    InvalidAmount,
    InvalidCard,
    InsufficientFunds,
    ExpiredCard,
    NotPermitted,
    ExceedsWithdrawalLimit,
    Inoperative,
    SystemMalfunction,
}

impl ResponseCode {
    pub fn as_de39(self) -> &'static str {
        match self {
            ResponseCode::Approved => "00",
            ResponseCode::DoNotHonor => "05",
            ResponseCode::InvalidTransaction => "12",
            ResponseCode::InvalidAmount => "13",
            ResponseCode::InvalidCard => "14",
            ResponseCode::InsufficientFunds => "51",
            ResponseCode::ExpiredCard => "54",
            ResponseCode::NotPermitted => "57",
            ResponseCode::ExceedsWithdrawalLimit => "61",
            ResponseCode::Inoperative => "91",
            ResponseCode::SystemMalfunction => "96",
        }
    }

    pub fn approved(self) -> bool {
        matches!(self, ResponseCode::Approved)
    }

    /// Every variant, so tests can be exhaustive without reflection.
    pub const ALL: [ResponseCode; 11] = [
        ResponseCode::Approved,
        ResponseCode::DoNotHonor,
        ResponseCode::InvalidTransaction,
        ResponseCode::InvalidAmount,
        ResponseCode::InvalidCard,
        ResponseCode::InsufficientFunds,
        ResponseCode::ExpiredCard,
        ResponseCode::NotPermitted,
        ResponseCode::ExceedsWithdrawalLimit,
        ResponseCode::Inoperative,
        ResponseCode::SystemMalfunction,
    ];
}

/// Everything a message handler needs. Held behind an Arc and shared across
/// connections, so nothing in here may be mutable without interior locking.
#[derive(Debug)]
pub struct Context {
    pub spec: Spec,
    pub clock: Arc<dyn Clock>,
    pub auth_codes: Arc<dyn AuthCodeGen>,
    pub acquirer_id: String,
}

/// Turn a request into its response, or None when the message does not call for
/// one. Pure with respect to the network: the caller writes the bytes.
pub fn dispatch(ctx: &Context, request: &Message) -> Result<Option<Message>, CodecError> {
    match request.mti() {
        Mti::NETWORK_REQUEST => Ok(Some(network_response(ctx, request)?)),
        Mti::AUTH_REQUEST => Ok(Some(authorize(ctx, request)?)),
        other => {
            // Decodable but not something this phase answers. DE 39 12 is the
            // honest reply rather than silence.
            match other.response() {
                Some(mti) => Ok(Some(reject(
                    ctx,
                    request,
                    mti,
                    ResponseCode::InvalidTransaction,
                )?)),
                None => Ok(None),
            }
        }
    }
}

fn network_response(ctx: &Context, request: &Message) -> Result<Message, CodecError> {
    let mut m = Message::new(Mti::NETWORK_RESPONSE);
    m.set(7, FieldValue::text(ctx.clock.de7()))?;
    copy(request, &mut m, 11)?;
    m.set(39, FieldValue::text(ResponseCode::Approved.as_de39()))?;
    Ok(m)
}

/// Phase 2 approves everything. Balance, policy and the chain arrive in phase 4.
/// The response shape is already the real one so the terminal simulator and the
/// ordering test have something honest to work against.
fn authorize(ctx: &Context, request: &Message) -> Result<Message, CodecError> {
    let mut m = Message::new(Mti::AUTH_RESPONSE);
    m.set(7, FieldValue::text(ctx.clock.de7()))?;
    copy(request, &mut m, 11)?;
    copy(request, &mut m, 12)?;
    copy(request, &mut m, 13)?;
    copy(request, &mut m, 37)?;
    copy(request, &mut m, 41)?;
    copy(request, &mut m, 49)?;
    m.set(38, FieldValue::text(ctx.auth_codes.next()))?;
    m.set(39, FieldValue::text(ResponseCode::Approved.as_de39()))?;
    Ok(m)
}

pub fn reject(
    ctx: &Context,
    request: &Message,
    mti: Mti,
    code: ResponseCode,
) -> Result<Message, CodecError> {
    let mut m = Message::new(mti);
    m.set(7, FieldValue::text(ctx.clock.de7()))?;
    copy(request, &mut m, 11)?;
    copy(request, &mut m, 37)?;
    m.set(39, FieldValue::text(code.as_de39()))?;
    Ok(m)
}

/// Echo a field back if the request carried it. Absent fields stay absent rather
/// than becoming empty strings, which would change the bitmap.
fn copy(from: &Message, to: &mut Message, de: u8) -> Result<(), CodecError> {
    if let Some(v) = from.get(de) {
        to.set(de, v.clone())?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use crate::clock::MockClock;
    use std::collections::HashSet;

    #[derive(Debug)]
    struct FixedCode(&'static str);
    impl AuthCodeGen for FixedCode {
        fn next(&self) -> String {
            self.0.to_string()
        }
    }

    fn ctx() -> Context {
        Context {
            spec: Spec::load(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../config/spec-ascii.toml"
            ))
            .unwrap(),
            clock: Arc::new(MockClock::at(1786451696)),
            auth_codes: Arc::new(FixedCode("A1B2C3")),
            acquirer_id: "12345678901".into(),
        }
    }

    fn auth_request() -> Message {
        let mut m = Message::new(Mti::AUTH_REQUEST);
        m.set(2, FieldValue::text("4111111111111111")).unwrap();
        m.set(3, FieldValue::text("000000")).unwrap();
        m.set(4, FieldValue::text("000000001234")).unwrap();
        m.set(11, FieldValue::text("000042")).unwrap();
        m.set(37, FieldValue::text("RRN000000042")).unwrap();
        m.set(49, FieldValue::text("840")).unwrap();
        m
    }

    #[test]
    fn only_the_approve_arm_can_produce_00() {
        // Spec section 4.4: any decline path that returns 00 is a critical bug.
        let approving: Vec<ResponseCode> = ResponseCode::ALL
            .into_iter()
            .filter(|c| c.as_de39() == "00")
            .collect();
        assert_eq!(approving, vec![ResponseCode::Approved]);

        // And every other code is distinct, so none of them collides onto 00 by
        // a copy paste slip.
        let codes: HashSet<&str> = ResponseCode::ALL.iter().map(|c| c.as_de39()).collect();
        assert_eq!(codes.len(), ResponseCode::ALL.len(), "duplicate DE 39 code");
    }

    #[test]
    fn every_code_matches_the_spec_table() {
        assert_eq!(ResponseCode::Approved.as_de39(), "00");
        assert_eq!(ResponseCode::DoNotHonor.as_de39(), "05");
        assert_eq!(ResponseCode::InvalidTransaction.as_de39(), "12");
        assert_eq!(ResponseCode::InvalidAmount.as_de39(), "13");
        assert_eq!(ResponseCode::InvalidCard.as_de39(), "14");
        assert_eq!(ResponseCode::InsufficientFunds.as_de39(), "51");
        assert_eq!(ResponseCode::ExpiredCard.as_de39(), "54");
        assert_eq!(ResponseCode::NotPermitted.as_de39(), "57");
        assert_eq!(ResponseCode::ExceedsWithdrawalLimit.as_de39(), "61");
        assert_eq!(ResponseCode::Inoperative.as_de39(), "91");
        assert_eq!(ResponseCode::SystemMalfunction.as_de39(), "96");
    }

    #[test]
    fn a_reject_can_never_carry_an_auth_code() {
        let c = ctx();
        for code in ResponseCode::ALL.into_iter().filter(|c| !c.approved()) {
            let r = reject(&c, &auth_request(), Mti::AUTH_RESPONSE, code).unwrap();
            assert_eq!(r.text(39), Some(code.as_de39()));
            assert!(r.get(38).is_none(), "{code:?} carried DE 38");
        }
    }

    #[test]
    fn echo_is_answered_with_0810() {
        let c = ctx();
        let mut req = Message::new(Mti::NETWORK_REQUEST);
        req.set(7, FieldValue::text("0811120000")).unwrap();
        req.set(11, FieldValue::text("000001")).unwrap();

        let r = dispatch(&c, &req).unwrap().unwrap();
        assert_eq!(r.mti(), Mti::NETWORK_RESPONSE);
        assert_eq!(r.text(11), Some("000001"), "STAN must come back");
        assert_eq!(r.text(39), Some("00"));
    }

    #[test]
    fn an_auth_request_gets_a_0110_carrying_the_matching_keys() {
        let c = ctx();
        let r = dispatch(&c, &auth_request()).unwrap().unwrap();
        assert_eq!(r.mti(), Mti::AUTH_RESPONSE);
        assert_eq!(r.text(11), Some("000042"), "STAN");
        assert_eq!(r.text(37), Some("RRN000000042"), "RRN");
        assert_eq!(r.text(38), Some("A1B2C3"), "auth code");
        assert_eq!(r.text(39), Some("00"));
        assert_eq!(r.text(49), Some("840"));
    }

    #[test]
    fn the_response_never_carries_the_pan_or_the_pin_block() {
        let c = ctx();
        let mut req = auth_request();
        req.set(52, FieldValue::binary(vec![1, 2, 3, 4, 5, 6, 7, 8]))
            .unwrap();
        let r = dispatch(&c, &req).unwrap().unwrap();
        assert!(r.get(2).is_none(), "PAN echoed back to the terminal");
        assert!(r.get(52).is_none(), "PIN block echoed back");
    }

    #[test]
    fn an_unsupported_message_is_declined_rather_than_ignored() {
        let c = ctx();
        let mut req = Message::new(Mti::FINANCIAL_REQUEST);
        req.set(11, FieldValue::text("000099")).unwrap();
        let r = dispatch(&c, &req).unwrap().unwrap();
        assert_eq!(r.mti(), Mti::FINANCIAL_RESPONSE);
        assert_eq!(r.text(39), Some("12"));
    }

    #[test]
    fn a_response_message_gets_no_reply() {
        let c = ctx();
        let mut req = Message::new(Mti::AUTH_RESPONSE);
        req.set(11, FieldValue::text("000042")).unwrap();
        assert!(dispatch(&c, &req).unwrap().is_none());
    }

    #[test]
    fn responses_encode_against_the_real_spec() {
        let c = ctx();
        for req in [auth_request(), {
            let mut m = Message::new(Mti::NETWORK_REQUEST);
            m.set(11, FieldValue::text("000001")).unwrap();
            m
        }] {
            let r = dispatch(&c, &req).unwrap().unwrap();
            let wire = r.encode(&c.spec).unwrap();
            assert_eq!(iso8583::Message::decode(&wire, &c.spec).unwrap(), r);
        }
    }
}
