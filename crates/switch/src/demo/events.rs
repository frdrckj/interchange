//! The event schema from Phase 9 section 4.
//!
//! This is a contract in three directions: switch to browser, recorder to
//! fixture, fixture to replay player. Changing a field name here breaks all
//! three at once, which is why the shapes are spelled out as types rather than
//! assembled ad hoc with serde_json::json!.
//!
//! Two encoding rules are load bearing and easy to get wrong:
//!
//! Amounts are decimal strings in minor units, never JSON numbers. A uint256
//! does not fit a JavaScript Number, and even 4500 as a float is a bug waiting
//! for a bigger number. Every field carrying one ends in `_minor`.
//!
//! Currency is the ISO 4217 integer and always travels with its exponent. The
//! browser formats; it never assumes a divisor. Section 4.6 of the main spec
//! exists because that assumption is the classic way to be wrong by a hundred.

use serde::{Deserialize, Serialize};

/// Wraps every event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope {
    /// Monotonic and gapless from zero. A gap means events were dropped and the
    /// UI says so rather than rendering a state it cannot justify.
    pub seq: u64,
    /// Milliseconds since the session started. Non decreasing.
    pub t_ms: u64,
    /// ISO 8601 UTC. Display only.
    pub wall: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub payload: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChainInfo {
    pub chain_id: u64,
    pub block: u64,
    pub vault: String,
    pub delegate: String,
    pub settlement_recipient: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountView {
    pub id: String,
    pub address: String,
    /// Already masked. A full card number never reaches this struct.
    pub pan_masked: String,
    pub balance_minor: String,
    pub held_minor: String,
    pub available_minor: String,
    pub currency: u16,
    pub currency_exponent: u8,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionHello {
    /// "live" or "replay".
    pub mode: String,
    pub scenario: String,
    pub spec_version: String,
    pub chain: ChainInfo,
    pub accounts: Vec<AccountView>,
}

/// One run of bytes, ready for the wire pane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WireSegment {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub de: Option<u8>,
    pub offset: usize,
    pub length: usize,
    /// Lowercase hex of these bytes. Masked already, for a redacted field.
    pub hex: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoded: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bits_set: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IsoMessage {
    /// "rx" or "tx".
    pub direction: String,
    pub mti: String,
    pub mti_label: String,
    pub byte_length: usize,
    /// The whole message, length header included, lowercase, no separators.
    pub hex: String,
    /// Which data elements were masked before this left the process.
    pub redacted: Vec<u8>,
    pub segments: Vec<WireSegment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub name: String,
    pub passed: bool,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AuthDecision {
    pub auth_id: String,
    pub rrn: String,
    pub stan: String,
    pub account_id: String,
    /// "approve" or "decline".
    pub outcome: String,
    pub response_code: String,
    pub response_label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_code: Option<String>,
    pub amount_minor: String,
    pub currency: u16,
    pub currency_exponent: u8,
    pub mcc: u16,
    pub mcc_label: String,
    pub decision_us: u64,
    pub balance_cache_age_blocks: u64,
    /// The risk engine made legible. On a decline exactly one of these failed,
    /// and it is the one that produced the response code.
    pub checks: Vec<Check>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChainSubmitted {
    pub auth_id: String,
    pub call: String,
    pub tx_hash: Option<String>,
    pub nonce: Option<u64>,
    pub args: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChainLog {
    pub name: String,
    pub args: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChainConfirmed {
    pub auth_id: String,
    pub call: String,
    pub tx_hash: String,
    pub block: u64,
    pub gas_used: Option<u64>,
    /// Submission to confirmation, measured. Never synthesised: this number is
    /// the one the timeline shows and the whole point of the page.
    pub latency_ms: u64,
    pub logs: Vec<ChainLog>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChainFailed {
    pub auth_id: String,
    pub call: String,
    pub tx_hash: Option<String>,
    /// "reverted", "timeout", "nonce_gap" or "rpc_error".
    pub reason: String,
    pub revert_data: Option<String>,
    pub revert_label: Option<String>,
    pub retryable: bool,
    pub attempt: u32,
    pub max_attempts: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultAccount {
    pub id: String,
    pub balance_minor: String,
    pub held_minor: String,
    pub available_minor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VaultState {
    pub block: u64,
    pub accounts: Vec<VaultAccount>,
    pub settlement_recipient_minor: String,
    pub total_held_minor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HoldState {
    pub auth_id: String,
    /// active, captured, released, expired or exposed.
    pub status: String,
    pub amount_minor: String,
    pub captured_total_minor: String,
    pub expiry: i64,
    pub mcc: u16,
    pub tolerance_bps: u16,
    pub max_capturable_minor: String,
}

/// The B08 case, and the reason this page exists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExposureRaised {
    pub auth_id: String,
    pub amount_minor: String,
    pub currency: u16,
    pub currency_exponent: u8,
    pub cause: String,
    pub reversal_mti: String,
    pub net_exposure_minor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockAdvance {
    pub from: i64,
    pub to: i64,
    pub reason: String,
    pub label: String,
    /// Tells the replay player to compress the wait and show a marker. Without
    /// it the T+1 step looks like the page has frozen.
    pub compress: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReconBreak {
    pub code: String,
    pub label: String,
    pub count: u64,
    pub amount_minor: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReconReport {
    pub date: String,
    pub matched: u64,
    pub currency: u16,
    pub currency_exponent: u8,
    pub breaks: Vec<ReconBreak>,
    pub net_exposure_minor: String,
}

/// A recorded session, exactly as it came off the live stream.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fixture {
    pub version: u32,
    pub scenario: String,
    pub recorded_at: String,
    pub recorder_version: String,
    pub duration_ms: u64,
    /// Unmodified envelopes. A fixture is a recording, not a re-encoding, and
    /// hand editing one turns the demo into a lie.
    pub events: Vec<Envelope>,
}

/// Every type name the switch emits, so the recorder and the UI can be checked
/// against one list rather than against scattered string literals.
pub const EVENT_TYPES: [&str; 11] = [
    "session.hello",
    "iso.rx",
    "iso.tx",
    "auth.decision",
    "chain.submitted",
    "chain.confirmed",
    "chain.failed",
    "vault.state",
    "hold.state",
    "exposure.raised",
    "clock.advance",
];

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn an_envelope_round_trips_and_keeps_its_field_names() {
        let e = Envelope {
            seq: 42,
            t_ms: 1247,
            wall: "2026-08-11T09:14:22.481Z".into(),
            kind: "chain.confirmed".into(),
            payload: serde_json::json!({}),
        };
        let s = serde_json::to_string(&e).unwrap();
        // The browser reads these names. A rename here is a silent break there.
        assert!(s.contains("\"seq\":42"), "{s}");
        assert!(s.contains("\"t_ms\":1247"), "{s}");
        assert!(s.contains("\"type\":\"chain.confirmed\""), "{s}");
        assert_eq!(serde_json::from_str::<Envelope>(&s).unwrap(), e);
    }

    #[test]
    fn every_amount_serialises_as_a_string() {
        // A JSON number here would be read into a JavaScript Number and quietly
        // lose precision on anything large.
        let v = VaultState {
            block: 13,
            accounts: vec![VaultAccount {
                id: "acct_01".into(),
                balance_minor: "100000".into(),
                held_minor: "4500".into(),
                available_minor: "95500".into(),
            }],
            settlement_recipient_minor: "0".into(),
            total_held_minor: "4500".into(),
        };
        let s = serde_json::to_string(&v).unwrap();
        assert!(s.contains("\"balance_minor\":\"100000\""), "{s}");
        assert!(s.contains("\"total_held_minor\":\"4500\""), "{s}");
        assert!(
            !s.contains("\"balance_minor\":100000"),
            "an amount went out as a number: {s}"
        );
    }

    #[test]
    fn currency_always_travels_with_its_exponent() {
        // Every struct carrying a currency must carry the exponent too, or the
        // browser has to guess a divisor.
        let a = AccountView {
            id: "acct_01".into(),
            address: "0xabc".into(),
            pan_masked: "411111......1111".into(),
            balance_minor: "1".into(),
            held_minor: "0".into(),
            available_minor: "1".into(),
            currency: 392,
            currency_exponent: 0,
        };
        let s = serde_json::to_string(&a).unwrap();
        assert!(s.contains("\"currency\":392"), "{s}");
        assert!(s.contains("\"currency_exponent\":0"), "{s}");
    }

    #[test]
    fn optional_segment_fields_are_omitted_rather_than_null() {
        // A bitmap has no `format` and a field has no `bits_set`. Emitting nulls
        // would make the UI check two things instead of one.
        let s = WireSegment {
            kind: "mti".into(),
            de: None,
            offset: 2,
            length: 4,
            hex: "30313030".into(),
            label: "MTI".into(),
            format: None,
            raw: None,
            decoded: Some("0100".into()),
            bits_set: None,
        };
        let j = serde_json::to_string(&s).unwrap();
        assert!(!j.contains("null"), "{j}");
        assert!(!j.contains("bits_set"), "{j}");
        assert!(j.contains("\"decoded\""), "{j}");
    }

    #[test]
    fn a_fixture_round_trips() {
        let f = Fixture {
            version: 1,
            scenario: "chain-fail".into(),
            recorded_at: "2026-08-11T09:14:22.104Z".into(),
            recorder_version: "interchange 0.9.0".into(),
            duration_ms: 4820,
            events: vec![Envelope {
                seq: 0,
                t_ms: 0,
                wall: "2026-08-11T09:14:22.104Z".into(),
                kind: "session.hello".into(),
                payload: serde_json::json!({"mode": "live"}),
            }],
        };
        let s = serde_json::to_string(&f).unwrap();
        assert_eq!(serde_json::from_str::<Fixture>(&s).unwrap(), f);
    }

    #[test]
    fn the_event_type_list_has_no_duplicates() {
        let mut seen = std::collections::HashSet::new();
        for t in EVENT_TYPES {
            assert!(seen.insert(t), "{t} listed twice");
            assert!(t.contains('.'), "{t} is not a dotted namespace");
        }
    }
}
