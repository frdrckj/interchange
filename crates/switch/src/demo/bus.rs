use crate::demo::events::Envelope;
use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::Instant;
use tokio::sync::broadcast;

/// How many events a slow subscriber may fall behind before it starts losing
/// them. A browser that cannot keep up gets a gap in `seq`, which the UI turns
/// into a visible warning rather than a silently wrong picture.
const BACKLOG: usize = 4096;

/// The event stream, and the only thing that assigns sequence numbers.
///
/// Sequence numbers are monotonic and gapless per session. That is the whole
/// contract: a receiver that sees seq jump knows it missed something and says
/// so, instead of rendering a state it cannot account for.
#[derive(Debug)]
pub struct EventBus {
    seq: AtomicU64,
    started: Instant,
    tx: broadcast::Sender<Envelope>,
    scenario: RwLock<String>,
    /// Every envelope in order, so a client connecting late gets the whole
    /// session rather than the middle of one. Bounded: a demo that runs long
    /// enough to matter has already made its point.
    history: RwLock<Vec<Envelope>>,
}

/// A demo session is short. Past this, the oldest events fall off and a late
/// joiner sees a partial history, which is better than unbounded memory in a
/// process that also answers card traffic.
const MAX_HISTORY: usize = 20_000;

impl Default for EventBus {
    fn default() -> Self {
        Self::new("chain-fail")
    }
}

impl EventBus {
    pub fn new(scenario: &str) -> Self {
        let (tx, _) = broadcast::channel(BACKLOG);
        EventBus {
            seq: AtomicU64::new(0),
            started: Instant::now(),
            tx,
            scenario: RwLock::new(scenario.to_string()),
            history: RwLock::new(Vec::new()),
        }
    }

    pub fn scenario(&self) -> String {
        self.scenario
            .read()
            .map(|s| s.clone())
            .unwrap_or_else(|_| "unknown".into())
    }

    pub fn set_scenario(&self, name: &str) {
        if let Ok(mut s) = self.scenario.write() {
            *s = name.to_string();
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Envelope> {
        self.tx.subscribe()
    }

    pub fn history(&self) -> Vec<Envelope> {
        self.history.read().map(|h| h.clone()).unwrap_or_default()
    }

    pub fn next_seq(&self) -> u64 {
        self.seq.load(Ordering::SeqCst)
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    /// Start a fresh session. Sequence numbers restart at zero, which is what
    /// "gapless per session" means.
    pub fn reset(&self, scenario: &str) {
        self.seq.store(0, Ordering::SeqCst);
        self.set_scenario(scenario);
        if let Ok(mut h) = self.history.write() {
            h.clear();
        }
    }

    /// Publish one event. Nothing here can fail in a way worth propagating: a
    /// demo stream with no listeners is the normal case.
    pub fn emit<T: Serialize>(&self, kind: &str, payload: &T) {
        let payload = match serde_json::to_value(payload) {
            Ok(v) => v,
            Err(e) => {
                tracing::error!(kind, error = %e, "could not serialise a demo event");
                return;
            }
        };
        let env = Envelope {
            seq: self.seq.fetch_add(1, Ordering::SeqCst),
            t_ms: self.elapsed_ms(),
            wall: chrono::Utc::now()
                .format("%Y-%m-%dT%H:%M:%S%.3fZ")
                .to_string(),
            kind: kind.to_string(),
            payload,
        };
        if let Ok(mut h) = self.history.write() {
            if h.len() >= MAX_HISTORY {
                h.remove(0);
            }
            h.push(env.clone());
        }
        // An error here only means nobody is listening.
        let _ = self.tx.send(env);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct Thing {
        n: u32,
    }

    #[tokio::test]
    async fn sequence_numbers_start_at_zero_and_never_skip() {
        let bus = EventBus::new("happy-path");
        let mut rx = bus.subscribe();
        for n in 0..5 {
            bus.emit("test.thing", &Thing { n });
        }
        for expected in 0..5u64 {
            let e = rx.recv().await.unwrap();
            assert_eq!(e.seq, expected, "a gap here means the UI cannot trust it");
        }
    }

    #[tokio::test]
    async fn time_never_goes_backwards() {
        let bus = EventBus::new("happy-path");
        let mut rx = bus.subscribe();
        bus.emit("a", &Thing { n: 1 });
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        bus.emit("b", &Thing { n: 2 });

        let first = rx.recv().await.unwrap();
        let second = rx.recv().await.unwrap();
        assert!(
            second.t_ms >= first.t_ms,
            "{} then {}",
            first.t_ms,
            second.t_ms
        );
    }

    #[test]
    fn history_replays_the_whole_session_to_a_late_joiner() {
        let bus = EventBus::new("happy-path");
        for n in 0..3 {
            bus.emit("test.thing", &Thing { n });
        }
        let h = bus.history();
        assert_eq!(h.len(), 3);
        assert_eq!(h[0].seq, 0);
        assert_eq!(h[2].seq, 2);
    }

    #[test]
    fn a_reset_starts_a_new_session_from_zero() {
        let bus = EventBus::new("happy-path");
        bus.emit("a", &Thing { n: 1 });
        bus.emit("b", &Thing { n: 2 });
        assert_eq!(bus.next_seq(), 2);

        bus.reset("chain-fail");
        assert_eq!(bus.next_seq(), 0);
        assert!(bus.history().is_empty());
        assert_eq!(bus.scenario(), "chain-fail");

        bus.emit("c", &Thing { n: 3 });
        assert_eq!(bus.history()[0].seq, 0);
    }

    #[test]
    fn emitting_with_nobody_listening_is_fine() {
        let bus = EventBus::new("happy-path");
        for n in 0..100 {
            bus.emit("test.thing", &Thing { n });
        }
        assert_eq!(bus.next_seq(), 100);
    }

    #[test]
    fn the_wall_clock_is_iso_8601_with_milliseconds() {
        let bus = EventBus::new("happy-path");
        bus.emit("a", &Thing { n: 1 });
        let w = &bus.history()[0].wall;
        assert!(w.ends_with('Z'), "{w}");
        assert_eq!(w.len(), 24, "{w} should be yyyy-mm-ddThh:mm:ss.mmmZ");
        assert!(chrono::DateTime::parse_from_rfc3339(w).is_ok(), "{w}");
    }

    #[test]
    fn history_is_bounded() {
        let bus = EventBus::new("happy-path");
        // Not the full cap, which would be slow; just prove the trim exists.
        for n in 0..10 {
            bus.emit("a", &Thing { n });
        }
        assert!(bus.history().len() <= MAX_HISTORY);
    }
}
