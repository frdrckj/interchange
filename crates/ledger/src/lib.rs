//! Double entry hold and capture ledger over SQLite.
//!
//! The switch's own books, kept so that reconciliation has something to compare
//! the clearing file and the chain against. Nothing here stores a card number:
//! the only card identifier is a keccak256 token, and the schema has no column
//! a PAN could be written to by mistake.

pub mod models;
pub mod store;

pub use models::{ClearingRecord, EntryKind, HoldRecord, HoldStatus, LedgerAccount, Posting};
pub use store::LedgerStore;

#[derive(Debug, thiserror::Error)]
pub enum LedgerError {
    #[error("database: {0}")]
    Db(#[from] sqlx::Error),

    #[error("migration: {0}")]
    Migrate(#[from] sqlx::migrate::MigrateError),

    #[error("unknown hold status {0:?} in the database")]
    UnknownStatus(String),

    #[error("no hold for auth id {0}")]
    UnknownHold(String),

    #[error("{kind} entry postings sum to {sum}, they must sum to zero")]
    Unbalanced { kind: &'static str, sum: i64 },

    #[error("hold {auth_id} is {status}, so nothing more can move against it")]
    HoldNotOpen {
        auth_id: String,
        status: models::HoldStatus,
    },

    #[error("hold {auth_id}: capturing to {requested} exceeds the ceiling of {ceiling}")]
    ExceedsCaptureCeiling {
        auth_id: String,
        requested: i64,
        ceiling: i64,
    },

    #[error("amount {0} is not a positive number of minor units")]
    BadAmount(i64),
}
