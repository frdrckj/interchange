use crate::client::{ChainClient, TxFailure};
use alloy::primitives::{Address, B256};
use async_trait::async_trait;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

/// What the mock should do the next time a given authorization is locked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    /// Fail this many times with a transient error, then succeed.
    TransientTimes(u32),
    /// Fail permanently, the way a contract revert does.
    Revert(String),
}

/// A chain that does what the test tells it to.
///
/// Spec section 8 requires failure injection through a mock rather than by
/// breaking Anvil, and the reason shows up immediately: the approved-but-chain-
/// failed path needs a lock that reverts deterministically on one specific
/// authorization while everything around it keeps working. A broken node cannot
/// do that.
#[derive(Debug, Default)]
pub struct MockChainClient {
    balances: Mutex<HashMap<Address, u128>>,
    faults: Mutex<HashMap<B256, Fault>>,
    /// Applies to whichever authorization locks next, whatever its id turns out
    /// to be. The demo control cannot know the id in advance: it is derived from
    /// an RRN the terminal has not generated yet.
    next_fault: Mutex<Option<Fault>>,
    /// Every lock, capture and release that actually landed, in order.
    pub calls: Mutex<Vec<Call>>,
    block: AtomicU64,
    /// Bumped on every submission, so a test can prove ordering against a socket
    /// write without depending on timing.
    pub submissions: AtomicU64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Lock {
        auth_id: B256,
        account: Address,
        amount: u128,
        expiry: u64,
        mcc: u16,
    },
    Capture {
        auth_id: B256,
        amount: u128,
    },
    Release {
        auth_id: B256,
    },
}

impl MockChainClient {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_balance(self, account: Address, amount: u128) -> Self {
        if let Ok(mut b) = self.balances.lock() {
            b.insert(account, amount);
        }
        self
    }

    pub fn set_balance(&self, account: Address, amount: u128) {
        if let Ok(mut b) = self.balances.lock() {
            b.insert(account, amount);
        }
    }

    /// Arrange for the next lock, whichever it is, to fail.
    pub fn fail_next_lock(&self, fault: Fault) {
        if let Ok(mut f) = self.next_fault.lock() {
            *f = Some(fault);
        }
    }

    /// Arrange for the next lock on this authorization to fail.
    pub fn fail_lock(&self, auth_id: B256, fault: Fault) {
        if let Ok(mut f) = self.faults.lock() {
            f.insert(auth_id, fault);
        }
    }

    pub fn set_block(&self, n: u64) {
        self.block.store(n, Ordering::SeqCst);
    }

    pub fn advance_blocks(&self, n: u64) {
        self.block.fetch_add(n, Ordering::SeqCst);
    }

    pub fn recorded(&self) -> Vec<Call> {
        self.calls.lock().map(|c| c.clone()).unwrap_or_default()
    }

    pub fn submission_count(&self) -> u64 {
        self.submissions.load(Ordering::SeqCst)
    }

    /// Consumes one unit of whatever fault is armed for this authorization.
    fn take_fault(&self, auth_id: B256) -> Option<TxFailure> {
        let mut faults = self.faults.lock().ok()?;
        match faults.get_mut(&auth_id) {
            Some(Fault::Revert(msg)) => Some(TxFailure::Reverted(msg.clone())),
            Some(Fault::TransientTimes(n)) => {
                if *n == 0 {
                    faults.remove(&auth_id);
                    None
                } else {
                    *n -= 1;
                    Some(TxFailure::Transient("injected rpc timeout".into()))
                }
            }
            None => None,
        }
    }

    fn record(&self, call: Call) -> B256 {
        if let Ok(mut c) = self.calls.lock() {
            c.push(call);
        }
        // Deterministic stand-in for a transaction hash.
        let n = self.submissions.load(Ordering::SeqCst);
        let mut h = [0u8; 32];
        h[24..].copy_from_slice(&n.to_be_bytes());
        B256::from(h)
    }
}

#[async_trait]
impl ChainClient for MockChainClient {
    async fn lock(
        &self,
        auth_id: B256,
        account: Address,
        amount: u128,
        expiry: u64,
        mcc: u16,
    ) -> Result<B256, TxFailure> {
        self.submissions.fetch_add(1, Ordering::SeqCst);
        if let Some(f) = self.take_fault(auth_id) {
            return Err(f);
        }
        if let Some(f) = self.next_fault.lock().ok().and_then(|mut f| f.take()) {
            return Err(match f {
                Fault::Revert(r) => TxFailure::Reverted(r),
                Fault::TransientTimes(_) => TxFailure::Transient("injected".into()),
            });
        }
        // Mirror the contract: a lock beyond what is available does not land.
        let free = self
            .balances
            .lock()
            .ok()
            .and_then(|b| b.get(&account).copied())
            .unwrap_or(0);
        if amount > free {
            return Err(TxFailure::Reverted(format!(
                "InsufficientAvailable({amount}, {free})"
            )));
        }
        if let Ok(mut b) = self.balances.lock() {
            b.insert(account, free - amount);
        }
        Ok(self.record(Call::Lock {
            auth_id,
            account,
            amount,
            expiry,
            mcc,
        }))
    }

    async fn capture(&self, auth_id: B256, amount: u128) -> Result<B256, TxFailure> {
        self.submissions.fetch_add(1, Ordering::SeqCst);
        if let Some(f) = self.take_fault(auth_id) {
            return Err(f);
        }
        if let Some(f) = self.next_fault.lock().ok().and_then(|mut f| f.take()) {
            return Err(match f {
                Fault::Revert(r) => TxFailure::Reverted(r),
                Fault::TransientTimes(_) => TxFailure::Transient("injected".into()),
            });
        }
        Ok(self.record(Call::Capture { auth_id, amount }))
    }

    async fn release(&self, auth_id: B256) -> Result<B256, TxFailure> {
        self.submissions.fetch_add(1, Ordering::SeqCst);
        if let Some(f) = self.take_fault(auth_id) {
            return Err(f);
        }
        if let Some(f) = self.next_fault.lock().ok().and_then(|mut f| f.take()) {
            return Err(match f {
                Fault::Revert(r) => TxFailure::Reverted(r),
                Fault::TransientTimes(_) => TxFailure::Transient("injected".into()),
            });
        }
        Ok(self.record(Call::Release { auth_id }))
    }

    async fn available_balance(&self, account: Address) -> Result<u128, TxFailure> {
        Ok(self
            .balances
            .lock()
            .ok()
            .and_then(|b| b.get(&account).copied())
            .unwrap_or(0))
    }

    async fn block_number(&self) -> Result<u64, TxFailure> {
        Ok(self.block.load(Ordering::SeqCst))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use crate::auth_id;

    fn acct() -> Address {
        Address::repeat_byte(0x11)
    }

    #[tokio::test]
    async fn a_lock_within_balance_lands_and_is_recorded() {
        let c = MockChainClient::new().with_balance(acct(), 1000);
        let id = auth_id("RRN000000001", "000001", "12345678901");
        c.lock(id, acct(), 400, 1_790_000_000, 5812).await.unwrap();

        assert_eq!(c.available_balance(acct()).await.unwrap(), 600);
        assert_eq!(
            c.recorded(),
            vec![Call::Lock {
                auth_id: id,
                account: acct(),
                amount: 400,
                expiry: 1_790_000_000,
                mcc: 5812
            }]
        );
    }

    #[tokio::test]
    async fn a_lock_beyond_balance_reverts_like_the_contract_would() {
        let c = MockChainClient::new().with_balance(acct(), 100);
        let id = auth_id("RRN000000001", "000001", "12345678901");
        let err = c.lock(id, acct(), 500, 1, 0).await.unwrap_err();
        assert!(!err.retryable(), "a revert must not be retried");
        assert!(err.reason().contains("InsufficientAvailable"), "{err}");
        assert!(
            c.recorded().is_empty(),
            "a failed lock must not be recorded"
        );
    }

    #[tokio::test]
    async fn an_injected_revert_is_permanent() {
        let c = MockChainClient::new().with_balance(acct(), 1000);
        let id = auth_id("RRN000000002", "000002", "12345678901");
        c.fail_lock(id, Fault::Revert("AuthIdAlreadyUsed".into()));

        for _ in 0..3 {
            let err = c.lock(id, acct(), 100, 1, 0).await.unwrap_err();
            assert!(!err.retryable());
        }
        assert!(c.recorded().is_empty());
    }

    #[tokio::test]
    async fn an_injected_transient_fault_clears_after_its_count() {
        let c = MockChainClient::new().with_balance(acct(), 1000);
        let id = auth_id("RRN000000003", "000003", "12345678901");
        c.fail_lock(id, Fault::TransientTimes(2));

        assert!(c.lock(id, acct(), 100, 1, 0).await.unwrap_err().retryable());
        assert!(c.lock(id, acct(), 100, 1, 0).await.unwrap_err().retryable());
        // Third attempt gets through, which is what a backoff retry depends on.
        assert!(c.lock(id, acct(), 100, 1, 0).await.is_ok());
        assert_eq!(c.recorded().len(), 1);
    }

    #[tokio::test]
    async fn faults_are_scoped_to_one_authorization() {
        // The chain-fail scenario needs exactly this: break one transaction and
        // leave the traffic around it working.
        let c = MockChainClient::new().with_balance(acct(), 1000);
        let doomed = auth_id("RRN000000004", "000004", "12345678901");
        let fine = auth_id("RRN000000005", "000005", "12345678901");
        c.fail_lock(doomed, Fault::Revert("nope".into()));

        assert!(c.lock(doomed, acct(), 100, 1, 0).await.is_err());
        assert!(c.lock(fine, acct(), 100, 1, 0).await.is_ok());
    }

    #[tokio::test]
    async fn every_submission_is_counted_even_when_it_fails() {
        // The ordering test leans on this: it needs to see that a submission was
        // attempted, not only that one succeeded.
        let c = MockChainClient::new().with_balance(acct(), 100);
        let id = auth_id("RRN000000006", "000006", "12345678901");
        c.fail_lock(id, Fault::Revert("nope".into()));
        let _ = c.lock(id, acct(), 10, 1, 0).await;
        assert_eq!(c.submission_count(), 1);
    }
}
