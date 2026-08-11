use crate::cache::BalanceCache;
use alloy::primitives::Address;
use chain::ChainClient;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, warn};

/// Keeps the balance cache current so the authorization path never has to ask.
///
/// This polls `availableBalance` rather than reconstructing balances from
/// events. Events would be lower latency and would scale past a handful of
/// accounts, and a real deployment should use them. Polling is here because it
/// is honest about what it knows: every entry carries the block it was read at,
/// which is the input the staleness rule actually needs, and reconstructing that
/// from a log stream correctly is a larger job than it looks.
///
/// ponytail: polls every enrolled account each tick. Move to a log subscription
/// when the account count makes that silly.
pub struct BalanceWatcher {
    chain: Arc<dyn ChainClient>,
    cache: Arc<BalanceCache>,
    head: Arc<AtomicU64>,
    accounts: Vec<Address>,
    interval: Duration,
    demo: Option<VaultReporter>,
}

/// What the explainer needs to draw the vault, which is more than the watcher
/// itself keeps: the chain knows balances, the hold book knows what is spoken
/// for, and the panel wants both side by side.
#[derive(Clone)]
pub struct VaultReporter {
    pub bus: Arc<crate::demo::EventBus>,
    pub holds: Arc<crate::holds::HoldBook>,
    /// Display currency exponent. Token units are always six.
    pub exponent: u8,
}

impl BalanceWatcher {
    pub fn new(
        chain: Arc<dyn ChainClient>,
        cache: Arc<BalanceCache>,
        head: Arc<AtomicU64>,
        accounts: Vec<Address>,
        interval: Duration,
    ) -> Self {
        BalanceWatcher {
            chain,
            cache,
            head,
            accounts,
            interval,
            demo: None,
        }
    }

    /// Only ever called under --demo.
    pub fn reporting_to(mut self, r: VaultReporter) -> Self {
        self.demo = Some(r);
        self
    }

    fn report(&self, block: u64) {
        let Some(r) = &self.demo else {
            return;
        };
        let to_minor = |v: u128| crate::demo::server::token_to_minor(v, r.exponent);
        let mut total_held = 0u128;
        let accounts = self
            .accounts
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let available = self.cache.read(*a).map(|c| c.available).unwrap_or(0);
                let held = r.holds.reserved_for(*a).total();
                total_held = total_held.saturating_add(held);
                crate::demo::events::VaultAccount {
                    id: format!("acct_{:02}", i + 1),
                    balance_minor: to_minor(available.saturating_add(held)),
                    held_minor: to_minor(held),
                    available_minor: to_minor(available),
                }
            })
            .collect();
        r.bus.emit(
            "vault.state",
            &crate::demo::events::VaultState {
                block,
                accounts,
                // The vault does not expose the recipient's balance through the
                // client trait, and inventing one would be worse than omitting it.
                settlement_recipient_minor: "0".into(),
                total_held_minor: to_minor(total_held),
            },
        );
    }

    /// Read everything once. Called at start up so the switch is not declining
    /// with 91 for the first tick of its life.
    pub async fn refresh(&self) -> Result<u64, chain::TxFailure> {
        let block = self.chain.block_number().await?;
        self.head.store(block, Ordering::Relaxed);
        for a in &self.accounts {
            match self.chain.available_balance(*a).await {
                Ok(v) => self.cache.put(*a, v, block),
                Err(e) => warn!(account = %a, error = %e, "balance read failed"),
            }
        }
        self.report(block);
        Ok(block)
    }

    pub async fn run(self) {
        loop {
            match self.refresh().await {
                Ok(block) => debug!(block, accounts = self.accounts.len(), "cache refreshed"),
                Err(e) => {
                    // The cache goes stale on its own, and the staleness rule
                    // turns that into declines. Nothing to do but say so.
                    warn!(error = %e, "could not reach the chain, cache is going stale");
                }
            }
            tokio::time::sleep(self.interval).await;
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use chain::mock::MockChainClient;

    fn account() -> Address {
        Address::repeat_byte(0x88)
    }

    #[tokio::test]
    async fn a_refresh_fills_the_cache_with_the_current_block() {
        let chain = Arc::new(MockChainClient::new().with_balance(account(), 5_000_000));
        chain.set_block(42);
        let cache = Arc::new(BalanceCache::new());
        let head = Arc::new(AtomicU64::new(0));

        let w = BalanceWatcher::new(
            chain,
            cache.clone(),
            head.clone(),
            vec![account()],
            Duration::from_millis(10),
        );
        assert_eq!(w.refresh().await.unwrap(), 42);

        let entry = cache.read(account()).unwrap();
        assert_eq!(entry.available, 5_000_000);
        assert_eq!(
            entry.block, 42,
            "the block is what the staleness rule reads"
        );
        assert_eq!(head.load(Ordering::Relaxed), 42);
    }

    #[tokio::test]
    async fn a_later_read_moves_the_cache_forward() {
        let chain = Arc::new(MockChainClient::new().with_balance(account(), 100));
        chain.set_block(10);
        let cache = Arc::new(BalanceCache::new());
        let head = Arc::new(AtomicU64::new(0));
        let w = BalanceWatcher::new(
            chain.clone(),
            cache.clone(),
            head,
            vec![account()],
            Duration::from_millis(10),
        );
        w.refresh().await.unwrap();

        chain.set_balance(account(), 900);
        chain.set_block(11);
        w.refresh().await.unwrap();

        let entry = cache.read(account()).unwrap();
        assert_eq!(entry.available, 900);
        assert_eq!(entry.block, 11);
    }

    #[tokio::test]
    async fn an_account_that_cannot_be_read_leaves_the_others_alone() {
        // One bad account must not stop the rest of the cache updating.
        let good = Address::repeat_byte(0x01);
        let chain = Arc::new(MockChainClient::new().with_balance(good, 777));
        chain.set_block(5);
        let cache = Arc::new(BalanceCache::new());
        let w = BalanceWatcher::new(
            chain,
            cache.clone(),
            Arc::new(AtomicU64::new(0)),
            vec![Address::repeat_byte(0x02), good],
            Duration::from_millis(10),
        );
        w.refresh().await.unwrap();
        assert_eq!(cache.read(good).unwrap().available, 777);
    }
}
