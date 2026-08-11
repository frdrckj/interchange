//! Fixed wire samples with their expected parse.
//!
//! The bytes in tests/golden were produced by a separate implementation written
//! straight from the spec, not by this codec, so a match is evidence rather than
//! a tautology. Each fixture is checked both ways: bytes parse to the expected
//! fields, and those fields encode back to the identical bytes.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use iso8583::spec::Format;
use iso8583::{Bitmap, FieldValue, Message, Mti, Spec};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(serde::Deserialize)]
struct Fixture {
    name: String,
    note: String,
    mti: String,
    bitmap: String,
    fields: BTreeMap<String, String>,
    wire: String,
}

fn spec() -> Spec {
    Spec::load(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/spec-ascii.toml"
    ))
    .unwrap()
}

fn load_all() -> Vec<Fixture> {
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden"));
    let mut out = Vec::new();
    let mut paths: Vec<_> = std::fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("{}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    for p in paths {
        let raw = std::fs::read_to_string(&p).unwrap();
        out.push(serde_json::from_str(&raw).unwrap_or_else(|e| panic!("{}: {e}", p.display())));
    }
    out
}

fn hex_to_bytes(s: &str) -> Vec<u8> {
    s.as_bytes()
        .chunks(2)
        .map(|pair| {
            let hi = (pair[0] as char).to_digit(16).unwrap();
            let lo = (pair[1] as char).to_digit(16).unwrap();
            ((hi << 4) | lo) as u8
        })
        .collect()
}

/// Rebuild the message the fixture describes, without going through the decoder.
fn expected_message(f: &Fixture, s: &Spec) -> Message {
    let mut m = Message::new(Mti::parse(f.mti.as_bytes()).unwrap());
    for (de, value) in &f.fields {
        let de: u8 = de.parse().unwrap();
        let def = s.require(de).unwrap();
        let v = if def.format == Format::B {
            FieldValue::binary(hex_to_bytes(value))
        } else {
            // Fixed text fields sit on the wire padded, so the expected value is
            // the padded form.
            FieldValue::text(pad(value, def))
        };
        m.set(de, v).unwrap();
    }
    m
}

fn pad(value: &str, def: &iso8583::FieldDef) -> String {
    if def.length != iso8583::LengthRule::Fixed || value.len() >= def.size {
        return value.to_string();
    }
    match def.format {
        Format::N => format!("{}{}", "0".repeat(def.size - value.len()), value),
        _ => format!("{}{}", value, " ".repeat(def.size - value.len())),
    }
}

#[test]
fn we_have_at_least_ten_fixtures() {
    assert!(load_all().len() >= 10, "spec asks for at least ten");
}

#[test]
fn every_fixture_decodes_to_its_expected_fields() {
    let s = spec();
    for f in load_all() {
        let decoded =
            Message::decode(f.wire.as_bytes(), &s).unwrap_or_else(|e| panic!("{}: {e}", f.name));
        let expected = expected_message(&f, &s);
        assert_eq!(decoded, expected, "{} ({})", f.name, f.note);
    }
}

#[test]
fn every_fixture_encodes_back_to_the_identical_bytes() {
    let s = spec();
    for f in load_all() {
        let wire = expected_message(&f, &s)
            .encode(&s)
            .unwrap_or_else(|e| panic!("{}: {e}", f.name));
        assert_eq!(
            String::from_utf8_lossy(&wire),
            f.wire,
            "{} ({})",
            f.name,
            f.note
        );
    }
}

#[test]
fn the_bitmap_on_the_wire_matches_the_fixture() {
    let s = spec();
    for f in load_all() {
        let m = Message::decode(f.wire.as_bytes(), &s).unwrap();
        assert_eq!(m.bitmap().to_hex(), f.bitmap, "{}", f.name);
        // And the fixture's own bytes carry it in the right place.
        assert!(
            f.wire.starts_with(&format!("{}{}", f.mti, f.bitmap)),
            "{}",
            f.name
        );
    }
}

#[test]
fn reversals_are_the_secondary_bitmap_case() {
    // DE 90 is the only in-scope field above 64, so every fixture carrying it
    // must use two bitmaps and every fixture without it must use one.
    let s = spec();
    for f in load_all() {
        let has_de90 = f.fields.contains_key("90");
        let m = Message::decode(f.wire.as_bytes(), &s).unwrap();
        let hex = m.bitmap().to_hex();
        if has_de90 {
            assert_eq!(hex.len(), 32, "{} should have two bitmaps", f.name);
            assert!(
                hex.starts_with('8')
                    || hex.starts_with('9')
                    || hex.starts_with('A')
                    || hex.starts_with('B')
                    || hex.starts_with('C')
                    || hex.starts_with('D')
                    || hex.starts_with('E')
                    || hex.starts_with('F'),
                "{}: bit 1 must be set, got {hex}",
                f.name
            );
        } else {
            assert_eq!(hex.len(), 16, "{} should have one bitmap", f.name);
        }
    }
}

#[test]
fn a_high_bit_the_spec_does_not_declare_is_rejected() {
    // Same shape as a reversal, but claiming DE 91, which is not in section 4.3.
    let s = spec();
    let mut bits = Bitmap::new();
    bits.set(11).unwrap();
    bits.set(91).unwrap();
    let wire = format!("0400{}000047{}", bits.to_hex(), "0".repeat(42));
    assert_eq!(
        Message::decode(wire.as_bytes(), &s).unwrap_err(),
        iso8583::CodecError::UnknownField(91)
    );
}

#[test]
fn no_fixture_carries_a_pan_outside_the_test_set() {
    // A guard against a realistic looking number sneaking into the repo.
    const ALLOWED: [&str; 3] = ["4111111111111111", "5555555555554444", "378282246310005"];
    for f in load_all() {
        if let Some(pan) = f.fields.get("2") {
            assert!(ALLOWED.contains(&pan.as_str()), "{}: {pan}", f.name);
        }
    }
}
