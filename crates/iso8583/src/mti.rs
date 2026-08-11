use crate::error::CodecError;
use std::fmt;

/// Message Type Indicator: four digits reading version, class, function, origin.
///
/// We speak the 1987 version, so everything starts with 0. Stored as a number
/// rather than four bytes because the switch dispatches on the whole value and
/// `Mti::AUTH_REQUEST` reads better at a match arm than `b"0100"`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mti(u16);

impl Mti {
    pub const AUTH_REQUEST: Mti = Mti(100);
    pub const AUTH_RESPONSE: Mti = Mti(110);
    pub const AUTH_ADVICE: Mti = Mti(120);
    pub const AUTH_ADVICE_RESPONSE: Mti = Mti(130);
    pub const FINANCIAL_REQUEST: Mti = Mti(200);
    pub const FINANCIAL_RESPONSE: Mti = Mti(210);
    pub const PRESENTMENT: Mti = Mti(220);
    pub const PRESENTMENT_RESPONSE: Mti = Mti(230);
    pub const REVERSAL_REQUEST: Mti = Mti(400);
    pub const REVERSAL_RESPONSE: Mti = Mti(410);
    pub const REVERSAL_ADVICE: Mti = Mti(420);
    pub const REVERSAL_ADVICE_RESPONSE: Mti = Mti(430);
    pub const NETWORK_REQUEST: Mti = Mti(800);
    pub const NETWORK_RESPONSE: Mti = Mti(810);

    /// Everything we handle. Anything else decodes fine but the switch answers 12.
    pub const IN_SCOPE: [Mti; 5] = [
        Mti::NETWORK_REQUEST,
        Mti::AUTH_REQUEST,
        Mti::PRESENTMENT,
        Mti::REVERSAL_REQUEST,
        Mti::REVERSAL_ADVICE,
    ];

    pub fn parse(buf: &[u8]) -> Result<Self, CodecError> {
        let digits: &[u8; 4] =
            buf.get(..4)
                .and_then(|s| s.try_into().ok())
                .ok_or(CodecError::Truncated {
                    need: 4,
                    have: buf.len(),
                })?;

        let mut value = 0u16;
        for d in digits {
            let n = (*d as char).to_digit(10).ok_or(CodecError::BadMti)?;
            // Four digits cannot exceed 9999, so this never overflows u16.
            value = value.saturating_mul(10).saturating_add(n as u16);
        }
        Ok(Mti(value))
    }

    pub fn to_ascii(self) -> [u8; 4] {
        let v = self.0;
        [
            b'0' + (v / 1000) as u8,
            b'0' + (v / 100 % 10) as u8,
            b'0' + (v / 10 % 10) as u8,
            b'0' + (v % 10) as u8,
        ]
    }

    pub fn version(self) -> u8 {
        (self.0 / 1000) as u8
    }

    pub fn class(self) -> u8 {
        (self.0 / 100 % 10) as u8
    }

    pub fn function(self) -> u8 {
        (self.0 / 10 % 10) as u8
    }

    pub fn origin(self) -> u8 {
        (self.0 % 10) as u8
    }

    /// Function digit 0 is a request, 2 is an advice. Both expect us to answer.
    pub fn expects_response(self) -> bool {
        matches!(self.function(), 0 | 2)
    }

    /// The message we send back. Response is the request's function digit plus one.
    pub fn response(self) -> Option<Mti> {
        if !self.expects_response() {
            return None;
        }
        Some(Mti(self.0 + 10))
    }

    pub fn as_u16(self) -> u16 {
        self.0
    }
}

impl fmt::Display for Mti {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}", self.0)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_digits_apart() {
        let m = Mti::parse(b"0100").unwrap();
        assert_eq!(m, Mti::AUTH_REQUEST);
        assert_eq!(m.version(), 0);
        assert_eq!(m.class(), 1);
        assert_eq!(m.function(), 0);
        assert_eq!(m.origin(), 0);
    }

    #[test]
    fn rejects_non_digits() {
        assert_eq!(Mti::parse(b"01x0"), Err(CodecError::BadMti));
        assert_eq!(Mti::parse(b"    "), Err(CodecError::BadMti));
        // A minus sign would sneak past a naive from_str_radix.
        assert_eq!(Mti::parse(b"-100"), Err(CodecError::BadMti));
    }

    #[test]
    fn rejects_short_input() {
        assert_eq!(
            Mti::parse(b"010"),
            Err(CodecError::Truncated { need: 4, have: 3 })
        );
        assert_eq!(
            Mti::parse(b""),
            Err(CodecError::Truncated { need: 4, have: 0 })
        );
    }

    #[test]
    fn ignores_bytes_past_the_mti() {
        assert_eq!(Mti::parse(b"0100EXTRA").unwrap(), Mti::AUTH_REQUEST);
    }

    #[test]
    fn every_mti_in_the_table_round_trips() {
        let all = [
            "0100", "0110", "0120", "0130", "0200", "0210", "0220", "0230", "0400", "0410", "0420",
            "0430", "0800", "0810",
        ];
        for s in all {
            let m = Mti::parse(s.as_bytes()).unwrap();
            assert_eq!(&m.to_ascii(), s.as_bytes(), "{s}");
            assert_eq!(m.to_string(), s, "{s}");
        }
    }

    #[test]
    fn requests_and_advices_pair_with_their_responses() {
        assert_eq!(Mti::AUTH_REQUEST.response(), Some(Mti::AUTH_RESPONSE));
        assert_eq!(Mti::PRESENTMENT.response(), Some(Mti::PRESENTMENT_RESPONSE));
        assert_eq!(
            Mti::REVERSAL_REQUEST.response(),
            Some(Mti::REVERSAL_RESPONSE)
        );
        assert_eq!(
            Mti::REVERSAL_ADVICE.response(),
            Some(Mti::REVERSAL_ADVICE_RESPONSE)
        );
        assert_eq!(Mti::NETWORK_REQUEST.response(), Some(Mti::NETWORK_RESPONSE));
        // A response does not get a response.
        assert_eq!(Mti::AUTH_RESPONSE.response(), None);
        assert_eq!(Mti::REVERSAL_ADVICE_RESPONSE.response(), None);
    }

    #[test]
    fn leading_zero_survives_the_round_trip() {
        // The whole reason MTI is not just a u16 in the wire format.
        assert_eq!(&Mti::AUTH_REQUEST.to_ascii(), b"0100");
        assert_eq!(Mti(0).to_ascii(), *b"0000");
    }
}
