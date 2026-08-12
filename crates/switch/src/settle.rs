use crate::handler::{AfterResponse, Context};
use chain::{ChainClient, TxFailure};
use std::time::Duration;
use tracing::{error, info, warn};

/// How hard to retry a chain write that failed for transport reasons.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub attempts: u32,
    pub initial_backoff: Duration,
    pub max_backoff: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        RetryPolicy {
            attempts: 4,
            initial_backoff: Duration::from_millis(100),
            max_backoff: Duration::from_secs(5),
        }
    }
}

/// What happened to a hold after the acquirer was already told yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettleOutcome {
    /// The lock landed. The reservation is real now.
    Confirmed {
        attempts: u32,
        tx: alloy::primitives::B256,
    },
    /// It will never land. The acquirer has an approval we cannot back.
    Exposed { reason: String, attempts: u32 },
}

/// Submit the lock a decision asked for, and deal with it not landing.
///
/// This runs strictly after the 0110 is on the wire, which means every failure
/// here is a failure the acquirer has already been told will not happen. There
/// is no way to take the approval back, so the job is to bound the damage and
/// make sure it is visible: mark the hold, count it, log it loudly, and leave it
/// somewhere reconciliation will find it.
pub async fn submit_lock(
    chain: &dyn ChainClient,
    retry: RetryPolicy,
    job: &AfterResponse,
) -> SettleOutcome {
    let AfterResponse::SubmitLock {
        auth_id,
        account,
        amount_token,
        expiry_unix,
        mcc,
        rrn,
        ..
    } = job
    else {
        return SettleOutcome::Exposed {
            reason: "not a lock job".into(),
            attempts: 0,
        };
    };

    let mut backoff = retry.initial_backoff;

    for attempt in 1..=retry.attempts {
        match chain
            .lock(*auth_id, *account, *amount_token, *expiry_unix, *mcc)
            .await
        {
            Ok(tx) => {
                info!(%rrn, tx = %tx, attempt, "lock confirmed");
                return SettleOutcome::Confirmed {
                    attempts: attempt,
                    tx,
                };
            }
            Err(e @ TxFailure::Reverted(_)) => {
                // The contract said no and will say no again. Retrying would
                // burn gas to learn nothing.
                return SettleOutcome::Exposed {
                    reason: e.reason().to_string(),
                    attempts: attempt,
                };
            }
            Err(e @ TxFailure::Transient(_)) => {
                if attempt == retry.attempts {
                    return SettleOutcome::Exposed {
                        reason: e.reason().to_string(),
                        attempts: attempt,
                    };
                }
                warn!(%rrn, attempt, error = %e, "lock failed, retrying");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(retry.max_backoff);
            }
        }
    }

    SettleOutcome::Exposed {
        reason: "retries exhausted".into(),
        attempts: retry.attempts,
    }
}

/// Where an unprompted advice goes. The acquirer link that sent the request.
pub type Outbound = tokio::sync::mpsc::Sender<bytes::Bytes>;

/// A job and the link that should hear about it if it goes wrong.
pub type SettleJob = (AfterResponse, Outbound);

/// How many settlements may be waiting before the handler has to wait too.
///
/// Settlement runs off the authorization path on purpose. A chain write takes
/// milliseconds and a decision takes microseconds, so doing the write inside the
/// handler makes authorization throughput a function of chain throughput, which
/// is the coupling this whole design exists to break. Measured, that difference
/// was 683 messages a second against 32,818.
///
/// The queue is bounded rather than unbounded because a switch that accepts work
/// faster than it can settle it forever is a switch that runs out of memory. When
/// it fills, backpressure reaches the acquirer link, which is where it belongs.
pub const SETTLE_QUEUE: usize = 1024;

/// Drains the settlement queue.
///
/// One worker, because one delegate key is one nonce sequence and submissions
/// serialise anyway. More workers would queue on the same mutex one layer down.
pub async fn settlement_worker(
    ctx: std::sync::Arc<Context>,
    mut rx: tokio::sync::mpsc::Receiver<SettleJob>,
) {
    while let Some((job, out)) = rx.recv().await {
        settle(&ctx, job, &out).await;
    }
}

// --------------------------------------------------------------- the books
//
// The switch's own double entry record, written from here and never from the
// authorization path. A SQLite write inside the issuer window would put disk
// latency back on the hot path, which is the coupling the settlement queue
// exists to remove.
//
// None of these can fail the settlement. The chain is the authority on money;
// this is bookkeeping, and a bookkeeping error that took down a settlement
// would be a worse outcome than a gap in the books. Every failure is logged
// loudly instead, and reconciliation is what notices.

/// Open the hold in the books before the lock is submitted.
///
/// Status is Pending rather than Active on purpose: the acquirer already has
/// the approval, but nothing onchain backs it yet, and that gap is the whole
/// subject of this project. It becomes Active on confirmation and Exposed if
/// the lock never lands.
async fn book_hold(ctx: &Context, job: &AfterResponse) {
    let Some(store) = ctx.ledger.as_ref() else {
        return;
    };
    let AfterResponse::SubmitLock {
        auth_id,
        account,
        mcc,
        rrn,
        stan,
        auth_code,
        amount_minor,
        currency,
        expiry_unix,
        pan_token,
        ..
    } = job
    else {
        return;
    };

    let now = ctx.clock.now().to_rfc3339();
    let token = pan_token.to_hex();
    let address = format!("{account:#x}");
    if let Err(e) = store.upsert_account(&token, &address, &now).await {
        error!(error = %e, "could not open the account in the ledger");
        return;
    }

    let tol = ctx.mcc.tolerance_bps(*mcc) as i64;
    let record = ledger::HoldRecord {
        auth_id: format!("{auth_id:#x}"),
        rrn: rrn.clone(),
        stan: stan.clone(),
        acquirer_id: ctx.acquirer_id.clone(),
        pan_token: token,
        address,
        amount_minor: *amount_minor,
        max_capture_minor: amount_minor.saturating_mul(10_000 + tol) / 10_000,
        currency: *currency,
        mcc: *mcc,
        expiry: *expiry_unix as i64,
        auth_code: auth_code.clone(),
        status: ledger::HoldStatus::Pending,
        captured_minor: 0,
        exposed_minor: 0,
        chain_tx: None,
    };
    if let Err(e) = store.record_hold(&record, &now).await {
        error!(%rrn, error = %e, "could not write the hold to the ledger");
    }
}

async fn book_confirmed(
    ctx: &Context,
    auth_id: alloy::primitives::B256,
    tx: alloy::primitives::B256,
) {
    let Some(store) = ctx.ledger.as_ref() else {
        return;
    };
    let id = format!("{auth_id:#x}");
    let now = ctx.clock.now().to_rfc3339();
    if let Err(e) = store
        .set_status(&id, ledger::HoldStatus::Active, &now)
        .await
    {
        error!(auth_id = %id, error = %e, "could not mark the hold active");
    }
    if let Err(e) = store.set_chain_tx(&id, &format!("{tx:#x}")).await {
        error!(auth_id = %id, error = %e, "could not record the lock transaction");
    }
}

/// Park the shortfall against the exposure account, which is where the
/// reconciliation report goes looking for it.
async fn book_exposure(ctx: &Context, auth_id: alloy::primitives::B256, amount_minor: i64) {
    let Some(store) = ctx.ledger.as_ref() else {
        return;
    };
    let id = format!("{auth_id:#x}");
    if let Err(e) = store
        .record_exposure(&id, amount_minor, &ctx.clock.now().to_rfc3339())
        .await
    {
        error!(auth_id = %id, error = %e, "could not book the exposure");
    }
}

async fn book_capture(ctx: &Context, auth_id: alloy::primitives::B256, amount_minor: i64) {
    let Some(store) = ctx.ledger.as_ref() else {
        return;
    };
    let id = format!("{auth_id:#x}");
    if let Err(e) = store
        .record_capture(&id, amount_minor, &ctx.clock.now().to_rfc3339())
        .await
    {
        error!(auth_id = %id, error = %e, "could not book the capture");
    }
}

async fn book_unwind(
    ctx: &Context,
    auth_id: alloy::primitives::B256,
    kind: ledger::EntryKind,
    status: ledger::HoldStatus,
) {
    let Some(store) = ctx.ledger.as_ref() else {
        return;
    };
    let id = format!("{auth_id:#x}");
    if let Err(e) = store
        .record_unwind(&id, kind, status, &ctx.clock.now().to_rfc3339())
        .await
    {
        error!(auth_id = %id, error = %e, "could not unwind the hold in the ledger");
    }
}

// --------------------------------------------------------------- demo stream
//
// Every one of these is a no-op unless the switch was started with --demo. The
// numbers they carry are measured, not modelled: a latency the page invents is
// worse than no page at all.

/// What the explainer should be told about a hold, read from the book rather
/// than from whatever the caller happens to be holding.
fn emit_hold(ctx: &Context, auth_id: alloy::primitives::B256, status: &str) {
    if ctx.demo.is_none() {
        return;
    }
    let Some(r) = ctx.holds.get(auth_id) else {
        return;
    };
    let tol = ctx.mcc.tolerance_bps(r.mcc);
    let max = r
        .amount_minor
        .saturating_mul(10_000i64.saturating_add(tol as i64))
        / 10_000;
    ctx.emit(
        "hold.state",
        &crate::demo::events::HoldState {
            auth_id: format!("{auth_id:#x}"),
            status: status.into(),
            amount_minor: r.amount_minor.to_string(),
            captured_total_minor: r.captured_minor.to_string(),
            expiry: r.expiry,
            mcc: r.mcc,
            tolerance_bps: tol,
            max_capturable_minor: max.to_string(),
        },
    );
}

fn emit_submitted(
    ctx: &Context,
    auth_id: alloy::primitives::B256,
    call: &str,
    args: serde_json::Value,
) {
    ctx.emit(
        "chain.submitted",
        &crate::demo::events::ChainSubmitted {
            auth_id: format!("{auth_id:#x}"),
            call: call.into(),
            // The client hands back a hash only once the receipt is in, so
            // there is nothing honest to put here yet.
            tx_hash: None,
            nonce: None,
            args,
        },
    );
}

fn emit_confirmed(
    ctx: &Context,
    auth_id: alloy::primitives::B256,
    call: &str,
    tx: alloy::primitives::B256,
    block: u64,
    latency_ms: u64,
) {
    ctx.emit(
        "chain.confirmed",
        &crate::demo::events::ChainConfirmed {
            auth_id: format!("{auth_id:#x}"),
            call: call.into(),
            tx_hash: format!("{tx:#x}"),
            block,
            // The trait returns a hash, not a receipt. Reporting a made up
            // number here would be the one lie this page cannot afford.
            gas_used: None,
            latency_ms,
            logs: Vec::new(),
        },
    );
}

fn emit_failed(
    ctx: &Context,
    auth_id: alloy::primitives::B256,
    call: &str,
    reason: &str,
    retryable: bool,
    attempt: u32,
    max_attempts: u32,
) {
    ctx.emit(
        "chain.failed",
        &crate::demo::events::ChainFailed {
            auth_id: format!("{auth_id:#x}"),
            call: call.into(),
            tx_hash: None,
            reason: if retryable {
                "rpc_error".into()
            } else {
                "reverted".into()
            },
            revert_data: None,
            revert_label: Some(reason.to_string()),
            retryable,
            attempt,
            max_attempts,
        },
    );
}

/// Run the chain half of an approval or a presentment, and record what happened.
pub async fn settle(ctx: &Context, job: AfterResponse, out: &Outbound) {
    match job {
        AfterResponse::SubmitLock { .. } => settle_lock(ctx, job, out).await,
        AfterResponse::SubmitCapture { .. } => settle_capture(ctx, job).await,
        AfterResponse::SubmitRelease { auth_id, rrn } => {
            // A reversal. The reserve is already back in memory, so this is only
            // the chain catching up. If it never lands, the hold expires on its
            // own and the user's escape hatch still works, which is why this
            // failing is a log rather than an exposure.
            let Some(chain) = ctx.chain.as_ref() else {
                return;
            };
            emit_submitted(ctx, auth_id, "release", serde_json::json!({}));
            let started = std::time::Instant::now();
            match chain.release(auth_id).await {
                Ok(tx) => {
                    info!(%rrn, tx = %tx, "hold released onchain");
                    emit_confirmed(
                        ctx,
                        auth_id,
                        "release",
                        tx,
                        ctx.chain_head.load(std::sync::atomic::Ordering::Relaxed),
                        started.elapsed().as_millis() as u64,
                    );
                    book_unwind(
                        ctx,
                        auth_id,
                        ledger::EntryKind::Release,
                        ledger::HoldStatus::Released,
                    )
                    .await;
                    emit_hold(ctx, auth_id, "released");
                }
                Err(e) => {
                    warn!(
                        %rrn,
                        auth_id = %auth_id,
                        error = %e,
                        "release did not land, the hold will expire instead"
                    );
                    emit_failed(ctx, auth_id, "release", e.reason(), e.retryable(), 1, 1);
                }
            }
        }
    }
}

/// Settle a presentment.
///
/// A capture that fails is a different animal from a lock that fails. The money
/// is already reserved onchain and the merchant has not been paid, so nothing is
/// over-committed and nobody has been told a lie. It is a retry, not an exposure.
async fn settle_capture(ctx: &Context, job: AfterResponse) {
    let AfterResponse::SubmitCapture {
        auth_id,
        amount_token,
        amount_minor,
        rrn,
        closes,
        ..
    } = &job
    else {
        return;
    };
    let (auth_id, amount_token, amount_minor, rrn, closes) =
        (*auth_id, *amount_token, *amount_minor, rrn.clone(), *closes);

    let Some(chain) = ctx.chain.as_ref() else {
        return;
    };

    emit_submitted(
        ctx,
        auth_id,
        "capture",
        serde_json::json!({"amount_token": amount_token.to_string(), "closes": closes}),
    );
    let started = std::time::Instant::now();

    let mut backoff = ctx.retry.initial_backoff;
    for attempt in 1..=ctx.retry.attempts {
        match chain.capture(auth_id, amount_token).await {
            Ok(tx) => {
                info!(%rrn, tx = %tx, amount_minor, closes, attempt, "capture settled");
                emit_confirmed(
                    ctx,
                    auth_id,
                    "capture",
                    tx,
                    ctx.chain_head.load(std::sync::atomic::Ordering::Relaxed),
                    started.elapsed().as_millis() as u64,
                );
                book_capture(ctx, auth_id, amount_minor).await;
                if closes {
                    ctx.holds.close(auth_id);
                }
                emit_hold(ctx, auth_id, if closes { "captured" } else { "active" });
                return;
            }
            Err(e) if !e.retryable() || attempt == ctx.retry.attempts => {
                // The switch already told the acquirer the presentment was
                // accepted, and it will not now settle. Reconciliation sees it as
                // a clearing record with no onchain capture, which is B05.
                error!(
                    %rrn,
                    auth_id = %auth_id,
                    amount_minor,
                    attempt,
                    error = %e,
                    "CAPTURE FAILED: clearing accepted but nothing settled onchain"
                );
                emit_failed(
                    ctx,
                    auth_id,
                    "capture",
                    e.reason(),
                    e.retryable(),
                    attempt,
                    ctx.retry.attempts,
                );
                // Undo the in memory bookkeeping so a later presentment for the
                // same clearing is not rejected as already settled.
                ctx.holds.record_capture(auth_id, -amount_minor);
                return;
            }
            Err(e) => {
                warn!(%rrn, attempt, error = %e, "capture failed, retrying");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(ctx.retry.max_backoff);
            }
        }
    }
}

async fn settle_lock(ctx: &Context, job: AfterResponse, out: &Outbound) {
    let AfterResponse::SubmitLock {
        auth_id,
        amount_token,
        amount_minor,
        currency,
        rrn,
        stan,
        transmission,
        ..
    } = &job
    else {
        return;
    };
    let (auth_id, rrn, stan, amount_token, amount_minor, currency, transmission) = (
        *auth_id,
        rrn.clone(),
        stan.clone(),
        *amount_token,
        *amount_minor,
        *currency,
        transmission.clone(),
    );

    let Some(chain) = ctx.chain.as_ref() else {
        // No chain wired up. Leaving the reservation in place would slowly starve
        // the account, so it goes.
        ctx.holds.release(auth_id);
        return;
    };

    book_hold(ctx, &job).await;

    emit_submitted(
        ctx,
        auth_id,
        "lock",
        serde_json::json!({
            "account": format!("{:#x}", ctx.holds.get(auth_id).map(|r| r.account).unwrap_or_default()),
            "amount_token": amount_token.to_string(),
            "mcc": ctx.holds.get(auth_id).map(|r| r.mcc).unwrap_or(0),
        }),
    );
    let started = std::time::Instant::now();

    match submit_lock(chain.as_ref(), ctx.retry, &job).await {
        SettleOutcome::Confirmed { tx, .. } => {
            // The block matters: it is how the authorization path knows whether
            // the balance cache has caught up with this lock yet.
            let at = chain
                .block_number()
                .await
                .unwrap_or_else(|_| ctx.chain_head.load(std::sync::atomic::Ordering::Relaxed));
            ctx.holds.confirm(auth_id, at);
            book_confirmed(ctx, auth_id, tx).await;
            emit_confirmed(
                ctx,
                auth_id,
                "lock",
                tx,
                at,
                started.elapsed().as_millis() as u64,
            );
            emit_hold(ctx, auth_id, "active");
        }
        SettleOutcome::Exposed { reason, attempts } => {
            // Spec section 5.3. The acquirer holds an approval nothing backs.
            ctx.exposure
                .record(auth_id, amount_token, &rrn, &stan, &reason);
            book_exposure(ctx, auth_id, amount_minor).await;
            emit_failed(
                ctx,
                auth_id,
                "lock",
                &reason,
                false,
                attempts,
                ctx.retry.attempts,
            );
            emit_hold(ctx, auth_id, "exposed");
            if ctx.demo.is_some() {
                let exp = ctx.currencies.exponent(currency).unwrap_or(2);
                ctx.emit(
                    "exposure.raised",
                    &crate::demo::events::ExposureRaised {
                        auth_id: format!("{auth_id:#x}"),
                        amount_minor: amount_minor.to_string(),
                        currency,
                        currency_exponent: exp,
                        cause: reason.clone(),
                        reversal_mti: "0420".into(),
                        net_exposure_minor: crate::demo::server::token_to_minor(
                            ctx.exposure.total() as u128,
                            exp,
                        ),
                    },
                );
            }
            // The reservation was speculative and the speculation lost, so the
            // room goes back. The exposure is tracked separately, because it is
            // not a reservation, it is a loss.
            ctx.holds.release(auth_id);
            error!(
                %rrn,
                %stan,
                auth_id = %auth_id,
                amount_token,
                attempts,
                reason = %reason,
                "APPROVED BUT NOT LOCKED: exposure recorded"
            );

            // Spec section 5.3.2. The acquirer holds an approval code for a
            // transaction nothing backs, and has no way to know unless we say so.
            // A 0420 down the same link is the only mechanism there is.
            let advice_stan = ctx.auth_codes.next();
            let advice_stan: String = advice_stan
                .chars()
                .filter(|c| c.is_ascii_digit())
                .chain(std::iter::repeat('0'))
                .take(6)
                .collect();
            let advice = crate::reversal::Advice {
                original_mti: iso8583::Mti::AUTH_REQUEST,
                original_stan: &stan,
                original_transmission: &transmission,
                rrn: &rrn,
                amount_minor,
                currency,
            };
            match crate::reversal::chain_failed_advice(ctx, &advice, &advice_stan)
                .and_then(|m| m.encode(&ctx.spec))
            {
                Ok(bytes) => {
                    if out.send(bytes).await.is_err() {
                        error!(%rrn, "could not send the 0420, the link is gone");
                    }
                }
                Err(e) => error!(%rrn, error = %e, "could not build the 0420 advice"),
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use alloy::primitives::Address;
    use chain::auth_id;
    use chain::mock::{Fault, MockChainClient};

    fn fast() -> RetryPolicy {
        RetryPolicy {
            attempts: 4,
            initial_backoff: Duration::from_millis(1),
            max_backoff: Duration::from_millis(4),
        }
    }

    fn job(auth: alloy::primitives::B256, amount: u128) -> AfterResponse {
        AfterResponse::SubmitLock {
            auth_id: auth,
            account: Address::repeat_byte(0x44),
            amount_token: amount,
            expiry_unix: 1_790_000_000,
            mcc: 5812,
            rrn: "622307000042".into(),
            stan: "000042".into(),
            auth_code: "A1B2C3".into(),
            amount_minor: 1234,
            currency: 840,
            transmission: "0811120000".into(),
            pan_token: crate::token::tokenize(
                "4111111111111111",
                b"0123456789abcdef0123456789abcdef",
            )
            .unwrap(),
        }
    }

    #[tokio::test]
    async fn a_clean_lock_confirms_first_time() {
        let c = MockChainClient::new().with_balance(Address::repeat_byte(0x44), 1_000_000);
        let id = auth_id("622307000042", "000042", "12345678901");
        assert!(matches!(
            submit_lock(&c, fast(), &job(id, 500)).await,
            SettleOutcome::Confirmed { attempts: 1, .. }
        ));
    }

    #[tokio::test]
    async fn a_revert_is_not_retried() {
        // Retrying a revert wastes time the exposure report could have had.
        let c = MockChainClient::new().with_balance(Address::repeat_byte(0x44), 1_000_000);
        let id = auth_id("622307000042", "000042", "12345678901");
        c.fail_lock(id, Fault::Revert("InsufficientAvailable".into()));

        let out = submit_lock(&c, fast(), &job(id, 500)).await;
        match out {
            SettleOutcome::Exposed { attempts, reason } => {
                assert_eq!(attempts, 1, "a revert must be tried exactly once");
                assert!(reason.contains("InsufficientAvailable"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(c.submission_count(), 1);
    }

    #[tokio::test]
    async fn a_transient_failure_is_retried_and_can_recover() {
        let c = MockChainClient::new().with_balance(Address::repeat_byte(0x44), 1_000_000);
        let id = auth_id("622307000042", "000042", "12345678901");
        c.fail_lock(id, Fault::TransientTimes(2));

        assert!(matches!(
            submit_lock(&c, fast(), &job(id, 500)).await,
            SettleOutcome::Confirmed { attempts: 3, .. }
        ));
    }

    #[tokio::test]
    async fn transient_failures_that_never_clear_end_as_an_exposure() {
        let c = MockChainClient::new().with_balance(Address::repeat_byte(0x44), 1_000_000);
        let id = auth_id("622307000042", "000042", "12345678901");
        c.fail_lock(id, Fault::TransientTimes(99));

        let out = submit_lock(&c, fast(), &job(id, 500)).await;
        match out {
            SettleOutcome::Exposed { attempts, .. } => assert_eq!(attempts, 4),
            other => panic!("{other:?}"),
        }
        assert_eq!(c.submission_count(), 4, "one submission per attempt");
    }

    #[tokio::test]
    async fn an_insufficient_balance_onchain_becomes_an_exposure_not_a_retry_loop() {
        // The withdrawal race: the user moved their money between our read and
        // our write. The contract reverts, and there is nothing to retry.
        let c = MockChainClient::new().with_balance(Address::repeat_byte(0x44), 100);
        let id = auth_id("622307000042", "000042", "12345678901");
        let out = submit_lock(&c, fast(), &job(id, 5_000)).await;
        match out {
            SettleOutcome::Exposed { attempts, reason } => {
                assert_eq!(attempts, 1);
                assert!(reason.contains("InsufficientAvailable"), "{reason}");
            }
            other => panic!("{other:?}"),
        }
    }
}
