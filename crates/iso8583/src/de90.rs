use crate::error::CodecError;
use crate::mti::Mti;

/// DE 90, original data elements. Forty two digits that say which authorization
/// a reversal is reversing.
///
/// There is no other link between a reversal and its original. The acquirer does
/// not resend the RRN, so this concatenation of MTI, STAN, transmission time and
/// two institution IDs is the whole matching key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OriginalDataElements {
    pub mti: Mti,
    /// DE 11 of the original, six digits.
    pub stan: String,
    /// DE 7 of the original, MMDDhhmmss.
    pub transmission: String,
    /// Eleven digits, zero filled when unused.
    pub acquirer_id: String,
    /// Eleven digits, zero filled when unused.
    pub forwarding_id: String,
}

const LEN_STAN: usize = 6;
const LEN_TRANSMISSION: usize = 10;
const LEN_INSTITUTION: usize = 11;
pub const LEN_DE90: usize = 4 + LEN_STAN + LEN_TRANSMISSION + LEN_INSTITUTION * 2;

impl OriginalDataElements {
    pub fn encode(&self) -> Result<String, CodecError> {
        let mut s = String::with_capacity(LEN_DE90);
        s.push_str(std::str::from_utf8(&self.mti.to_ascii()).unwrap_or("0000"));
        push_fixed(&mut s, &self.stan, LEN_STAN)?;
        push_fixed(&mut s, &self.transmission, LEN_TRANSMISSION)?;
        push_fixed(&mut s, &self.acquirer_id, LEN_INSTITUTION)?;
        push_fixed(&mut s, &self.forwarding_id, LEN_INSTITUTION)?;
        Ok(s)
    }

    pub fn parse(s: &str) -> Result<Self, CodecError> {
        let b = s.as_bytes();
        if b.len() != LEN_DE90 {
            return Err(CodecError::OriginalDataElements(
                "must be exactly 42 characters",
            ));
        }
        if !b.iter().all(|c| c.is_ascii_digit()) {
            return Err(CodecError::OriginalDataElements("must be all digits"));
        }

        let slice = |from: usize, len: usize| -> Result<String, CodecError> {
            s.get(from..from + len)
                .map(str::to_string)
                .ok_or(CodecError::OriginalDataElements("layout overflow"))
        };

        Ok(OriginalDataElements {
            mti: Mti::parse(b)?,
            stan: slice(4, LEN_STAN)?,
            transmission: slice(10, LEN_TRANSMISSION)?,
            acquirer_id: slice(20, LEN_INSTITUTION)?,
            forwarding_id: slice(31, LEN_INSTITUTION)?,
        })
    }
}

fn push_fixed(out: &mut String, value: &str, width: usize) -> Result<(), CodecError> {
    if value.len() > width {
        return Err(CodecError::OriginalDataElements("component too long"));
    }
    if !value.bytes().all(|c| c.is_ascii_digit()) {
        return Err(CodecError::OriginalDataElements("component must be digits"));
    }
    for _ in 0..(width - value.len()) {
        out.push('0');
    }
    out.push_str(value);
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn sample() -> OriginalDataElements {
        OriginalDataElements {
            mti: Mti::AUTH_REQUEST,
            stan: "000123".into(),
            transmission: "0811120000".into(),
            acquirer_id: "12345678901".into(),
            forwarding_id: "00000000000".into(),
        }
    }

    #[test]
    fn layout_matches_the_offsets_in_the_spec() {
        let s = sample().encode().unwrap();
        assert_eq!(s.len(), 42);
        assert_eq!(&s[0..4], "0100");
        assert_eq!(&s[4..10], "000123");
        assert_eq!(&s[10..20], "0811120000");
        assert_eq!(&s[20..31], "12345678901");
        assert_eq!(&s[31..42], "00000000000");
    }

    #[test]
    fn round_trips() {
        let original = sample();
        assert_eq!(
            OriginalDataElements::parse(&original.encode().unwrap()).unwrap(),
            original
        );
    }

    #[test]
    fn short_components_are_zero_filled() {
        let o = OriginalDataElements {
            mti: Mti::AUTH_REQUEST,
            stan: "7".into(),
            transmission: "0811120000".into(),
            acquirer_id: "1".into(),
            forwarding_id: String::new(),
        };
        let s = o.encode().unwrap();
        assert_eq!(&s[4..10], "000007");
        assert_eq!(&s[20..31], "00000000001");
        assert_eq!(&s[31..42], "00000000000");
    }

    #[test]
    fn wrong_length_is_rejected() {
        assert!(OriginalDataElements::parse(&"1".repeat(41)).is_err());
        assert!(OriginalDataElements::parse(&"1".repeat(43)).is_err());
        assert!(OriginalDataElements::parse("").is_err());
    }

    #[test]
    fn non_digits_are_rejected() {
        let mut s = sample().encode().unwrap();
        s.replace_range(20..21, "X");
        assert!(OriginalDataElements::parse(&s).is_err());
    }

    #[test]
    fn a_component_longer_than_its_slot_is_rejected() {
        let o = OriginalDataElements {
            stan: "1234567".into(),
            ..sample()
        };
        assert!(o.encode().is_err());
    }
}
