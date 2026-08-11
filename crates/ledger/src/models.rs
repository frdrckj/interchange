use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Where a hold is in its life.
///
/// Mirrors the contract's HoldStatus with one addition. Exposed has no onchain
/// equivalent because it describes a state the chain does not know about: the
/// acquirer was told the transaction was approved and the lock afterwards did
/// not land. That gap is the whole reason this project exists, so it gets a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoldStatus {
    /// Reserved in memory, response already sent, lock not yet confirmed.
    Pending,
    /// Lock confirmed onchain.
    Active,
    Captured,
    Released,
    Expired,
    /// Approved to the acquirer, then the chain write failed for good.
    Exposed,
}

impl HoldStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            HoldStatus::Pending => "pending",
            HoldStatus::Active => "active",
            HoldStatus::Captured => "captured",
            HoldStatus::Released => "released",
            HoldStatus::Expired => "expired",
            HoldStatus::Exposed => "exposed",
        }
    }

    /// Whether more money can still move against this hold.
    pub fn open(self) -> bool {
        matches!(self, HoldStatus::Pending | HoldStatus::Active)
    }
}

impl fmt::Display for HoldStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for HoldStatus {
    type Err = crate::LedgerError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "pending" => Ok(HoldStatus::Pending),
            "active" => Ok(HoldStatus::Active),
            "captured" => Ok(HoldStatus::Captured),
            "released" => Ok(HoldStatus::Released),
            "expired" => Ok(HoldStatus::Expired),
            "exposed" => Ok(HoldStatus::Exposed),
            other => Err(crate::LedgerError::UnknownStatus(other.to_string())),
        }
    }
}

/// The accounts a posting can name.
///
/// Deliberately small. A cardholder's money is either theirs to spend, reserved
/// against an authorization, or gone to the merchant, and every movement is
/// between two of those.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerAccount {
    /// Cardholder funds not reserved by anything.
    CardholderAvailable,
    /// Cardholder funds reserved by a live authorization.
    CardholderHeld,
    /// Settled to the merchant.
    Settlement,
    /// Approved but never backed onchain. The contra account for a shortfall.
    Exposure,
}

impl LedgerAccount {
    pub fn as_str(self) -> &'static str {
        match self {
            LedgerAccount::CardholderAvailable => "cardholder_available",
            LedgerAccount::CardholderHeld => "cardholder_held",
            LedgerAccount::Settlement => "settlement",
            LedgerAccount::Exposure => "exposure",
        }
    }
}

impl fmt::Display for LedgerAccount {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    Hold,
    Capture,
    Release,
    Expire,
    Exposure,
}

impl EntryKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EntryKind::Hold => "hold",
            EntryKind::Capture => "capture",
            EntryKind::Release => "release",
            EntryKind::Expire => "expire",
            EntryKind::Exposure => "exposure",
        }
    }
}

/// One side of a movement. Debits positive, credits negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Posting {
    pub account: LedgerAccount,
    pub amount_minor: i64,
    pub currency: u16,
}

impl Posting {
    pub fn debit(account: LedgerAccount, amount_minor: i64, currency: u16) -> Self {
        Posting {
            account,
            amount_minor,
            currency,
        }
    }

    pub fn credit(account: LedgerAccount, amount_minor: i64, currency: u16) -> Self {
        Posting {
            account,
            amount_minor: -amount_minor,
            currency,
        }
    }
}

/// A hold as the switch knows it. No card number anywhere, by construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldRecord {
    pub auth_id: String,
    pub rrn: String,
    pub stan: String,
    pub acquirer_id: String,
    pub pan_token: String,
    pub address: String,
    pub amount_minor: i64,
    /// Authorized amount plus MCC tolerance, fixed at authorization time.
    pub max_capture_minor: i64,
    pub currency: u16,
    pub mcc: u16,
    pub expiry: i64,
    pub auth_code: String,
    pub status: HoldStatus,
    pub captured_minor: i64,
    pub exposed_minor: i64,
    pub chain_tx: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClearingRecord {
    pub rrn: String,
    pub stan: String,
    pub acquirer_id: String,
    pub amount_minor: i64,
    pub currency: u16,
    pub mcc: u16,
    pub presented_at: String,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trips_through_its_string_form() {
        for s in [
            HoldStatus::Pending,
            HoldStatus::Active,
            HoldStatus::Captured,
            HoldStatus::Released,
            HoldStatus::Expired,
            HoldStatus::Exposed,
        ] {
            assert_eq!(s.as_str().parse::<HoldStatus>().unwrap(), s);
        }
    }

    #[test]
    fn an_unknown_status_is_an_error_not_a_default() {
        // Reading a row written by a newer build must fail loudly rather than
        // quietly becoming Pending.
        assert!("settled".parse::<HoldStatus>().is_err());
        assert!("".parse::<HoldStatus>().is_err());
    }

    #[test]
    fn only_pending_and_active_can_still_move_money() {
        assert!(HoldStatus::Pending.open());
        assert!(HoldStatus::Active.open());
        assert!(!HoldStatus::Captured.open());
        assert!(!HoldStatus::Released.open());
        assert!(!HoldStatus::Expired.open());
        assert!(!HoldStatus::Exposed.open());
    }

    #[test]
    fn a_debit_and_its_credit_cancel() {
        let d = Posting::debit(LedgerAccount::CardholderHeld, 1234, 840);
        let c = Posting::credit(LedgerAccount::CardholderAvailable, 1234, 840);
        assert_eq!(d.amount_minor + c.amount_minor, 0);
    }
}
