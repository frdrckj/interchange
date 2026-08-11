//! Three way reconciliation across the switch ledger, the acquirer's clearing
//! file, and what actually happened onchain.
//!
//! Reconciliation is the part that proves the rest of the system works. Every
//! other component can be individually correct and the whole still be wrong,
//! because the three views are produced at different times by different parties
//! and only agreeing with each other makes any of them evidence.

pub mod breaks;
pub mod report;
pub mod sources;

pub use breaks::{Break, BreakCode, Reconciler};
pub use report::Report;
pub use sources::{AuthRecord, ChainEvent, ChainEventKind, ClearingRecord};

#[derive(Debug, thiserror::Error)]
pub enum ReconError {
    #[error("reading {path}: {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("{path} line {line}: {source}")]
    Parse {
        path: String,
        line: usize,
        #[source]
        source: serde_json::Error,
    },

    #[error("ledger: {0}")]
    Ledger(#[from] ledger::LedgerError),

    #[error("currency table: {0}")]
    Currency(#[from] iso8583::CodecError),
}
