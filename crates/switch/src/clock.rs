use chrono::{DateTime, Datelike, TimeZone, Timelike, Utc};

/// Time, injected.
///
/// Nothing in the switch reads the wall clock directly. Hold expiry, DE 7 and
/// the velocity window all go through here, so a test can drive a transaction
/// past its expiry without sleeping.
pub trait Clock: Send + Sync + std::fmt::Debug {
    fn now(&self) -> DateTime<Utc>;

    /// DE 7, transmission date and time, MMDDhhmmss in UTC.
    fn de7(&self) -> String {
        let t = self.now();
        format!(
            "{:02}{:02}{:02}{:02}{:02}",
            t.month(),
            t.day(),
            t.hour(),
            t.minute(),
            t.second()
        )
    }

    /// DE 12, local transaction time, hhmmss.
    fn de12(&self) -> String {
        let t = self.now();
        format!("{:02}{:02}{:02}", t.hour(), t.minute(), t.second())
    }

    /// DE 13, local transaction date, MMDD.
    fn de13(&self) -> String {
        let t = self.now();
        format!("{:02}{:02}", t.month(), t.day())
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// A clock the tests move by hand.
#[derive(Debug)]
pub struct MockClock {
    /// Seconds since the epoch. Atomic so it can be advanced from another task.
    now: std::sync::atomic::AtomicI64,
}

impl MockClock {
    pub fn at(unix_secs: i64) -> Self {
        MockClock {
            now: std::sync::atomic::AtomicI64::new(unix_secs),
        }
    }

    pub fn advance(&self, secs: i64) {
        self.now
            .fetch_add(secs, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Clock for MockClock {
    fn now(&self) -> DateTime<Utc> {
        let secs = self.now.load(std::sync::atomic::Ordering::SeqCst);
        Utc.timestamp_opt(secs, 0)
            .single()
            .unwrap_or_else(|| DateTime::<Utc>::from_timestamp_nanos(0))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_date_fields_the_way_the_wire_wants_them() {
        // 2026-08-11T12:34:56Z
        let c = MockClock::at(1786451696);
        assert_eq!(c.de7(), "0811123456");
        assert_eq!(c.de12(), "123456");
        assert_eq!(c.de13(), "0811");
    }

    #[test]
    fn single_digit_months_and_hours_are_zero_padded() {
        let jan = MockClock::at(
            Utc.with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
                .single()
                .unwrap()
                .timestamp(),
        );
        assert_eq!(jan.de7(), "0102030405");
        assert_eq!(jan.de13(), "0102");
    }

    #[test]
    fn advancing_moves_it() {
        let c = MockClock::at(1786451696);
        let before = c.now();
        c.advance(3600);
        assert_eq!((c.now() - before).num_seconds(), 3600);
    }
}
