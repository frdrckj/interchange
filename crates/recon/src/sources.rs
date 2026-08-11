use crate::ReconError;
use serde::{Deserialize, Serialize};
use std::path::Path;

/// What the switch says it authorized.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthRecord {
    pub rrn: String,
    pub stan: String,
    pub acquirer_id: String,
    /// DE 7, the second half of the fallback matching key.
    pub transmission: String,
    pub amount_minor: i64,
    /// Authorized amount plus MCC tolerance, fixed when the hold was taken.
    pub max_capture_minor: i64,
    pub currency: u16,
    pub mcc: u16,
    pub status: String,
    pub captured_minor: i64,
    pub exposed_minor: i64,
}

impl AuthRecord {
    pub fn expired(&self) -> bool {
        self.status == "expired"
    }

    pub fn exposed(&self) -> bool {
        self.status == "exposed" || self.exposed_minor > 0
    }
}

/// What the acquirer presented for clearing.
pub type ClearingRecord = terminal_sim::clearing_file::ClearingLine;

/// What the chain actually recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChainEventKind {
    Locked,
    Captured,
    Released,
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChainEvent {
    /// Hex of keccak256(rrn || stan || acquirerId), no 0x prefix.
    pub auth_id: String,
    pub kind: ChainEventKind,
    /// Token minor units, which is not the transaction currency.
    pub amount_token: u128,
    pub block: u64,
}

/// Newline delimited JSON, same shape as the clearing file.
///
/// Three sources, three files, one function of them. Keeping recon a pure
/// function of its inputs is what makes every break category testable without
/// standing up a switch, a chain and an acquirer first.
pub fn read_ndjson<T: for<'de> Deserialize<'de>>(
    path: impl AsRef<Path>,
) -> Result<Vec<T>, ReconError> {
    let path = path.as_ref();
    let raw = std::fs::read_to_string(path).map_err(|source| ReconError::Io {
        path: path.display().to_string(),
        source,
    })?;
    let mut out = Vec::new();
    for (n, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        out.push(
            serde_json::from_str(line).map_err(|source| ReconError::Parse {
                path: path.display().to_string(),
                line: n + 1,
                source,
            })?,
        );
    }
    Ok(out)
}

pub fn write_ndjson<T: Serialize>(path: impl AsRef<Path>, rows: &[T]) -> Result<(), ReconError> {
    use std::io::Write;
    let path = path.as_ref();
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir).map_err(|source| ReconError::Io {
                path: dir.display().to_string(),
                source,
            })?;
        }
    }
    let mut f = std::fs::File::create(path).map_err(|source| ReconError::Io {
        path: path.display().to_string(),
        source,
    })?;
    for r in rows {
        let line = serde_json::to_string(r).map_err(|source| ReconError::Parse {
            path: path.display().to_string(),
            line: 0,
            source,
        })?;
        writeln!(f, "{line}").map_err(|source| ReconError::Io {
            path: path.display().to_string(),
            source,
        })?;
    }
    Ok(())
}

/// Pull the switch's own view out of the ledger.
pub async fn auths_from_ledger(store: &ledger::LedgerStore) -> Result<Vec<AuthRecord>, ReconError> {
    Ok(store
        .all_holds()
        .await?
        .into_iter()
        .map(|h| AuthRecord {
            rrn: h.rrn,
            stan: h.stan,
            acquirer_id: h.acquirer_id,
            // The ledger does not keep DE 7 as its own column; the RRN is the
            // primary key here and the fallback is only needed when a clearing
            // file carries no RRN at all.
            transmission: String::new(),
            amount_minor: h.amount_minor,
            max_capture_minor: h.max_capture_minor,
            currency: h.currency,
            mcc: h.mcc,
            status: h.status.to_string(),
            captured_minor: h.captured_minor,
            exposed_minor: h.exposed_minor,
        })
        .collect())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn chain_events_round_trip_through_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chain.ndjson");
        let events = vec![
            ChainEvent {
                auth_id: "aa".repeat(32),
                kind: ChainEventKind::Locked,
                amount_token: 12_340_000,
                block: 101,
            },
            ChainEvent {
                auth_id: "aa".repeat(32),
                kind: ChainEventKind::Captured,
                amount_token: 11_800_000,
                block: 105,
            },
        ];
        write_ndjson(&path, &events).unwrap();
        let back: Vec<ChainEvent> = read_ndjson(&path).unwrap();
        assert_eq!(back, events);
    }

    #[test]
    fn a_malformed_line_names_its_line_number() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bad.ndjson");
        std::fs::write(&path, "\n\n{\"nope\":1}\n").unwrap();
        let err = read_ndjson::<ChainEvent>(&path).unwrap_err();
        assert!(err.to_string().contains("line 3"), "{err}");
    }

    #[test]
    fn a_missing_file_says_which_one() {
        let err = read_ndjson::<ChainEvent>("/no/such/path.ndjson").unwrap_err();
        assert!(err.to_string().contains("/no/such/path.ndjson"), "{err}");
    }
}
