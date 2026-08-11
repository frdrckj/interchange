//! Re-records every explainer fixture and compares it against the one checked in.
//!
//! The comparison is structural. A recording carries timings, transaction
//! hashes and a randomly seeded RRN, all of which change every run and none of
//! which the page's rendering depends on. What it does depend on is the order
//! of the events and the shape of their payloads, so a rename, a dropped field
//! or a reordered flow fails here while a different microsecond count does not.
//!
//! This is what stops the fixtures rotting: they are the only part of the
//! project a reader sees without running anything, and a fixture that no longer
//! matches the switch is a demo that lies.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

use switch::demo::events::Fixture;
use terminal_sim::record::{check, record, structure, FIXTURES};

fn dir() -> std::path::PathBuf {
    std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../web/fixtures"))
}

fn checked_in(name: &str) -> Option<Fixture> {
    let body = std::fs::read_to_string(dir().join(format!("{name}.json"))).ok()?;
    serde_json::from_str(&body).ok()
}

#[tokio::test(flavor = "multi_thread")]
async fn no_fixture_has_drifted_from_what_the_switch_emits() {
    let mut stale = Vec::new();
    for name in FIXTURES {
        let fresh = record(name).await.expect(name);
        check(&fresh).expect(name);

        let Some(old) = checked_in(name) else {
            stale.push(format!("{name}: not checked in, run `just record-all`"));
            continue;
        };

        let (a, b) = (structure(&old), structure(&fresh));
        if a == b {
            continue;
        }
        // Name the first difference rather than dumping both lists. Whoever
        // reads this failure wants to know what changed, not to diff by eye.
        let at = a.iter().zip(b.iter()).position(|(x, y)| x != y);
        stale.push(match at {
            Some(i) => format!(
                "{name}: event {i} was\n      {}\n    now\n      {}",
                a[i], b[i]
            ),
            None => format!(
                "{name}: {} events recorded, {} checked in",
                b.len(),
                a.len()
            ),
        });
    }

    assert!(
        stale.is_empty(),
        "the explainer fixtures no longer match the switch:\n  {}\n\nRun `just record-all` and commit the result.",
        stale.join("\n  ")
    );
}

#[test]
fn the_shipped_fixtures_are_the_ones_the_page_lists() {
    // The page hardcodes its scenario list. If the two drift apart, a visitor
    // picks a scenario that 404s.
    let page = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../web/explainer.html"
    ))
    .expect("web/explainer.html");

    for name in FIXTURES {
        assert!(
            page.contains(&format!("\"{name}\"")),
            "{name} is recorded but the page does not offer it"
        );
        for ext in ["json", "js"] {
            let p = dir().join(format!("{name}.{ext}"));
            assert!(p.exists(), "{} is missing", p.display());
        }
    }

    // And nothing the page offers is missing a recording.
    let listed = page
        .split("const FIXTURES = [")
        .nth(1)
        .and_then(|s| s.split(']').next())
        .unwrap_or_default();
    for chunk in listed.split(',') {
        let name = chunk.trim().trim_matches('"').trim();
        if name.is_empty() {
            continue;
        }
        assert!(
            FIXTURES.contains(&name),
            "the page offers {name}, which nothing records"
        );
    }
}

#[test]
fn the_normaliser_ignores_what_changes_every_run_and_nothing_else() {
    let one = Fixture {
        version: 1,
        scenario: "t".into(),
        recorded_at: "a".into(),
        recorder_version: "a".into(),
        duration_ms: 1,
        events: vec![switch::demo::events::Envelope {
            seq: 0,
            t_ms: 10,
            wall: "then".into(),
            kind: "chain.confirmed".into(),
            payload: serde_json::json!({"tx_hash": "0xaa", "latency_ms": 3, "call": "lock"}),
        }],
    };
    let mut two = one.clone();
    two.events[0].t_ms = 9999;
    two.events[0].wall = "now".into();
    two.events[0].payload =
        serde_json::json!({"tx_hash": "0xbb", "latency_ms": 900, "call": "lock"});
    assert_eq!(
        structure(&one),
        structure(&two),
        "volatile values leaked in"
    );

    // A renamed field is exactly what this is supposed to catch.
    let mut renamed = one.clone();
    renamed.events[0].payload =
        serde_json::json!({"tx_hash": "0xaa", "latency_ms": 3, "method": "lock"});
    assert_ne!(
        structure(&one),
        structure(&renamed),
        "a rename slipped past"
    );

    // So is a different event order.
    let mut extra = one.clone();
    extra.events.push(switch::demo::events::Envelope {
        seq: 1,
        t_ms: 11,
        wall: "then".into(),
        kind: "chain.failed".into(),
        payload: serde_json::json!({}),
    });
    assert_ne!(structure(&one), structure(&extra));
}
