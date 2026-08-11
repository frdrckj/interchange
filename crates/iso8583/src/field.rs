use crate::spec::is_redacted;
use bytes::Bytes;
use std::fmt;

/// A data element's value.
///
/// Two variants rather than one per format: numeric and alphanumeric differ only
/// in how the packager pads them, and the spec already says which is which.
/// Keeping that knowledge in one place means a field cannot disagree with its
/// own definition.
#[derive(Clone, PartialEq, Eq)]
pub enum FieldValue {
    Text(String),
    Binary(Bytes),
}

impl FieldValue {
    pub fn text(s: impl Into<String>) -> Self {
        FieldValue::Text(s.into())
    }

    pub fn binary(b: impl Into<Bytes>) -> Self {
        FieldValue::Binary(b.into())
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            FieldValue::Text(s) => Some(s),
            FieldValue::Binary(_) => None,
        }
    }

    pub fn as_binary(&self) -> Option<&Bytes> {
        match self {
            FieldValue::Binary(b) => Some(b),
            FieldValue::Text(_) => None,
        }
    }

    /// Units as the spec counts them: characters for text, bytes for binary.
    pub fn len(&self) -> usize {
        match self {
            FieldValue::Text(s) => s.len(),
            FieldValue::Binary(b) => b.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Debug on a bare value has no idea which data element it belongs to, so it
/// cannot decide whether to redact. Print the shape only and let the callers
/// that do know the DE number use `render`.
impl fmt::Debug for FieldValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FieldValue::Text(s) => write!(f, "Text({} chars)", s.len()),
            FieldValue::Binary(b) => write!(f, "Binary({} bytes)", b.len()),
        }
    }
}

pub const REDACTION: &str = "[REDACTED]";

/// How a value prints when the data element is known. This is the only path
/// that ever produces field contents for human eyes.
pub fn render(de: u8, value: &FieldValue) -> String {
    if is_redacted(de) {
        return REDACTION.to_string();
    }
    match value {
        FieldValue::Text(s) => s.clone(),
        FieldValue::Binary(b) => hex_upper(b),
    }
}

pub fn hex_upper(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        // Two hex digits per byte, written straight rather than via format! in a
        // loop because this runs on the auth path.
        s.push(nibble(b >> 4));
        s.push(nibble(b & 0x0f));
    }
    s
}

fn nibble(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + n - 10) as char,
        _ => '0',
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn redacted_fields_never_render_their_contents() {
        let pan = FieldValue::text("4111111111111111");
        assert_eq!(render(2, &pan), REDACTION);

        let pin = FieldValue::binary(vec![0xde, 0xad, 0xbe, 0xef, 0, 0, 0, 0]);
        assert_eq!(render(52, &pin), REDACTION);
    }

    #[test]
    fn ordinary_fields_render_normally() {
        assert_eq!(
            render(37, &FieldValue::text("RRN000000001")),
            "RRN000000001"
        );
        assert_eq!(render(55, &FieldValue::binary(vec![0x9f, 0x02])), "9F02");
    }

    #[test]
    fn debug_on_a_bare_value_shows_no_content() {
        let pan = FieldValue::text("4111111111111111");
        let shown = format!("{pan:?}");
        assert!(!shown.contains("4111"), "{shown}");
        assert_eq!(shown, "Text(16 chars)");
    }

    #[test]
    fn hex_is_uppercase_and_zero_padded() {
        assert_eq!(hex_upper(&[0x00, 0x0f, 0xa0, 0xff]), "000FA0FF");
        assert_eq!(hex_upper(&[]), "");
    }
}
