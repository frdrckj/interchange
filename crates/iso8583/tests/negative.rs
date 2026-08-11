//! Malformed input, one shape per test.
//!
//! Every case here is something a broken or hostile acquirer can put on the
//! wire. The requirement is the same each time: a typed error, no panic, and no
//! allocation proportional to a number the attacker chose.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use iso8583::{Bitmap, CodecError, Message, Spec};

fn spec() -> Spec {
    Spec::load(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/spec-ascii.toml"
    ))
    .unwrap()
}

fn bits(des: &[u8]) -> String {
    let mut b = Bitmap::new();
    for de in des {
        b.set(*de).unwrap();
    }
    b.to_hex()
}

#[test]
fn empty_input() {
    assert_eq!(
        Message::decode(b"", &spec()).unwrap_err(),
        CodecError::Truncated { need: 4, have: 0 }
    );
}

#[test]
fn mti_only() {
    assert_eq!(
        Message::decode(b"0100", &spec()).unwrap_err(),
        CodecError::BadBitmap { expected: 16 }
    );
}

#[test]
fn invalid_mti() {
    assert_eq!(
        Message::decode(b"01XX0000000000000000", &spec()).unwrap_err(),
        CodecError::BadMti
    );
}

#[test]
fn bitmap_is_short() {
    assert_eq!(
        Message::decode(b"0100022000000000", &spec()).unwrap_err(),
        CodecError::BadBitmap { expected: 16 }
    );
}

#[test]
fn bitmap_is_not_hex() {
    assert_eq!(
        Message::decode(b"0100ZZZZZZZZZZZZZZZZ", &spec()).unwrap_err(),
        CodecError::BadBitmap { expected: 16 }
    );
}

#[test]
fn bitmap_claims_de_65_without_a_secondary_bitmap() {
    // Bit 1 set, then nothing. The classic way to walk a parser off the end.
    assert_eq!(
        Message::decode(b"01008000000000000000", &spec()).unwrap_err(),
        CodecError::MissingSecondaryBitmap
    );
}

#[test]
fn secondary_bitmap_is_truncated() {
    assert_eq!(
        Message::decode(b"010080000000000000000000", &spec()).unwrap_err(),
        CodecError::MissingSecondaryBitmap
    );
}

#[test]
fn truncated_llvar_body() {
    // DE 2 says sixteen digits follow. Four are supplied.
    let wire = format!("0100{}164111", bits(&[2]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::LengthPrefixExceedsBuffer {
            de: 2,
            declared: 16,
            remaining: 4
        }
    );
}

#[test]
fn llvar_length_prefix_beyond_the_field_maximum() {
    // DE 2 is n..19. A prefix of 99 is a lie the spec already forbids, and it
    // has to be caught before we size a buffer from it.
    let wire = format!("0100{}99", bits(&[2]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::FieldTooLong {
            de: 2,
            max: 19,
            got: 99
        }
    );
}

#[test]
fn lllvar_length_prefix_beyond_the_field_maximum() {
    // DE 55 is b..255. 999 bytes would be 1998 hex characters we never allocate.
    let wire = format!("0100{}999", bits(&[55]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::FieldTooLong {
            de: 55,
            max: 255,
            got: 999
        }
    );
}

#[test]
fn length_prefix_is_not_numeric() {
    let wire = format!("0100{}XX4111", bits(&[2]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::BadLengthPrefix { de: 2, digits: 2 }
    );
}

#[test]
fn length_prefix_is_truncated() {
    let wire = format!("0100{}1", bits(&[2]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::BadLengthPrefix { de: 2, digits: 2 }
    );
}

#[test]
fn non_numeric_data_in_a_numeric_field() {
    // DE 4 is n12.
    let wire = format!("0100{}0000000012XY", bits(&[4]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::NonNumeric { de: 4 }
    );
}

#[test]
fn non_hex_data_in_a_binary_field() {
    // DE 52 is b64, sixteen hex characters.
    let wire = format!("0100{}ZZZZZZZZZZZZZZZZ", bits(&[52]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::NonHex { de: 52 }
    );
}

#[test]
fn bitmap_claims_a_field_the_spec_does_not_define() {
    // DE 5 is a real ISO field but not one we accept, and we cannot know its
    // length, so skipping it is not an option.
    let wire = format!("0100{}0000", bits(&[5]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::UnknownField(5)
    );
}

#[test]
fn trailing_bytes_after_the_last_field() {
    let wire = format!("0100{}000042EXTRA", bits(&[11]));
    assert_eq!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::TrailingBytes(5)
    );
}

#[test]
fn a_field_body_that_stops_one_byte_short() {
    // DE 11 is n6, five digits supplied.
    let wire = format!("0100{}00004", bits(&[11]));
    assert!(matches!(
        Message::decode(wire.as_bytes(), &spec()).unwrap_err(),
        CodecError::LengthPrefixExceedsBuffer { de: 11, .. }
    ));
}

#[test]
fn a_huge_declared_length_allocates_nothing() {
    // Every variable field in the spec, each claiming its maximum with an empty
    // body. If any of these allocated first and checked later we would notice.
    for de in [2u8, 54, 55] {
        let max = spec().require(de).unwrap().size;
        let digits = spec().require(de).unwrap().length.prefix_digits();
        let prefix = format!("{max:0digits$}");
        let wire = format!("0100{}{prefix}", bits(&[de]));
        let err = Message::decode(wire.as_bytes(), &spec()).unwrap_err();
        assert!(
            matches!(err, CodecError::LengthPrefixExceedsBuffer { .. }),
            "DE {de}: {err:?}"
        );
    }
}

#[test]
fn every_single_byte_prefix_of_a_valid_message_is_rejected_cleanly() {
    let s = spec();
    // Includes DE 90 so the secondary bitmap is in the cut range too.
    let mut m = Message::new(iso8583::Mti::AUTH_REQUEST);
    m.set(2, iso8583::FieldValue::text("4111111111111111"))
        .unwrap();
    m.set(4, iso8583::FieldValue::text("000000001234")).unwrap();
    m.set(11, iso8583::FieldValue::text("000042")).unwrap();
    m.set(90, iso8583::FieldValue::text("0".repeat(42)))
        .unwrap();
    let wire = m.encode(&s).unwrap();

    for cut in 0..wire.len() {
        let partial = wire.get(..cut).unwrap();
        assert!(
            Message::decode(partial, &s).is_err(),
            "prefix of {cut} bytes decoded when it should not"
        );
    }
    assert!(
        Message::decode(&wire, &s).is_ok(),
        "the full message is valid"
    );
}
