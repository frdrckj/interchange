use serde::Deserialize;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

/// Only the sections this phase reads. serde ignores the rest of switch.toml,
/// so later phases add their own structs as they start using them.
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    pub listen: SocketAddr,
    pub acquirer_id: String,
    pub spec: SpecPaths,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SpecPaths {
    pub fields: PathBuf,
    pub currencies: PathBuf,
    pub mcc: PathBuf,
}

impl Config {
    pub fn load(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        let raw = std::fs::read_to_string(path)
            .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        Ok(toml::from_str(&raw)?)
    }
}
