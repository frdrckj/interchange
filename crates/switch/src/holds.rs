use alloy::primitives::{Address, B256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::RwLock;

/// A reservation the switch has made, and everything clearing needs to settle it.
///
/// Clearing arrives days later with its own STAN, so the authId cannot be
/// recomputed from the presentment. The RRN is the only key that spans both
/// messages, which is why it is indexed here rather than looked up in the
/// database: the capture decision is still a decision, and it should not need a
/// round trip to make it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reservation {
    pub account: Address,
    /// Token minor units.
    pub amount: u128,
    /// What the acquirer authorized, in its own currency's minor units.
    pub amount_minor: i64,
    pub currency: u16,
    pub mcc: u16,
    pub rrn: String,
    /// DE 11 and DE 7 of the authorization. A reversal identifies its original
    /// through DE 90, which carries these rather than the RRN.
    pub stan: String,
    pub transmission: String,
    pub captured_minor: i64,
    /// Unix seconds. The same value that went into the onchain lock, kept here
    /// so the hold can be described without recomputing it from a later clock.
    pub expiry: i64,
    pub confirmed: bool,
    /// The block the confirmation was seen at, if it has been.
    ///
    /// This decides whether the balance cache already knows about this lock. The
    /// chain's availableBalance subtracts confirmed holds itself, so subtracting
    /// them again here would count the same money twice and slowly starve an
    /// account of spending room it actually has.
    pub confirmed_block: Option<u64>,
    pub closed: bool,
}

impl Reservation {
    /// What the hold still reserves, in token units. Nothing once it is closed.
    pub fn outstanding(&self) -> u128 {
        if self.closed {
            0
        } else {
            self.amount
        }
    }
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
    /// RRN to authorization. Clearing matches on this.
    by_rrn: RwLock<HashMap<String, B256>>,
    /// (STAN, transmission) to authorization. Reversals match on this, because
    /// DE 90 carries those two and not the RRN.
    by_original: RwLock<HashMap<(String, String), B256>>,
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
            by_rrn: RwLock::new(HashMap::new()),
            by_original: RwLock::new(HashMap::new()),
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
    pub fn reserve(&self, auth_id: B256, reservation: Reservation) -> bool {
        let Ok(mut seen) = self.seen.write() else {
            return false;
        };
        if !seen.insert(auth_id) {
            return false;
        }
        let rrn = reservation.rrn.clone();
        let original_key = (reservation.stan.clone(), reservation.transmission.clone());
        match self.by_auth.write() {
            Ok(mut m) => {
                m.insert(auth_id, reservation);
                if let Ok(mut idx) = self.by_original.write() {
                    idx.entry(original_key.clone()).or_insert(auth_id);
                }
                if let Ok(mut idx) = self.by_rrn.write() {
                    // A duplicate RRN across two authorizations is a break the
                    // reconciler reports. Keeping the first means clearing settles
                    // against the authorization the acquirer actually got an
                    // approval code for.
                    idx.entry(rrn).or_insert(auth_id);
                }
                true
            }
            Err(_) => false,
        }
    }

    /// The authorization a presentment refers to, matched on RRN.
    pub fn find_by_rrn(&self, rrn: &str) -> Option<(B256, Reservation)> {
        let id = *self.by_rrn.read().ok()?.get(rrn)?;
        let r = self.by_auth.read().ok()?.get(&id)?.clone();
        Some((id, r))
    }

    /// The authorization a reversal points at, matched through DE 90.
    pub fn find_by_original(
        &self,
        original: &iso8583::OriginalDataElements,
    ) -> Option<(B256, Reservation)> {
        let key = (original.stan.clone(), original.transmission.clone());
        let id = *self.by_original.read().ok()?.get(&key)?;
        let r = self.by_auth.read().ok()?.get(&id)?.clone();
        Some((id, r))
    }

    /// Add to what a hold has settled, and close it once the authorized amount
    /// is fully covered. Mirrors the contract so the two agree without asking.
    pub fn record_capture(&self, auth_id: B256, amount_minor: i64) -> Option<Reservation> {
        let mut m = self.by_auth.write().ok()?;
        let r = m.get_mut(&auth_id)?;
        r.captured_minor = r.captured_minor.saturating_add(amount_minor);
        if r.captured_minor >= r.amount_minor {
            r.closed = true;
        }
        Some(r.clone())
    }

    pub fn close(&self, auth_id: B256) {
        if let Ok(mut m) = self.by_auth.write() {
            if let Some(r) = m.get_mut(&auth_id) {
                r.closed = true;
            }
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
            by_rrn: RwLock::new(HashMap::new()),
            by_original: RwLock::new(HashMap::new()),
            seen: RwLock::new(SeenSet::with_capacity(capacity)),
        }
    }

    /// The lock landed. The reservation stops being speculative.
    pub fn confirm(&self, auth_id: B256, at_block: u64) {
        if let Ok(mut m) = self.by_auth.write() {
            if let Some(r) = m.get_mut(&auth_id) {
                r.confirmed = true;
                r.confirmed_block = Some(at_block);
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
        self.by_auth.read().ok()?.get(&auth_id).cloned()
    }

    /// What to subtract from the cached balance.
    ///
    /// Every open hold counts, confirmed or not, and that is deliberately
    /// conservative. The chain's own availableBalance already excludes a
    /// confirmed hold, so counting it again here subtracts the same money twice
    /// and the account has less room than it really does.
    ///
    /// The obvious refinement is to stop counting a hold once the cache has
    /// caught up with its confirmation. It was tried and reverted: the cache
    /// block and the confirmation block come from two reads that are not ordered
    /// with respect to each other, so "the cache is newer" does not reliably mean
    /// "the cache saw this lock", and getting it wrong over approves. An
    /// integration test caught exactly that, approving six transactions against
    /// room for two.
    ///
    /// Being short of spending room is a worse approval rate. Being long of it is
    /// somebody else's money. Doing it properly needs the cache to carry its own
    /// monotonic sequence and the reservation to record the sequence it was
    /// confirmed against, which is a real change rather than a comparison tweak.
    ///
    /// ponytail: conservative by one open hold's worth per hold. Fix with a cache
    /// sequence number if approval rate ever matters more than certainty.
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
            let amount = r.outstanding();
            if amount == 0 {
                continue;
            }
            if r.confirmed {
                out.confirmed = out.confirmed.saturating_add(amount);
            } else {
                out.inflight = out.inflight.saturating_add(amount);
            }
        }
        out
    }

    /// Every live reservation. The recorder needs this to find the hold it just
    /// created without having recomputed the authorization id itself.
    pub fn snapshot(&self) -> Vec<(B256, Reservation)> {
        self.by_auth
            .read()
            .map(|m| m.iter().map(|(k, v)| (*k, v.clone())).collect())
            .unwrap_or_default()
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

    fn res(account: Address, amount: u128) -> Reservation {
        Reservation {
            account,
            amount,
            amount_minor: amount as i64,
            currency: 840,
            mcc: 5812,
            rrn: format!("RRN{amount:09}"),
            stan: format!("{:06}", amount % 1_000_000),
            transmission: "0811120000".into(),
            captured_minor: 0,
            expiry: 0,
            confirmed: false,
            confirmed_block: None,
            closed: false,
        }
    }

    #[test]
    fn a_new_reservation_counts_as_inflight_until_confirmed() {
        let book = HoldBook::new();
        assert!(book.reserve(id(1), res(a(), 500)));
        assert_eq!(
            book.reserved_for(a()),
            Reserved {
                confirmed: 0,
                inflight: 500
            }
        );

        book.confirm(id(1), 100);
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
        assert!(book.reserve(id(1), res(a(), 500)));
        assert!(
            !book.reserve(id(1), res(a(), 500)),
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
        assert!(book.reserve(id(1), res(a(), 500)));
        book.release(id(1));
        assert_eq!(
            book.reserved_for(a()),
            Reserved::default(),
            "room came back"
        );
        assert!(book.already_seen(id(1)));
        assert!(
            !book.reserve(id(1), res(a(), 500)),
            "the same authorization was approved twice"
        );
    }

    #[test]
    fn a_confirmed_reservation_is_also_remembered() {
        let book = HoldBook::new();
        book.reserve(id(1), res(a(), 500));
        book.confirm(id(1), 100);
        assert!(!book.reserve(id(1), res(a(), 500)));
    }

    #[test]
    fn the_replay_memory_is_bounded() {
        // Driven by remote input, so it cannot grow without limit.
        let book = HoldBook::with_seen_capacity(4);
        for n in 0..10u8 {
            assert!(book.reserve(id(n), res(a(), 1)), "id {n}");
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
        book.reserve(id(1), res(a(), 500));
        let released = book.release(id(1)).unwrap();
        assert_eq!(released.amount, 500);
        assert_eq!(book.reserved_for(a()), Reserved::default());
    }

    #[test]
    fn reservations_do_not_bleed_between_accounts() {
        let book = HoldBook::new();
        book.reserve(id(1), res(a(), 500));
        book.reserve(id(2), res(b(), 900));
        assert_eq!(book.reserved_for(a()).total(), 500);
        assert_eq!(book.reserved_for(b()).total(), 900);
    }

    #[test]
    fn several_reservations_on_one_account_add_up() {
        let book = HoldBook::new();
        book.reserve(id(1), res(a(), 100));
        book.reserve(id(2), res(a(), 200));
        book.confirm(id(1), 100);
        book.reserve(id(3), res(a(), 300));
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
    fn an_open_hold_is_subtracted_whether_or_not_it_is_confirmed() {
        // Conservative on purpose. See the note on reserved_for: being short of
        // spending room costs an approval, being long of it costs somebody's
        // money, and the two are not symmetric.
        let book = HoldBook::new();
        book.reserve(id(1), res(a(), 500));
        assert_eq!(book.reserved_for(a()).total(), 500);
        book.confirm(id(1), 105);
        assert_eq!(book.reserved_for(a()).total(), 500);
        book.close(id(1));
        assert_eq!(
            book.reserved_for(a()).total(),
            0,
            "a closed hold reserves nothing"
        );
    }

    #[test]
    fn a_total_that_would_overflow_saturates_rather_than_wrapping() {
        let book = HoldBook::new();
        book.reserve(id(1), res(a(), u128::MAX));
        book.reserve(id(2), res(a(), u128::MAX));
        assert_eq!(book.reserved_for(a()).inflight, u128::MAX);
        assert_eq!(book.reserved_for(a()).total(), u128::MAX);
    }
}
