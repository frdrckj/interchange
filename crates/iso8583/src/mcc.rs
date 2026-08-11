use crate::error::CodecError;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// How far above the authorized amount a merchant category may clear.
///
/// A restaurant adds a tip after the card leaves the terminal. A fuel pump
/// pre-authorizes a nominal amount and bills the real one. Neither is a break,
/// and the tolerance is a property of the merchant type, not of the transaction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MccTable {
    by_code: BTreeMap<u16, Entry>,
    default_bps: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Entry {
    pub code: u16,
    pub name: String,
    pub tolerance_bps: u16,
}

/// A hundred percent over the authorized amount is already generous. Anything
/// past that is a configuration mistake, and it would let a merchant clear an
/// arbitrary multiple of what the cardholder approved.
pub const MAX_TOLERANCE_BPS: u16 = 10_000;

impl MccTable {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CodecError> {
        let path = path.as_ref();
        let raw = std::fs::read_to_string(path)
            .map_err(|e| CodecError::Spec(format!("{}: {e}", path.display())))?;
        Self::parse(&raw)
    }

    pub fn parse(toml_src: &str) -> Result<Self, CodecError> {
        #[derive(Deserialize)]
        struct Doc {
            default_bps: u16,
            #[serde(default)]
            mcc: Vec<Entry>,
        }
        let doc: Doc = toml::from_str(toml_src).map_err(|e| CodecError::Spec(e.to_string()))?;

        if doc.default_bps > MAX_TOLERANCE_BPS {
            return Err(CodecError::Spec(format!(
                "default tolerance {} exceeds {MAX_TOLERANCE_BPS} bps",
                doc.default_bps
            )));
        }

        let mut by_code = BTreeMap::new();
        for e in doc.mcc {
            if e.tolerance_bps > MAX_TOLERANCE_BPS {
                return Err(CodecError::Spec(format!(
                    "MCC {} tolerance {} exceeds {MAX_TOLERANCE_BPS} bps",
                    e.code, e.tolerance_bps
                )));
            }
            if by_code.insert(e.code, e.clone()).is_some() {
                return Err(CodecError::Spec(format!("MCC {} listed twice", e.code)));
            }
        }
        Ok(MccTable {
            by_code,
            default_bps: doc.default_bps,
        })
    }

    pub fn tolerance_bps(&self, mcc: u16) -> u16 {
        self.by_code
            .get(&mcc)
            .map(|e| e.tolerance_bps)
            .unwrap_or(self.default_bps)
    }

    pub fn name(&self, mcc: u16) -> Option<&str> {
        self.by_code.get(&mcc).map(|e| e.name.as_str())
    }

    /// The most a hold for `authorized` at this MCC may ever capture in total.
    pub fn max_capture(&self, mcc: u16, authorized: u128) -> Option<u128> {
        let bps = self.tolerance_bps(mcc) as u128;
        authorized
            .checked_mul(10_000 + bps)
            .map(|scaled| scaled / 10_000)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn table() -> MccTable {
        MccTable::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/mcc.toml"
        ))
        .unwrap()
    }

    #[test]
    fn tolerances_match_the_spec_table() {
        let t = table();
        assert_eq!(t.tolerance_bps(5812), 2000, "restaurants, tip adjustment");
        assert_eq!(t.tolerance_bps(5813), 2000);
        assert_eq!(t.tolerance_bps(5814), 2000);
        assert_eq!(t.tolerance_bps(5541), 10000, "fuel, nominal pre-auth");
        assert_eq!(t.tolerance_bps(5542), 10000);
        assert_eq!(t.tolerance_bps(7011), 1500, "hotels");
        assert_eq!(t.tolerance_bps(7512), 1500, "car rental");
    }

    #[test]
    fn an_unlisted_mcc_gets_no_tolerance() {
        assert_eq!(table().tolerance_bps(5999), 0);
    }

    #[test]
    fn max_capture_applies_the_tolerance() {
        let t = table();
        // 10.00 at a restaurant may clear up to 12.00.
        assert_eq!(t.max_capture(5812, 1000), Some(1200));
        // A fuel pre-auth may double.
        assert_eq!(t.max_capture(5541, 1000), Some(2000));
        // Everywhere else, not a cent more.
        assert_eq!(t.max_capture(5999, 1000), Some(1000));
    }

    #[test]
    fn max_capture_rounds_down() {
        let t = table();
        // 1 unit at 20 percent is 1.2, which has to floor to 1 rather than
        // silently granting an extra unit.
        assert_eq!(t.max_capture(5812, 1), Some(1));
        assert_eq!(t.max_capture(5812, 7), Some(8));
    }

    #[test]
    fn max_capture_declines_rather_than_overflowing() {
        assert_eq!(table().max_capture(5541, u128::MAX), None);
    }

    #[test]
    fn config_cannot_set_an_unbounded_tolerance() {
        let err = MccTable::parse(
            r#"
            default_bps = 0
            [[mcc]]
            code = 5812
            name = "restaurants"
            tolerance_bps = 50000
            "#,
        );
        assert!(matches!(err, Err(CodecError::Spec(_))), "{err:?}");
    }

    #[test]
    fn the_table_is_data_not_constants() {
        // Same lookup, different file, different answer.
        let t = MccTable::parse(
            r#"
            default_bps = 500
            [[mcc]]
            code = 5812
            name = "restaurants"
            tolerance_bps = 100
            "#,
        )
        .unwrap();
        assert_eq!(t.tolerance_bps(5812), 100);
        assert_eq!(t.tolerance_bps(5999), 500);
    }
}
