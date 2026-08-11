use crate::sources::{AuthRecord, ChainEvent, ChainEventKind, ClearingRecord};
use iso8583::Currencies;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The eight ways the three views can disagree.
///
/// Each one means something commercially different, which is why they are
/// separate codes rather than a single "mismatch". B01 is money the cardholder
/// got back. B02 is money someone took without asking. B08 is money we promised
/// and do not have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BreakCode {
    /// Authorized, never cleared, hold expired.
    B01,
    /// Cleared with no matching authorization. A force post or a late
    /// presentment.
    B02,
    /// Clearing exceeds the authorized amount beyond the MCC tolerance.
    B03,
    /// Onchain capture with no clearing record behind it.
    B04,
    /// Clearing record with no onchain capture behind it.
    B05,
    /// The same presentment arrived twice.
    B06,
    /// Authorization and clearing disagree about the currency.
    B07,
    /// An approval the chain never backed.
    B08,
}

impl BreakCode {
    pub fn as_str(self) -> &'static str {
        match self {
            BreakCode::B01 => "B01",
            BreakCode::B02 => "B02",
            BreakCode::B03 => "B03",
            BreakCode::B04 => "B04",
            BreakCode::B05 => "B05",
            BreakCode::B06 => "B06",
            BreakCode::B07 => "B07",
            BreakCode::B08 => "B08",
        }
    }

    /// What it means to somebody who has to do something about it.
    pub fn meaning(self) -> &'static str {
        match self {
            BreakCode::B01 => "authorized, never cleared, the hold expired and the money went back",
            BreakCode::B02 => "cleared with nothing authorizing it",
            BreakCode::B03 => "cleared for more than the authorization allows",
            BreakCode::B04 => "settled onchain with no clearing record behind it",
            BreakCode::B05 => "clearing record with nothing settled onchain",
            BreakCode::B06 => "the same presentment arrived twice",
            BreakCode::B07 => "authorization and clearing disagree about the currency",
            BreakCode::B08 => "approved to the acquirer and never backed onchain",
        }
    }

    pub const ALL: [BreakCode; 8] = [
        BreakCode::B01,
        BreakCode::B02,
        BreakCode::B03,
        BreakCode::B04,
        BreakCode::B05,
        BreakCode::B06,
        BreakCode::B07,
        BreakCode::B08,
    ];
}

impl std::fmt::Display for BreakCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Break {
    pub code: BreakCode,
    pub key: String,
    pub detail: String,
    /// In the transaction's own currency minor units where one applies.
    pub amount_minor: i64,
    pub currency: u16,
}

/// The three views of one transaction, brought together.
#[derive(Debug, Clone, Default)]
pub struct Triple {
    pub auth: Option<AuthRecord>,
    pub clearings: Vec<ClearingRecord>,
    pub chain: Vec<ChainEvent>,
}

impl Triple {
    fn cleared_total(&self) -> i64 {
        self.clearings.iter().map(|c| c.amount_minor).sum()
    }

    fn captured_onchain(&self) -> u128 {
        self.chain
            .iter()
            .filter(|e| e.kind == ChainEventKind::Captured)
            .map(|e| e.amount_token)
            .sum()
    }

    fn has_capture(&self) -> bool {
        self.chain
            .iter()
            .any(|e| e.kind == ChainEventKind::Captured)
    }
}

pub struct Reconciler {
    triples: BTreeMap<String, Triple>,
    currencies: Currencies,
}

impl Reconciler {
    /// Group the three views by their matching key.
    ///
    /// RRN is the primary key, which is what it exists for. When a clearing
    /// record carries no RRN the fallback is the acquirer's STAN plus the
    /// transmission time, which is unique enough in practice because a STAN only
    /// wraps after a million messages.
    pub fn new(
        currencies: Currencies,
        auths: Vec<AuthRecord>,
        clearings: Vec<ClearingRecord>,
        chain: Vec<ChainEvent>,
    ) -> Self {
        let mut triples: BTreeMap<String, Triple> = BTreeMap::new();

        // authId to key, so chain events can find their way home. The chain knows
        // nothing about RRNs, only the hash the switch derived from one.
        let mut by_auth_id: BTreeMap<String, String> = BTreeMap::new();

        for a in auths {
            let key = match_key(&a.rrn, &a.stan, &a.transmission, &a.acquirer_id);
            let id = chain::auth_id(&a.rrn, &a.stan, &a.acquirer_id);
            by_auth_id.insert(format!("{id:x}"), key.clone());
            triples.entry(key).or_default().auth = Some(a);
        }

        for c in clearings {
            let key = match_key(&c.rrn, &c.stan, &c.local_time, &c.acquirer_id);
            triples.entry(key).or_default().clearings.push(c);
        }

        for e in chain {
            // An event whose authId matches nothing the switch knows about is
            // itself a finding, and it lands under its own key so B04 sees it.
            let key = by_auth_id
                .get(&e.auth_id.to_lowercase())
                .cloned()
                .unwrap_or_else(|| format!("chain:{}", e.auth_id));
            triples.entry(key).or_default().chain.push(e);
        }

        Reconciler {
            triples,
            currencies,
        }
    }

    pub fn matched(&self) -> usize {
        self.triples.len()
    }

    pub fn run(&self) -> Vec<Break> {
        let mut out = Vec::new();
        for (key, t) in &self.triples {
            self.check(key, t, &mut out);
        }
        out.sort_by_key(|b| (b.code, b.key.clone()));
        out
    }

    fn check(&self, key: &str, t: &Triple, out: &mut Vec<Break>) {
        let currency = t
            .auth
            .as_ref()
            .map(|a| a.currency)
            .or_else(|| t.clearings.first().map(|c| c.currency))
            .unwrap_or(0);

        // B08 first. An approval nothing backed is the most serious thing on this
        // list, and it explains away several of the others: of course there is no
        // capture, the lock never landed.
        if let Some(a) = &t.auth {
            if a.exposed() {
                out.push(Break {
                    code: BreakCode::B08,
                    key: key.to_string(),
                    detail: format!(
                        "approved {} and the lock never landed",
                        display(&self.currencies, a.currency, a.amount_minor)
                    ),
                    amount_minor: if a.exposed_minor > 0 {
                        a.exposed_minor
                    } else {
                        a.amount_minor
                    },
                    currency: a.currency,
                });
                // Nothing else about this transaction is informative. There is no
                // capture because there was never a hold.
                return;
            }
        }

        // B02: something cleared that nothing authorized.
        if t.auth.is_none() && !t.clearings.is_empty() {
            out.push(Break {
                code: BreakCode::B02,
                key: key.to_string(),
                detail: format!(
                    "{} presented with no authorization",
                    display(&self.currencies, currency, t.cleared_total())
                ),
                amount_minor: t.cleared_total(),
                currency,
            });
        }

        // B06: the same presentment twice. Two records for one transaction with
        // the same amount are a duplicate; two with different amounts are a split
        // shipment, which is legitimate and is checked by B03 instead.
        let mut seen: BTreeMap<(i64, u16), usize> = BTreeMap::new();
        for c in &t.clearings {
            *seen.entry((c.amount_minor, c.currency)).or_insert(0) += 1;
        }
        for ((amount, cur), n) in seen.iter().filter(|(_, n)| **n > 1) {
            out.push(Break {
                code: BreakCode::B06,
                key: key.to_string(),
                detail: format!(
                    "{} presented {n} times",
                    display(&self.currencies, *cur, *amount)
                ),
                amount_minor: amount.saturating_mul(n.saturating_sub(1) as i64),
                currency: *cur,
            });
        }

        if let Some(a) = &t.auth {
            // B07: the two sides do not even agree what money this is.
            for c in t.clearings.iter().filter(|c| c.currency != a.currency) {
                out.push(Break {
                    code: BreakCode::B07,
                    key: key.to_string(),
                    detail: format!("authorized in {} and cleared in {}", a.currency, c.currency),
                    amount_minor: c.amount_minor,
                    currency: c.currency,
                });
            }

            // B03: cleared for more than the authorization stretches to. Only
            // meaningful when both sides agree on the currency.
            let same_currency: i64 = t
                .clearings
                .iter()
                .filter(|c| c.currency == a.currency)
                .map(|c| c.amount_minor)
                .sum();
            if same_currency > a.max_capture_minor {
                out.push(Break {
                    code: BreakCode::B03,
                    key: key.to_string(),
                    detail: format!(
                        "cleared {} against an authorization allowing at most {}",
                        display(&self.currencies, a.currency, same_currency),
                        display(&self.currencies, a.currency, a.max_capture_minor)
                    ),
                    amount_minor: same_currency - a.max_capture_minor,
                    currency: a.currency,
                });
            }

            // B01: the cardholder got their money back because nobody claimed it.
            if t.clearings.is_empty() && a.expired() {
                out.push(Break {
                    code: BreakCode::B01,
                    key: key.to_string(),
                    detail: format!(
                        "{} authorized and never claimed",
                        display(&self.currencies, a.currency, a.amount_minor)
                    ),
                    amount_minor: a.amount_minor,
                    currency: a.currency,
                });
            }
        }

        // B04: money left the vault with no clearing record explaining why.
        if t.has_capture() && t.clearings.is_empty() {
            let token = t.captured_onchain();
            out.push(Break {
                code: BreakCode::B04,
                key: key.to_string(),
                detail: format!("{token} token units settled with no clearing record"),
                amount_minor: self
                    .currencies
                    .from_token_minor(currency, token)
                    .and_then(|v| i64::try_from(v).ok())
                    .unwrap_or(0),
                currency,
            });
        }

        // B05: a clearing record the chain never honoured. Only a break when
        // something authorized it, otherwise B02 already covers it.
        if !t.clearings.is_empty() && !t.has_capture() && t.auth.is_some() {
            out.push(Break {
                code: BreakCode::B05,
                key: key.to_string(),
                detail: format!(
                    "{} cleared and nothing settled onchain",
                    display(&self.currencies, currency, t.cleared_total())
                ),
                amount_minor: t.cleared_total(),
                currency,
            });
        }
    }
}

/// RRN when there is one, the acquirer's own reference when there is not.
pub fn match_key(rrn: &str, stan: &str, fallback_time: &str, acquirer_id: &str) -> String {
    if !rrn.trim().is_empty() {
        return rrn.trim().to_string();
    }
    format!("{acquirer_id}:{stan}:{fallback_time}")
}

fn display(c: &Currencies, currency: u16, minor: i64) -> String {
    let sign = if minor < 0 { "-" } else { "" };
    let abs = minor.unsigned_abs();
    match c.to_display(currency, abs) {
        Some(s) => format!("{sign}{s} ({currency})"),
        // An unknown currency prints its raw minor units rather than guessing a
        // decimal place, which is the same rule the rest of the system follows.
        None => format!("{sign}{abs} minor units ({currency})"),
    }
}
