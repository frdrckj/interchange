# Where the issuer window goes

Every number here was measured on the machine described at the bottom. Nothing
is estimated, apportioned or rounded up from a guess. Where a measurement turned
out to be measuring the wrong thing, that is said rather than quietly corrected.

## The short version

The switch decides in about **2.5 microseconds** and answers over a socket in
about **28 microseconds**, and it still answers in about **55 microseconds** with
a real chain behind it. A chain write against a local Anvil takes about
**2 milliseconds**, which is roughly seventy times longer than the entire
network round trip and eight hundred times longer than the decision.

That ratio is not the argument, though. Anvil mines instantly and lives on
loopback. The real argument is at the end of this document, and it is about
block time rather than microseconds.

## Method

Two harnesses, because they answer different questions.

**Criterion**, in `crates/switch/benches/auth.rs`, measures each stage of the
decision on its own, in a release build, with the input constructed outside the
timed region. This is the number that says what the design costs. It excludes
the socket, the scheduler and the allocator warming up, deliberately.

**A socket harness**, in `crates/terminal-sim/tests/measure_latency.rs`, runs a
real switch on a real loopback socket and measures round trips from a real
client. This is the number that says what the system does. It includes framing,
the tokio scheduler, the loopback stack, and everything a benchmark leaves out.

Both are reproducible:

```
cargo bench -p switch
cargo test --release -p terminal-sim --test measure_latency -- --ignored --nocapture
```

The chain numbers come from `crates/chain/tests/measure_anvil.rs`, run against a
live Anvil with the vault deployed, through the same alloy client the switch
uses. Not through `cast`: see the correction below.

## Stage by stage

Criterion, release build, one transaction of fifteen fields. Middle figure of
criterion's confidence interval.

| Stage | Time | What it is |
|---|---|---|
| Decode the 0100 | 628 ns | Bitmap, then fifteen fields off the wire |
| Parse the fields | 94 ns | Pulling out amount, currency, MCC, RRN, STAN |
| Tokenize the PAN | 179 ns | keccak256 over the card number and salt |
| Decide | 170 ns | Expiry, limits, currency conversion, balance |
| Reserve the hold | 35 ns | Two map writes behind a lock |
| Encode the 0110 | 140 ns | Six fields and a bitmap back onto the wire |
| **Sum of the parts** | **1.25 µs** | |
| **Whole path, measured** | **2.46 µs** | Decode, dispatch, encode |

The whole is about twice the sum of its parts, which is worth noticing rather
than explaining away. The difference is the work the stage benchmarks do not
isolate: building the response message, copying six fields across from the
request, and the allocations that go with a fresh `Message`. It is not
mysterious, but it is real, and it is why the whole path is measured rather
than added up.

The single largest item is decoding, at half the total. That is the untrusted
input boundary doing bounds checks on every length prefix, which is exactly
where the time should be going.

Declines are much cheaper, because they stop early:

| Decline | Time |
|---|---|
| Insufficient funds | 15.6 ns |
| Cache too stale | 13.6 ns |

A switch spends a lot of its day saying no, and a slow no is as bad as a slow
yes. These are effectively free.

## Over a socket

Release build, loopback, five thousand sequential round trips after a five
hundred message warm up. One message in flight at a time, so each sample is a
complete request and response rather than a share of a pipeline.

| | |
|---|---|
| p50 | 28.3 µs |
| p95 | 36.2 µs |
| p99 | 45.7 µs |
| max | 364.1 µs |
| throughput | 33,196 messages per second |

The gap between 2.46 µs of work and 28.3 µs of round trip is the socket: two
syscalls, the loopback stack, a task wakeup and the framing codec. Ten times the
decision, and still four orders of magnitude inside the issuer window.

The spec asks for p99 under 150 ms of switch-internal processing. It is 45.7 µs,
which is about 3,300 times under budget. The test asserts that floor so a
regression that made it a thousand times worse would still be caught.

## The chain

Against a live Anvil, through the alloy client the switch uses, on loopback.

| Operation | n | min | p50 | p95 | max |
|---|---|---|---|---|---|
| `eth_call availableBalance` | 50 | 76.7 µs | 136.8 µs | 273.8 µs | 509.5 µs |
| `lock()` submit to receipt | 30 | 754.8 µs | 1.955 ms | 2.216 ms | 2.238 ms |

### A correction worth recording

The first attempt at this measurement used `cast send` in a shell loop and
produced 290 ms per lock. That number was almost entirely the `cast` binary
starting up. Measured through the client the switch actually uses, the same
operation is 1.955 ms, about a hundred and fifty times faster.

This is left in the document rather than deleted because it is the most useful
thing in it. A measurement harness that costs more than the thing it measures
will happily tell you a story that is off by two orders of magnitude, and it
will not look wrong.

## Under load against a real chain

The socket numbers above use a mock chain, which measures the switch. This
measures the system: a release build, a live Anvil with the vault deployed, and
two thousand authorizations that each produce a real `lock()`.

| | Mock chain, 5000 msgs | Live Anvil, 2000 msgs |
|---|---|---|
| p50 | 28.3 µs | 55.3 µs |
| p95 | 36.2 µs | 7.08 ms |
| p99 | 45.7 µs | 8.17 ms |
| throughput | 33,196 /s | 520 /s |

The p50 barely moves. That is the design working: the response does not wait for
the chain, so a typical transaction is answered at the same speed whether the
chain is a mock or a real node.

The p95 is the burst running out. Settlement has a bounded queue, and once it
fills the handler waits to enqueue, which stalls the read loop and pushes
backpressure onto the socket. Two thousand authorizations against a chain that
settles a few hundred a second is more work than the queue absorbs, so the tail
is the chain rather than the switch. That is the correct shape: a switch that
accepted work faster than it could settle it forever would run out of memory
instead.

### Two findings from measuring this rather than assuming it

**Settlement was on the read path.** The handler awaited the chain write while
still holding the permit that bounds messages in flight on that link, so every
authorization paid for the settlement of the one before it. Three hundred
messages ran at a p50 of 1.83 ms, which is a chain round trip, not a decision.
Moving settlement to its own bounded queue and worker took the p50 to 55 µs,
about thirty three times better and back in line with the mock.

Sustained throughput did not improve, and saying it did would be wrong: the two
runs are not comparable, because the shorter one never filled the queue and the
longer one did. Throughput against a real chain is bounded by the chain in either
design. What changed is that a single transaction is no longer charged for it.

The coupling was invisible until there was a real chain behind it. With a mock,
settlement was free, so holding the permit through it cost nothing and the
architecture looked fine.

**A quarter of a second of the tail was the client library.** The first
measurement showed p95 at 253 ms and p99 at 254 ms, suspiciously flat, and
sustained throughput of 15 messages a second. That was alloy's default receipt
poll interval, which is sensible for a chain with seconds between blocks and
absurd against one that mines instantly. Setting it to 5 ms took the same run
from 137 seconds to 3.85 seconds. Nothing about the chain changed.

Both are the same lesson as the `cast` correction above: a number that looks like
a property of the system is often a property of how it was measured.

## So why can the chain write not go inside the window

On these numbers it obviously can. A 2 ms lock is a tenth of a percent of a two
second budget. If Anvil were the deployment target, this entire project would be
unnecessary.

The reason it cannot is not latency, and pretending otherwise would be the
easiest way to be wrong in public. The reasons are:

**Block time.** Anvil mines a block the instant it receives a transaction. A
real chain does not. On a two second block time the expected wait for inclusion
is one second before anything else happens, which is half the issuer window
spent doing nothing. That is the floor, and it is a floor set by consensus
rather than by anything an engineer can optimise.

**Inclusion is not certainty.** A transaction in the newest block can be
reorganised out of it. Waiting for enough confirmations to stop caring costs
tens of seconds on most chains and minutes on some. The card network will have
timed out, retried, and timed out again.

**Congestion is not a tail, it is a mode.** The 2.238 ms maximum above is what a
quiet single-tenant chain looks like. A public chain under load has a fee market,
and a transaction priced for normal conditions simply does not get in. The
distribution has no useful upper bound, and an authorization path cannot be
written against a distribution with no upper bound.

**Failure has to be answerable.** Even if the write usually landed in time,
sometimes it would not, and the terminal would still be waiting. Something has
to answer within two seconds regardless, which means the code path that answers
without waiting has to exist and be tested. Once it exists, running it always is
simpler and faster than running it sometimes.

So the response goes out first, always, and the chain write follows. The cost of
that choice is that the switch can approve something it then cannot back, which
is not a corner case to be swept up later but the central thing the design has
to answer for. `03-failure-modes.md` is about what happens then.

## What is not measured here

**Anvil is not a chain.** Every chain number above is a floor. It tells you the
client, the encoding and the RPC layer are not the problem, and nothing more.

**No ledger writes are on the authorization path.** The SQLite ledger exists and
is tested, but the decision reads only in memory state. Adding a synchronous
write would put a disk flush inside the window, which is the same mistake as the
chain write in a smaller costume.

**Single connection, sequential.** The socket numbers are one client sending one
message at a time. Concurrency is bounded at sixty four in flight per link, and
what happens at that boundary is tested for correctness rather than measured for
speed.

**One delegate key.** Chain submissions serialise behind a mutex, because one key
is one nonce sequence. Sustained settlement throughput is therefore one chain
round trip at a time, and sharding across several delegate keys is the obvious
lever nobody has pulled.

**One machine, one architecture.** Absolute numbers will differ elsewhere. The
ratios are the durable part.

## The machine

| | |
|---|---|
| Host | Apple silicon, aarch64, macOS 27.0 |
| Rust | 1.96.0, release profile, thin LTO, one codegen unit |
| Foundry | forge and anvil 1.7.1 |
| Chain | Anvil, default settings, instant mining, loopback |
| Criterion | 100 samples per benchmark, default warm up |
| Socket harness | 5,000 samples after 500 warm up, sequential |
| Chain harness | 30 writes, 50 reads, sequential |
