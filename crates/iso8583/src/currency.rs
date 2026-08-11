use crate::error::CodecError;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// ISO 4217 minor unit exponents, and conversion between them.
///
/// DE 4 is expressed in minor units of DE 49, and the exponent is not always 2.
/// JPY has no minor unit at all and KWD has three, so `amount / 100` is wrong for
/// both. Every amount that crosses a currency boundary in this codebase goes
/// through here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Currencies {
    by_code: BTreeMap<u16, Currency>,
    token_exponent: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Currency {
    pub code: u16,
    pub alpha: String,
    pub exponent: u8,
}

impl Currencies {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CodecError> {
        let path = path.as_ref();
        let raw = std::fs::read_to_string(path)
            .map_err(|e| CodecError::Spec(format!("{}: {e}", path.display())))?;
        Self::parse(&raw)
    }

    pub fn parse(toml_src: &str) -> Result<Self, CodecError> {
        #[derive(Deserialize)]
        struct Doc {
            token_exponent: u8,
            currency: Vec<Currency>,
        }
        let doc: Doc = toml::from_str(toml_src).map_err(|e| CodecError::Spec(e.to_string()))?;

        // 10^exponent has to fit somewhere sane. Anything past 18 is not a real
        // currency, it is a typo.
        if doc.token_exponent > 18 {
            return Err(CodecError::Spec("token_exponent above 18".into()));
        }

        let mut by_code = BTreeMap::new();
        for c in doc.currency {
            if c.exponent > 18 {
                return Err(CodecError::Spec(format!(
                    "currency {} has exponent {}",
                    c.code, c.exponent
                )));
            }
            if by_code.insert(c.code, c.clone()).is_some() {
                return Err(CodecError::Spec(format!(
                    "currency {} listed twice",
                    c.code
                )));
            }
        }
        Ok(Currencies {
            by_code,
            token_exponent: doc.token_exponent,
        })
    }

    /// Decimal places for a currency, or None if we do not know it. There is no
    /// fallback to 2 on purpose: guessing here silently moves a decimal point.
    pub fn exponent(&self, code: u16) -> Option<u8> {
        self.by_code.get(&code).map(|c| c.exponent)
    }

    pub fn alpha(&self, code: u16) -> Option<&str> {
        self.by_code.get(&code).map(|c| c.alpha.as_str())
    }

    pub fn token_exponent(&self) -> u8 {
        self.token_exponent
    }

    pub fn is_known(&self, code: u16) -> bool {
        self.by_code.contains_key(&code)
    }

    /// Restate an amount from its own currency's minor units into `to_exponent`.
    ///
    /// Scaling down returns None unless it is exact, because losing a fraction of
    /// a cent quietly is how a switch ends up out of balance at the end of a day.
    pub fn rescale(&self, code: u16, minor: u64, to_exponent: u8) -> Option<u128> {
        let from = self.exponent(code)?;
        let value = minor as u128;
        if to_exponent >= from {
            let steps = to_exponent - from;
            let factor = 10u128.checked_pow(steps as u32)?;
            value.checked_mul(factor)
        } else {
            let steps = from - to_exponent;
            let factor = 10u128.checked_pow(steps as u32)?;
            if !value.is_multiple_of(factor) {
                return None;
            }
            Some(value / factor)
        }
    }

    /// The conversion the settlement path actually uses: DE 4 to token units.
    pub fn to_token_minor(&self, code: u16, minor: u64) -> Option<u128> {
        self.rescale(code, minor, self.token_exponent)
    }

    /// Token units back to a currency's minor units, for reconciliation.
    pub fn from_token_minor(&self, code: u16, token_minor: u128) -> Option<u128> {
        let to = self.exponent(code)?;
        if to >= self.token_exponent {
            let factor = 10u128.checked_pow((to - self.token_exponent) as u32)?;
            token_minor.checked_mul(factor)
        } else {
            let factor = 10u128.checked_pow((self.token_exponent - to) as u32)?;
            if !token_minor.is_multiple_of(factor) {
                return None;
            }
            Some(token_minor / factor)
        }
    }

    /// Human readable, for reports and logs. Never used for arithmetic.
    pub fn to_display(&self, code: u16, minor: u64) -> Option<String> {
        let exp = self.exponent(code)? as usize;
        if exp == 0 {
            return Some(minor.to_string());
        }
        let digits = minor.to_string();
        let padded = if digits.len() <= exp {
            format!("{}{}", "0".repeat(exp + 1 - digits.len()), digits)
        } else {
            digits
        };
        let split = padded.len().checked_sub(exp)?;
        let whole = padded.get(..split)?;
        let frac = padded.get(split..)?;
        Some(format!("{whole}.{frac}"))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    const USD: u16 = 840;
    const JPY: u16 = 392;
    const KWD: u16 = 414;

    fn table() -> Currencies {
        Currencies::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/currencies.toml"
        ))
        .unwrap()
    }

    #[test]
    fn exponents_match_iso_4217() {
        let c = table();
        assert_eq!(c.exponent(USD), Some(2));
        assert_eq!(c.exponent(978), Some(2));
        assert_eq!(c.exponent(JPY), Some(0));
        assert_eq!(c.exponent(KWD), Some(3));
        assert_eq!(c.exponent(360), Some(2));
    }

    #[test]
    fn jpy_has_no_minor_unit() {
        // 1234 in DE 4 with DE 49 = 392 means 1234 yen, not 12.34.
        let c = table();
        assert_eq!(c.to_display(JPY, 1234).unwrap(), "1234");
    }

    #[test]
    fn kwd_has_three() {
        // 1234 with DE 49 = 414 means KD 1.234.
        let c = table();
        assert_eq!(c.to_display(KWD, 1234).unwrap(), "1.234");
    }

    #[test]
    fn usd_is_the_boring_case() {
        let c = table();
        assert_eq!(c.to_display(USD, 1234).unwrap(), "12.34");
        assert_eq!(c.to_display(USD, 5).unwrap(), "0.05");
        assert_eq!(c.to_display(USD, 0).unwrap(), "0.00");
        assert_eq!(c.to_display(USD, 100).unwrap(), "1.00");
    }

    #[test]
    fn scaling_into_token_units_respects_the_exponent() {
        let c = table();
        assert_eq!(c.token_exponent(), 6);
        // The same 1234 means very different amounts of token.
        assert_eq!(c.to_token_minor(USD, 1234), Some(12_340_000));
        assert_eq!(c.to_token_minor(JPY, 1234), Some(1_234_000_000));
        assert_eq!(c.to_token_minor(KWD, 1234), Some(1_234_000));
    }

    #[test]
    fn token_units_convert_back() {
        let c = table();
        assert_eq!(c.from_token_minor(USD, 12_340_000), Some(1234));
        assert_eq!(c.from_token_minor(JPY, 1_234_000_000), Some(1234));
        assert_eq!(c.from_token_minor(KWD, 1_234_000), Some(1234));
    }

    #[test]
    fn a_lossy_conversion_returns_none_instead_of_rounding() {
        let c = table();
        // Half a cent of token cannot be expressed in USD minor units.
        assert_eq!(c.from_token_minor(USD, 12_340_001), None);
        assert_eq!(c.rescale(USD, 1234, 1), None);
        // Exact downscale is fine.
        assert_eq!(c.rescale(USD, 1200, 0), Some(12));
    }

    #[test]
    fn an_unknown_currency_never_falls_back_to_two() {
        let c = table();
        assert_eq!(c.exponent(999), None);
        assert_eq!(c.to_display(999, 1234), None);
        assert_eq!(c.to_token_minor(999, 1234), None);
        assert!(!c.is_known(999));
    }

    #[test]
    fn huge_amounts_return_none_rather_than_wrapping() {
        let c = table();
        // u64::MAX yen into 6dp token units is about 1.8e25, which still fits u128.
        assert!(c.to_token_minor(JPY, u64::MAX).is_some());
        // Ask for an absurd exponent and it declines instead of wrapping.
        assert_eq!(c.rescale(JPY, u64::MAX, 39), None);
    }

    #[test]
    fn rejects_a_duplicate_currency() {
        let err = Currencies::parse(
            r#"
            token_exponent = 6
            [[currency]]
            code = 840
            alpha = "USD"
            exponent = 2
            [[currency]]
            code = 840
            alpha = "USD"
            exponent = 3
            "#,
        );
        assert!(matches!(err, Err(CodecError::Spec(_))), "{err:?}");
    }
}
