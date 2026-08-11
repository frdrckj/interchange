use crate::cache::{CacheConfig, CachedBalance, Staleness};
use crate::handler::ResponseCode;
use crate::policy::{
    card_expired, expiry_is_wellformed, transaction_type, Limits, RecentActivity, TransactionType,
};
use alloy::primitives::{Address, B256};
use chrono::{DateTime, Utc};
use iso8583::{Currencies, Message};

/// A card number in transit, which is the only place one legitimately exists.
///
/// The codec guarantees a PAN cannot be printed out of a Message. Lifting one
/// into a plain String with a derived Debug would hand that guarantee straight
/// back, so the value carries its own redaction wherever it goes.
#[derive(Clone, PartialEq, Eq)]
pub struct CardNumber(String);

impl CardNumber {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for CardNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(iso8583::field::REDACTION)
    }
}

impl std::fmt::Display for CardNumber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(iso8583::field::REDACTION)
    }
}

/// The fields an authorization turns on, pulled out of the message once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedAuth {
    pub pan: CardNumber,
    pub amount_minor: i64,
    pub currency: u16,
    pub mcc: u16,
    pub stan: String,
    pub rrn: String,
    /// DE 7. A reversal points back at the authorization through this.
    pub transmission: String,
    pub expiry_yymm: String,
    pub kind: TransactionType,
}

/// What the switch knows about the account at decision time.
#[derive(Debug, Clone, Copy)]
pub struct AccountView {
    pub address: Address,
    pub cached: Option<CachedBalance>,
    /// Token minor units already reserved by confirmed holds.
    pub active_holds: u128,
    /// Token minor units reserved by locks the switch has approved but not yet
    /// seen confirmed. Subtracting these is what stops the switch from
    /// double spending against itself.
    pub inflight_locks: u128,
    pub activity: RecentActivity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Approve(Approval),
    Decline(ResponseCode),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub auth_id: B256,
    pub auth_code: String,
    /// The amount restated in token minor units, which is what the chain wants.
    pub amount_token: u128,
    pub expiry_unix: u64,
}

impl Decision {
    pub fn code(&self) -> ResponseCode {
        match self {
            Decision::Approve(_) => ResponseCode::Approved,
            Decision::Decline(c) => *c,
        }
    }
}

/// One risk check and how it went, recorded as the decision makes it.
///
/// Section 4.3 requires that a decline has exactly one failed check and that it
/// is the one that produced the response code. Recording them from inside the
/// decision rather than reconstructing them afterwards is what makes that true
/// by construction instead of by careful maintenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckRecord {
    pub name: &'static str,
    pub passed: bool,
    pub detail: Option<String>,
}

/// Collects checks when the explainer is listening, and is None otherwise so the
/// authorization path allocates nothing.
pub type Checks<'a> = Option<&'a mut Vec<CheckRecord>>;

fn note(sink: &mut Checks<'_>, name: &'static str, passed: bool, detail: Option<String>) {
    if let Some(v) = sink.as_deref_mut() {
        v.push(CheckRecord {
            name,
            passed,
            detail,
        });
    }
}

/// Everything the decision reads, gathered so the function below can stay pure.
pub struct AuthPolicy<'a> {
    pub currencies: &'a Currencies,
    pub limits: &'a Limits,
    pub cache: &'a CacheConfig,
    pub acquirer_id: &'a str,
    pub hold_duration_secs: i64,
}

/// Pull the decision inputs out of a 0100.
///
/// Separated from the decision so the decision itself has no parsing failure
/// modes, and so a benchmark can measure the two stages apart.
pub fn parse(msg: &Message) -> Result<ParsedAuth, ResponseCode> {
    let pan = CardNumber(msg.text(2).ok_or(ResponseCode::InvalidCard)?.to_string());

    let de3 = msg.text(3).ok_or(ResponseCode::InvalidTransaction)?;
    let kind = transaction_type(de3).ok_or(ResponseCode::InvalidTransaction)?;
    if kind == TransactionType::Refund {
        // A refund credits the cardholder, and this vault has no path that moves
        // money back to an account. Declining is honest; pretending would leave a
        // hold that could never settle.
        return Err(ResponseCode::InvalidTransaction);
    }

    let amount_minor: i64 = msg
        .text(4)
        .ok_or(ResponseCode::InvalidAmount)?
        .parse()
        .map_err(|_| ResponseCode::InvalidAmount)?;
    if amount_minor <= 0 {
        return Err(ResponseCode::InvalidAmount);
    }

    let currency: u16 = msg
        .text(49)
        .ok_or(ResponseCode::InvalidTransaction)?
        .parse()
        .map_err(|_| ResponseCode::InvalidTransaction)?;

    // DE 18 is optional on the wire. Absent means no category, which means no
    // capture tolerance, which is the safe reading.
    let mcc: u16 = msg.text(18).and_then(|s| s.parse().ok()).unwrap_or(0);

    let stan = msg
        .text(11)
        .ok_or(ResponseCode::InvalidTransaction)?
        .to_string();
    let rrn = msg
        .text(37)
        .ok_or(ResponseCode::InvalidTransaction)?
        .to_string();
    // DE 7. A reversal points back at this authorization through DE 90, which
    // carries the transmission time rather than the RRN.
    let transmission = msg
        .text(7)
        .ok_or(ResponseCode::InvalidTransaction)?
        .to_string();

    let expiry_yymm = msg.text(14).unwrap_or_default().to_string();
    if !expiry_yymm.is_empty() && !expiry_is_wellformed(&expiry_yymm) {
        return Err(ResponseCode::InvalidTransaction);
    }

    Ok(ParsedAuth {
        pan,
        amount_minor,
        currency,
        mcc,
        stan,
        rrn,
        transmission,
        expiry_yymm,
        kind,
    })
}

/// The decision itself. Pure, synchronous, no allocation beyond the auth code.
///
/// This is the function the latency budget is about. It touches no socket, no
/// database and no RPC, which is what makes the two second issuer window
/// survivable at all.
pub fn decide(
    p: &AuthPolicy<'_>,
    auth: &ParsedAuth,
    account: &AccountView,
    now: DateTime<Utc>,
    chain_head: u64,
    auth_code: impl FnOnce() -> String,
) -> Decision {
    decide_explained(p, auth, account, now, chain_head, auth_code, None)
}

/// The decision, optionally recording every check it made.
///
/// `checks` is None on the authorization path, where it costs one branch and no
/// allocation. The explainer passes a sink and gets the risk engine's reasoning
/// out of the same code that made the call.
#[allow(clippy::too_many_arguments)]
pub fn decide_explained(
    p: &AuthPolicy<'_>,
    auth: &ParsedAuth,
    account: &AccountView,
    now: DateTime<Utc>,
    chain_head: u64,
    auth_code: impl FnOnce() -> String,
    mut checks: Checks<'_>,
) -> Decision {
    if !auth.expiry_yymm.is_empty() && card_expired(&auth.expiry_yymm, now) {
        note(
            &mut checks,
            "card_expiry",
            false,
            Some(format!("expired {}", auth.expiry_yymm)),
        );
        return Decision::Decline(ResponseCode::ExpiredCard);
    }
    note(
        &mut checks,
        "card_expiry",
        true,
        if auth.expiry_yymm.is_empty() {
            None
        } else {
            Some(format!("expires {}", auth.expiry_yymm))
        },
    );

    if p.limits.blocks(auth.mcc) {
        note(
            &mut checks,
            "mcc_allowed",
            false,
            Some(format!("{} is blocked", auth.mcc)),
        );
        return Decision::Decline(ResponseCode::NotPermitted);
    }
    note(&mut checks, "mcc_allowed", true, None);

    if account.activity.count_in_window >= p.limits.velocity_count {
        note(
            &mut checks,
            "velocity",
            false,
            Some(format!(
                "{} of {} in window",
                account.activity.count_in_window, p.limits.velocity_count
            )),
        );
        return Decision::Decline(ResponseCode::NotPermitted);
    }
    note(
        &mut checks,
        "velocity",
        true,
        Some(format!(
            "{} of {} in window",
            account.activity.count_in_window, p.limits.velocity_count
        )),
    );

    if let Some(code) = p
        .limits
        .check(auth.mcc, auth.amount_minor, account.activity)
    {
        note(
            &mut checks,
            "daily_limit",
            false,
            Some(format!(
                "spent {} of {}",
                account.activity.spend_today_minor, p.limits.daily_amount_minor
            )),
        );
        return Decision::Decline(code);
    }
    note(
        &mut checks,
        "daily_limit",
        true,
        Some(format!(
            "spent {} of {}",
            account.activity.spend_today_minor, p.limits.daily_amount_minor
        )),
    );

    // An unknown currency cannot be converted, and converting it wrongly is worse
    // than declining it.
    let Some(amount_token) = amount_in_token_units(p.currencies, auth) else {
        note(
            &mut checks,
            "currency_known",
            false,
            Some(format!("{} is not in the table", auth.currency)),
        );
        return Decision::Decline(ResponseCode::InvalidTransaction);
    };
    note(&mut checks, "currency_known", true, None);

    let reserved = account.active_holds.saturating_add(account.inflight_locks);
    let staleness = account
        .cached
        .map(|c| chain_head.saturating_sub(c.block))
        .unwrap_or(0);

    match p.cache.evaluate(account.cached, chain_head) {
        // Nothing to authorize against. Not the same as a zero balance, so not 51.
        Staleness::Unknown => {
            note(
                &mut checks,
                "cache_freshness",
                false,
                Some("no cached balance for this account".into()),
            );
            return Decision::Decline(ResponseCode::Inoperative);
        }
        Staleness::TooOld { blocks } => {
            note(
                &mut checks,
                "cache_freshness",
                false,
                Some(format!(
                    "{blocks} blocks stale, limit {}",
                    p.cache.max_staleness_blocks
                )),
            );
            return Decision::Decline(ResponseCode::Inoperative);
        }
        Staleness::Usable { raw, usable } => {
            let free_raw = raw.saturating_sub(reserved);
            if amount_token > free_raw {
                // Genuinely not enough money, on any reading of the cache.
                note(
                    &mut checks,
                    "sufficient_funds",
                    false,
                    Some(format!("available {free_raw} < {amount_token}")),
                );
                return Decision::Decline(ResponseCode::InsufficientFunds);
            }
            let free_usable = usable.saturating_sub(reserved);
            if amount_token > free_usable {
                // The funds appear to be there but the view is old enough that we
                // will not bet this much on it. Telling the cardholder they have
                // insufficient funds would be a lie, so this is 91.
                note(
                    &mut checks,
                    "cache_freshness",
                    false,
                    Some(format!(
                        "{staleness} blocks stale, usable {free_usable} < {amount_token}"
                    )),
                );
                return Decision::Decline(ResponseCode::Inoperative);
            }
            note(
                &mut checks,
                "sufficient_funds",
                true,
                Some(format!("available {free_raw} >= {amount_token}")),
            );
            note(
                &mut checks,
                "cache_freshness",
                true,
                Some(format!(
                    "{staleness} blocks stale, limit {}",
                    p.cache.max_staleness_blocks
                )),
            );
        }
    }

    let expiry_unix = now.timestamp().saturating_add(p.hold_duration_secs).max(0) as u64;

    Decision::Approve(Approval {
        auth_id: chain::auth_id(&auth.rrn, &auth.stan, p.acquirer_id),
        auth_code: auth_code(),
        amount_token,
        expiry_unix,
    })
}

fn amount_in_token_units(currencies: &Currencies, auth: &ParsedAuth) -> Option<u128> {
    let minor = u64::try_from(auth.amount_minor).ok()?;
    currencies.to_token_minor(auth.currency, minor)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use iso8583::{FieldValue, Mti, Spec};

    const ONE_DOLLAR_TOKEN: u128 = 1_000_000;

    fn currencies() -> Currencies {
        Currencies::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/currencies.toml"
        ))
        .unwrap()
    }

    fn spec() -> Spec {
        Spec::load(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../config/spec-ascii.toml"
        ))
        .unwrap()
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 8, 11, 12, 0, 0)
            .single()
            .unwrap_or_default()
    }

    fn request(amount: &str, currency: &str) -> Message {
        let mut m = Message::new(Mti::AUTH_REQUEST);
        m.set(2, FieldValue::text("4111111111111111")).unwrap();
        m.set(3, FieldValue::text("000000")).unwrap();
        m.set(4, FieldValue::text(amount)).unwrap();
        m.set(7, FieldValue::text("0811120000")).unwrap();
        m.set(11, FieldValue::text("000042")).unwrap();
        m.set(14, FieldValue::text("3012")).unwrap();
        m.set(18, FieldValue::text("5812")).unwrap();
        m.set(37, FieldValue::text("622307000042")).unwrap();
        m.set(49, FieldValue::text(currency)).unwrap();
        m
    }

    fn account(balance_token: u128) -> AccountView {
        AccountView {
            address: Address::repeat_byte(0x33),
            cached: Some(CachedBalance {
                available: balance_token,
                block: 100,
            }),
            active_holds: 0,
            inflight_locks: 0,
            activity: RecentActivity::default(),
        }
    }

    struct Ctx {
        currencies: Currencies,
        limits: Limits,
        cache: CacheConfig,
    }

    impl Ctx {
        fn new() -> Self {
            Ctx {
                currencies: currencies(),
                limits: Limits::default(),
                cache: CacheConfig::default(),
            }
        }
        fn policy(&self) -> AuthPolicy<'_> {
            AuthPolicy {
                currencies: &self.currencies,
                limits: &self.limits,
                cache: &self.cache,
                acquirer_id: "12345678901",
                hold_duration_secs: 604_800,
            }
        }
    }

    fn run(ctx: &Ctx, msg: &Message, account: &AccountView, head: u64) -> Decision {
        let parsed = match parse(msg) {
            Ok(p) => p,
            Err(c) => return Decision::Decline(c),
        };
        decide(&ctx.policy(), &parsed, account, now(), head, || {
            "A1B2C3".into()
        })
    }

    // -------------------------------------------------------------- approve

    #[test]
    fn a_good_transaction_is_approved() {
        let ctx = Ctx::new();
        let d = run(
            &ctx,
            &request("000000001234", "840"),
            &account(100 * ONE_DOLLAR_TOKEN),
            100,
        );
        let Decision::Approve(a) = d else {
            panic!("{d:?}")
        };
        assert_eq!(a.amount_token, 12_340_000, "USD 12.34 into six decimals");
        assert_eq!(a.auth_code, "A1B2C3");
        assert_eq!(a.expiry_unix, (now().timestamp() + 604_800) as u64);
    }

    #[test]
    fn the_amount_conversion_honours_the_currency_exponent() {
        let ctx = Ctx::new();
        // Same digits in DE 4, three different real amounts.
        for (currency, expected) in [
            ("840", 12_340_000u128),
            ("392", 1_234_000_000),
            ("414", 1_234_000),
        ] {
            let d = run(
                &ctx,
                &request("000000001234", currency),
                &account(10_000 * ONE_DOLLAR_TOKEN),
                100,
            );
            let Decision::Approve(a) = d else {
                panic!("{currency}: {d:?}")
            };
            assert_eq!(a.amount_token, expected, "currency {currency}");
        }
    }

    // -------------------------------------------------------------- decline

    #[test]
    fn insufficient_funds_is_51() {
        let ctx = Ctx::new();
        let d = run(
            &ctx,
            &request("000000100000", "840"),
            &account(10 * ONE_DOLLAR_TOKEN),
            100,
        );
        assert_eq!(d, Decision::Decline(ResponseCode::InsufficientFunds));
    }

    #[test]
    fn an_expired_card_is_54() {
        let ctx = Ctx::new();
        let mut m = request("000000001234", "840");
        m.set(14, FieldValue::text("2507")).unwrap();
        let d = run(&ctx, &m, &account(100 * ONE_DOLLAR_TOKEN), 100);
        assert_eq!(d, Decision::Decline(ResponseCode::ExpiredCard));
    }

    #[test]
    fn a_blocked_category_is_57() {
        let ctx = Ctx::new();
        let mut m = request("000000001234", "840");
        m.set(18, FieldValue::text("7995")).unwrap();
        let d = run(&ctx, &m, &account(100 * ONE_DOLLAR_TOKEN), 100);
        assert_eq!(d, Decision::Decline(ResponseCode::NotPermitted));
    }

    #[test]
    fn breaching_the_daily_limit_is_61() {
        let ctx = Ctx::new();
        let mut acc = account(10_000 * ONE_DOLLAR_TOKEN);
        acc.activity.spend_today_minor = ctx.limits.daily_amount_minor;
        let d = run(&ctx, &request("000000001234", "840"), &acc, 100);
        assert_eq!(d, Decision::Decline(ResponseCode::ExceedsWithdrawalLimit));
    }

    #[test]
    fn too_many_transactions_in_the_window_is_57() {
        let ctx = Ctx::new();
        let mut acc = account(10_000 * ONE_DOLLAR_TOKEN);
        acc.activity.count_in_window = ctx.limits.velocity_count;
        let d = run(&ctx, &request("000000001234", "840"), &acc, 100);
        assert_eq!(d, Decision::Decline(ResponseCode::NotPermitted));
    }

    #[test]
    fn an_unsupported_processing_code_is_12() {
        let ctx = Ctx::new();
        let mut m = request("000000001234", "840");
        m.set(3, FieldValue::text("990000")).unwrap();
        assert_eq!(
            run(&ctx, &m, &account(100 * ONE_DOLLAR_TOKEN), 100),
            Decision::Decline(ResponseCode::InvalidTransaction)
        );
    }

    #[test]
    fn a_refund_is_declined_because_there_is_nowhere_for_it_to_settle() {
        let ctx = Ctx::new();
        let mut m = request("000000001234", "840");
        m.set(3, FieldValue::text("200000")).unwrap();
        assert_eq!(
            run(&ctx, &m, &account(100 * ONE_DOLLAR_TOKEN), 100),
            Decision::Decline(ResponseCode::InvalidTransaction)
        );
    }

    #[test]
    fn a_zero_amount_is_13() {
        let ctx = Ctx::new();
        assert_eq!(
            run(
                &ctx,
                &request("000000000000", "840"),
                &account(100 * ONE_DOLLAR_TOKEN),
                100
            ),
            Decision::Decline(ResponseCode::InvalidAmount)
        );
    }

    #[test]
    fn an_unknown_currency_is_declined_rather_than_guessed() {
        let ctx = Ctx::new();
        assert_eq!(
            run(
                &ctx,
                &request("000000001234", "999"),
                &account(10_000 * ONE_DOLLAR_TOKEN),
                100
            ),
            Decision::Decline(ResponseCode::InvalidTransaction)
        );
    }

    // ------------------------------------------------------------ staleness

    #[test]
    fn an_account_with_no_cached_balance_is_91_not_51() {
        let ctx = Ctx::new();
        let mut acc = account(0);
        acc.cached = None;
        assert_eq!(
            run(&ctx, &request("000000001234", "840"), &acc, 100),
            Decision::Decline(ResponseCode::Inoperative),
            "not knowing is different from knowing there is nothing"
        );
    }

    #[test]
    fn a_cache_past_the_cutoff_is_91() {
        let ctx = Ctx::new();
        let d = run(
            &ctx,
            &request("000000001234", "840"),
            &account(10_000 * ONE_DOLLAR_TOKEN),
            200,
        );
        assert_eq!(d, Decision::Decline(ResponseCode::Inoperative));
    }

    #[test]
    fn a_large_ticket_on_stale_state_is_91_while_a_small_one_goes_through() {
        // The size aware rule, end to end. Balance 100 dollars, cache 40 of 50
        // blocks old, so 20 percent is discounted and 80 dollars is usable.
        let ctx = Ctx::new();
        let acc = account(100 * ONE_DOLLAR_TOKEN);
        let head = 140;

        let small = run(&ctx, &request("000000000500", "840"), &acc, head);
        assert!(matches!(small, Decision::Approve(_)), "{small:?}");

        let large = run(&ctx, &request("000000009000", "840"), &acc, head);
        assert_eq!(
            large,
            Decision::Decline(ResponseCode::Inoperative),
            "90 dollars is inside the raw balance but outside the discounted one"
        );

        // And on fresh state the same large one is fine.
        let fresh = run(&ctx, &request("000000009000", "840"), &acc, 100);
        assert!(matches!(fresh, Decision::Approve(_)), "{fresh:?}");
    }

    #[test]
    fn genuinely_insufficient_stays_51_even_on_stale_state() {
        // The discount must not turn a real decline into a confusing one.
        let ctx = Ctx::new();
        let acc = account(10 * ONE_DOLLAR_TOKEN);
        assert_eq!(
            run(&ctx, &request("000000010000", "840"), &acc, 140),
            Decision::Decline(ResponseCode::InsufficientFunds)
        );
    }

    // ------------------------------------------------------------ reserving

    #[test]
    fn holds_and_inflight_locks_both_reduce_what_is_available() {
        let ctx = Ctx::new();
        let mut acc = account(100 * ONE_DOLLAR_TOKEN);
        acc.active_holds = 60 * ONE_DOLLAR_TOKEN;
        acc.inflight_locks = 35 * ONE_DOLLAR_TOKEN;
        // 5 dollars left. Four is fine.
        assert!(matches!(
            run(&ctx, &request("000000000400", "840"), &acc, 100),
            Decision::Approve(_)
        ));
        // Six is not.
        assert_eq!(
            run(&ctx, &request("000000000600", "840"), &acc, 100),
            Decision::Decline(ResponseCode::InsufficientFunds)
        );
    }

    #[test]
    fn the_switch_cannot_double_spend_against_itself() {
        // Without counting inflight locks, two authorizations arriving before
        // either confirms would both see the full balance.
        let ctx = Ctx::new();
        let mut acc = account(100 * ONE_DOLLAR_TOKEN);
        assert!(matches!(
            run(&ctx, &request("000000010000", "840"), &acc, 100),
            Decision::Approve(_)
        ));
        acc.inflight_locks = 100 * ONE_DOLLAR_TOKEN;
        assert_eq!(
            run(&ctx, &request("000000010000", "840"), &acc, 100),
            Decision::Decline(ResponseCode::InsufficientFunds)
        );
    }

    // ------------------------------------------------------- the 00 gate

    #[test]
    fn only_the_approve_branch_can_produce_00() {
        // Spec section 4.4 calls a decline returning 00 a critical bug. Walk every
        // input shape that produces a decline and assert none of them says 00.
        let ctx = Ctx::new();
        let plenty = account(10_000 * ONE_DOLLAR_TOKEN);

        let mut cases: Vec<(&str, Message, AccountView, u64)> = Vec::new();

        let mut expired = request("000000001234", "840");
        expired.set(14, FieldValue::text("2001")).unwrap();
        cases.push(("expired card", expired, plenty, 100));

        let mut blocked = request("000000001234", "840");
        blocked.set(18, FieldValue::text("7995")).unwrap();
        cases.push(("blocked mcc", blocked, plenty, 100));

        let mut bad_code = request("000000001234", "840");
        bad_code.set(3, FieldValue::text("990000")).unwrap();
        cases.push(("bad processing code", bad_code, plenty, 100));

        let mut refund = request("000000001234", "840");
        refund.set(3, FieldValue::text("200000")).unwrap();
        cases.push(("refund", refund, plenty, 100));

        cases.push(("zero amount", request("000000000000", "840"), plenty, 100));
        cases.push((
            "unknown currency",
            request("000000001234", "999"),
            plenty,
            100,
        ));
        cases.push((
            "insufficient",
            request("000000001234", "840"),
            account(1),
            100,
        ));
        cases.push((
            "stale cache",
            request("000000001234", "840"),
            plenty,
            100_000,
        ));

        let mut no_cache = plenty;
        no_cache.cached = None;
        cases.push(("no cache", request("000000001234", "840"), no_cache, 100));

        let mut maxed = plenty;
        maxed.activity.spend_today_minor = ctx.limits.daily_amount_minor;
        cases.push(("daily limit", request("000000001234", "840"), maxed, 100));

        let mut fast = plenty;
        fast.activity.count_in_window = ctx.limits.velocity_count;
        cases.push(("velocity", request("000000001234", "840"), fast, 100));

        for (name, msg, acc, head) in cases {
            let d = run(&ctx, &msg, &acc, head);
            assert!(
                matches!(d, Decision::Decline(_)),
                "{name} should decline: {d:?}"
            );
            assert_ne!(d.code().as_de39(), "00", "{name} produced an approval code");
        }
    }

    #[test]
    fn a_missing_mandatory_field_declines_rather_than_defaulting() {
        let ctx = Ctx::new();
        for de in [3u8, 4, 7, 11, 37, 49] {
            let mut m = request("000000001234", "840");
            m.remove(de);
            let d = run(&ctx, &m, &account(100 * ONE_DOLLAR_TOKEN), 100);
            assert!(matches!(d, Decision::Decline(_)), "DE {de} missing: {d:?}");
            assert_ne!(d.code().as_de39(), "00", "DE {de}");
        }
    }

    #[test]
    fn the_auth_id_is_derived_from_the_matching_keys() {
        let ctx = Ctx::new();
        let d = run(
            &ctx,
            &request("000000001234", "840"),
            &account(100 * ONE_DOLLAR_TOKEN),
            100,
        );
        let Decision::Approve(a) = d else {
            panic!("{d:?}")
        };
        assert_eq!(
            a.auth_id,
            chain::auth_id("622307000042", "000042", "12345678901")
        );
    }

    #[test]
    fn the_parsed_request_survives_a_wire_round_trip() {
        let s = spec();
        let m = request("000000001234", "840");
        let wire = m.encode(&s).unwrap();
        let back = Message::decode(&wire, &s).unwrap();
        assert_eq!(parse(&m).unwrap(), parse(&back).unwrap());
    }
}
