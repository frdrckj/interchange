-- Double entry over the hold lifecycle.
--
-- Money never appears or disappears here: every movement is two postings that
-- sum to zero, so the reconciler can prove the switch's own books balance before
-- it starts comparing them against the clearing file and the chain.
--
-- Nothing in this schema stores a card number. The only card identifier is a
-- keccak256 token, and there is no column a PAN could be written to by mistake.

PRAGMA foreign_keys = ON;

CREATE TABLE accounts (
    pan_token   TEXT PRIMARY KEY NOT NULL,   -- hex of keccak256(pan || salt)
    address     TEXT NOT NULL,               -- the vault account, 0x hex
    created_at  TEXT NOT NULL
);

CREATE TABLE holds (
    auth_id        TEXT PRIMARY KEY NOT NULL, -- hex of keccak256(rrn, stan, acquirer)
    rrn            TEXT NOT NULL,
    stan           TEXT NOT NULL,
    acquirer_id    TEXT NOT NULL,
    pan_token      TEXT NOT NULL REFERENCES accounts (pan_token),
    address        TEXT NOT NULL,
    amount_minor   INTEGER NOT NULL,          -- in the currency's own minor units
    -- The ceiling including MCC tolerance, worked out by the caller at
    -- authorization time. Stored so the ledger can enforce it without needing to
    -- know what a merchant category is, and so a later tolerance change cannot
    -- re-price a hold that already exists.
    max_capture_minor INTEGER NOT NULL,
    currency       INTEGER NOT NULL,          -- ISO 4217 numeric
    mcc            INTEGER NOT NULL,
    expiry         INTEGER NOT NULL,          -- unix seconds
    auth_code      TEXT NOT NULL,             -- DE 38
    status         TEXT NOT NULL,             -- see ledger::models::HoldStatus
    captured_minor INTEGER NOT NULL DEFAULT 0,
    exposed_minor  INTEGER NOT NULL DEFAULT 0,-- shortfall when the chain write failed
    chain_tx       TEXT,
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);

CREATE INDEX holds_by_rrn ON holds (rrn);
CREATE INDEX holds_by_status ON holds (status);
-- Lookup only, deliberately not unique. Replay protection is the auth_id primary
-- key, which matches what the contract enforces. A STAN is a rolling counter that
-- wraps at 999999, so the same one legitimately comes round again, and a duplicate
-- RRN is a reconciliation break to report rather than a write to refuse.
CREATE INDEX holds_by_stan ON holds (acquirer_id, stan);

-- One row per event that moved money. Postings hang off this.
CREATE TABLE entries (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    kind       TEXT NOT NULL,                 -- hold, capture, release, expire, exposure
    auth_id    TEXT NOT NULL REFERENCES holds (auth_id),
    rrn        TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE INDEX entries_by_auth ON entries (auth_id);

-- Debits are positive, credits negative. Every entry's postings sum to zero,
-- which ledger::store::assert_balanced checks and a test enforces.
CREATE TABLE postings (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    entry_id     INTEGER NOT NULL REFERENCES entries (id),
    account      TEXT NOT NULL,               -- see ledger::models::LedgerAccount
    amount_minor INTEGER NOT NULL,
    currency     INTEGER NOT NULL
);

CREATE INDEX postings_by_entry ON postings (entry_id);

-- Audit trail of what crossed the wire. PAN free by construction: there is no
-- column for it.
CREATE TABLE message_log (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    mti         TEXT NOT NULL,
    direction   TEXT NOT NULL,                -- in, out
    stan        TEXT,
    rrn         TEXT,
    response    TEXT,                         -- DE 39
    created_at  TEXT NOT NULL
);

-- What the acquirer presented for clearing, whether or not it matched a hold.
CREATE TABLE clearing_records (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    rrn          TEXT NOT NULL,
    stan         TEXT NOT NULL,
    acquirer_id  TEXT NOT NULL,
    amount_minor INTEGER NOT NULL,
    currency     INTEGER NOT NULL,
    mcc          INTEGER NOT NULL,
    presented_at TEXT NOT NULL
);

CREATE INDEX clearing_by_rrn ON clearing_records (rrn);
