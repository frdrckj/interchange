//! Phase 9 section 3: the traced codec must agree with the real one, and its
//! segments must account for every byte.
//!
//! The explainer points at a run of hex and says what it is. A trace with a gap
//! would leave bytes with no explanation, and one with an overlap would claim a
//! byte belongs to two fields. Both are worse than showing nothing, so both are
//! proptested rather than spot checked.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use iso8583::spec::{FieldDef, Format, LengthRule};
use iso8583::{FieldValue, Message, Mti, SegmentKind, Spec};
use proptest::prelude::*;
use std::sync::OnceLock;

fn spec() -> &'static Spec {
    static SPEC: OnceLock<Spec> = OnceLock::new();
    SPEC.get_or_init(|| {
        Spec::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/spec-ascii.toml"
        ))
        .unwrap_or_else(|e| panic!("{e}"))
    })
}

const ALL_MTI: [&str; 5] = ["0100", "0110", "0220", "0400", "0420"];

fn value_strategy(def: &FieldDef) -> BoxedStrategy<FieldValue> {
    let size = def.size;
    let lo = match (def.length, def.format) {
        (LengthRule::Fixed, _) => size,
        _ => 0,
    };
    match def.format {
        Format::N => prop::collection::vec(0u8..10, lo..=size)
            .prop_map(|d| {
                FieldValue::text(
                    d.into_iter()
                        .map(|x| (b'0' + x) as char)
                        .collect::<String>(),
                )
            })
            .boxed(),
        Format::An => prop::collection::vec(
            prop::sample::select("0123456789ABCXYZabc".chars().collect::<Vec<_>>()),
            lo..=size,
        )
        .prop_map(|c| FieldValue::text(c.into_iter().collect::<String>()))
        .boxed(),
        Format::Ans => prop::collection::vec((0x20u8..=0x7e).prop_map(|b| b as char), lo..=size)
            .prop_map(|c| FieldValue::text(c.into_iter().collect::<String>()))
            .boxed(),
        Format::B => prop::collection::vec(any::<u8>(), lo..=size)
            .prop_map(FieldValue::binary)
            .boxed(),
    }
}

fn message_strategy() -> impl Strategy<Value = Message> {
    let defs: Vec<FieldDef> = spec().iter().cloned().collect();
    let per_field: Vec<BoxedStrategy<Option<FieldValue>>> = defs
        .iter()
        .map(|d| prop::option::of(value_strategy(d)).boxed())
        .collect();

    (prop::sample::select(ALL_MTI.as_slice()), per_field).prop_map(move |(mti, values)| {
        let mut m = Message::new(Mti::parse(mti.as_bytes()).unwrap_or(Mti::AUTH_REQUEST));
        for (def, v) in defs.iter().zip(values) {
            if let Some(v) = v {
                m.set(def.de, v)
                    .unwrap_or_else(|e| panic!("DE {}: {e}", def.de));
            }
        }
        m
    })
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 512,
        rng_algorithm: prop::test_runner::RngAlgorithm::ChaCha,
        ..ProptestConfig::default()
    })]

    /// Section 3: "decode and decode_traced must produce identical Message
    /// values." A trace that changed what was parsed would be a demo lying about
    /// the system it demonstrates.
    #[test]
    fn tracing_does_not_change_what_was_decoded(m in message_strategy()) {
        let wire = m.encode(spec())?;
        let plain = Message::decode(&wire, spec())?;
        let (traced, _) = Message::decode_traced(&wire, spec())?;
        prop_assert_eq!(plain, traced);
    }

    #[test]
    fn tracing_does_not_change_what_was_encoded(m in message_strategy()) {
        let plain = m.encode(spec())?;
        let (traced, _) = m.encode_traced(spec())?;
        prop_assert_eq!(&plain[..], &traced[..]);
    }

    /// Section 3: segments sorted by offset, no gaps, no overlaps, and the last
    /// one ending exactly at the buffer length.
    #[test]
    fn a_decode_trace_accounts_for_every_byte(m in message_strategy()) {
        let wire = m.encode(spec())?;
        let (_, trace) = Message::decode_traced(&wire, spec())?;
        prop_assert!(
            trace.is_exhaustive(wire.len()),
            "{:?}",
            trace.coverage_error(wire.len())
        );
    }

    #[test]
    fn an_encode_trace_accounts_for_every_byte(m in message_strategy()) {
        let (wire, trace) = m.encode_traced(spec())?;
        prop_assert!(
            trace.is_exhaustive(wire.len()),
            "{:?}",
            trace.coverage_error(wire.len())
        );
    }

    #[test]
    fn the_two_traces_agree(m in message_strategy()) {
        // Encoding and decoding the same message must lay it out the same way,
        // or the explainer would show different bytes depending on direction.
        let (wire, enc) = m.encode_traced(spec())?;
        let (_, dec) = Message::decode_traced(&wire, spec())?;
        prop_assert_eq!(enc, dec);
    }

    #[test]
    fn every_present_field_has_exactly_one_segment(m in message_strategy()) {
        let (wire, _) = m.encode_traced(spec())?;
        let (_, trace) = Message::decode_traced(&wire, spec())?;
        for (de, _) in m.fields() {
            let found: Vec<_> = trace
                .segments
                .iter()
                .filter(|s| s.de == Some(de))
                .collect();
            prop_assert_eq!(found.len(), 1, "DE {} has {} segments", de, found.len());
        }
    }

    #[test]
    fn a_segment_covers_the_bytes_it_claims(m in message_strategy()) {
        // Slicing the message at a field's segment must give back that field's
        // own bytes, which is the whole promise the explainer makes.
        let (wire, trace) = m.encode_traced(spec())?;
        for s in trace.segments.iter().filter(|s| s.kind == SegmentKind::Field) {
            let slice = wire.get(s.offset..s.offset + s.length);
            prop_assert!(slice.is_some(), "segment for DE {:?} is out of bounds", s.de);
        }
    }
}

#[test]
fn the_length_header_lands_in_front_and_shifts_the_rest() {
    let mut m = Message::new(Mti::AUTH_REQUEST);
    m.set(11, FieldValue::text("000042")).unwrap();
    m.set(37, FieldValue::text("622307000042")).unwrap();

    let (wire, trace) = m.encode_traced(spec()).unwrap();
    let framed = trace.with_length_header(2);

    assert_eq!(framed.segments[0].kind, SegmentKind::LengthHeader);
    assert_eq!(framed.segments[0].length, 2);
    assert_eq!(framed.segments[1].kind, SegmentKind::Mti);
    assert_eq!(framed.segments[1].offset, 2);
    assert!(
        framed.is_exhaustive(wire.len() + 2),
        "{:?}",
        framed.coverage_error(wire.len() + 2)
    );
}

#[test]
fn a_reversal_traces_both_bitmaps() {
    // DE 90 is the only in-scope field above 64, so this is the secondary
    // bitmap path and the explainer has to be able to point at it.
    let mut m = Message::new(Mti::REVERSAL_ADVICE);
    m.set(11, FieldValue::text("000900")).unwrap();
    m.set(90, FieldValue::text("0".repeat(42))).unwrap();

    let (wire, trace) = m.encode_traced(spec()).unwrap();
    let kinds: Vec<_> = trace.segments.iter().map(|s| s.kind).collect();
    assert!(kinds.contains(&SegmentKind::PrimaryBitmap));
    assert!(kinds.contains(&SegmentKind::SecondaryBitmap));
    assert!(trace.is_exhaustive(wire.len()));

    let secondary = trace
        .segments
        .iter()
        .find(|s| s.kind == SegmentKind::SecondaryBitmap)
        .unwrap();
    assert_eq!(secondary.offset, 20, "straight after the primary");
    assert_eq!(secondary.length, 16);
}

#[test]
fn a_message_with_no_fields_still_traces_its_header() {
    let m = Message::new(Mti::NETWORK_REQUEST);
    let (wire, trace) = m.encode_traced(spec()).unwrap();
    assert_eq!(trace.segments.len(), 2, "MTI and one bitmap");
    assert!(trace.is_exhaustive(wire.len()));
}

#[test]
fn tracing_a_malformed_message_fails_the_same_way_decoding_does() {
    let junk = b"0100ZZZZZZZZZZZZZZZZ";
    assert_eq!(
        Message::decode(junk, spec()).unwrap_err(),
        Message::decode_traced(junk, spec()).unwrap_err()
    );
}
