use alloy::primitives::B256;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

/// An approval the chain never backed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exposure {
    pub auth_id: B256,
    pub rrn: String,
    pub stan: String,
    /// Token minor units the acquirer thinks are reserved and are not.
    pub shortfall: u128,
    pub reason: String,
}

/// Everything the switch has promised and cannot deliver.
///
/// This is the number that says whether the design works. It should be small,
/// it should be visible, and it should never be swallowed: an exposure that
/// nobody can see is indistinguishable from a system that lost money quietly.
#[derive(Debug, Default)]
pub struct ExposureBook {
    entries: RwLock<Vec<Exposure>>,
    /// Cumulative, in token minor units. Never goes down, because the point is
    /// the total risk taken rather than the risk outstanding.
    total: AtomicU64,
    count: AtomicU64,
}

impl ExposureBook {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, auth_id: B256, shortfall: u128, rrn: &str, stan: &str, reason: &str) {
        if let Ok(mut e) = self.entries.write() {
            e.push(Exposure {
                auth_id,
                rrn: rrn.to_string(),
                stan: stan.to_string(),
                shortfall,
                reason: reason.to_string(),
            });
        }
        // Saturating at u64 rather than wrapping. A gauge that wraps to zero
        // after a bad day is worse than one that pins at its maximum.
        let add = u64::try_from(shortfall).unwrap_or(u64::MAX);
        self.total
            .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |t| {
                Some(t.saturating_add(add))
            })
            .ok();
        self.count.fetch_add(1, Ordering::SeqCst);
    }

    pub fn total(&self) -> u64 {
        self.total.load(Ordering::SeqCst)
    }

    pub fn count(&self) -> u64 {
        self.count.load(Ordering::SeqCst)
    }

    pub fn entries(&self) -> Vec<Exposure> {
        self.entries.read().map(|e| e.clone()).unwrap_or_default()
    }

    pub fn find(&self, auth_id: B256) -> Option<Exposure> {
        self.entries
            .read()
            .ok()?
            .iter()
            .find(|e| e.auth_id == auth_id)
            .cloned()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn recording_moves_both_the_gauge_and_the_list() {
        let b = ExposureBook::new();
        assert_eq!(b.total(), 0);
        assert_eq!(b.count(), 0);

        b.record(
            B256::repeat_byte(1),
            12_340_000,
            "RRN1",
            "000001",
            "reverted",
        );
        b.record(B256::repeat_byte(2), 5_000_000, "RRN2", "000002", "timeout");

        assert_eq!(b.total(), 17_340_000);
        assert_eq!(b.count(), 2);
        assert_eq!(b.entries().len(), 2);
    }

    #[test]
    fn an_exposure_can_be_found_by_its_authorization() {
        let b = ExposureBook::new();
        let id = B256::repeat_byte(7);
        b.record(id, 999, "RRN9", "000009", "reverted");
        let found = b.find(id).unwrap();
        assert_eq!(found.shortfall, 999);
        assert_eq!(found.rrn, "RRN9");
        assert!(b.find(B256::repeat_byte(8)).is_none());
    }

    #[test]
    fn the_gauge_pins_rather_than_wrapping() {
        // A counter that wraps to zero after a catastrophe reads as a clean day.
        let b = ExposureBook::new();
        b.record(B256::repeat_byte(1), u128::MAX, "R", "S", "x");
        b.record(B256::repeat_byte(2), u128::MAX, "R", "S", "x");
        assert_eq!(b.total(), u64::MAX);
        assert_eq!(b.count(), 2);
    }
}
