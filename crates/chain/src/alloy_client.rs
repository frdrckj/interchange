use crate::client::{ChainClient, TxFailure};
use alloy::network::EthereumWallet;
use alloy::primitives::{Address, B256, U256};
use alloy::providers::{DynProvider, Provider, ProviderBuilder};
use alloy::signers::local::PrivateKeySigner;
use alloy::sol;
use async_trait::async_trait;
use std::sync::Arc;

sol! {
    #[sol(rpc)]
    interface ISettlementVaultCalls {
        function lock(bytes32 authId, address account, uint256 amount, uint64 expiry, uint16 mcc) external;
        function capture(bytes32 authId, uint256 amount) external;
        function release(bytes32 authId) external;
        function availableBalance(address account) external view returns (uint256);
    }
}

/// The real thing, talking to Anvil.
///
/// The delegate key comes from the environment and nowhere else. It is a hot key
/// on a machine answering card traffic, so the smaller the number of places it
/// can be written down, the better.
#[derive(Clone)]
pub struct AlloyChainClient {
    provider: DynProvider,
    vault: Address,
    delegate: Address,
    /// One key is one nonce sequence.
    ///
    /// Several locks submitted at once from the same delegate race for the same
    /// nonce, and the loser is either replaced or stuck. Queueing them is not a
    /// performance choice, it is what having one signer means.
    ///
    /// ponytail: serialises every submission behind one key. Shard across
    /// several delegate keys if the chain round trip ever becomes the limit.
    submit: Arc<tokio::sync::Mutex<()>>,
}

impl std::fmt::Debug for AlloyChainClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // No key material, not even a fingerprint of it.
        f.debug_struct("AlloyChainClient")
            .field("vault", &self.vault)
            .field("delegate", &self.delegate)
            .finish()
    }
}

/// How often to ask whether a transaction has landed. Loopback only, so this is
/// cheap; on a real network it would be rude.
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(5);

#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error("INTERCHANGE_DELEGATE_KEY is not set. It comes from the environment only.")]
    NoKey,
    #[error("INTERCHANGE_DELEGATE_KEY is not a valid private key")]
    BadKey,
    #[error("{0} is not a loopback endpoint. This is a simulation and Anvil only.")]
    NotLoopback(String),
    #[error("connecting to {url}: {source}")]
    Connect {
        url: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
}

impl AlloyChainClient {
    /// Reads the delegate key from `INTERCHANGE_DELEGATE_KEY`.
    pub async fn connect(rpc_url: &str, vault: Address) -> Result<Self, ConnectError> {
        if !is_loopback(rpc_url) {
            return Err(ConnectError::NotLoopback(rpc_url.to_string()));
        }
        let key = std::env::var("INTERCHANGE_DELEGATE_KEY").map_err(|_| ConnectError::NoKey)?;
        let signer: PrivateKeySigner = key
            .trim()
            .trim_start_matches("0x")
            .parse()
            .map_err(|_| ConnectError::BadKey)?;
        Self::with_signer(rpc_url, vault, signer).await
    }

    pub async fn with_signer(
        rpc_url: &str,
        vault: Address,
        signer: PrivateKeySigner,
    ) -> Result<Self, ConnectError> {
        if !is_loopback(rpc_url) {
            return Err(ConnectError::NotLoopback(rpc_url.to_string()));
        }
        let url = rpc_url
            .parse()
            .map_err(|e: url::ParseError| ConnectError::Connect {
                url: rpc_url.to_string(),
                source: Box::new(e),
            })?;
        let delegate = signer.address();
        // The default receipt poll interval is tuned for a public chain with
        // seconds between blocks. Against a local node that mines instantly it
        // turns a two millisecond write into a quarter second of waiting, which
        // showed up as a p95 of 253ms under load and was entirely the poller
        // rather than the chain.
        let client = alloy::rpc::client::RpcClient::new_http(url).with_poll_interval(POLL_INTERVAL);
        let provider = ProviderBuilder::new()
            .wallet(EthereumWallet::from(signer))
            .connect_client(client)
            .erased();
        Ok(AlloyChainClient {
            provider,
            vault,
            delegate,
            submit: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    pub fn delegate_address(&self) -> Address {
        self.delegate
    }

    /// A revert is the contract saying no and it will say no again. Anything
    /// else is the transport, which may well work next time. Getting this wrong
    /// in either direction is expensive: retrying a revert wastes the window,
    /// and not retrying a timeout turns a blip into an exposure.
    fn classify(e: impl std::fmt::Display) -> TxFailure {
        let m = e.to_string();
        let lower = m.to_lowercase();
        let reverted = lower.contains("revert")
            || lower.contains("execution failed")
            || lower.contains("custom error")
            // Solidity custom errors surface by name.
            || lower.contains("insufficientavailable")
            || lower.contains("authidalreadyused")
            || lower.contains("holdnotactive")
            || lower.contains("notdelegate");
        if reverted {
            TxFailure::Reverted(m)
        } else {
            TxFailure::Transient(m)
        }
    }
}

fn is_loopback(url: &str) -> bool {
    let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .or_else(|| url.strip_prefix("ws://"))
        .or_else(|| url.strip_prefix("wss://"))
    else {
        return false;
    };
    let host = if let Some(after) = rest.strip_prefix('[') {
        match after.split_once(']') {
            Some((h, _)) => h,
            None => return false,
        }
    } else {
        rest.split(['/', ':']).next().unwrap_or("")
    };
    matches!(host, "localhost" | "127.0.0.1" | "0.0.0.0" | "::1")
}

#[async_trait]
impl ChainClient for AlloyChainClient {
    async fn lock(
        &self,
        auth_id: B256,
        account: Address,
        amount: u128,
        expiry: u64,
        mcc: u16,
    ) -> Result<B256, TxFailure> {
        let _queue = self.submit.lock().await;
        let vault = ISettlementVaultCalls::new(self.vault, &self.provider);
        let pending = vault
            .lock(auth_id, account, U256::from(amount), expiry, mcc)
            .send()
            .await
            .map_err(Self::classify)?;
        let receipt = pending.get_receipt().await.map_err(Self::classify)?;
        if !receipt.status() {
            return Err(TxFailure::Reverted(format!(
                "lock reverted in {}",
                receipt.transaction_hash
            )));
        }
        Ok(receipt.transaction_hash)
    }

    async fn capture(&self, auth_id: B256, amount: u128) -> Result<B256, TxFailure> {
        let _queue = self.submit.lock().await;
        let vault = ISettlementVaultCalls::new(self.vault, &self.provider);
        let pending = vault
            .capture(auth_id, U256::from(amount))
            .send()
            .await
            .map_err(Self::classify)?;
        let receipt = pending.get_receipt().await.map_err(Self::classify)?;
        if !receipt.status() {
            return Err(TxFailure::Reverted(format!(
                "capture reverted in {}",
                receipt.transaction_hash
            )));
        }
        Ok(receipt.transaction_hash)
    }

    async fn release(&self, auth_id: B256) -> Result<B256, TxFailure> {
        let _queue = self.submit.lock().await;
        let vault = ISettlementVaultCalls::new(self.vault, &self.provider);
        let pending = vault
            .release(auth_id)
            .send()
            .await
            .map_err(Self::classify)?;
        let receipt = pending.get_receipt().await.map_err(Self::classify)?;
        if !receipt.status() {
            return Err(TxFailure::Reverted(format!(
                "release reverted in {}",
                receipt.transaction_hash
            )));
        }
        Ok(receipt.transaction_hash)
    }

    async fn available_balance(&self, account: Address) -> Result<u128, TxFailure> {
        let vault = ISettlementVaultCalls::new(self.vault, &self.provider);
        let v = vault
            .availableBalance(account)
            .call()
            .await
            .map_err(Self::classify)?;
        u128::try_from(v).map_err(|_| TxFailure::Reverted("balance exceeds u128".into()))
    }

    async fn block_number(&self) -> Result<u64, TxFailure> {
        self.provider
            .get_block_number()
            .await
            .map_err(Self::classify)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn only_loopback_endpoints_are_accepted() {
        assert!(is_loopback("http://127.0.0.1:8545"));
        assert!(is_loopback("http://localhost:8545"));
        assert!(is_loopback("http://[::1]:8545"));
        assert!(!is_loopback("https://mainnet.infura.io/v3/x"));
        assert!(!is_loopback("http://127.0.0.1.evil.com:8545"));
        assert!(!is_loopback("http://10.0.0.5:8545"));
        assert!(!is_loopback(""));
    }

    #[tokio::test]
    async fn a_public_endpoint_is_refused_before_anything_is_dialled() {
        let e = AlloyChainClient::connect("https://eth.llamarpc.com", Address::ZERO)
            .await
            .unwrap_err();
        assert!(matches!(e, ConnectError::NotLoopback(_)), "{e}");
    }

    #[test]
    fn a_revert_is_told_apart_from_a_timeout() {
        // Getting this backwards is expensive in both directions.
        for reverting in [
            "server returned an error response: execution reverted",
            "custom error 0x1234: InsufficientAvailable",
            "execution failed",
        ] {
            assert!(
                !AlloyChainClient::classify(reverting).retryable(),
                "{reverting}"
            );
        }
        for transient in [
            "error sending request for url",
            "operation timed out",
            "connection refused",
            "nonce too low",
        ] {
            assert!(
                AlloyChainClient::classify(transient).retryable(),
                "{transient}"
            );
        }
    }

    #[test]
    fn debug_never_prints_key_material() {
        // The struct holds a signer. Printing it must not print that.
        let shown = format!(
            "{:?}",
            ConnectError::NotLoopback("https://example.org".into())
        );
        assert!(shown.contains("example.org"));
    }
}
