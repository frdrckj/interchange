use thiserror::Error;
use tiny_keccak::{Hasher, Keccak};

/// The only card numbers this switch will touch.
///
/// These are the published test numbers every payments vendor uses. The guard is
/// not politeness: a real PAN reaching this process would put the whole thing in
/// PCI scope, and the project explicitly has none.
pub const TEST_PANS: [&str; 3] = ["4111111111111111", "5555555555554444", "378282246310005"];

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TokenError {
    #[error("card number is not in the test set")]
    NotATestPan,
    #[error("PAN salt is missing or too short")]
    BadSalt,
}

/// keccak256(pan || salt). The PAN itself is never stored anywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PanToken([u8; 32]);

impl PanToken {
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(&self) -> String {
        iso8583::field::hex_upper(&self.0)
    }
}

/// Deliberately shows the token, never anything derived from the card number in
/// a reversible way.
impl std::fmt::Display for PanToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // First eight hex characters are enough to correlate log lines.
        let hex = self.to_hex();
        write!(f, "tok:{}", hex.get(..8).unwrap_or(&hex))
    }
}

/// A salt shorter than this is not doing anything useful against a rainbow table
/// over the small space of card numbers.
const MIN_SALT_LEN: usize = 16;

pub fn tokenize(pan: &str, salt: &[u8]) -> Result<PanToken, TokenError> {
    if salt.len() < MIN_SALT_LEN {
        return Err(TokenError::BadSalt);
    }
    if !TEST_PANS.contains(&pan) {
        return Err(TokenError::NotATestPan);
    }

    let mut k = Keccak::v256();
    k.update(pan.as_bytes());
    k.update(salt);
    let mut out = [0u8; 32];
    k.finalize(&mut out);
    Ok(PanToken(out))
}

/// Luhn, for the terminal simulator to build valid test traffic. Not used to
/// decide anything: passing Luhn does not make a number acceptable here.
pub fn luhn_valid(pan: &str) -> bool {
    let digits: Vec<u32> = pan.chars().filter_map(|c| c.to_digit(10)).collect();
    if digits.len() != pan.len() || digits.len() < 12 {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, d)| {
            if i % 2 == 1 {
                let doubled = d * 2;
                if doubled > 9 {
                    doubled - 9
                } else {
                    doubled
                }
            } else {
                *d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    const SALT: &[u8] = b"0123456789abcdef0123456789abcdef";

    #[test]
    fn the_three_test_pans_tokenize() {
        for pan in TEST_PANS {
            assert!(tokenize(pan, SALT).is_ok(), "{pan}");
        }
    }

    #[test]
    fn anything_else_is_refused_even_if_it_passes_luhn() {
        // A Luhn valid number that is not on the list. This is the guard that
        // keeps a real card out of the process.
        let other = "4242424242424242";
        assert!(luhn_valid(other), "test setup: should pass Luhn");
        assert_eq!(tokenize(other, SALT), Err(TokenError::NotATestPan));
    }

    #[test]
    fn a_short_salt_is_refused() {
        assert_eq!(tokenize(TEST_PANS[0], b"short"), Err(TokenError::BadSalt));
    }

    #[test]
    fn tokens_are_stable_and_distinct() {
        let a = tokenize(TEST_PANS[0], SALT).unwrap();
        let b = tokenize(TEST_PANS[0], SALT).unwrap();
        let c = tokenize(TEST_PANS[1], SALT).unwrap();
        assert_eq!(a, b, "same input, same token");
        assert_ne!(a, c, "different card, different token");
    }

    #[test]
    fn changing_the_salt_changes_every_token() {
        let a = tokenize(TEST_PANS[0], SALT).unwrap();
        let b = tokenize(TEST_PANS[0], b"a completely different salt value").unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn a_token_never_prints_the_card_number() {
        let t = tokenize(TEST_PANS[0], SALT).unwrap();
        let shown = format!("{t} {t:?}");
        assert!(!shown.contains("4111"), "{shown}");
        assert!(shown.starts_with("tok:"), "{shown}");
    }

    #[test]
    fn luhn_rejects_junk() {
        assert!(!luhn_valid("4111111111111112"));
        assert!(!luhn_valid("411111111111111x"));
        assert!(!luhn_valid(""));
        assert!(!luhn_valid("41111"));
    }
}
