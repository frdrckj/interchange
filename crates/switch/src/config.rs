use crate::policy::Limits;
use serde::Deserialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

/// Only the sections the switch actually reads. serde ignores the rest of
/// switch.toml, so later phases add their own structs as they start using them.
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub listen: SocketAddr,
    pub acquirer_id: String,
    pub spec: SpecPaths,
    pub chain: ChainConfig,
    #[serde(default)]
    pub cache: crate::cache::CacheConfig,
    pub limits: Limits,
    pub hold: HoldConfig,
    #[serde(default)]
    pub ledger: LedgerConfig,
}

/// Where the switch keeps its own books.
///
/// The config file has carried this section for a while; until now nothing
/// read it, so the ledger existed and was never written to.
#[derive(Debug, Clone, Deserialize)]
pub struct LedgerConfig {
    pub url: String,
}

impl Default for LedgerConfig {
    fn default() -> Self {
        LedgerConfig {
            url: "sqlite://run/interchange.db?mode=rwc".into(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpecPaths {
    pub fields: PathBuf,
    pub currencies: PathBuf,
    pub mcc: PathBuf,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ChainConfig {
    pub rpc_url: String,
    pub vault: String,
    #[serde(default = "one")]
    pub confirmations: u64,
}

fn one() -> u64 {
    1
}

impl ChainConfig {
    /// Anvil only. Checked at start up rather than trusted, because the cost of
    /// being wrong is pointing a simulation at somebody's real money.
    pub fn is_loopback(&self) -> bool {
        let Some(rest) = self
            .rpc_url
            .strip_prefix("http://")
            .or_else(|| self.rpc_url.strip_prefix("https://"))
            .or_else(|| self.rpc_url.strip_prefix("ws://"))
            .or_else(|| self.rpc_url.strip_prefix("wss://"))
        else {
            return false;
        };
        // A bracketed IPv6 literal contains colons, so it cannot be split on one.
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
}

#[derive(Debug, Clone, Copy, Deserialize)]
pub struct HoldConfig {
    pub expiry_secs: i64,
}

/// Which card maps to which vault account.
#[derive(Debug, Clone, Deserialize)]
pub struct AccountEntry {
    pub pan: String,
    pub address: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Accounts {
    #[serde(default)]
    pub accounts: Vec<AccountEntry>,
}

impl Accounts {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        let raw = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        Ok(toml::from_str(&raw)?)
    }
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        let raw = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        Ok(toml::from_str(&raw)?)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    fn chain(url: &str) -> ChainConfig {
        ChainConfig {
            rpc_url: url.into(),
            vault: "0x0000000000000000000000000000000000000000".into(),
            confirmations: 1,
        }
    }

    #[test]
    fn the_shipped_config_parses() {
        let c = Config::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/switch.toml"
        ))
        .unwrap();
        assert_eq!(c.cache.max_staleness_blocks, 50);
        assert_eq!(c.cache.staleness_haircut_max_bps, 2500);
        assert!(c.limits.blocked_mccs.contains(&7995));
        assert!(c.chain.is_loopback());
    }

    #[test]
    fn loopback_endpoints_are_accepted() {
        for url in [
            "http://127.0.0.1:8545",
            "http://localhost:8545",
            "ws://127.0.0.1:8545",
            "http://[::1]:8545",
        ] {
            assert!(chain(url).is_loopback(), "{url}");
        }
    }

    #[test]
    fn anything_off_the_machine_is_refused() {
        // The check that keeps a simulation away from real money.
        for url in [
            "https://mainnet.infura.io/v3/abc",
            "https://eth.llamarpc.com",
            "http://10.0.0.5:8545",
            "http://127.0.0.1.evil.com:8545",
            "http://sepolia.example.org",
            "",
            "127.0.0.1:8545",
        ] {
            assert!(!chain(url).is_loopback(), "{url} should be refused");
        }
    }
}
