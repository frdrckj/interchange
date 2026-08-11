use crate::models::{ClearingRecord, EntryKind, HoldRecord, HoldStatus, LedgerAccount, Posting};
use crate::LedgerError;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use std::str::FromStr;
use std::sync::Arc;

/// The switch's own books.
///
/// Every movement is written as an entry plus a set of postings that sum to
/// zero, so the reconciler can establish that the switch balances against itself
/// before it starts arguing with the clearing file or the chain.
///
/// Queries use the runtime API rather than the compile-time macros, so building
/// never needs a live database or a checked-in metadata cache.
#[derive(Debug, Clone)]
pub struct LedgerStore {
    pool: SqlitePool,
    /// Serialises the read-modify-write operations.
    ///
    /// record_capture and record_unwind both decide what to post based on what
    /// the hold currently says. Without this, two of them running at once would
    /// each read the same captured_minor and each post against it, and the hold
    /// would settle twice. SQLite takes one writer at a time anyway, so the
    /// ceiling this imposes is the one the database already had.
    ///
    /// ponytail: a process-wide write lock. If the switch ever needs concurrent
    /// ledger writes, move to per-account locks or BEGIN IMMEDIATE with retry.
    write: Arc<tokio::sync::Mutex<()>>,
}

impl LedgerStore {
    pub async fn open(url: &str) -> Result<Self, LedgerError> {
        let opts = SqliteConnectOptions::from_str(url)?.create_if_missing(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(5)
            .connect_with(opts)
            .await?;
        sqlx::migrate!("./migrations").run(&pool).await?;
        Ok(LedgerStore {
            pool,
            write: Arc::new(tokio::sync::Mutex::new(())),
        })
    }

    pub async fn in_memory() -> Result<Self, LedgerError> {
        Self::open("sqlite::memory:").await
    }

    pub fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub async fn upsert_account(
        &self,
        pan_token: &str,
        address: &str,
        now: &str,
    ) -> Result<(), LedgerError> {
        sqlx::query(
            "INSERT INTO accounts (pan_token, address, created_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (pan_token) DO UPDATE SET address = excluded.address",
        )
        .bind(pan_token)
        .bind(address)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Record a hold and the postings that move the money into reserve.
    pub async fn record_hold(&self, h: &HoldRecord, now: &str) -> Result<(), LedgerError> {
        let mut tx = self.pool.begin().await?;

        sqlx::query(
            "INSERT INTO holds (auth_id, rrn, stan, acquirer_id, pan_token, address,
                 amount_minor, max_capture_minor, currency, mcc, expiry, auth_code, status,
                 captured_minor, exposed_minor, chain_tx, created_at, updated_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?17)",
        )
        .bind(&h.auth_id)
        .bind(&h.rrn)
        .bind(&h.stan)
        .bind(&h.acquirer_id)
        .bind(&h.pan_token)
        .bind(&h.address)
        .bind(h.amount_minor)
        .bind(h.max_capture_minor)
        .bind(h.currency as i64)
        .bind(h.mcc as i64)
        .bind(h.expiry)
        .bind(&h.auth_code)
        .bind(h.status.as_str())
        .bind(h.captured_minor)
        .bind(h.exposed_minor)
        .bind(&h.chain_tx)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        write_entry(
            &mut tx,
            EntryKind::Hold,
            &h.auth_id,
            &h.rrn,
            now,
            &[
                Posting::debit(LedgerAccount::CardholderHeld, h.amount_minor, h.currency),
                Posting::credit(
                    LedgerAccount::CardholderAvailable,
                    h.amount_minor,
                    h.currency,
                ),
            ],
        )
        .await?;

        tx.commit().await?;
        Ok(())
    }

    pub async fn record_capture(
        &self,
        auth_id: &str,
        amount_minor: i64,
        now: &str,
    ) -> Result<(), LedgerError> {
        if amount_minor <= 0 {
            return Err(LedgerError::BadAmount(amount_minor));
        }
        let _guard = self.write.lock().await;
        let mut tx = self.pool.begin().await?;

        let hold = fetch_hold(&mut tx, auth_id).await?;

        // A hold that has been released, expired or written off as an exposure
        // has already handed its reserve back. Capturing against it would draw
        // from money that is no longer there.
        if !hold.status.open() {
            return Err(LedgerError::HoldNotOpen {
                auth_id: auth_id.to_string(),
                status: hold.status,
            });
        }

        let new_total = hold
            .captured_minor
            .checked_add(amount_minor)
            .ok_or(LedgerError::BadAmount(amount_minor))?;
        if new_total > hold.max_capture_minor {
            return Err(LedgerError::ExceedsCaptureCeiling {
                auth_id: auth_id.to_string(),
                requested: new_total,
                ceiling: hold.max_capture_minor,
            });
        }

        // A capture beyond the authorized amount draws the excess from available
        // rather than from the reserve, because the reserve never held it.
        let still_held = (hold.amount_minor - hold.captured_minor.min(hold.amount_minor)).max(0);
        let from_held = amount_minor.min(still_held);
        let from_available = amount_minor - from_held;

        let mut postings = vec![Posting::debit(
            LedgerAccount::Settlement,
            amount_minor,
            hold.currency,
        )];
        if from_held > 0 {
            postings.push(Posting::credit(
                LedgerAccount::CardholderHeld,
                from_held,
                hold.currency,
            ));
        }
        if from_available > 0 {
            postings.push(Posting::credit(
                LedgerAccount::CardholderAvailable,
                from_available,
                hold.currency,
            ));
        }

        write_entry(
            &mut tx,
            EntryKind::Capture,
            auth_id,
            &hold.rrn,
            now,
            &postings,
        )
        .await?;

        // Closing at the authorized amount, the same rule the contract follows.
        let status = if new_total >= hold.amount_minor {
            HoldStatus::Captured
        } else {
            hold.status
        };
        sqlx::query(
            "UPDATE holds SET captured_minor = ?2, status = ?3, updated_at = ?4 \
             WHERE auth_id = ?1",
        )
        .bind(auth_id)
        .bind(new_total)
        .bind(status.as_str())
        .bind(now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(())
    }

    /// Give the unclaimed remainder back. Used by release and by expiry.
    pub async fn record_unwind(
        &self,
        auth_id: &str,
        kind: EntryKind,
        status: HoldStatus,
        now: &str,
    ) -> Result<i64, LedgerError> {
        let _guard = self.write.lock().await;
        let mut tx = self.pool.begin().await?;

        let hold = fetch_hold(&mut tx, auth_id).await?;

        // Unwinding twice would hand the remainder back twice. A hold that is
        // already closed has nothing left to give.
        if !hold.status.open() {
            return Err(LedgerError::HoldNotOpen {
                auth_id: auth_id.to_string(),
                status: hold.status,
            });
        }

        let returned = (hold.amount_minor - hold.captured_minor.min(hold.amount_minor)).max(0);

        if returned > 0 {
            write_entry(
                &mut tx,
                kind,
                auth_id,
                &hold.rrn,
                now,
                &[
                    Posting::debit(LedgerAccount::CardholderAvailable, returned, hold.currency),
                    Posting::credit(LedgerAccount::CardholderHeld, returned, hold.currency),
                ],
            )
            .await?;
        }
        sqlx::query("UPDATE holds SET status = ?2, updated_at = ?3 WHERE auth_id = ?1")
            .bind(auth_id)
            .bind(status.as_str())
            .bind(now)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(returned)
    }

    /// The marquee case. The acquirer was told yes and the chain said no.
    pub async fn record_exposure(
        &self,
        auth_id: &str,
        shortfall_minor: i64,
        now: &str,
    ) -> Result<(), LedgerError> {
        let _guard = self.write.lock().await;
        let mut tx = self.pool.begin().await?;

        let hold = fetch_hold(&mut tx, auth_id).await?;
        if !hold.status.open() {
            return Err(LedgerError::HoldNotOpen {
                auth_id: auth_id.to_string(),
                status: hold.status,
            });
        }

        // The reserve was never real, so it comes back, and the shortfall is
        // parked against the exposure account where the recon report will find it.
        write_entry(
            &mut tx,
            EntryKind::Exposure,
            auth_id,
            &hold.rrn,
            now,
            &[
                Posting::debit(LedgerAccount::Exposure, shortfall_minor, hold.currency),
                Posting::credit(
                    LedgerAccount::CardholderHeld,
                    shortfall_minor,
                    hold.currency,
                ),
            ],
        )
        .await?;

        // Accumulates, so the column and the postings cannot disagree.
        sqlx::query(
            "UPDATE holds SET status = ?2, exposed_minor = exposed_minor + ?3, updated_at = ?4 \
             WHERE auth_id = ?1",
        )
        .bind(auth_id)
        .bind(HoldStatus::Exposed.as_str())
        .bind(shortfall_minor)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(())
    }

    pub async fn set_status(
        &self,
        auth_id: &str,
        status: HoldStatus,
        now: &str,
    ) -> Result<(), LedgerError> {
        sqlx::query("UPDATE holds SET status = ?2, updated_at = ?3 WHERE auth_id = ?1")
            .bind(auth_id)
            .bind(status.as_str())
            .bind(now)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn set_chain_tx(&self, auth_id: &str, tx_hash: &str) -> Result<(), LedgerError> {
        sqlx::query("UPDATE holds SET chain_tx = ?2 WHERE auth_id = ?1")
            .bind(auth_id)
            .bind(tx_hash)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn hold(&self, auth_id: &str) -> Result<Option<HoldRecord>, LedgerError> {
        let row = sqlx::query(HOLD_COLUMNS_SQL)
            .bind(auth_id)
            .fetch_optional(&self.pool)
            .await?;
        row.map(hold_from_row).transpose()
    }

    pub async fn holds_by_rrn(&self, rrn: &str) -> Result<Vec<HoldRecord>, LedgerError> {
        let rows = sqlx::query(&format!(
            "SELECT {HOLD_COLUMNS} FROM holds WHERE rrn = ?1 ORDER BY created_at"
        ))
        .bind(rrn)
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(hold_from_row).collect()
    }

    pub async fn all_holds(&self) -> Result<Vec<HoldRecord>, LedgerError> {
        let rows = sqlx::query(&format!(
            "SELECT {HOLD_COLUMNS} FROM holds ORDER BY created_at"
        ))
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(hold_from_row).collect()
    }

    pub async fn log_message(
        &self,
        mti: &str,
        direction: &str,
        stan: Option<&str>,
        rrn: Option<&str>,
        response: Option<&str>,
        now: &str,
    ) -> Result<(), LedgerError> {
        sqlx::query(
            "INSERT INTO message_log (mti, direction, stan, rrn, response, created_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
        )
        .bind(mti)
        .bind(direction)
        .bind(stan)
        .bind(rrn)
        .bind(response)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn record_clearing(&self, c: &ClearingRecord) -> Result<(), LedgerError> {
        sqlx::query(
            "INSERT INTO clearing_records
                (rrn, stan, acquirer_id, amount_minor, currency, mcc, presented_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7)",
        )
        .bind(&c.rrn)
        .bind(&c.stan)
        .bind(&c.acquirer_id)
        .bind(c.amount_minor)
        .bind(c.currency as i64)
        .bind(c.mcc as i64)
        .bind(&c.presented_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Every entry's postings must sum to zero. If this ever returns rows the
    /// books are broken and no comparison against anything else means anything.
    pub async fn unbalanced_entries(&self) -> Result<Vec<(i64, i64)>, LedgerError> {
        let rows = sqlx::query(
            "SELECT entry_id, SUM(amount_minor) AS total
             FROM postings GROUP BY entry_id HAVING total != 0",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok((
                    r.try_get::<i64, _>("entry_id")?,
                    r.try_get::<i64, _>("total")?,
                ))
            })
            .collect()
    }

    /// Net position of one ledger account in one currency.
    ///
    /// Currency is not optional. Summing minor units across currencies would add
    /// yen to cents and produce a number that means nothing, which is a
    /// comfortable way to be wrong for a long time.
    pub async fn account_balance(
        &self,
        account: LedgerAccount,
        currency: u16,
    ) -> Result<i64, LedgerError> {
        let row = sqlx::query(
            "SELECT COALESCE(SUM(amount_minor), 0) AS total FROM postings \
             WHERE account = ?1 AND currency = ?2",
        )
        .bind(account.as_str())
        .bind(currency as i64)
        .fetch_one(&self.pool)
        .await?;
        row.try_get::<i64, _>("total").map_err(LedgerError::from)
    }

    /// Every currency this account has a position in.
    pub async fn account_balances(
        &self,
        account: LedgerAccount,
    ) -> Result<Vec<(u16, i64)>, LedgerError> {
        let rows = sqlx::query(
            "SELECT currency, COALESCE(SUM(amount_minor), 0) AS total FROM postings \
             WHERE account = ?1 GROUP BY currency ORDER BY currency",
        )
        .bind(account.as_str())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|r| {
                Ok((
                    r.try_get::<i64, _>("currency")? as u16,
                    r.try_get::<i64, _>("total")?,
                ))
            })
            .collect()
    }
}

const HOLD_COLUMNS: &str = "auth_id, rrn, stan, acquirer_id, pan_token, address, amount_minor, \
     max_capture_minor, currency, mcc, expiry, auth_code, status, captured_minor, exposed_minor, \
     chain_tx";

const HOLD_COLUMNS_SQL: &str = "SELECT auth_id, rrn, stan, acquirer_id, pan_token, address, \
     amount_minor, max_capture_minor, currency, mcc, expiry, auth_code, status, captured_minor, \
     exposed_minor, chain_tx FROM holds WHERE auth_id = ?1";

/// try_get throughout rather than get, which panics on a decode failure. A
/// library that panics reading its own database is a library that takes the
/// switch down with it.
fn hold_from_row(r: sqlx::sqlite::SqliteRow) -> Result<HoldRecord, LedgerError> {
    Ok(HoldRecord {
        auth_id: r.try_get("auth_id")?,
        rrn: r.try_get("rrn")?,
        stan: r.try_get("stan")?,
        acquirer_id: r.try_get("acquirer_id")?,
        pan_token: r.try_get("pan_token")?,
        address: r.try_get("address")?,
        amount_minor: r.try_get("amount_minor")?,
        max_capture_minor: r.try_get("max_capture_minor")?,
        currency: r.try_get::<i64, _>("currency")? as u16,
        mcc: r.try_get::<i64, _>("mcc")? as u16,
        expiry: r.try_get("expiry")?,
        auth_code: r.try_get("auth_code")?,
        status: r.try_get::<String, _>("status")?.parse()?,
        captured_minor: r.try_get("captured_minor")?,
        exposed_minor: r.try_get("exposed_minor")?,
        chain_tx: r.try_get("chain_tx")?,
    })
}

/// Read a hold inside the caller's transaction, so the decision that follows
/// cannot be made against a row somebody else has since changed.
async fn fetch_hold(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    auth_id: &str,
) -> Result<HoldRecord, LedgerError> {
    let row = sqlx::query(HOLD_COLUMNS_SQL)
        .bind(auth_id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or_else(|| LedgerError::UnknownHold(auth_id.to_string()))?;
    hold_from_row(row)
}

async fn write_entry(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    kind: EntryKind,
    auth_id: &str,
    rrn: &str,
    now: &str,
    postings: &[Posting],
) -> Result<i64, LedgerError> {
    let sum: i64 = postings.iter().map(|p| p.amount_minor).sum();
    if sum != 0 {
        // Refusing here rather than writing it and detecting later: an unbalanced
        // entry in the database is a fact nobody can undo.
        return Err(LedgerError::Unbalanced {
            kind: kind.as_str(),
            sum,
        });
    }

    let res =
        sqlx::query("INSERT INTO entries (kind, auth_id, rrn, created_at) VALUES (?1,?2,?3,?4)")
            .bind(kind.as_str())
            .bind(auth_id)
            .bind(rrn)
            .bind(now)
            .execute(&mut **tx)
            .await?;
    let entry_id = res.last_insert_rowid();

    for p in postings {
        sqlx::query(
            "INSERT INTO postings (entry_id, account, amount_minor, currency)
             VALUES (?1,?2,?3,?4)",
        )
        .bind(entry_id)
        .bind(p.account.as_str())
        .bind(p.amount_minor)
        .bind(p.currency as i64)
        .execute(&mut **tx)
        .await?;
    }

    Ok(entry_id)
}
