# Interchange

An ISO 8583 authorization switch that settles onchain.

## This is a simulation

There is no BIN sponsor, no scheme certification, and no PCI scope. The acquirer
and scheme sides are stubbed by a traffic generator in this repository. Nothing
here has touched a card network and nothing here should be pointed at one. Only
Luhn-valid test PANs are accepted, and the switch refuses to start against a
non-loopback RPC endpoint.

What it is: a working model of the part of card processing that gets hand-waved
in most crypto card writeups, which is the timing.

## The problem

Card authorization is two phase. The terminal asks, the issuer answers in about
two seconds, and the money moves days later when the merchant clears the batch.
In between there are reversals, partial captures, tip adjustments and expiries.

A blockchain write is one phase and final.

So the switch approves against local state and settles afterwards, which means it
can approve a transaction and then fail to write it. That case is not an edge to
be swept up later. It is the thing the design has to answer for, and most of this
repository exists to make it visible, bounded and reconciled.

## What the numbers say

Measured, not estimated. Method and machine in
[docs/02-latency-budget.md](docs/02-latency-budget.md).

| | |
|---|---|
| Authorization decision | 2.46 µs |
| Round trip over a socket | 28.3 µs p50, 45.7 µs p99 |
| Same, with a live chain behind it | 55.3 µs p50 |
| Throughput, one connection | 33,196 messages per second |
| `lock()` against Anvil | 1.955 ms p50 |
| Codec fuzzing | 857,332,237 executions, no findings |

The chain write is about seventy times the whole network round trip. That is not
why it cannot go inside the issuer window, though. The real reasons are block
time, finality and congestion, and they are in the latency document.

## Layout

    crates/iso8583       message codec, the untrusted input boundary
    crates/switch        TCP server, risk policy, the authorization path
    crates/ledger        double-entry holds and captures over SQLite
    crates/chain         vault client, fault injection, tx submission
    crates/recon         three-way diff across ledger, clearing file, chain
    crates/terminal-sim  traffic generator, including the ugly scenarios
    contracts/           SettlementVault and its invariant suite
    web/                 the protocol explainer and its recorded sessions
    docs/                domain primer, latency budget, failure modes, threat model

## Quickstart

Requires Rust 1.96, Foundry and [just](https://github.com/casey/just).

```
git clone --recursive https://github.com/frdrckj/interchange.git
cd interchange
just test
```

That runs the whole suite: the Rust workspace and the Foundry contracts,
including the vault's seven invariants.

To watch it work, in one terminal:

```
just dev
```

which starts Anvil, deploys the vault, funds a test cardholder with 1,000,000 USDC
and runs the switch. In another:

```
just scenario happy-path
just scenario tip-adjust
just scenario over-tolerance
cargo run -q -p terminal-sim -- flood --count 2000
```

`terminal-sim list` prints every scenario.

### The whole path in one run

```
./scripts/demo.sh
```

Tap, approve, lock, clear, capture, reverse, reconcile. A recording of it is at
[docs/demo.cast](docs/demo.cast), playable with `asciinema play docs/demo.cast`.

The last thing it prints is worth checking by hand: the vault's `totalSettledOut`
and the merchant's token balance are the same number, which is invariant I2
holding on a live chain rather than in a test.

## The protocol explainer

![The explainer replaying the chain-fail session: a 0100 authorization request
broken down byte by byte on the left, the vault and the approved decision on the
right, and a timeline along the bottom showing the 0110 approval leaving before
the lock that then reverted.](docs/explainer.png)

`web/explainer.html` is a protocol explainer: one page, no build step, no
dependencies. It shows the two things prose is bad at.

The first is the wire format. Every byte of a real ISO 8583 message is drawn in
a hex grid with each field located in it, so hovering DE 4 lights up the twelve
bytes that carry the amount and the bitmap expands into the list of data
elements its bits claim.

The second is the timing. The timeline puts the `0110` approval on the wire
before the `lock()` is submitted, and in the `chain-fail` recording it then
shows the lock reverting. The approval is already gone. That is the whole
problem in one line, and it is the scenario the page opens on.

Open the file. It plays a recorded session with nothing else running:

```
open web/explainer.html
```

or serve it, which is the same page in the same mode:

```
just explainer
```

The six recordings are real. `just record-all` runs each scenario against a
switch over a real socket and writes down what the switch emitted; nothing in
`web/fixtures/` is hand written, and a test re-records them all and fails if
they no longer match what the code does.

### Demo mode

The page can also watch a live switch:

```
just dev --demo
```

**`--demo` publishes the switch's internal state, including decoded card
traffic, and accepts control commands over HTTP with no authentication.** It is
for reading the protocol against Anvil and nothing else. Without the flag no
HTTP listener is bound, no events are produced, and the trace decoder is never
called.

## Commands

| | |
|---|---|
| `just test` | Rust and Solidity suites |
| `just lint` | fmt and clippy, warnings denied |
| `just dev` | Anvil, deploy, fund, run the switch |
| `just scenario <name>` | one scenario against a running switch |
| `just bench` | criterion, the authorization path |
| `just fuzz [secs]` | the codec fuzzer, one hour by default |
| `just recon` | three-way reconciliation report |
| `just demo` | the whole path against a running switch, recordable |
| `just explainer` | serve the protocol explainer, replay mode |
| `just record-all` | re-record every explainer fixture |
| `just guard` | check nothing internal is tracked |

## Where to start reading

[docs/01-domain-primer.md](docs/01-domain-primer.md) if ISO 8583 is unfamiliar.
It assumes you have written a blockchain client and no card software.

[docs/03-failure-modes.md](docs/03-failure-modes.md) for the interesting part:
what happens when the switch approves something it then cannot back, why the
withdrawal race is bounded rather than prevented, and where the honest answer is
that somebody loses money.

[docs/04-threat-model.md](docs/04-threat-model.md) for what an attacker who owns
the delegate key can actually reach, and why the Gnosis Pay Delay Module exploit
of June 2026 is the reference point for this class of system.

In the code, `crates/switch/src/handler.rs` and `crates/switch/tests/ordering.rs`
are the spine. The response is written before the chain write is submitted, and
that ordering is enforced by the type system rather than by remembering.

## What is deliberately not here

Real card network connectivity. Any claim of PCI compliance. Mainnet or public
testnet deployment. Handling of real card numbers. KYC or AML. Multi-chain
anything. PIN verification, which is parsed and discarded. Refunds, because there
is nowhere for the money to come from.

## License

MIT
