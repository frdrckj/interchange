//! Round trip over arbitrary valid messages.
//!
//! Two properties, because the codec pads. A message whose fixed fields are
//! already full width comes back byte identical. One with short values comes
//! back padded, so the invariant there is that encoding is stable once the
//! padding has been applied.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use iso8583::spec::{FieldDef, Format, LengthRule};
use iso8583::{FieldValue, Message, Mti, Spec};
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

const ALL_MTI: [&str; 14] = [
    "0100", "0110", "0120", "0130", "0200", "0210", "0220", "0230", "0400", "0410", "0420", "0430",
    "0800", "0810",
];

fn mti_strategy() -> impl Strategy<Value = Mti> {
    prop::sample::select(ALL_MTI.as_slice()).prop_map(|s| {
        Mti::parse(s.as_bytes()).unwrap_or_else(|e| panic!("bad fixture MTI {s}: {e}"))
    })
}

/// A value that is legal for this field. `exact` forces fixed fields to their
/// full width so the round trip is byte identical.
fn value_strategy(def: &FieldDef, exact: bool) -> BoxedStrategy<FieldValue> {
    let size = def.size;
    // Fixed binary has no pad character. A PIN block is eight bytes or it is not
    // a PIN block, so those stay full width even in the short-value run.
    let lo = match (def.length, def.format, exact) {
        (LengthRule::Fixed, Format::B, _) => size,
        (LengthRule::Fixed, _, true) => size,
        _ => 0,
    };

    match def.format {
        Format::N => prop::collection::vec(0u8..10, lo..=size)
            .prop_map(|digits| {
                FieldValue::text(
                    digits
                        .into_iter()
                        .map(|d| (b'0' + d) as char)
                        .collect::<String>(),
                )
            })
            .boxed(),
        Format::An => prop::collection::vec(alnum_char(), lo..=size)
            .prop_map(|cs| FieldValue::text(cs.into_iter().collect::<String>()))
            .boxed(),
        Format::Ans => prop::collection::vec(printable_char(), lo..=size)
            .prop_map(|cs| FieldValue::text(cs.into_iter().collect::<String>()))
            .boxed(),
        Format::B => prop::collection::vec(any::<u8>(), lo..=size)
            .prop_map(FieldValue::binary)
            .boxed(),
    }
}

fn alnum_char() -> impl Strategy<Value = char> {
    prop::sample::select(
        "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"
            .chars()
            .collect::<Vec<_>>(),
    )
}

fn printable_char() -> impl Strategy<Value = char> {
    (0x20u8..=0x7e).prop_map(|b| b as char)
}

fn message_strategy(exact: bool) -> impl Strategy<Value = Message> {
    let defs: Vec<FieldDef> = spec().iter().cloned().collect();
    let per_field: Vec<BoxedStrategy<Option<FieldValue>>> = defs
        .iter()
        .map(|d| prop::option::of(value_strategy(d, exact)).boxed())
        .collect();

    (mti_strategy(), per_field).prop_map(move |(mti, values)| {
        let mut m = Message::new(mti);
        for (def, value) in defs.iter().zip(values) {
            if let Some(v) = value {
                m.set(def.de, v)
                    .unwrap_or_else(|e| panic!("DE {}: {e}", def.de));
            }
        }
        m
    })
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 1024,
        // Fixed so a failure is reproducible from the test name alone.
        rng_algorithm: prop::test_runner::RngAlgorithm::ChaCha,
        ..ProptestConfig::default()
    })]

    #[test]
    fn full_width_messages_round_trip_byte_for_byte(m in message_strategy(true)) {
        let wire = m.encode(spec())?;
        let back = Message::decode(&wire, spec())?;
        prop_assert_eq!(back, m);
    }

    #[test]
    fn encoding_is_stable_once_padding_is_applied(m in message_strategy(false)) {
        let first = m.encode(spec())?;
        let decoded = Message::decode(&first, spec())?;
        let second = decoded.encode(spec())?;
        prop_assert_eq!(&first[..], &second[..]);
    }

    #[test]
    fn the_bitmap_always_describes_exactly_the_fields_present(m in message_strategy(true)) {
        let present: Vec<u8> = m.fields().map(|(de, _)| de).collect();
        let claimed: Vec<u8> = m.bitmap().iter().collect();
        prop_assert_eq!(claimed, present);
    }

    #[test]
    fn decoding_arbitrary_bytes_never_panics(raw in prop::collection::vec(any::<u8>(), 0..512)) {
        // The only contract is that it returns.
        let _ = Message::decode(&raw, spec());
    }

    #[test]
    fn decoding_a_corrupted_valid_message_never_panics(
        m in message_strategy(true),
        at in 0usize..400,
        byte in any::<u8>(),
    ) {
        let mut wire = m.encode(spec())?.to_vec();
        if !wire.is_empty() {
            let idx = at % wire.len();
            if let Some(slot) = wire.get_mut(idx) {
                *slot = byte;
            }
        }
        let _ = Message::decode(&wire, spec());
    }

    #[test]
    fn truncating_a_valid_message_never_panics(m in message_strategy(true), cut in 0usize..400) {
        let wire = m.encode(spec())?;
        let idx = cut.min(wire.len());
        if let Some(partial) = wire.get(..idx) {
            let _ = Message::decode(partial, spec());
        }
    }
}
