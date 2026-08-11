//! DE 2 and DE 52 must not reach a log. Spec section 9.1 makes this not optional,
//! so it gets a test that goes through a real tracing subscriber rather than only
//! checking the Debug impl in isolation.

#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

use iso8583::{FieldValue, Message, Mti, Spec};
use std::io;
use std::sync::{Arc, Mutex};
use tracing_subscriber::fmt::MakeWriter;

const TEST_PAN: &str = "4111111111111111";
const PIN_BLOCK: [u8; 8] = [0xde, 0xad, 0xbe, 0xef, 0x01, 0x02, 0x03, 0x04];

fn spec() -> Spec {
    Spec::load(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../config/spec-ascii.toml"
    ))
    .unwrap()
}

fn auth_with_secrets() -> Message {
    let mut m = Message::new(Mti::AUTH_REQUEST);
    m.set(2, FieldValue::text(TEST_PAN)).unwrap();
    m.set(3, FieldValue::text("000000")).unwrap();
    m.set(4, FieldValue::text("000000001234")).unwrap();
    m.set(11, FieldValue::text("000042")).unwrap();
    m.set(37, FieldValue::text("RRN000000042")).unwrap();
    m.set(52, FieldValue::binary(PIN_BLOCK.to_vec())).unwrap();
    m
}

#[derive(Clone, Default)]
struct Capture(Arc<Mutex<Vec<u8>>>);

impl Capture {
    fn contents(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap_or_else(|e| e.into_inner())).into_owned()
    }
}

impl io::Write for Capture {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for Capture {
    type Writer = Capture;
    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

#[test]
fn debug_hides_the_pan_and_the_pin_block() {
    let shown = format!("{:?}", auth_with_secrets());
    assert!(!shown.contains(TEST_PAN), "PAN leaked: {shown}");
    assert!(!shown.contains("4111"), "PAN prefix leaked: {shown}");
    assert!(!shown.contains("DEADBEEF"), "PIN block leaked: {shown}");
    assert!(!shown.contains("deadbeef"), "PIN block leaked: {shown}");
    assert!(shown.contains("[REDACTED]"), "no redaction marker: {shown}");
    // Everything else still prints, otherwise the log is useless.
    assert!(shown.contains("RRN000000042"), "{shown}");
    assert!(shown.contains("0100"), "{shown}");
}

#[test]
fn display_hides_them_too() {
    let shown = auth_with_secrets().to_string();
    assert!(!shown.contains(TEST_PAN), "{shown}");
    assert!(!shown.contains("DEADBEEF"), "{shown}");
    assert!(shown.contains("2=[REDACTED]"), "{shown}");
    assert!(shown.contains("52=[REDACTED]"), "{shown}");
}

#[test]
fn nothing_leaks_through_a_real_tracing_subscriber() {
    let sink = Capture::default();
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(sink.clone())
        .with_max_level(tracing::Level::TRACE)
        .finish();

    tracing::subscriber::with_default(subscriber, || {
        let m = auth_with_secrets();
        // Both of the shapes a careless caller would reach for.
        tracing::info!(message = ?m, "decoded");
        tracing::info!(message = %m, "decoded");
    });

    let logged = sink.contents();
    assert!(!logged.is_empty(), "subscriber captured nothing");
    assert!(!logged.contains(TEST_PAN), "PAN in log: {logged}");
    assert!(!logged.contains("4111"), "PAN prefix in log: {logged}");
    assert!(!logged.contains("DEADBEEF"), "PIN in log: {logged}");
    assert!(logged.contains("REDACTED"), "{logged}");
}

#[test]
fn the_encoded_wire_still_carries_the_real_values() {
    // Redaction is a printing concern. The message we send has to be correct,
    // otherwise we would be silently breaking the protocol to protect a log.
    let wire = auth_with_secrets().encode(&spec()).unwrap();
    let text = String::from_utf8_lossy(&wire);
    assert!(text.contains(TEST_PAN), "PAN must be on the wire");
    assert!(text.contains("DEADBEEF"), "PIN block must be on the wire");

    let back = Message::decode(&wire, &spec()).unwrap();
    assert_eq!(back.text(2), Some(TEST_PAN));
    assert_eq!(
        back.get(52).and_then(|v| v.as_binary()).map(|b| b.to_vec()),
        Some(PIN_BLOCK.to_vec())
    );
}

#[test]
fn error_messages_never_quote_field_contents() {
    // A parse error on DE 2 must not echo the partial PAN back into the log.
    let s = spec();
    // LLVAR prefix says 16 digits, gives a PAN with a letter in it.
    let wire = format!("0100{}16411111111111111X", {
        let mut b = iso8583::Bitmap::new();
        b.set(2).unwrap();
        b.to_hex()
    });
    let err = Message::decode(wire.as_bytes(), &s).unwrap_err();
    let text = err.to_string();
    assert!(!text.contains("4111"), "error leaked the PAN: {text}");
    assert!(text.contains("DE 2"), "error should name the field: {text}");
}
