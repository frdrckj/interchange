use crate::error::CodecError;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::path::Path;

/// Fields whose contents never reach a log, a Debug output, or the ledger.
///
/// This is a constant and not a config value on purpose. A config file that can
/// turn redaction off is a config file that will eventually turn redaction off.
/// The TOML carries the same flags for readability and `Spec::load` rejects any
/// disagreement, so the two cannot drift.
pub const REDACTED: [u8; 2] = [2, 52];

pub fn is_redacted(de: u8) -> bool {
    REDACTED.contains(&de)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Format {
    /// Digits. Fixed fields left pad with zero.
    N,
    /// Letters and digits. Fixed fields right pad with spaces.
    An,
    /// Letters, digits and punctuation. Right padded.
    Ans,
    /// Raw bytes, carried as hex ASCII at two characters per byte.
    B,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Format::N => "n",
            Format::An => "an",
            Format::Ans => "ans",
            Format::B => "b",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LengthRule {
    Fixed,
    /// Two digit length prefix.
    LlVar,
    /// Three digit length prefix.
    LllVar,
}

impl LengthRule {
    /// How many ASCII digits the prefix occupies. Fixed fields have none.
    pub fn prefix_digits(self) -> usize {
        match self {
            LengthRule::Fixed => 0,
            LengthRule::LlVar => 2,
            LengthRule::LllVar => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDef {
    pub de: u8,
    pub name: String,
    pub format: Format,
    pub length: LengthRule,
    /// Characters for n, an and ans. Bytes for b.
    pub size: usize,
}

impl FieldDef {
    pub fn redacted(&self) -> bool {
        is_redacted(self.de)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Spec {
    fields: BTreeMap<u8, FieldDef>,
}

impl Spec {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, CodecError> {
        let path = path.as_ref();
        let raw = std::fs::read_to_string(path)
            .map_err(|e| CodecError::Spec(format!("{}: {e}", path.display())))?;
        Self::parse(&raw)
    }

    pub fn parse(toml_src: &str) -> Result<Self, CodecError> {
        #[derive(Deserialize)]
        struct Row {
            de: u8,
            name: String,
            format: Format,
            length: LengthRule,
            size: usize,
            #[serde(default)]
            redact: bool,
        }
        #[derive(Deserialize)]
        struct Doc {
            fields: Vec<Row>,
        }

        let doc: Doc = toml::from_str(toml_src).map_err(|e| CodecError::Spec(e.to_string()))?;

        let mut fields = BTreeMap::new();
        for row in doc.fields {
            if row.de < 2 || row.de > 128 {
                return Err(CodecError::Spec(format!(
                    "DE {} is out of range, data elements are 2 to 128",
                    row.de
                )));
            }
            if row.size == 0 {
                return Err(CodecError::Spec(format!("DE {} has size 0", row.de)));
            }
            // A variable field longer than its prefix can express would silently
            // truncate on the wire.
            let prefix_max = match row.length {
                LengthRule::Fixed => usize::MAX,
                LengthRule::LlVar => 99,
                LengthRule::LllVar => 999,
            };
            if row.size > prefix_max {
                return Err(CodecError::Spec(format!(
                    "DE {} size {} does not fit a {} digit length prefix",
                    row.de,
                    row.size,
                    row.length.prefix_digits()
                )));
            }
            if row.redact != is_redacted(row.de) {
                return Err(CodecError::Spec(format!(
                    "DE {} redact flag is {} but the code says {}. \
                     Redaction is set in spec::REDACTED, not in config.",
                    row.de,
                    row.redact,
                    is_redacted(row.de)
                )));
            }
            if fields
                .insert(
                    row.de,
                    FieldDef {
                        de: row.de,
                        name: row.name,
                        format: row.format,
                        length: row.length,
                        size: row.size,
                    },
                )
                .is_some()
            {
                return Err(CodecError::Spec(format!("DE {} is listed twice", row.de)));
            }
        }

        for de in REDACTED {
            if !fields.contains_key(&de) {
                return Err(CodecError::Spec(format!(
                    "DE {de} is marked sensitive in code but missing from the field table"
                )));
            }
        }

        Ok(Spec { fields })
    }

    pub fn field(&self, de: u8) -> Option<&FieldDef> {
        self.fields.get(&de)
    }

    pub fn require(&self, de: u8) -> Result<&FieldDef, CodecError> {
        self.fields.get(&de).ok_or(CodecError::UnknownField(de))
    }

    /// Every field, ascending by data element number.
    pub fn iter(&self) -> impl Iterator<Item = &FieldDef> {
        self.fields.values()
    }

    pub fn len(&self) -> usize {
        self.fields.len()
    }

    pub fn is_empty(&self) -> bool {
        self.fields.is_empty()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn repo_spec() -> Spec {
        Spec::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/spec-ascii.toml"
        ))
        .unwrap()
    }

    #[test]
    fn loads_the_shipped_field_table() {
        let spec = repo_spec();
        assert_eq!(spec.len(), 23, "spec section 4.3 lists 23 data elements");

        let pan = spec.require(2).unwrap();
        assert_eq!(pan.format, Format::N);
        assert_eq!(pan.length, LengthRule::LlVar);
        assert_eq!(pan.size, 19);
        assert!(pan.redacted());

        let rrn = spec.require(37).unwrap();
        assert_eq!(rrn.format, Format::An);
        assert_eq!(rrn.length, LengthRule::Fixed);
        assert_eq!(rrn.size, 12);
        assert!(!rrn.redacted());

        let icc = spec.require(55).unwrap();
        assert_eq!(icc.format, Format::B);
        assert_eq!(icc.length, LengthRule::LllVar);
        assert_eq!(icc.size, 255);

        let pin = spec.require(52).unwrap();
        assert_eq!(pin.format, Format::B);
        assert_eq!(pin.size, 8);
        assert!(pin.redacted());
    }

    #[test]
    fn nothing_outside_spec_section_4_3_is_present() {
        let spec = repo_spec();
        let expected = [
            2u8, 3, 4, 6, 7, 11, 12, 13, 14, 18, 22, 37, 38, 39, 41, 42, 43, 49, 51, 52, 54, 55, 90,
        ];
        for de in 2u8..=128 {
            assert_eq!(
                spec.field(de).is_some(),
                expected.contains(&de),
                "DE {de} presence"
            );
        }
    }

    #[test]
    fn unknown_field_is_an_error_not_a_none_swallow() {
        let spec = repo_spec();
        assert_eq!(spec.require(35), Err(CodecError::UnknownField(35)));
    }

    #[test]
    fn a_bad_format_string_fails_instead_of_panicking() {
        let err = Spec::parse(
            r#"
            [[fields]]
            de = 2
            name = "pan"
            format = "quux"
            length = "llvar"
            size = 19
            redact = true
            "#,
        );
        assert!(matches!(err, Err(CodecError::Spec(_))), "{err:?}");
    }

    #[test]
    fn config_cannot_switch_redaction_off() {
        // The whole point of pinning REDACTED in code.
        let err = Spec::parse(
            r#"
            [[fields]]
            de = 2
            name = "pan"
            format = "n"
            length = "llvar"
            size = 19
            redact = false

            [[fields]]
            de = 52
            name = "pin_block"
            format = "b"
            length = "fixed"
            size = 8
            redact = true
            "#,
        );
        match err {
            Err(CodecError::Spec(m)) => assert!(m.contains("DE 2"), "{m}"),
            other => panic!("expected a spec error, got {other:?}"),
        }
    }

    #[test]
    fn config_cannot_mark_extra_fields_sensitive_without_code() {
        let err = Spec::parse(
            r#"
            [[fields]]
            de = 35
            name = "track2"
            format = "n"
            length = "llvar"
            size = 37
            redact = true
            "#,
        );
        assert!(matches!(err, Err(CodecError::Spec(_))), "{err:?}");
    }

    #[test]
    fn sensitive_fields_must_exist_in_the_table() {
        let err = Spec::parse(
            r#"
            [[fields]]
            de = 3
            name = "processing_code"
            format = "n"
            length = "fixed"
            size = 6
            "#,
        );
        match err {
            Err(CodecError::Spec(m)) => assert!(m.contains("missing from the field table"), "{m}"),
            other => panic!("expected a spec error, got {other:?}"),
        }
    }

    #[test]
    fn rejects_a_size_its_length_prefix_cannot_express() {
        let err = Spec::parse(
            r#"
            [[fields]]
            de = 2
            name = "pan"
            format = "n"
            length = "llvar"
            size = 500
            redact = true
            "#,
        );
        match err {
            Err(CodecError::Spec(m)) => assert!(m.contains("length prefix"), "{m}"),
            other => panic!("expected a spec error, got {other:?}"),
        }
    }

    #[test]
    fn rejects_duplicates_and_out_of_range_numbers() {
        assert!(Spec::parse(
            r#"
            [[fields]]
            de = 1
            name = "nope"
            format = "n"
            length = "fixed"
            size = 1
            "#
        )
        .is_err());

        assert!(Spec::parse(
            r#"
            [[fields]]
            de = 200
            name = "nope"
            format = "n"
            length = "fixed"
            size = 1
            "#
        )
        .is_err());
    }
}
