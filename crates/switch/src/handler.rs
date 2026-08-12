use crate::auth::{self, AccountView, AuthPolicy, Decision};
use crate::authcode::AuthCodeGen;
use crate::cache::{BalanceCache, CacheConfig};
use crate::clock::Clock;
use crate::holds::HoldBook;
use crate::policy::{Limits, RecentActivity};
use crate::token::{tokenize, PanToken};
use alloy::primitives::{Address, B256};
use iso8583::{CodecError, Currencies, FieldValue, MccTable, Message, Mti, Spec};
use std::collections::HashMap;
use std::sync::Arc;

/// DE 39 response codes. Only the approve arm may ever produce 00, and there is
/// a test that walks every variant to prove it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseCode {
    Approved,
    DoNotHonor,
    InvalidTransaction,
    InvalidAmount,
    InvalidCard,
    InsufficientFunds,
    ExpiredCard,
    NotPermitted,
    ExceedsWithdrawalLimit,
    Inoperative,
    SystemMalfunction,
}

impl ResponseCode {
    pub fn as_de39(self) -> &'static str {
        match self {
            ResponseCode::Approved => "00",
            ResponseCode::DoNotHonor => "05",
            ResponseCode::InvalidTransaction => "12",
            ResponseCode::InvalidAmount => "13",
            ResponseCode::InvalidCard => "14",
            ResponseCode::InsufficientFunds => "51",
            ResponseCode::ExpiredCard => "54",
            ResponseCode::NotPermitted => "57",
            ResponseCode::ExceedsWithdrawalLimit => "61",
            ResponseCode::Inoperative => "91",
            ResponseCode::SystemMalfunction => "96",
        }
    }

    pub fn approved(self) -> bool {
        matches!(self, ResponseCode::Approved)
    }

    /// Every variant, so tests can be exhaustive without reflection.
    pub const ALL: [ResponseCode; 11] = [
        ResponseCode::Approved,
        ResponseCode::DoNotHonor,
        ResponseCode::InvalidTransaction,
        ResponseCode::InvalidAmount,
        ResponseCode::InvalidCard,
        ResponseCode::InsufficientFunds,
        ResponseCode::ExpiredCard,
        ResponseCode::NotPermitted,
        ResponseCode::ExceedsWithdrawalLimit,
        ResponseCode::Inoperative,
        ResponseCode::SystemMalfunction,
    ];
}

/// Everything a message handler needs. Held behind an Arc and shared across
/// connections, so nothing in here may be mutable without interior locking.
///
/// Debug is written by hand rather than derived, because this struct holds the
/// PAN tokenization salt. A salt in a log turns the token map into a lookup
/// table: there are only so many card numbers, and anyone who can hash them all
/// can undo the tokenization.
pub struct Context {
    pub spec: Spec,
    pub clock: Arc<dyn Clock>,
    pub auth_codes: Arc<dyn AuthCodeGen>,
    pub acquirer_id: String,
    pub currencies: Currencies,
    pub mcc: MccTable,
    pub limits: Limits,
    pub cache_cfg: CacheConfig,
    pub cache: Arc<BalanceCache>,
    pub holds: Arc<HoldBook>,
    /// PAN token to vault account. Populated at start up; the switch does not
    /// enrol cards on the fly.
    pub accounts: HashMap<PanToken, Address>,
    pub pan_salt: Vec<u8>,
    pub hold_duration_secs: i64,
    /// Head of the chain as the watcher last saw it.
    pub chain_head: Arc<std::sync::atomic::AtomicU64>,
    /// None until the chain is wired up, which keeps the phase 2 tests honest.
    pub chain: Option<Arc<dyn chain::ChainClient>>,
    pub exposure: Arc<crate::exposure::ExposureBook>,
    pub retry: crate::settle::RetryPolicy,
    /// Settlement runs off the authorization path through this. None means the
    /// caller settles inline, which is what the tests want.
    pub settle_tx: Option<tokio::sync::mpsc::Sender<crate::settle::SettleJob>>,
    /// The explainer's event stream. None unless the switch was started with
    /// --demo, and when it is None nothing is emitted and nothing is traced.
    pub demo: Option<Arc<crate::demo::EventBus>>,
    /// The switch's own books. Written from the settlement worker, never from
    /// the authorization path: a SQLite write inside the issuer window would
    /// reintroduce exactly the coupling the queue exists to remove.
    pub ledger: Option<Arc<ledger::LedgerStore>>,
}

impl std::fmt::Debug for Context {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("acquirer_id", &self.acquirer_id)
            .field("enrolled_cards", &self.accounts.len())
            .field("pan_salt", &"[REDACTED]")
            .field("cached_accounts", &self.cache.len())
            .field("live_holds", &self.holds.len())
            .field("chain", &self.chain.is_some())
            .field("exposure_total", &self.exposure.total())
            .finish()
    }
}

/// Work that must happen strictly after the response is on the wire.
///
/// This exists as a separate return value rather than a call inside the handler
/// because spec section 5.2 forbids reordering them, and a rule the type system
/// enforces survives refactoring in a way a comment does not. `dispatch` cannot
/// submit anything: it can only describe what should be submitted once the
/// caller has finished writing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfterResponse {
    SubmitLock {
        auth_id: B256,
        account: Address,
        amount_token: u128,
        expiry_unix: u64,
        mcc: u16,
        rrn: String,
        stan: String,
        auth_code: String,
        amount_minor: i64,
        currency: u16,
        transmission: String,
        pan_token: PanToken,
    },
    SubmitRelease {
        auth_id: B256,
        rrn: String,
    },
    SubmitCapture {
        auth_id: B256,
        amount_token: u128,
        amount_minor: i64,
        rrn: String,
        stan: String,
        /// Whether this settles the authorization in full.
        closes: bool,
    },
}

/// A response to write, and what to do once it is written.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Outcome {
    pub response: Option<Message>,
    pub after: Vec<AfterResponse>,
}

impl Outcome {
    pub fn reply(m: Message) -> Self {
        Outcome {
            response: Some(m),
            after: Vec::new(),
        }
    }

    pub fn silent() -> Self {
        Outcome::default()
    }
}

/// Turn a request into its response, or None when the message does not call for
/// one. Pure with respect to the network: the caller writes the bytes.
pub fn dispatch(ctx: &Context, request: &Message) -> Result<Outcome, CodecError> {
    ctx.emit_iso(request, "rx");
    let outcome = dispatch_inner(ctx, request)?;
    if let Some(r) = &outcome.response {
        ctx.emit_iso(r, "tx");
    }
    Ok(outcome)
}

fn dispatch_inner(ctx: &Context, request: &Message) -> Result<Outcome, CodecError> {
    match request.mti() {
        Mti::NETWORK_REQUEST => Ok(Outcome::reply(network_response(ctx, request)?)),
        Mti::AUTH_REQUEST => authorize(ctx, request),
        Mti::PRESENTMENT => crate::clearing::present(ctx, request),
        Mti::REVERSAL_REQUEST => crate::reversal::reverse(ctx, request),
        other => {
            // Decodable but not something we answer. DE 39 12 is the honest reply
            // rather than silence.
            match other.response() {
                Some(mti) => Ok(Outcome::reply(reject(
                    ctx,
                    request,
                    mti,
                    ResponseCode::InvalidTransaction,
                )?)),
                None => Ok(Outcome::silent()),
            }
        }
    }
}

fn network_response(ctx: &Context, request: &Message) -> Result<Message, CodecError> {
    let mut m = Message::new(Mti::NETWORK_RESPONSE);
    m.set(7, FieldValue::text(ctx.clock.de7()))?;
    copy(request, &mut m, 11)?;
    m.set(39, FieldValue::text(ResponseCode::Approved.as_de39()))?;
    Ok(m)
}

/// The critical section.
///
/// Reads only in-memory state: the token map, the balance cache and the hold
/// book. No socket, no database, no RPC, nothing that can block. What comes back
/// is the response plus a description of the chain write, and the caller is the
/// one that decides when each happens.
fn authorize(ctx: &Context, request: &Message) -> Result<Outcome, CodecError> {
    let parsed = match auth::parse(request) {
        Ok(p) => p,
        Err(code) => {
            return Ok(Outcome::reply(reject(
                ctx,
                request,
                Mti::AUTH_RESPONSE,
                code,
            )?))
        }
    };

    // A card outside the test set never gets as far as a decision.
    let Ok(pan_token) = tokenize(parsed.pan.as_str(), &ctx.pan_salt) else {
        return Ok(Outcome::reply(reject(
            ctx,
            request,
            Mti::AUTH_RESPONSE,
            ResponseCode::InvalidCard,
        )?));
    };
    let Some(&address) = ctx.accounts.get(&pan_token) else {
        return Ok(Outcome::reply(reject(
            ctx,
            request,
            Mti::AUTH_RESPONSE,
            ResponseCode::InvalidCard,
        )?));
    };

    let cached = ctx.cache.read(address);
    let reserved = ctx.holds.reserved_for(address);
    let view = AccountView {
        address,
        cached,
        active_holds: reserved.confirmed,
        inflight_locks: reserved.inflight,
        // Velocity and daily spend come from the ledger in a later phase. Zero
        // here means those limits do not bite yet, which is stated rather than
        // hidden: see the switch_activity test.
        activity: RecentActivity::default(),
    };

    let policy = AuthPolicy {
        currencies: &ctx.currencies,
        limits: &ctx.limits,
        cache: &ctx.cache_cfg,
        acquirer_id: &ctx.acquirer_id,
        hold_duration_secs: ctx.hold_duration_secs,
    };

    let head = ctx.chain_head.load(std::sync::atomic::Ordering::Relaxed);
    let started = std::time::Instant::now();
    // The sink is None outside demo mode, so this costs one branch.
    let mut checks = ctx.demo.as_ref().map(|_| Vec::new());
    let decision = auth::decide_explained(
        &policy,
        &parsed,
        &view,
        ctx.clock.now(),
        head,
        || ctx.auth_codes.next(),
        checks.as_mut(),
    );
    let decision_us = started.elapsed().as_micros() as u64;

    if ctx.demo.is_some() {
        emit_decision(
            ctx,
            &parsed,
            address,
            &decision,
            checks.unwrap_or_default(),
            decision_us,
            head,
            view.cached
                .map(|c| head.saturating_sub(c.block))
                .unwrap_or(0),
        );
    }

    let approval = match decision {
        Decision::Decline(code) => {
            return Ok(Outcome::reply(reject(
                ctx,
                request,
                Mti::AUTH_RESPONSE,
                code,
            )?))
        }
        Decision::Approve(a) => a,
    };

    // Reserve before the response leaves, not after. Between the two there is a
    // window where another authorization could arrive on a different connection,
    // and it has to see this money as spoken for.
    let reservation = crate::holds::Reservation {
        account: address,
        amount: approval.amount_token,
        amount_minor: parsed.amount_minor,
        currency: parsed.currency,
        mcc: parsed.mcc,
        rrn: parsed.rrn.clone(),
        stan: parsed.stan.clone(),
        transmission: parsed.transmission.clone(),
        captured_minor: 0,
        expiry: approval.expiry_unix as i64,
        confirmed: false,
        confirmed_block: None,
        closed: false,
    };
    if !ctx.holds.reserve(approval.auth_id, reservation) {
        // Same authorization already in flight. Answering 12 rather than
        // approving twice.
        return Ok(Outcome::reply(reject(
            ctx,
            request,
            Mti::AUTH_RESPONSE,
            ResponseCode::InvalidTransaction,
        )?));
    }

    let mut m = Message::new(Mti::AUTH_RESPONSE);
    m.set(7, FieldValue::text(ctx.clock.de7()))?;
    copy(request, &mut m, 11)?;
    copy(request, &mut m, 12)?;
    copy(request, &mut m, 13)?;
    copy(request, &mut m, 37)?;
    copy(request, &mut m, 41)?;
    copy(request, &mut m, 49)?;
    m.set(38, FieldValue::text(&approval.auth_code))?;
    m.set(39, FieldValue::text(ResponseCode::Approved.as_de39()))?;

    Ok(Outcome {
        response: Some(m),
        after: vec![AfterResponse::SubmitLock {
            auth_id: approval.auth_id,
            account: address,
            amount_token: approval.amount_token,
            expiry_unix: approval.expiry_unix,
            mcc: parsed.mcc,
            rrn: parsed.rrn,
            stan: parsed.stan,
            auth_code: approval.auth_code,
            amount_minor: parsed.amount_minor,
            currency: parsed.currency,
            transmission: parsed.transmission.clone(),
            pan_token,
        }],
    })
}

pub fn reject(
    ctx: &Context,
    request: &Message,
    mti: Mti,
    code: ResponseCode,
) -> Result<Message, CodecError> {
    let mut m = Message::new(mti);
    m.set(7, FieldValue::text(ctx.clock.de7()))?;
    copy(request, &mut m, 11)?;
    copy(request, &mut m, 37)?;
    m.set(39, FieldValue::text(code.as_de39()))?;
    Ok(m)
}

/// Put the decision, and the reasoning behind it, on the explainer's stream.
#[allow(clippy::too_many_arguments)]
fn emit_decision(
    ctx: &Context,
    parsed: &auth::ParsedAuth,
    address: Address,
    decision: &Decision,
    checks: Vec<auth::CheckRecord>,
    decision_us: u64,
    _head: u64,
    cache_age: u64,
) {
    let code = decision.code();
    let (outcome, auth_code, auth_id) = match decision {
        Decision::Approve(a) => (
            "approve",
            Some(a.auth_code.clone()),
            format!("{:#x}", a.auth_id),
        ),
        Decision::Decline(_) => (
            "decline",
            None,
            format!(
                "{:#x}",
                chain::auth_id(&parsed.rrn, &parsed.stan, &ctx.acquirer_id)
            ),
        ),
    };

    let exponent = ctx.currencies.exponent(parsed.currency).unwrap_or(2);
    ctx.emit(
        "auth.decision",
        &crate::demo::events::AuthDecision {
            auth_id,
            rrn: parsed.rrn.clone(),
            stan: parsed.stan.clone(),
            account_id: format!("{address:#x}"),
            outcome: outcome.into(),
            response_code: code.as_de39().into(),
            response_label: crate::demo::wire::response_label(code.as_de39()).into(),
            auth_code,
            amount_minor: parsed.amount_minor.to_string(),
            currency: parsed.currency,
            currency_exponent: exponent,
            mcc: parsed.mcc,
            mcc_label: crate::demo::wire::mcc_label(parsed.mcc).into(),
            decision_us,
            balance_cache_age_blocks: cache_age,
            checks: checks
                .into_iter()
                .map(|c| crate::demo::events::Check {
                    name: c.name.to_string(),
                    passed: c.passed,
                    detail: c.detail,
                })
                .collect(),
        },
    );
}

/// Echo a field back if the request carried it. Absent fields stay absent rather
/// than becoming empty strings, which would change the bitmap.
fn copy(from: &Message, to: &mut Message, de: u8) -> Result<(), CodecError> {
    if let Some(v) = from.get(de) {
        to.set(de, v.clone())?;
    }
    Ok(())
}

impl Context {
    /// A context with everything wired to safe defaults. Callers override the
    /// pieces they care about, which keeps a fourteen field literal out of every
    /// test and out of main.
    pub fn new(
        spec: Spec,
        currencies: Currencies,
        mcc: MccTable,
        acquirer_id: impl Into<String>,
    ) -> Self {
        Context {
            spec,
            clock: Arc::new(crate::clock::SystemClock),
            auth_codes: Arc::new(crate::authcode::OsRngAuthCodes),
            acquirer_id: acquirer_id.into(),
            currencies,
            mcc,
            limits: Limits::default(),
            cache_cfg: CacheConfig::default(),
            cache: Arc::new(BalanceCache::new()),
            holds: Arc::new(HoldBook::new()),
            accounts: HashMap::new(),
            pan_salt: Vec::new(),
            hold_duration_secs: 604_800,
            chain_head: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            chain: None,
            exposure: Arc::new(crate::exposure::ExposureBook::new()),
            retry: crate::settle::RetryPolicy::default(),
            settle_tx: None,
            demo: None,
            ledger: None,
        }
    }

    pub fn with_clock(mut self, c: Arc<dyn Clock>) -> Self {
        self.clock = c;
        self
    }

    pub fn with_auth_codes(mut self, g: Arc<dyn AuthCodeGen>) -> Self {
        self.auth_codes = g;
        self
    }

    pub fn with_chain(mut self, c: Arc<dyn chain::ChainClient>) -> Self {
        self.chain = Some(c);
        self
    }

    pub fn with_salt(mut self, salt: impl Into<Vec<u8>>) -> Self {
        self.pan_salt = salt.into();
        self
    }

    pub fn with_limits(mut self, l: Limits) -> Self {
        self.limits = l;
        self
    }

    pub fn with_retry(mut self, r: crate::settle::RetryPolicy) -> Self {
        self.retry = r;
        self
    }

    pub fn with_ledger(mut self, store: Arc<ledger::LedgerStore>) -> Self {
        self.ledger = Some(store);
        self
    }

    pub fn with_demo(mut self, bus: Arc<crate::demo::EventBus>) -> Self {
        self.demo = Some(bus);
        self
    }

    /// Describe a message on the explainer's stream. Costs nothing outside demo
    /// mode: the trace is only built when somebody is listening.
    pub fn emit_iso(&self, m: &Message, direction: &str) {
        let Some(bus) = &self.demo else { return };
        match crate::demo::wire::describe(m, &self.spec, &self.currencies, direction) {
            Ok(payload) => bus.emit(
                if direction == "rx" {
                    "iso.rx"
                } else {
                    "iso.tx"
                },
                &payload,
            ),
            Err(e) => tracing::warn!(error = %e, "could not describe a message for the explainer"),
        }
    }

    pub fn emit<T: serde::Serialize>(&self, kind: &str, payload: &T) {
        if let Some(bus) = &self.demo {
            bus.emit(kind, payload);
        }
    }

    pub fn with_settle_queue(
        mut self,
        tx: tokio::sync::mpsc::Sender<crate::settle::SettleJob>,
    ) -> Self {
        self.settle_tx = Some(tx);
        self
    }

    /// Enrol a card against a vault account. The switch does not do this on the
    /// fly: an unknown token answers 14 rather than creating something.
    pub fn enrol(mut self, pan: &str, address: Address) -> Result<Self, crate::token::TokenError> {
        let token = tokenize(pan, &self.pan_salt)?;
        self.accounts.insert(token, address);
        Ok(self)
    }

    pub fn set_head(&self, n: u64) {
        self.chain_head
            .store(n, std::sync::atomic::Ordering::Relaxed);
    }
}
