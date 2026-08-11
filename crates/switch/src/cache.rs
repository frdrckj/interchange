use alloy::primitives::Address;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::RwLock;

/// What the chain told us, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CachedBalance {
    /// Available balance in token minor units.
    pub available: u128,
    /// The block this was read at.
    pub block: u64,
}

/// How much staleness we will authorize against.
///
/// Spec section 12 leaves this open, and a flat cutoff is wrong in both
/// directions: it declines a two dollar coffee on state that is one block old
/// and approves a two thousand dollar purchase on state that is forty nine
/// blocks old. The risk of stale state scales with the size of the ticket, so
/// the usable balance is discounted in proportion to how stale the view is.
///
/// Everything is in basis points. No floating point anywhere near a money
/// decision, because a fraction of a cent that rounds the wrong way at scale is
/// exactly the kind of drift reconciliation exists to catch.
#[derive(Debug, Clone, Copy, Deserialize)]
pub struct CacheConfig {
    /// Past this, we stop authorizing at all and answer 91.
    pub max_staleness_blocks: u64,
    /// The discount applied at exactly max_staleness_blocks. Scales linearly
    /// from zero at a fresh cache.
    pub staleness_haircut_max_bps: u16,
}

impl Default for CacheConfig {
    fn default() -> Self {
        CacheConfig {
            max_staleness_blocks: 50,
            staleness_haircut_max_bps: 2500,
        }
    }
}

/// Why the cache would not answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Staleness {
    /// Fresh enough. Carries the usable balance after the haircut.
    Usable { raw: u128, usable: u128 },
    /// No entry at all, so there is nothing to authorize against.
    Unknown,
    /// Older than we are willing to trust.
    TooOld { blocks: u64 },
}

impl CacheConfig {
    /// Linear from zero at a fresh cache to the maximum at the cutoff.
    pub fn haircut_bps(&self, staleness_blocks: u64) -> u16 {
        if self.max_staleness_blocks == 0 {
            return self.staleness_haircut_max_bps;
        }
        let capped = staleness_blocks.min(self.max_staleness_blocks);
        let scaled = (self.staleness_haircut_max_bps as u64).saturating_mul(capped)
            / self.max_staleness_blocks;
        scaled.min(u16::MAX as u64) as u16
    }

    pub fn evaluate(&self, entry: Option<CachedBalance>, head: u64) -> Staleness {
        let Some(e) = entry else {
            return Staleness::Unknown;
        };
        // A cache ahead of the head means a reorg or a clock we cannot trust, so
        // treat it as fresh rather than underflowing into a huge staleness.
        let blocks = head.saturating_sub(e.block);
        if blocks > self.max_staleness_blocks {
            return Staleness::TooOld { blocks };
        }
        let bps = self.haircut_bps(blocks) as u128;
        let usable = e.available.saturating_mul(10_000u128.saturating_sub(bps)) / 10_000;
        Staleness::Usable {
            raw: e.available,
            usable,
        }
    }
}

/// Balances, kept current by the event watcher.
///
/// A read lock on the authorization path and a write lock only when an event
/// arrives. Nothing here is held across an await.
#[derive(Debug, Default)]
pub struct BalanceCache {
    entries: RwLock<HashMap<Address, CachedBalance>>,
}

impl BalanceCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn read(&self, account: Address) -> Option<CachedBalance> {
        self.entries.read().ok()?.get(&account).copied()
    }

    pub fn put(&self, account: Address, available: u128, block: u64) {
        if let Ok(mut e) = self.entries.write() {
            // An event from an older block must not overwrite a newer read.
            match e.get(&account) {
                Some(existing) if existing.block > block => {}
                _ => {
                    e.insert(account, CachedBalance { available, block });
                }
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.read().map(|e| e.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn cfg() -> CacheConfig {
        CacheConfig::default()
    }

    fn acct() -> Address {
        Address::repeat_byte(0x22)
    }

    #[test]
    fn a_fresh_cache_has_no_haircut() {
        let c = cfg();
        assert_eq!(c.haircut_bps(0), 0);
        assert_eq!(
            c.evaluate(
                Some(CachedBalance {
                    available: 1_000_000,
                    block: 100
                }),
                100
            ),
            Staleness::Usable {
                raw: 1_000_000,
                usable: 1_000_000
            }
        );
    }

    #[test]
    fn the_haircut_grows_linearly_to_the_cutoff() {
        let c = cfg();
        assert_eq!(c.haircut_bps(0), 0);
        assert_eq!(c.haircut_bps(25), 1250, "half way is half the discount");
        assert_eq!(c.haircut_bps(50), 2500, "the cutoff is the full discount");
    }

    #[test]
    fn past_the_cutoff_it_refuses_rather_than_discounting_harder() {
        let c = cfg();
        assert_eq!(
            c.evaluate(
                Some(CachedBalance {
                    available: 1_000_000,
                    block: 100
                }),
                151
            ),
            Staleness::TooOld { blocks: 51 }
        );
    }

    #[test]
    fn exactly_at_the_cutoff_is_still_usable() {
        let c = cfg();
        // 50 blocks stale, 25 percent off.
        assert_eq!(
            c.evaluate(
                Some(CachedBalance {
                    available: 1_000_000,
                    block: 100
                }),
                150
            ),
            Staleness::Usable {
                raw: 1_000_000,
                usable: 750_000
            }
        );
    }

    #[test]
    fn a_small_ticket_survives_staleness_that_a_large_one_does_not() {
        // The whole reason for the size aware rule. Same cache entry, same age.
        let c = cfg();
        let entry = Some(CachedBalance {
            available: 100_000_000,
            block: 100,
        });
        let Staleness::Usable { raw, usable } = c.evaluate(entry, 140) else {
            panic!("should be usable at 40 blocks");
        };
        assert_eq!(raw, 100_000_000);
        assert_eq!(usable, 80_000_000, "20 percent off at 40 of 50 blocks");

        let coffee = 5_000_000u128;
        let television = 90_000_000u128;
        assert!(coffee <= usable, "the small ticket still goes through");
        assert!(television > usable, "the large one does not");
        assert!(television <= raw, "and it would have, on fresh state");
    }

    #[test]
    fn an_unknown_account_is_not_treated_as_zero_balance() {
        // Zero would decline with insufficient funds, which is a lie. We do not
        // know, and the answer to not knowing is different.
        assert_eq!(cfg().evaluate(None, 100), Staleness::Unknown);
    }

    #[test]
    fn a_cache_entry_ahead_of_the_head_does_not_underflow() {
        let c = cfg();
        assert!(matches!(
            c.evaluate(
                Some(CachedBalance {
                    available: 500,
                    block: 200
                }),
                100
            ),
            Staleness::Usable { .. }
        ));
    }

    #[test]
    fn a_zero_block_cutoff_discounts_everything() {
        // Degenerate config, but it must not divide by zero.
        let c = CacheConfig {
            max_staleness_blocks: 0,
            staleness_haircut_max_bps: 2500,
        };
        assert_eq!(c.haircut_bps(0), 2500);
        assert!(matches!(
            c.evaluate(
                Some(CachedBalance {
                    available: 100,
                    block: 5
                }),
                5
            ),
            Staleness::Usable { usable: 75, .. }
        ));
    }

    #[test]
    fn a_huge_balance_does_not_overflow_the_haircut() {
        let c = cfg();
        let entry = Some(CachedBalance {
            available: u128::MAX,
            block: 0,
        });
        // Saturating rather than wrapping. The exact number does not matter, the
        // absence of a wrap does.
        assert!(matches!(c.evaluate(entry, 25), Staleness::Usable { .. }));
    }

    #[test]
    fn writes_land_and_reads_see_them() {
        let cache = BalanceCache::new();
        assert!(cache.read(acct()).is_none());
        cache.put(acct(), 5_000_000, 42);
        assert_eq!(
            cache.read(acct()),
            Some(CachedBalance {
                available: 5_000_000,
                block: 42
            })
        );
    }

    #[test]
    fn an_out_of_order_event_cannot_move_the_cache_backwards() {
        // Event streams reorder. Applying an older balance over a newer one would
        // silently reopen spending room that has already been used.
        let cache = BalanceCache::new();
        cache.put(acct(), 1_000, 100);
        cache.put(acct(), 9_999, 90);
        assert_eq!(
            cache.read(acct()),
            Some(CachedBalance {
                available: 1_000,
                block: 100
            })
        );
        cache.put(acct(), 7_777, 101);
        assert_eq!(
            cache.read(acct()),
            Some(CachedBalance {
                available: 7_777,
                block: 101
            })
        );
    }
}
