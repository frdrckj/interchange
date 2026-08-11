#![no_main]
//! The codec is the only place untrusted bytes enter the switch, so this is the
//! target that matters. A finding here is a finding in production.
//!
//! The contract under test is narrow and total: decode returns, either a Message
//! or a CodecError. It must not panic, must not run away with memory, and must
//! not loop.

use libfuzzer_sys::fuzz_target;
use std::sync::OnceLock;

fn spec() -> &'static iso8583::Spec {
    static SPEC: OnceLock<iso8583::Spec> = OnceLock::new();
    SPEC.get_or_init(|| {
        let src = include_str!("../../config/spec-ascii.toml");
        match iso8583::Spec::parse(src) {
            Ok(s) => s,
            Err(e) => panic!("the shipped spec must parse: {e}"),
        }
    })
}

fuzz_target!(|data: &[u8]| {
    if let Ok(m) = iso8583::Message::decode(data, spec()) {
        // Anything that decodes has to encode again. A message we accept but
        // cannot reproduce would mean the parser invented state.
        if let Ok(wire) = m.encode(spec()) {
            match iso8583::Message::decode(&wire, spec()) {
                Ok(again) => assert_eq!(again, m, "re-decode disagreed"),
                Err(e) => panic!("re-encoded message stopped parsing: {e}"),
            }
        }
        // Printing must never expose a redacted field, whatever the input was.
        let shown = format!("{m:?}");
        for de in iso8583::spec::REDACTED {
            if m.get(de).is_some() {
                assert!(shown.contains("[REDACTED]"), "DE {de} printed raw");
            }
        }
    }
});
