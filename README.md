# Interchange

An ISO 8583 authorization switch that settles onchain.

## This is a simulation

There is no BIN sponsor, no scheme certification, and no PCI scope. The acquirer
and scheme sides are stubbed by a traffic generator in this repo. Nothing here
has touched a card network and nothing here should be pointed at one. Only
Luhn-valid test PANs are accepted, and the switch refuses to start against a
non-loopback RPC endpoint.

What it is: a working model of the part of card processing that gets hand-waved
in most "crypto card" writeups, which is the timing.

## The problem

Card authorization is two phase. The terminal asks, the issuer answers in about
two seconds, and the money moves days later when the merchant clears the batch.
In between there are reversals, partial captures, tip adjustments and expiries.

A blockchain write is one phase and final. It also takes longer than the issuer
window allows.

So the switch approves against local state and settles afterward, which means
it can approve a transaction and then fail to write it. That case is not an
edge case to be swept up later. It is the thing the design has to answer for,
and most of this repo exists to make it visible, bounded, and reconciled.

## Layout

    crates/iso8583       message codec, the untrusted input boundary
    crates/switch        TCP server, risk policy, the authorization path
    crates/ledger        double-entry holds and captures over SQLite
    crates/chain         vault client, event watcher, tx submission
    crates/recon         three-way diff across ledger, clearing file, chain
    crates/terminal-sim  traffic generator, including the ugly scenarios
    contracts/           SettlementVault and its invariant suite
    docs/                domain primer, latency budget, failure modes, threat model

## Quickstart

Requires Rust 1.96, Foundry, and just.

    git clone --recursive https://github.com/frdrckj/interchange.git
    cd interchange
    cp .env.example .env
    just hooks
    just test

`just dev` starts Anvil, deploys the vault, and runs the switch against it.
`just scenario happy-path` sends a transaction through.

## Status

Under construction. See `docs/` for the design writeups.

## License

MIT
