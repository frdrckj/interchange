use crate::error::CodecError;
use crate::field::FieldValue;
use crate::spec::{FieldDef, Format, LengthRule};
use bytes::{BufMut, BytesMut};

/// How a single data element goes on and off the wire.
///
/// Real acquirers use both ASCII and BCD packing. Only ASCII is implemented, but
/// the message layer only ever talks to this trait, so adding a BCD packager is
/// a new impl and a config switch rather than a rewrite.
pub trait Packager {
    fn pack(
        &self,
        def: &FieldDef,
        value: &FieldValue,
        out: &mut BytesMut,
    ) -> Result<(), CodecError>;

    /// Returns the value and how many bytes it consumed.
    fn unpack(&self, def: &FieldDef, buf: &[u8]) -> Result<(FieldValue, usize), CodecError>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct AsciiPackager;

impl Packager for AsciiPackager {
    fn pack(
        &self,
        def: &FieldDef,
        value: &FieldValue,
        out: &mut BytesMut,
    ) -> Result<(), CodecError> {
        match def.format {
            Format::B => {
                let bytes = value.as_binary().ok_or(CodecError::WrongValueType {
                    de: def.de,
                    format: def.format.as_str(),
                })?;
                match def.length {
                    LengthRule::Fixed => {
                        if bytes.len() != def.size {
                            return Err(CodecError::FixedLengthMismatch {
                                de: def.de,
                                want: def.size,
                                got: bytes.len(),
                            });
                        }
                    }
                    _ => {
                        if bytes.len() > def.size {
                            return Err(CodecError::FieldTooLong {
                                de: def.de,
                                max: def.size,
                                got: bytes.len(),
                            });
                        }
                        // The prefix counts bytes, not the hex characters we emit.
                        write_prefix(out, def.length.prefix_digits(), bytes.len());
                    }
                }
                for b in bytes.iter() {
                    out.put_u8(hex_digit(b >> 4));
                    out.put_u8(hex_digit(b & 0x0f));
                }
                Ok(())
            }
            _ => {
                let text = value.as_text().ok_or(CodecError::WrongValueType {
                    de: def.de,
                    format: def.format.as_str(),
                })?;
                check_charset(def, text.as_bytes())?;

                match def.length {
                    LengthRule::Fixed => {
                        if text.len() > def.size {
                            return Err(CodecError::FieldTooLong {
                                de: def.de,
                                max: def.size,
                                got: text.len(),
                            });
                        }
                        let pad = def.size - text.len();
                        if def.format == Format::N {
                            // Numeric pads on the left so the value keeps its magnitude.
                            for _ in 0..pad {
                                out.put_u8(b'0');
                            }
                            out.put_slice(text.as_bytes());
                        } else {
                            out.put_slice(text.as_bytes());
                            for _ in 0..pad {
                                out.put_u8(b' ');
                            }
                        }
                    }
                    _ => {
                        if text.len() > def.size {
                            return Err(CodecError::FieldTooLong {
                                de: def.de,
                                max: def.size,
                                got: text.len(),
                            });
                        }
                        write_prefix(out, def.length.prefix_digits(), text.len());
                        out.put_slice(text.as_bytes());
                    }
                }
                Ok(())
            }
        }
    }

    fn unpack(&self, def: &FieldDef, buf: &[u8]) -> Result<(FieldValue, usize), CodecError> {
        let prefix_digits = def.length.prefix_digits();

        // Declared length in the spec's units: characters for text, bytes for binary.
        let (units, offset) = if prefix_digits == 0 {
            (def.size, 0usize)
        } else {
            let raw = buf
                .get(..prefix_digits)
                .ok_or(CodecError::BadLengthPrefix {
                    de: def.de,
                    digits: prefix_digits,
                })?;
            let mut n = 0usize;
            for b in raw {
                let d = (*b as char)
                    .to_digit(10)
                    .ok_or(CodecError::BadLengthPrefix {
                        de: def.de,
                        digits: prefix_digits,
                    })?;
                n = n
                    .checked_mul(10)
                    .and_then(|v| v.checked_add(d as usize))
                    .ok_or(CodecError::BadLengthPrefix {
                        de: def.de,
                        digits: prefix_digits,
                    })?;
            }
            if n > def.size {
                return Err(CodecError::FieldTooLong {
                    de: def.de,
                    max: def.size,
                    got: n,
                });
            }
            (n, prefix_digits)
        };

        // Hex doubles the byte count. Check the buffer before touching it, so a
        // lying length prefix costs us nothing.
        let on_wire = if def.format == Format::B {
            units.checked_mul(2).ok_or(CodecError::FieldTooLong {
                de: def.de,
                max: def.size,
                got: units,
            })?
        } else {
            units
        };

        let end = offset
            .checked_add(on_wire)
            .ok_or(CodecError::LengthPrefixExceedsBuffer {
                de: def.de,
                declared: on_wire,
                remaining: buf.len(),
            })?;

        let body = buf
            .get(offset..end)
            .ok_or(CodecError::LengthPrefixExceedsBuffer {
                de: def.de,
                declared: on_wire,
                remaining: buf.len().saturating_sub(offset),
            })?;

        let value = if def.format == Format::B {
            let mut bytes = Vec::with_capacity(units);
            let mut chunks = body.chunks_exact(2);
            for pair in chunks.by_ref() {
                let hi = pair.first().copied().unwrap_or(b'0');
                let lo = pair.get(1).copied().unwrap_or(b'0');
                let hi = (hi as char)
                    .to_digit(16)
                    .ok_or(CodecError::NonHex { de: def.de })?;
                let lo = (lo as char)
                    .to_digit(16)
                    .ok_or(CodecError::NonHex { de: def.de })?;
                bytes.push(((hi << 4) | lo) as u8);
            }
            if !chunks.remainder().is_empty() {
                return Err(CodecError::NonHex { de: def.de });
            }
            FieldValue::binary(bytes)
        } else {
            check_charset(def, body)?;
            // Charset check already proved this is ASCII.
            FieldValue::text(String::from_utf8_lossy(body).into_owned())
        };

        Ok((value, end))
    }
}

fn write_prefix(out: &mut BytesMut, digits: usize, value: usize) {
    // Only two and three digit prefixes exist, and the spec loader has already
    // checked that the field's max fits in them.
    let mut buf = [b'0'; 3];
    let mut v = value;
    for slot in buf.iter_mut().rev() {
        *slot = b'0' + (v % 10) as u8;
        v /= 10;
    }
    if let Some(s) = buf.get(buf.len().saturating_sub(digits)..) {
        out.put_slice(s);
    }
}

fn check_charset(def: &FieldDef, body: &[u8]) -> Result<(), CodecError> {
    match def.format {
        Format::N => {
            if body.iter().all(|b| b.is_ascii_digit()) {
                Ok(())
            } else {
                Err(CodecError::NonNumeric { de: def.de })
            }
        }
        // Space is allowed because it is the pad character for fixed fields, so a
        // decoded value handed straight back to pack has to survive the check.
        Format::An => {
            if body.iter().all(|b| b.is_ascii_alphanumeric() || *b == b' ') {
                Ok(())
            } else {
                Err(CodecError::WrongValueType {
                    de: def.de,
                    format: "an",
                })
            }
        }
        Format::Ans => {
            if body.iter().all(|b| (0x20..=0x7e).contains(b)) {
                Ok(())
            } else {
                Err(CodecError::WrongValueType {
                    de: def.de,
                    format: "ans",
                })
            }
        }
        Format::B => Ok(()),
    }
}

fn hex_digit(n: u8) -> u8 {
    match n {
        0..=9 => b'0' + n,
        10..=15 => b'A' + n - 10,
        _ => b'0',
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn def(de: u8, format: Format, length: LengthRule, size: usize) -> FieldDef {
        FieldDef {
            de,
            name: format!("de{de}"),
            format,
            length,
            size,
        }
    }

    fn packed(d: &FieldDef, v: &FieldValue) -> Vec<u8> {
        let mut out = BytesMut::new();
        AsciiPackager.pack(d, v, &mut out).unwrap();
        out.to_vec()
    }

    #[test]
    fn fixed_numeric_pads_on_the_left() {
        let d = def(4, Format::N, LengthRule::Fixed, 12);
        assert_eq!(packed(&d, &FieldValue::text("1234")), b"000000001234");
    }

    #[test]
    fn fixed_alpha_pads_on_the_right() {
        let d = def(43, Format::Ans, LengthRule::Fixed, 10);
        assert_eq!(packed(&d, &FieldValue::text("SHOP")), b"SHOP      ");
    }

    #[test]
    fn llvar_writes_a_two_digit_prefix() {
        let d = def(2, Format::N, LengthRule::LlVar, 19);
        assert_eq!(
            packed(&d, &FieldValue::text("4111111111111111")),
            b"164111111111111111"
        );
    }

    #[test]
    fn lllvar_binary_prefix_counts_bytes_not_hex_characters() {
        let d = def(55, Format::B, LengthRule::LllVar, 255);
        let out = packed(&d, &FieldValue::binary(vec![0x9f, 0x02, 0xff]));
        assert_eq!(out, b"0039F02FF");
        assert_eq!(&out[..3], b"003", "three bytes, not six characters");
    }

    #[test]
    fn round_trips_every_shape() {
        let cases: Vec<(FieldDef, FieldValue)> = vec![
            (
                def(4, Format::N, LengthRule::Fixed, 12),
                FieldValue::text("000000001234"),
            ),
            (
                def(22, Format::N, LengthRule::Fixed, 3),
                FieldValue::text("051"),
            ),
            (
                def(43, Format::Ans, LengthRule::Fixed, 8),
                FieldValue::text("SHOP    "),
            ),
            (
                def(2, Format::N, LengthRule::LlVar, 19),
                FieldValue::text("4111111111111111"),
            ),
            (
                def(52, Format::B, LengthRule::Fixed, 8),
                FieldValue::binary(vec![1, 2, 3, 4, 5, 6, 7, 8]),
            ),
            (
                def(55, Format::B, LengthRule::LllVar, 255),
                FieldValue::binary(vec![0xde, 0xad]),
            ),
        ];
        for (d, v) in cases {
            let wire = packed(&d, &v);
            let (back, used) = AsciiPackager.unpack(&d, &wire).unwrap();
            assert_eq!(used, wire.len(), "DE {}", d.de);
            assert_eq!(back, v, "DE {}", d.de);
        }
    }

    #[test]
    fn leading_zeros_survive_decoding() {
        // Stripping them would turn POS entry mode 051 into 51.
        let d = def(22, Format::N, LengthRule::Fixed, 3);
        let (v, _) = AsciiPackager.unpack(&d, b"051").unwrap();
        assert_eq!(v.as_text(), Some("051"));
    }

    #[test]
    fn length_prefix_beyond_the_buffer_is_caught_before_allocating() {
        let d = def(2, Format::N, LengthRule::LlVar, 19);
        // Says 19 digits follow, supplies 5.
        let err = AsciiPackager.unpack(&d, b"1912345").unwrap_err();
        assert_eq!(
            err,
            CodecError::LengthPrefixExceedsBuffer {
                de: 2,
                declared: 19,
                remaining: 5
            }
        );
    }

    #[test]
    fn length_prefix_above_the_field_max_is_rejected() {
        let d = def(2, Format::N, LengthRule::LlVar, 19);
        let err = AsciiPackager.unpack(&d, b"99".as_slice()).unwrap_err();
        assert_eq!(
            err,
            CodecError::FieldTooLong {
                de: 2,
                max: 19,
                got: 99
            }
        );
    }

    #[test]
    fn truncated_length_prefix() {
        let d = def(55, Format::B, LengthRule::LllVar, 255);
        assert_eq!(
            AsciiPackager.unpack(&d, b"01").unwrap_err(),
            CodecError::BadLengthPrefix { de: 55, digits: 3 }
        );
    }

    #[test]
    fn non_numeric_length_prefix() {
        let d = def(2, Format::N, LengthRule::LlVar, 19);
        assert_eq!(
            AsciiPackager.unpack(&d, b"XX1234").unwrap_err(),
            CodecError::BadLengthPrefix { de: 2, digits: 2 }
        );
    }

    #[test]
    fn letters_in_a_numeric_field_are_rejected() {
        let d = def(4, Format::N, LengthRule::Fixed, 12);
        assert_eq!(
            AsciiPackager.unpack(&d, b"00000000123X").unwrap_err(),
            CodecError::NonNumeric { de: 4 }
        );
        let mut out = BytesMut::new();
        assert_eq!(
            AsciiPackager
                .pack(&d, &FieldValue::text("12X4"), &mut out)
                .unwrap_err(),
            CodecError::NonNumeric { de: 4 }
        );
    }

    #[test]
    fn non_hex_in_a_binary_field_is_rejected() {
        let d = def(52, Format::B, LengthRule::Fixed, 2);
        assert_eq!(
            AsciiPackager.unpack(&d, b"ZZZZ").unwrap_err(),
            CodecError::NonHex { de: 52 }
        );
    }

    #[test]
    fn binary_field_with_an_odd_number_of_hex_characters() {
        let d = def(55, Format::B, LengthRule::LllVar, 255);
        // Says 2 bytes, so 4 hex characters, but only 3 are present.
        assert!(matches!(
            AsciiPackager.unpack(&d, b"002ABC").unwrap_err(),
            CodecError::LengthPrefixExceedsBuffer { de: 55, .. }
        ));
    }

    #[test]
    fn a_value_longer_than_the_field_cannot_be_packed() {
        let d = def(39, Format::An, LengthRule::Fixed, 2);
        let mut out = BytesMut::new();
        assert_eq!(
            AsciiPackager
                .pack(&d, &FieldValue::text("LONG"), &mut out)
                .unwrap_err(),
            CodecError::FieldTooLong {
                de: 39,
                max: 2,
                got: 4
            }
        );
    }

    #[test]
    fn wrong_value_type_for_the_format() {
        let mut out = BytesMut::new();
        let binary_field = def(52, Format::B, LengthRule::Fixed, 8);
        assert_eq!(
            AsciiPackager
                .pack(&binary_field, &FieldValue::text("nope"), &mut out)
                .unwrap_err(),
            CodecError::WrongValueType {
                de: 52,
                format: "b"
            }
        );

        let text_field = def(4, Format::N, LengthRule::Fixed, 12);
        assert_eq!(
            AsciiPackager
                .pack(&text_field, &FieldValue::binary(vec![1]), &mut out)
                .unwrap_err(),
            CodecError::WrongValueType { de: 4, format: "n" }
        );
    }

    #[test]
    fn fixed_binary_must_be_exactly_the_declared_size() {
        let d = def(52, Format::B, LengthRule::Fixed, 8);
        let mut out = BytesMut::new();
        assert_eq!(
            AsciiPackager
                .pack(&d, &FieldValue::binary(vec![1, 2, 3]), &mut out)
                .unwrap_err(),
            CodecError::FixedLengthMismatch {
                de: 52,
                want: 8,
                got: 3
            }
        );
    }

    #[test]
    fn empty_variable_field_is_legal() {
        let d = def(54, Format::Ans, LengthRule::LllVar, 120);
        let wire = packed(&d, &FieldValue::text(""));
        assert_eq!(wire, b"000");
        let (v, used) = AsciiPackager.unpack(&d, &wire).unwrap();
        assert_eq!(used, 3);
        assert_eq!(v.as_text(), Some(""));
    }
}
