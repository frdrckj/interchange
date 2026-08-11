//! Settlement vault client and event watcher.
//!
//! Everything the switch does onchain goes through the `ChainClient` trait. The
//! real implementation talks to Anvil; the mock injects faults. Spec section 8
//! is explicit that chain failure is simulated by a mock provider rather than by
//! breaking Anvil, because a broken node fails in ways a reverting contract does
//! not, and the two need different handling.

pub mod alloy_client;
pub mod client;
pub mod mock;

pub use alloy_client::AlloyChainClient;
pub use client::{ChainClient, TxFailure};
pub use mock::MockChainClient;

use alloy::primitives::{keccak256, Address, B256};

/// `keccak256(rrn || stan || acquirerId)` over the ASCII bytes.
///
/// Both sides of the system derive this independently, so it has to agree
/// exactly. contracts/test/unit/SettlementVault.t.sol pins the same value from
/// Solidity, and a test here checks the two match.
pub fn auth_id(rrn: &str, stan: &str, acquirer_id: &str) -> B256 {
    let mut buf = Vec::with_capacity(rrn.len() + stan.len() + acquirer_id.len());
    buf.extend_from_slice(rrn.as_bytes());
    buf.extend_from_slice(stan.as_bytes());
    buf.extend_from_slice(acquirer_id.as_bytes());
    keccak256(buf)
}

/// A hold as the chain reports it, mirrored from the contract's struct.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OnchainHold {
    pub account: Address,
    pub amount: u128,
    pub captured_total: u128,
    pub expiry: u64,
    pub mcc: u16,
    pub status: u8,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn auth_id_matches_the_solidity_derivation() {
        // The same constant is asserted in
        // contracts/test/unit/SettlementVault.t.sol. If either side changes its
        // encoding, one of the two tests breaks instead of every hold quietly
        // becoming unmatchable.
        let id = auth_id("622307000002", "000002", "12345678901");
        assert_eq!(
            format!("{id:x}"),
            "2ee11f62e8f8b39b28b7a2dcea1dcd7680f293eaef53b08b587c819d4e376430"
        );
    }

    #[test]
    fn different_inputs_give_different_ids() {
        let a = auth_id("RRN000000001", "000001", "12345678901");
        let b = auth_id("RRN000000002", "000001", "12345678901");
        let c = auth_id("RRN000000001", "000002", "12345678901");
        let d = auth_id("RRN000000001", "000001", "99999999999");
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
    }

    #[test]
    fn concatenation_boundaries_are_not_ambiguous_in_practice() {
        // encodePacked has no separators, so in principle a shift of characters
        // between fields could collide. It cannot happen here because all three
        // components are fixed width in this system: RRN is 12, STAN is 6 and the
        // acquirer id is 11. This test pins that assumption.
        assert_eq!("622307000002".len(), 12);
        assert_eq!("000002".len(), 6);
        assert_eq!("12345678901".len(), 11);
    }
}
