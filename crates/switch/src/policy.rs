use crate::handler::ResponseCode;
use chrono::{DateTime, Datelike, Utc};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Limits {
    /// Ceiling on what one account may authorize in a day, in the transaction's
    /// own currency minor units.
    pub daily_amount_minor: i64,
    /// How many authorizations inside the window before we stop.
    pub velocity_count: u32,
    pub velocity_window_secs: i64,
    /// Categories this programme does not serve. Gambling and crypto purchase
    /// are the usual two.
    pub blocked_mccs: Vec<u16>,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            daily_amount_minor: 500_000,
            velocity_count: 20,
            velocity_window_secs: 3600,
            blocked_mccs: vec![7995, 6011],
        }
    }
}

/// What the account has been doing lately, as the switch sees it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecentActivity {
    /// Authorized today in the transaction's currency, minor units.
    pub spend_today_minor: i64,
    /// Authorizations inside the velocity window.
    pub count_in_window: u32,
}

impl Limits {
    pub fn blocks(&self, mcc: u16) -> bool {
        self.blocked_mccs.contains(&mcc)
    }

    /// Everything that does not depend on the balance. Returns the first reason
    /// to decline, or None to carry on.
    pub fn check(
        &self,
        mcc: u16,
        amount_minor: i64,
        activity: RecentActivity,
    ) -> Option<ResponseCode> {
        if self.blocks(mcc) {
            return Some(ResponseCode::NotPermitted);
        }
        if activity.count_in_window >= self.velocity_count {
            return Some(ResponseCode::NotPermitted);
        }
        if activity
            .spend_today_minor
            .checked_add(amount_minor)
            .is_none_or(|total| total > self.daily_amount_minor)
        {
            return Some(ResponseCode::ExceedsWithdrawalLimit);
        }
        None
    }
}

/// DE 14 is YYMM and the card is good through the end of that month.
///
/// Two digit years are read as 2000 to 2099. That is wrong in 2100 and correct
/// for every card that will ever touch this simulation.
pub fn card_expired(de14: &str, now: DateTime<Utc>) -> bool {
    let Some((yy, mm)) = parse_yymm(de14) else {
        // An unparseable expiry is not an expired card, it is a malformed
        // message, and the caller answers that separately.
        return false;
    };
    let year = 2000 + yy as i32;
    (year, mm) < (now.year(), now.month())
}

pub fn expiry_is_wellformed(de14: &str) -> bool {
    parse_yymm(de14).is_some()
}

fn parse_yymm(s: &str) -> Option<(u32, u32)> {
    if s.len() != 4 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let yy: u32 = s.get(..2)?.parse().ok()?;
    let mm: u32 = s.get(2..)?.parse().ok()?;
    if !(1..=12).contains(&mm) {
        return None;
    }
    Some((yy, mm))
}

/// DE 3 is TTFFTT. Only the transaction type matters here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionType {
    Purchase,
    CashWithdrawal,
    Refund,
}

pub fn transaction_type(de3: &str) -> Option<TransactionType> {
    match de3.get(..2)? {
        "00" => Some(TransactionType::Purchase),
        "01" => Some(TransactionType::CashWithdrawal),
        "20" => Some(TransactionType::Refund),
        _ => None,
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn now() -> DateTime<Utc> {
        // 2026-08-11
        Utc.with_ymd_and_hms(2026, 8, 11, 12, 0, 0)
            .single()
            .unwrap_or_default()
    }

    #[test]
    fn a_card_is_good_through_the_last_day_of_its_month() {
        assert!(
            !card_expired("2608", now()),
            "expires this month, still good"
        );
        assert!(!card_expired("2609", now()));
        assert!(!card_expired("3012", now()));
        assert!(card_expired("2607", now()), "last month");
        assert!(card_expired("2512", now()));
    }

    #[test]
    fn a_malformed_expiry_is_not_reported_as_expired() {
        // 54 would tell the cardholder their card is out of date, which is a
        // different problem from the acquirer sending nonsense.
        assert!(!card_expired("XXXX", now()));
        assert!(!card_expired("", now()));
        assert!(!card_expired("2613", now()), "month 13 is malformed");
        assert!(!expiry_is_wellformed("2613"));
        assert!(!expiry_is_wellformed("2600"));
        assert!(expiry_is_wellformed("2601"));
        assert!(expiry_is_wellformed("2612"));
    }

    #[test]
    fn processing_codes_from_the_spec_table() {
        assert_eq!(transaction_type("000000"), Some(TransactionType::Purchase));
        assert_eq!(
            transaction_type("010000"),
            Some(TransactionType::CashWithdrawal)
        );
        assert_eq!(transaction_type("200000"), Some(TransactionType::Refund));
        assert_eq!(transaction_type("990000"), None);
        assert_eq!(transaction_type(""), None);
    }

    #[test]
    fn a_blocked_category_is_refused() {
        let l = Limits::default();
        assert_eq!(
            l.check(7995, 100, RecentActivity::default()),
            Some(ResponseCode::NotPermitted)
        );
        assert_eq!(l.check(5812, 100, RecentActivity::default()), None);
    }

    #[test]
    fn velocity_stops_at_the_limit_not_after_it() {
        let l = Limits::default();
        let at_limit = RecentActivity {
            spend_today_minor: 0,
            count_in_window: l.velocity_count,
        };
        assert_eq!(
            l.check(5812, 100, at_limit),
            Some(ResponseCode::NotPermitted)
        );

        let just_under = RecentActivity {
            spend_today_minor: 0,
            count_in_window: l.velocity_count - 1,
        };
        assert_eq!(l.check(5812, 100, just_under), None);
    }

    #[test]
    fn the_daily_limit_counts_this_transaction_too() {
        let l = Limits::default();
        let spent = RecentActivity {
            spend_today_minor: l.daily_amount_minor - 100,
            count_in_window: 0,
        };
        assert_eq!(
            l.check(5812, 100, spent),
            None,
            "exactly at the limit is fine"
        );
        assert_eq!(
            l.check(5812, 101, spent),
            Some(ResponseCode::ExceedsWithdrawalLimit)
        );
    }

    #[test]
    fn a_daily_total_that_would_overflow_declines_rather_than_wrapping() {
        let l = Limits::default();
        let spent = RecentActivity {
            spend_today_minor: i64::MAX,
            count_in_window: 0,
        };
        assert_eq!(
            l.check(5812, 1, spent),
            Some(ResponseCode::ExceedsWithdrawalLimit)
        );
    }

    #[test]
    fn a_blocked_category_wins_over_a_limit_breach() {
        // Order matters only for which code the cardholder sees, but it should be
        // stable rather than accidental.
        let l = Limits::default();
        let maxed = RecentActivity {
            spend_today_minor: l.daily_amount_minor,
            count_in_window: 0,
        };
        assert_eq!(l.check(7995, 1, maxed), Some(ResponseCode::NotPermitted));
    }
}
