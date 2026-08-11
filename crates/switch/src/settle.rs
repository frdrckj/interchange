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
    Confirmed { attempts: u32 },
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
                return SettleOutcome::Confirmed { attempts: attempt };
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
            match chain.release(auth_id).await {
                Ok(tx) => info!(%rrn, tx = %tx, "hold released onchain"),
                Err(e) => warn!(
                    %rrn,
                    auth_id = %auth_id,
                    error = %e,
                    "release did not land, the hold will expire instead"
                ),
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

    let mut backoff = ctx.retry.initial_backoff;
    for attempt in 1..=ctx.retry.attempts {
        match chain.capture(auth_id, amount_token).await {
            Ok(tx) => {
                info!(%rrn, tx = %tx, amount_minor, closes, attempt, "capture settled");
                if closes {
                    ctx.holds.close(auth_id);
                }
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

    match submit_lock(chain.as_ref(), ctx.retry, &job).await {
        SettleOutcome::Confirmed { .. } => {
            // The block matters: it is how the authorization path knows whether
            // the balance cache has caught up with this lock yet.
            let at = chain
                .block_number()
                .await
                .unwrap_or_else(|_| ctx.chain_head.load(std::sync::atomic::Ordering::Relaxed));
            ctx.holds.confirm(auth_id, at);
        }
        SettleOutcome::Exposed { reason, attempts } => {
            // Spec section 5.3. The acquirer holds an approval nothing backs.
            ctx.exposure
                .record(auth_id, amount_token, &rrn, &stan, &reason);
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
        assert_eq!(
            submit_lock(&c, fast(), &job(id, 500)).await,
            SettleOutcome::Confirmed { attempts: 1 }
        );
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

        assert_eq!(
            submit_lock(&c, fast(), &job(id, 500)).await,
            SettleOutcome::Confirmed { attempts: 3 }
        );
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
