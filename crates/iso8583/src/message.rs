use crate::bitmap::Bitmap;
use crate::error::CodecError;
use crate::field::{render, FieldValue};
use crate::mti::Mti;
use crate::packager::{AsciiPackager, Packager};
use crate::spec::Spec;
use crate::trace::{Segment, SegmentKind, Trace};
use bytes::{BufMut, Bytes, BytesMut};
use std::collections::BTreeMap;
use std::fmt;

/// An ISO 8583 message: an MTI plus a sparse set of data elements.
///
/// The two byte length header that fronts the message on a TCP link is not part
/// of this type. Framing belongs to the transport, and keeping it out means the
/// codec can be fuzzed on message bodies without a framing layer in the way.
#[derive(Clone, PartialEq, Eq)]
pub struct Message {
    mti: Mti,
    fields: BTreeMap<u8, FieldValue>,
}

impl Message {
    pub fn new(mti: Mti) -> Self {
        Message {
            mti,
            fields: BTreeMap::new(),
        }
    }

    pub fn mti(&self) -> Mti {
        self.mti
    }

    pub fn set_mti(&mut self, mti: Mti) {
        self.mti = mti;
    }

    pub fn get(&self, de: u8) -> Option<&FieldValue> {
        self.fields.get(&de)
    }

    /// Convenience for the many text fields. Returns None for binary or absent.
    pub fn text(&self, de: u8) -> Option<&str> {
        self.fields.get(&de).and_then(|v| v.as_text())
    }

    pub fn set(&mut self, de: u8, value: FieldValue) -> Result<(), CodecError> {
        // DE 1 is the secondary bitmap flag and DE 0 does not exist. Everything
        // else is checked against the Spec at encode time.
        if !(2..=128).contains(&de) {
            return Err(CodecError::BadFieldNumber(de));
        }
        self.fields.insert(de, value);
        Ok(())
    }

    pub fn remove(&mut self, de: u8) -> Option<FieldValue> {
        self.fields.remove(&de)
    }

    pub fn fields(&self) -> impl Iterator<Item = (u8, &FieldValue)> {
        self.fields.iter().map(|(de, v)| (*de, v))
    }

    pub fn bitmap(&self) -> Bitmap {
        self.fields.keys().copied().collect()
    }

    pub fn encode(&self, spec: &Spec) -> Result<Bytes, CodecError> {
        self.encode_with(spec, &AsciiPackager)
    }

    pub fn encode_with<P: Packager>(&self, spec: &Spec, p: &P) -> Result<Bytes, CodecError> {
        self.encode_inner(spec, p, None)
    }

    /// The same bytes, plus where each one came from.
    ///
    /// Demo only. `encode` passes None and the tracing code is a branch that
    /// never allocates on the hot path.
    pub fn encode_traced(&self, spec: &Spec) -> Result<(Bytes, Trace), CodecError> {
        let mut segments = Vec::with_capacity(self.fields.len() + 2);
        let bytes = self.encode_inner(spec, &AsciiPackager, Some(&mut segments))?;
        let trace = Trace { segments };
        debug_assert!(
            trace.is_exhaustive(bytes.len()),
            "encode trace is not exhaustive: {:?}",
            trace.coverage_error(bytes.len())
        );
        Ok((bytes, trace))
    }

    fn encode_inner<P: Packager>(
        &self,
        spec: &Spec,
        p: &P,
        mut trace: Option<&mut Vec<Segment>>,
    ) -> Result<Bytes, CodecError> {
        let mut out = BytesMut::with_capacity(128);

        out.put_slice(&self.mti.to_ascii());
        if let Some(t) = trace.as_deref_mut() {
            t.push(Segment {
                kind: SegmentKind::Mti,
                offset: 0,
                length: 4,
                de: None,
            });
        }

        let bitmap = self.bitmap();
        let hex = bitmap.to_hex();
        out.put_slice(hex.as_bytes());
        if let Some(t) = trace.as_deref_mut() {
            t.push(Segment {
                kind: SegmentKind::PrimaryBitmap,
                offset: 4,
                length: 16,
                de: None,
            });
            if hex.len() > 16 {
                t.push(Segment {
                    kind: SegmentKind::SecondaryBitmap,
                    offset: 20,
                    length: hex.len() - 16,
                    de: None,
                });
            }
        }

        // BTreeMap iterates in key order, which is the ascending field order the
        // wire format requires.
        for (de, value) in &self.fields {
            let def = spec.require(*de)?;
            let before = out.len();
            p.pack(def, value, &mut out)?;
            if let Some(t) = trace.as_deref_mut() {
                t.push(Segment {
                    kind: SegmentKind::Field,
                    offset: before,
                    length: out.len() - before,
                    de: Some(*de),
                });
            }
        }
        Ok(out.freeze())
    }

    pub fn decode(buf: &[u8], spec: &Spec) -> Result<Message, CodecError> {
        Self::decode_with(buf, spec, &AsciiPackager)
    }

    /// The same message, plus where every byte went.
    ///
    /// Produces an identical Message to `decode`, which a proptest asserts. Demo
    /// only: nothing on the authorization path calls it.
    pub fn decode_traced(buf: &[u8], spec: &Spec) -> Result<(Message, Trace), CodecError> {
        let mut segments = Vec::new();
        let m = Message::decode_inner(buf, spec, &AsciiPackager, Some(&mut segments))?;
        let trace = Trace { segments };
        debug_assert!(
            trace.is_exhaustive(buf.len()),
            "decode trace is not exhaustive: {:?}",
            trace.coverage_error(buf.len())
        );
        Ok((m, trace))
    }

    pub fn decode_with<P: Packager>(buf: &[u8], spec: &Spec, p: &P) -> Result<Message, CodecError> {
        Self::decode_inner(buf, spec, p, None)
    }

    fn decode_inner<P: Packager>(
        buf: &[u8],
        spec: &Spec,
        p: &P,
        mut trace: Option<&mut Vec<Segment>>,
    ) -> Result<Message, CodecError> {
        let mti = Mti::parse(buf)?;
        let after_mti = buf.get(4..).ok_or(CodecError::Truncated {
            need: 4,
            have: buf.len(),
        })?;

        let (bitmap, bitmap_len) = Bitmap::parse(after_mti)?;
        let mut rest = after_mti
            .get(bitmap_len..)
            .ok_or(CodecError::MissingSecondaryBitmap)?;

        if let Some(t) = trace.as_deref_mut() {
            t.push(Segment {
                kind: SegmentKind::Mti,
                offset: 0,
                length: 4,
                de: None,
            });
            t.push(Segment {
                kind: SegmentKind::PrimaryBitmap,
                offset: 4,
                length: 16,
                de: None,
            });
            if bitmap_len > 16 {
                t.push(Segment {
                    kind: SegmentKind::SecondaryBitmap,
                    offset: 20,
                    length: bitmap_len - 16,
                    de: None,
                });
            }
        }

        let mut at = 4 + bitmap_len;
        let mut fields = BTreeMap::new();
        for de in bitmap.iter() {
            // A bitmap claiming a field we do not know about is a message we
            // cannot parse, not a field to skip: we would not know its length.
            let def = spec.require(de)?;
            let (value, used) = p.unpack(def, rest)?;
            rest = rest.get(used..).ok_or(CodecError::Truncated {
                need: used,
                have: rest.len(),
            })?;
            if let Some(t) = trace.as_deref_mut() {
                t.push(Segment {
                    kind: SegmentKind::Field,
                    offset: at,
                    length: used,
                    de: Some(de),
                });
            }
            at += used;
            fields.insert(de, value);
        }

        if !rest.is_empty() {
            return Err(CodecError::TrailingBytes(rest.len()));
        }

        Ok(Message { mti, fields })
    }
}

/// Both Debug and Display route field contents through `render`, which drops
/// anything in `spec::REDACTED`. There is no other way to print a field from a
/// Message, so a PAN cannot reach a log through this type.
impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut d = f.debug_struct("Message");
        d.field("mti", &self.mti.to_string());
        for (de, value) in &self.fields {
            d.field(&format!("de{de}"), &render(*de, value));
        }
        d.finish()
    }
}

impl fmt::Display for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.mti)?;
        for (de, value) in &self.fields {
            write!(f, " {de}={}", render(*de, value))?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn spec() -> Spec {
        Spec::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/spec-ascii.toml"
        ))
        .unwrap()
    }

    fn echo() -> Message {
        let mut m = Message::new(Mti::NETWORK_REQUEST);
        m.set(7, FieldValue::text("0811120000")).unwrap();
        m.set(11, FieldValue::text("000001")).unwrap();
        m
    }

    #[test]
    fn round_trips_a_network_echo() {
        let s = spec();
        let m = echo();
        let wire = m.encode(&s).unwrap();
        assert_eq!(Message::decode(&wire, &s).unwrap(), m);
    }

    #[test]
    fn fields_go_out_in_ascending_order() {
        let s = spec();
        let mut m = Message::new(Mti::AUTH_RESPONSE);
        // Insert out of order on purpose.
        m.set(39, FieldValue::text("00")).unwrap();
        m.set(11, FieldValue::text("000042")).unwrap();
        m.set(38, FieldValue::text("A1B2C3")).unwrap();

        let wire = m.encode(&s).unwrap();
        let body = std::str::from_utf8(&wire).unwrap();
        let de11 = body.find("000042").unwrap();
        let de38 = body.find("A1B2C3").unwrap();
        let de39 = body.rfind("00").unwrap();
        assert!(de11 < de38, "DE 11 before DE 38");
        assert!(de38 < de39, "DE 38 before DE 39");
    }

    #[test]
    fn trailing_bytes_are_rejected() {
        let s = spec();
        let mut wire = echo().encode(&s).unwrap().to_vec();
        wire.extend_from_slice(b"JUNK");
        assert_eq!(
            Message::decode(&wire, &s).unwrap_err(),
            CodecError::TrailingBytes(4)
        );
    }

    #[test]
    fn a_bitmap_claiming_an_unknown_field_is_rejected() {
        let s = spec();
        // DE 5 is not in spec section 4.3.
        let mut bits = Bitmap::new();
        bits.set(5).unwrap();
        let wire = format!("0100{}123456", bits.to_hex());
        assert_eq!(
            Message::decode(wire.as_bytes(), &s).unwrap_err(),
            CodecError::UnknownField(5)
        );
    }

    #[test]
    fn a_high_bit_outside_the_spec_is_rejected_not_ignored() {
        let s = spec();
        let mut bits = Bitmap::new();
        bits.set(100).unwrap();
        let wire = format!("0100{}", bits.to_hex());
        assert_eq!(
            Message::decode(wire.as_bytes(), &s).unwrap_err(),
            CodecError::UnknownField(100)
        );
    }

    #[test]
    fn de_90_forces_a_secondary_bitmap_on_the_wire() {
        let s = spec();
        let mut m = Message::new(Mti::REVERSAL_REQUEST);
        m.set(11, FieldValue::text("000007")).unwrap();
        m.set(
            90,
            FieldValue::text("010000000600811120000123456789010000000000"),
        )
        .unwrap();

        let wire = m.encode(&s).unwrap();
        let body = std::str::from_utf8(&wire).unwrap();
        // MTI is 4, then the bitmap. Two bitmaps means 32 hex characters.
        let bitmap = body.get(4..36).unwrap();
        assert!(bitmap.starts_with('8'), "secondary flag must be set");
        assert_eq!(Message::decode(&wire, &s).unwrap(), m);
    }

    #[test]
    fn truncated_input_never_panics() {
        let s = spec();
        let wire = echo().encode(&s).unwrap();
        for cut in 0..wire.len() {
            let partial = wire.get(..cut).unwrap();
            // Only requirement: it returns, and returns an error.
            assert!(
                Message::decode(partial, &s).is_err(),
                "prefix of length {cut} should not decode"
            );
        }
    }

    #[test]
    fn set_rejects_impossible_field_numbers() {
        let mut m = Message::new(Mti::AUTH_REQUEST);
        assert_eq!(
            m.set(0, FieldValue::text("x")),
            Err(CodecError::BadFieldNumber(0))
        );
        assert_eq!(
            m.set(1, FieldValue::text("x")),
            Err(CodecError::BadFieldNumber(1))
        );
        assert_eq!(
            m.set(129, FieldValue::text("x")),
            Err(CodecError::BadFieldNumber(129))
        );
    }

    #[test]
    fn encoding_a_field_outside_the_spec_fails() {
        let s = spec();
        let mut m = Message::new(Mti::AUTH_REQUEST);
        m.set(35, FieldValue::text("track2")).unwrap();
        assert_eq!(m.encode(&s).unwrap_err(), CodecError::UnknownField(35));
    }

    #[test]
    fn an_empty_message_is_just_mti_and_an_empty_bitmap() {
        let s = spec();
        let m = Message::new(Mti::NETWORK_REQUEST);
        let wire = m.encode(&s).unwrap();
        assert_eq!(&wire[..], b"08000000000000000000");
        assert_eq!(Message::decode(&wire, &s).unwrap(), m);
    }
}
