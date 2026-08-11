use alloy::primitives::{Address, B256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::RwLock;

/// A reservation the switch has made but the chain has not confirmed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reservation {
    pub account: Address,
    /// Token minor units.
    pub amount: u128,
    pub confirmed: bool,
}

/// What the switch believes it has reserved, in memory, right now.
///
/// The authorization path reads this to work out what is left to spend. It has
/// to be in memory because the response has to go out inside the issuer window,
/// and it has to include unconfirmed locks because otherwise two authorizations
/// arriving before either confirms would both see the whole balance.
#[derive(Debug)]
pub struct HoldBook {
    by_auth: RwLock<HashMap<B256, Reservation>>,
    /// Authorizations this process has already answered.
    ///
    /// Kept apart from the reservations on purpose. A reservation is released
    /// when its lock fails, because the money is not actually committed and
    /// holding the room would starve the account for nothing. Replay protection
    /// must survive that: the acquirer was still told yes once, and telling them
    /// yes a second time for the same RRN would be a duplicate authorization.
    seen: RwLock<SeenSet>,
}

impl Default for HoldBook {
    fn default() -> Self {
        HoldBook {
            by_auth: RwLock::new(HashMap::new()),
            seen: RwLock::new(SeenSet::with_capacity(DEFAULT_SEEN_CAPACITY)),
        }
    }
}

/// A day of traffic at a few hundred transactions a second, with room to spare.
const DEFAULT_SEEN_CAPACITY: usize = 1 << 20;

/// Bounded memory of authorizations already answered.
///
/// Remote input drives this, so it cannot be allowed to grow forever. Oldest
/// entries fall off once it is full. Losing the very oldest is safe in practice
/// because an RRN carries the day of year, so a genuine replay arrives close
/// behind the original rather than a million transactions later.
#[derive(Debug)]
struct SeenSet {
    ids: HashSet<B256>,
    order: VecDeque<B256>,
    capacity: usize,
}

impl SeenSet {
    fn with_capacity(capacity: usize) -> Self {
        SeenSet {
            ids: HashSet::new(),
            order: VecDeque::new(),
            capacity: capacity.max(1),
        }
    }

    /// True if this is the first time we have seen it.
    fn insert(&mut self, id: B256) -> bool {
        if !self.ids.insert(id) {
            return false;
        }
        self.order.push_back(id);
        while self.order.len() > self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.ids.remove(&old);
            }
        }
        true
    }

    fn contains(&self, id: &B256) -> bool {
        self.ids.contains(id)
    }
}

/// The two numbers the decision needs, in token minor units.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reserved {
    pub confirmed: u128,
    pub inflight: u128,
}

impl Reserved {
    pub fn total(&self) -> u128 {
        self.confirmed.saturating_add(self.inflight)
    }
}

impl HoldBook {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reserve before the response goes out. Returns false if this authorization
    /// is already known, which is the in-process half of replay protection.
    pub fn reserve(&self, auth_id: B256, account: Address, amount: u128) -> bool {
        let Ok(mut seen) = self.seen.write() else {
            return false;
        };
        if !seen.insert(auth_id) {
            return false;
        }
        match self.by_auth.write() {
            Ok(mut m) => {
                m.insert(
                    auth_id,
                    Reservation {
                        account,
                        amount,
                        confirmed: false,
                    },
                );
                true
            }
            Err(_) => false,
        }
    }

    /// Whether this authorization has already been answered, whatever became of
    /// its reservation.
    pub fn already_seen(&self, auth_id: B256) -> bool {
        self.seen
            .read()
            .map(|s| s.contains(&auth_id))
            .unwrap_or(true)
    }

    /// Test hook: a book that forgets sooner, so the eviction path is reachable.
    pub fn with_seen_capacity(capacity: usize) -> Self {
        HoldBook {
            by_auth: RwLock::new(HashMap::new()),
            seen: RwLock::new(SeenSet::with_capacity(capacity)),
        }
    }

    /// The lock landed. The reservation stops being speculative.
    pub fn confirm(&self, auth_id: B256) {
        if let Ok(mut m) = self.by_auth.write() {
            if let Some(r) = m.get_mut(&auth_id) {
                r.confirmed = true;
            }
        }
    }

    /// The lock will never land, or the hold is closed. Free the reservation.
    ///
    /// Releasing on failure matters as much as reserving: a lock that reverted
    /// never touched the chain, so continuing to count it would slowly starve the
    /// account of spending room for no reason. The replay record stays.
    pub fn release(&self, auth_id: B256) -> Option<Reservation> {
        self.by_auth.write().ok()?.remove(&auth_id)
    }

    pub fn get(&self, auth_id: B256) -> Option<Reservation> {
        self.by_auth.read().ok()?.get(&auth_id).copied()
    }

    pub fn reserved_for(&self, account: Address) -> Reserved {
        let Ok(m) = self.by_auth.read() else {
            // A poisoned lock means we cannot know what is reserved. Reporting the
            // maximum makes the caller decline, which is the safe direction.
            return Reserved {
                confirmed: u128::MAX,
                inflight: 0,
            };
        };
        let mut out = Reserved::default();
        for r in m.values().filter(|r| r.account == account) {
            if r.confirmed {
                out.confirmed = out.confirmed.saturating_add(r.amount);
            } else {
                out.inflight = out.inflight.saturating_add(r.amount);
            }
        }
        out
    }

    pub fn len(&self) -> usize {
        self.by_auth.read().map(|m| m.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn a() -> Address {
        Address::repeat_byte(0x01)
    }
    fn b() -> Address {
        Address::repeat_byte(0x02)
    }
    fn id(n: u8) -> B256 {
        B256::repeat_byte(n)
    }

    #[test]
    fn a_new_reservation_counts_as_inflight_until_confirmed() {
        let book = HoldBook::new();
        assert!(book.reserve(id(1), a(), 500));
        assert_eq!(
            book.reserved_for(a()),
            Reserved {
                confirmed: 0,
                inflight: 500
            }
        );

        book.confirm(id(1));
        assert_eq!(
            book.reserved_for(a()),
            Reserved {
                confirmed: 500,
                inflight: 0
            }
        );
    }

    #[test]
    fn reserving_the_same_authorization_twice_is_refused() {
        let book = HoldBook::new();
        assert!(book.reserve(id(1), a(), 500));
        assert!(
            !book.reserve(id(1), a(), 500),
            "replay must not double reserve"
        );
        assert_eq!(book.reserved_for(a()).total(), 500);
    }

    #[test]
    fn releasing_a_reservation_does_not_forget_the_authorization() {
        // The bug this guards: an approval whose lock failed released the
        // reservation and with it the replay record, so presenting the same RRN
        // again produced a second approval for one transaction.
        let book = HoldBook::new();
        assert!(book.reserve(id(1), a(), 500));
        book.release(id(1));
        assert_eq!(
            book.reserved_for(a()),
            Reserved::default(),
            "room came back"
        );
        assert!(book.already_seen(id(1)));
        assert!(
            !book.reserve(id(1), a(), 500),
            "the same authorization was approved twice"
        );
    }

    #[test]
    fn a_confirmed_reservation_is_also_remembered() {
        let book = HoldBook::new();
        book.reserve(id(1), a(), 500);
        book.confirm(id(1));
        assert!(!book.reserve(id(1), a(), 500));
    }

    #[test]
    fn the_replay_memory_is_bounded() {
        // Driven by remote input, so it cannot grow without limit.
        let book = HoldBook::with_seen_capacity(4);
        for n in 0..10u8 {
            assert!(book.reserve(id(n), a(), 1), "id {n}");
            book.release(id(n));
        }
        // The recent ones are still remembered.
        assert!(book.already_seen(id(9)));
        assert!(book.already_seen(id(6)));
        // The oldest have fallen off, which is the price of the bound.
        assert!(!book.already_seen(id(0)));
    }

    #[test]
    fn releasing_a_failed_lock_gives_the_room_back() {
        // A lock that reverted never happened onchain. Keeping the reservation
        // would starve the account for nothing.
        let book = HoldBook::new();
        book.reserve(id(1), a(), 500);
        let released = book.release(id(1)).unwrap();
        assert_eq!(released.amount, 500);
        assert_eq!(book.reserved_for(a()), Reserved::default());
    }

    #[test]
    fn reservations_do_not_bleed_between_accounts() {
        let book = HoldBook::new();
        book.reserve(id(1), a(), 500);
        book.reserve(id(2), b(), 900);
        assert_eq!(book.reserved_for(a()).total(), 500);
        assert_eq!(book.reserved_for(b()).total(), 900);
    }

    #[test]
    fn several_reservations_on_one_account_add_up() {
        let book = HoldBook::new();
        book.reserve(id(1), a(), 100);
        book.reserve(id(2), a(), 200);
        book.confirm(id(1));
        book.reserve(id(3), a(), 300);
        assert_eq!(
            book.reserved_for(a()),
            Reserved {
                confirmed: 100,
                inflight: 500
            }
        );
        assert_eq!(book.reserved_for(a()).total(), 600);
    }

    #[test]
    fn releasing_something_that_was_never_reserved_is_harmless() {
        let book = HoldBook::new();
        assert!(book.release(id(9)).is_none());
    }

    #[test]
    fn a_total_that_would_overflow_saturates_rather_than_wrapping() {
        let book = HoldBook::new();
        book.reserve(id(1), a(), u128::MAX);
        book.reserve(id(2), a(), u128::MAX);
        assert_eq!(book.reserved_for(a()).inflight, u128::MAX);
        assert_eq!(book.reserved_for(a()).total(), u128::MAX);
    }
}
