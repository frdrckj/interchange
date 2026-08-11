use alloy::primitives::{Address, B256};
use async_trait::async_trait;
use std::fmt;

/// Why a chain write did not land.
///
/// The split is the whole point. A revert is the contract saying no, and saying
/// it again will get the same answer, so retrying is pointless and would only
/// burn gas and time. A transient failure is the transport saying it did not
/// hear us, where the transaction may or may not have landed, and retrying is
/// both safe and necessary. Spec section 5.3 turns on exactly this distinction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TxFailure {
    /// RPC timeout, nonce gap, connection refused. Retry with backoff.
    Transient(String),
    /// The contract rejected it. Do not retry.
    Reverted(String),
}

impl TxFailure {
    pub fn retryable(&self) -> bool {
        matches!(self, TxFailure::Transient(_))
    }

    pub fn reason(&self) -> &str {
        match self {
            TxFailure::Transient(m) | TxFailure::Reverted(m) => m,
        }
    }
}

impl fmt::Display for TxFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TxFailure::Transient(m) => write!(f, "transient: {m}"),
            TxFailure::Reverted(m) => write!(f, "reverted: {m}"),
        }
    }
}

impl std::error::Error for TxFailure {}

/// What the switch needs from the chain.
///
/// Narrow on purpose. Everything the delegate can do onchain is these three
/// calls plus reading a balance, so the blast radius of the delegate key is
/// visible in one place.
#[async_trait]
pub trait ChainClient: Send + Sync + fmt::Debug {
    async fn lock(
        &self,
        auth_id: B256,
        account: Address,
        amount: u128,
        expiry: u64,
        mcc: u16,
    ) -> Result<B256, TxFailure>;

    async fn capture(&self, auth_id: B256, amount: u128) -> Result<B256, TxFailure>;

    async fn release(&self, auth_id: B256) -> Result<B256, TxFailure>;

    /// Balance minus everything reserved, as the chain currently sees it.
    async fn available_balance(&self, account: Address) -> Result<u128, TxFailure>;

    async fn block_number(&self) -> Result<u64, TxFailure>;
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn only_transient_failures_are_worth_retrying() {
        assert!(TxFailure::Transient("timeout".into()).retryable());
        assert!(!TxFailure::Reverted("InsufficientAvailable".into()).retryable());
    }

    #[test]
    fn the_reason_survives_display() {
        let t = TxFailure::Transient("nonce too low".into());
        assert!(t.to_string().contains("nonce too low"));
        assert_eq!(t.reason(), "nonce too low");
    }
}
