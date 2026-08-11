//! Turning a message into something the wire pane can draw.
//!
//! Redaction happens here, before the event leaves the process. The browser is
//! never sent a full card number or a PIN block, not even in a demo with
//! published test cards, because "it is only test data" is how the habit of
//! sending it forms.

use crate::demo::events::{IsoMessage, WireSegment};
use iso8583::trace::{format_label, SegmentKind};
use iso8583::{Currencies, Message, Mti, Spec};

/// The bullet the display form uses for a masked digit.
const BULLET: char = '\u{2022}';

/// Data elements whose contents never leave the process.
pub const REDACTED: [u8; 2] = [2, 52];

/// Build the whole payload for an `iso.rx` or `iso.tx` event.
///
/// `direction` is "rx" for something the acquirer sent and "tx" for something
/// the switch sent.
pub fn describe(
    m: &Message,
    spec: &Spec,
    currencies: &Currencies,
    direction: &str,
) -> Result<IsoMessage, iso8583::CodecError> {
    let (body, trace) = m.encode_traced(spec)?;

    // The explainer shows the message as it appeared on the link, so the two
    // byte framing header goes in front. The codec never sees it.
    let header_len = 2usize;
    let framed_len = header_len + body.len();
    let mut framed = Vec::with_capacity(framed_len);
    let len_be = u16::try_from(body.len()).unwrap_or(u16::MAX).to_be_bytes();
    framed.extend_from_slice(&len_be);
    framed.extend_from_slice(&body);

    let trace = trace.with_length_header(header_len);

    let mut segments = Vec::with_capacity(trace.segments.len());
    for s in &trace.segments {
        let raw_bytes = framed
            .get(s.offset..s.offset.saturating_add(s.length))
            .unwrap_or(&[]);

        let seg = match s.kind {
            SegmentKind::LengthHeader => WireSegment {
                kind: s.kind.as_str().into(),
                de: None,
                offset: s.offset,
                length: s.length,
                hex: hex_lower(raw_bytes),
                label: "Length header".into(),
                format: None,
                raw: None,
                decoded: Some(format!("{} bytes", body.len())),
                bits_set: None,
            },
            SegmentKind::Mti => WireSegment {
                kind: s.kind.as_str().into(),
                de: None,
                offset: s.offset,
                length: s.length,
                hex: hex_lower(raw_bytes),
                label: "MTI".into(),
                format: None,
                raw: Some(String::from_utf8_lossy(raw_bytes).into_owned()),
                decoded: Some(format!("{} {}", m.mti(), mti_label(m.mti()))),
                bits_set: None,
            },
            SegmentKind::PrimaryBitmap | SegmentKind::SecondaryBitmap => {
                let all: Vec<u8> = m.bitmap().iter().collect();
                let in_range: Vec<u8> = if s.kind == SegmentKind::PrimaryBitmap {
                    all.iter().copied().filter(|d| *d <= 64).collect()
                } else {
                    all.iter().copied().filter(|d| *d > 64).collect()
                };
                let label = if s.kind == SegmentKind::PrimaryBitmap {
                    "Primary bitmap"
                } else {
                    "Secondary bitmap"
                };
                WireSegment {
                    kind: s.kind.as_str().into(),
                    de: None,
                    offset: s.offset,
                    length: s.length,
                    hex: hex_lower(raw_bytes),
                    label: label.into(),
                    format: None,
                    raw: Some(String::from_utf8_lossy(raw_bytes).into_owned()),
                    decoded: Some(if in_range.is_empty() {
                        "no fields".into()
                    } else {
                        format!(
                            "DE {}",
                            in_range
                                .iter()
                                .map(|d| d.to_string())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }),
                    bits_set: Some(in_range),
                }
            }
            SegmentKind::Field => {
                let de = s.de.unwrap_or(0);
                let def = spec.require(de)?;
                let redacted = REDACTED.contains(&de);

                let (hex, raw, decoded) = if redacted {
                    let masked = mask_bytes(de, raw_bytes, def.length.prefix_digits());
                    let display = match de {
                        2 => mask_pan(m.text(2).unwrap_or_default()),
                        _ => "[redacted]".to_string(),
                    };
                    (
                        hex_lower(&masked),
                        Some(String::from_utf8_lossy(&masked).into_owned()),
                        Some(display),
                    )
                } else {
                    (
                        hex_lower(raw_bytes),
                        Some(String::from_utf8_lossy(raw_bytes).into_owned()),
                        Some(decode_for_display(m, de, currencies)),
                    )
                };

                WireSegment {
                    kind: s.kind.as_str().into(),
                    de: Some(de),
                    offset: s.offset,
                    length: s.length,
                    hex,
                    label: pretty_name(&def.name),
                    format: Some(format_label(def)),
                    raw,
                    decoded,
                    bits_set: None,
                }
            }
        };
        segments.push(seg);
    }

    // The full message hex is assembled from the segments so it cannot disagree
    // with them. Building it from `framed` would let an unmasked byte through if
    // a segment were ever missed.
    let hex: String = segments.iter().map(|s| s.hex.as_str()).collect();

    Ok(IsoMessage {
        direction: direction.to_string(),
        mti: m.mti().to_string(),
        mti_label: mti_label(m.mti()).to_string(),
        byte_length: framed_len,
        hex,
        redacted: REDACTED
            .iter()
            .copied()
            .filter(|de| m.get(*de).is_some())
            .collect(),
        segments,
    })
}

/// Replace a redacted field's bytes, keeping any length prefix intact so the
/// segment still parses as the shape it claims to be.
fn mask_bytes(de: u8, bytes: &[u8], prefix_digits: usize) -> Vec<u8> {
    let mut out = bytes.to_vec();
    let body = prefix_digits.min(out.len());
    match de {
        // Keep the first six and last four digits, the standard masking a
        // receipt uses. Everything between becomes a dot.
        2 => {
            let len = out.len();
            let keep_head = body + 6;
            let keep_tail = 4;
            for i in 0..len {
                if i >= keep_head && i + keep_tail < len {
                    if let Some(b) = out.get_mut(i) {
                        *b = b'.';
                    }
                }
            }
        }
        // A PIN block has no part worth showing.
        _ => {
            for b in out.iter_mut().skip(body) {
                *b = b'.';
            }
        }
    }
    out
}

/// The display form of a card number: first six, last four, bullets between.
pub fn mask_pan(pan: &str) -> String {
    let n = pan.chars().count();
    if n <= 10 {
        return BULLET.to_string().repeat(n);
    }
    pan.chars()
        .enumerate()
        .map(|(i, c)| if i < 6 || i >= n - 4 { c } else { BULLET })
        .collect()
}

fn decode_for_display(m: &Message, de: u8, currencies: &Currencies) -> String {
    let raw = m.text(de).unwrap_or_default();
    match de {
        // Amounts read as money, using the exponent of the message's own
        // currency rather than a guess.
        4 | 6 => {
            let cur: u16 = m.text(49).and_then(|c| c.parse().ok()).unwrap_or(840);
            let minor: u64 = raw.parse().unwrap_or(0);
            match currencies.to_display(cur, minor) {
                Some(v) => format!("{v} {}", currencies.alpha(cur).unwrap_or("")),
                None => format!("{minor} minor units"),
            }
        }
        3 => format!("{raw} ({})", processing_label(raw)),
        14 => format!("{raw} (YYMM)"),
        18 => format!("{raw} ({})", mcc_label(raw.parse().unwrap_or(0))),
        22 => format!("{raw} ({})", pos_entry_label(raw)),
        39 => format!("{raw} ({})", response_label(raw)),
        49 | 51 => {
            let c: u16 = raw.parse().unwrap_or(0);
            format!("{raw} ({})", currencies.alpha(c).unwrap_or("unknown"))
        }
        7 => format!("{raw} (MMDDhhmmss UTC)"),
        90 => "original data elements".into(),
        _ => raw.to_string(),
    }
}

pub fn mti_label(m: Mti) -> &'static str {
    match m {
        Mti::AUTH_REQUEST => "Authorization request",
        Mti::AUTH_RESPONSE => "Authorization response",
        Mti::AUTH_ADVICE => "Authorization advice",
        Mti::AUTH_ADVICE_RESPONSE => "Authorization advice response",
        Mti::FINANCIAL_REQUEST => "Financial request",
        Mti::FINANCIAL_RESPONSE => "Financial response",
        Mti::PRESENTMENT => "Presentment",
        Mti::PRESENTMENT_RESPONSE => "Presentment response",
        Mti::REVERSAL_REQUEST => "Reversal request",
        Mti::REVERSAL_RESPONSE => "Reversal response",
        Mti::REVERSAL_ADVICE => "Reversal advice",
        Mti::REVERSAL_ADVICE_RESPONSE => "Reversal advice response",
        Mti::NETWORK_REQUEST => "Network management request",
        Mti::NETWORK_RESPONSE => "Network management response",
        _ => "Unknown",
    }
}

pub fn response_label(code: &str) -> &'static str {
    match code {
        "00" => "Approved",
        "05" => "Do not honor",
        "12" => "Invalid transaction",
        "13" => "Invalid amount",
        "14" => "Invalid card number",
        "51" => "Insufficient funds",
        "54" => "Expired card",
        "57" => "Not permitted to cardholder",
        "61" => "Exceeds withdrawal limit",
        "91" => "Issuer or switch inoperative",
        "96" => "System malfunction",
        _ => "Unknown",
    }
}

pub fn mcc_label(mcc: u16) -> &'static str {
    match mcc {
        5812 => "Eating places, restaurants",
        5813 => "Drinking places",
        5814 => "Fast food restaurants",
        5541 => "Service stations",
        5542 => "Automated fuel dispensers",
        7011 => "Lodging, hotels",
        7512 => "Automobile rental",
        7995 => "Gambling",
        6011 => "Cash disbursement",
        0 => "Not supplied",
        _ => "Other",
    }
}

fn processing_label(code: &str) -> &'static str {
    match code.get(..2) {
        Some("00") => "purchase",
        Some("01") => "cash withdrawal",
        Some("20") => "refund",
        _ => "unsupported",
    }
}

fn pos_entry_label(code: &str) -> &'static str {
    match code {
        "051" => "chip",
        "071" => "contactless",
        "011" => "manual",
        "021" => "magnetic stripe",
        _ => "other",
    }
}

/// `card_acceptor_terminal_id` reads better as `Card acceptor terminal id`.
fn pretty_name(snake: &str) -> String {
    let mut out = String::with_capacity(snake.len());
    for (i, part) in snake.split('_').enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let mut chars = part.chars();
        match chars.next() {
            Some(c) if i == 0 => {
                out.extend(c.to_uppercase());
                out.push_str(chars.as_str());
            }
            Some(c) => {
                out.push(c);
                out.push_str(chars.as_str());
            }
            None => {}
        }
    }
    out
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(nibble(b >> 4));
        s.push(nibble(b & 0x0f));
    }
    s
}

fn nibble(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'a' + n - 10) as char,
        _ => '0',
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use iso8583::FieldValue;

    const PAN: &str = "4111111111111111";

    fn spec() -> Spec {
        Spec::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/spec-ascii.toml"
        ))
        .unwrap()
    }

    fn currencies() -> Currencies {
        Currencies::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/currencies.toml"
        ))
        .unwrap()
    }

    fn auth() -> Message {
        let mut m = Message::new(Mti::AUTH_REQUEST);
        m.set(2, FieldValue::text(PAN)).unwrap();
        m.set(3, FieldValue::text("000000")).unwrap();
        m.set(4, FieldValue::text("000000004500")).unwrap();
        m.set(7, FieldValue::text("0811120000")).unwrap();
        m.set(11, FieldValue::text("000042")).unwrap();
        m.set(18, FieldValue::text("5812")).unwrap();
        m.set(22, FieldValue::text("051")).unwrap();
        m.set(37, FieldValue::text("000000000042")).unwrap();
        m.set(49, FieldValue::text("840")).unwrap();
        m.set(
            52,
            FieldValue::binary(vec![0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4]),
        )
        .unwrap();
        m
    }

    #[test]
    fn no_part_of_a_card_number_reaches_the_payload() {
        // Section 2.3 and the acceptance criteria. Asserted against the real
        // test PAN constants rather than a lookalike.
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let json = serde_json::to_string(&e).unwrap();

        for pan in crate::token::TEST_PANS {
            assert!(!json.contains(pan), "{pan} appears in the payload");
            let pan_hex = hex_lower(pan.as_bytes());
            assert!(!json.contains(&pan_hex), "{pan} appears as hex");
        }
        // And the middle of the number specifically.
        assert!(!json.contains("11111111111"), "{json}");
    }

    #[test]
    fn a_pin_block_is_gone_entirely() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let json = serde_json::to_string(&e).unwrap();
        assert!(!json.to_lowercase().contains("deadbeef"), "{json}");

        let pin = e.segments.iter().find(|s| s.de == Some(52)).unwrap();
        assert_eq!(pin.decoded.as_deref(), Some("[redacted]"));
        assert!(pin.hex.chars().all(|c| c == '2' || c == 'e'), "{}", pin.hex);
    }

    #[test]
    fn the_card_number_keeps_its_first_six_and_last_four() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let pan = e.segments.iter().find(|s| s.de == Some(2)).unwrap();
        assert_eq!(
            pan.decoded.as_deref(),
            Some("411111\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}1111")
        );
        // The length prefix survives, so the segment still reads as an LLVAR.
        assert!(
            pan.raw.as_deref().unwrap_or_default().starts_with("16"),
            "{:?}",
            pan.raw
        );
        assert!(pan.raw.as_deref().unwrap_or_default().ends_with("1111"));
        assert!(pan.raw.as_deref().unwrap_or_default().contains('.'));
    }

    #[test]
    fn the_redacted_list_names_only_fields_that_are_present() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        assert_eq!(e.redacted, vec![2, 52]);

        let mut no_pin = auth();
        no_pin.remove(52);
        let e = describe(&no_pin, &spec(), &currencies(), "rx").unwrap();
        assert_eq!(e.redacted, vec![2]);
    }

    #[test]
    fn segments_are_contiguous_and_cover_the_framed_message() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let mut at = 0usize;
        for s in &e.segments {
            assert_eq!(s.offset, at, "gap or overlap before {}", s.label);
            assert_eq!(s.hex.len(), s.length * 2, "hex length for {}", s.label);
            at += s.length;
        }
        assert_eq!(at, e.byte_length);
        assert_eq!(e.hex.len(), e.byte_length * 2);
    }

    #[test]
    fn the_first_segment_is_the_framing_header() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let h = &e.segments[0];
        assert_eq!(h.kind, "length_header");
        assert_eq!(h.length, 2);
        assert_eq!(h.offset, 0);
        assert_eq!(e.segments[1].kind, "mti");
        assert_eq!(e.segments[1].offset, 2);
    }

    #[test]
    fn the_bitmap_says_which_fields_it_claims() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let bm = e
            .segments
            .iter()
            .find(|s| s.kind == "primary_bitmap")
            .unwrap();
        let bits = bm.bits_set.clone().unwrap();
        assert_eq!(bits, vec![2, 3, 4, 7, 11, 18, 22, 37, 49, 52]);
        assert!(
            bm.decoded
                .as_deref()
                .unwrap_or_default()
                .contains("DE 2, 3"),
            "{bm:?}"
        );
    }

    #[test]
    fn a_reversal_splits_its_bits_across_the_two_bitmaps() {
        let mut m = Message::new(Mti::REVERSAL_ADVICE);
        m.set(11, FieldValue::text("000900")).unwrap();
        m.set(90, FieldValue::text("0".repeat(42))).unwrap();
        let e = describe(&m, &spec(), &currencies(), "tx").unwrap();

        let primary = e
            .segments
            .iter()
            .find(|s| s.kind == "primary_bitmap")
            .unwrap();
        let secondary = e
            .segments
            .iter()
            .find(|s| s.kind == "secondary_bitmap")
            .unwrap();
        assert_eq!(primary.bits_set.clone().unwrap(), vec![11]);
        assert_eq!(secondary.bits_set.clone().unwrap(), vec![90]);
    }

    #[test]
    fn amounts_read_as_money_using_the_messages_own_currency() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let amt = e.segments.iter().find(|s| s.de == Some(4)).unwrap();
        assert_eq!(amt.decoded.as_deref(), Some("45.00 USD"));
        assert_eq!(amt.format.as_deref(), Some("n12"));

        // Yen has no minor unit, so the same digits are a hundred times more.
        let mut yen = auth();
        yen.set(49, FieldValue::text("392")).unwrap();
        let e = describe(&yen, &spec(), &currencies(), "rx").unwrap();
        let amt = e.segments.iter().find(|s| s.de == Some(4)).unwrap();
        assert_eq!(amt.decoded.as_deref(), Some("4500 JPY"));
    }

    #[test]
    fn fields_carry_their_format_so_the_pane_can_show_it() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let pan = e.segments.iter().find(|s| s.de == Some(2)).unwrap();
        assert_eq!(pan.format.as_deref(), Some("LLVAR n..19"));
        let pin = e.segments.iter().find(|s| s.de == Some(52)).unwrap();
        assert_eq!(pin.format.as_deref(), Some("b8"));
    }

    #[test]
    fn labels_are_readable_rather_than_snake_case() {
        let e = describe(&auth(), &spec(), &currencies(), "rx").unwrap();
        let pan = e.segments.iter().find(|s| s.de == Some(2)).unwrap();
        assert_eq!(pan.label, "Primary account number");
    }

    #[test]
    fn masking_a_short_number_does_not_reveal_it() {
        assert_eq!(mask_pan("1234567890"), "\u{2022}".repeat(10));
        assert_eq!(
            mask_pan("378282246310005"),
            "378282\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}0005"
        );
    }
}
