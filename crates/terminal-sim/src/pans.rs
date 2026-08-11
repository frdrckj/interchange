/// The switch keeps its own allowlist; this is the terminal side of the same
/// rule, so the simulator cannot be pointed at a real card even by accident.
pub use switch::token::{luhn_valid, TEST_PANS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    Visa,
    Mastercard,
    Amex,
}

impl Card {
    pub fn pan(self) -> &'static str {
        let i = match self {
            Card::Visa => 0,
            Card::Mastercard => 1,
            Card::Amex => 2,
        };
        // TEST_PANS is a fixed three element array, so this cannot miss.
        TEST_PANS.get(i).copied().unwrap_or(TEST_PANS[0])
    }

    /// DE 14, YYMM, always comfortably in the future for the happy paths.
    pub fn expiry(self) -> &'static str {
        "3012"
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn every_card_is_a_luhn_valid_test_number() {
        for c in [Card::Visa, Card::Mastercard, Card::Amex] {
            assert!(luhn_valid(c.pan()), "{c:?} {}", c.pan());
            assert!(TEST_PANS.contains(&c.pan()), "{c:?}");
        }
    }
}
