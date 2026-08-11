# Threat model

The interesting question about a system like this is not what it does when it
works. It is what an attacker who owns one piece of it can reach.

## Prior art, and why this document exists

On 1 June 2026, Gnosis Pay was exploited through its Delay Module. A
signature-verification flaw let an attacker push transactions into users'
transaction queues across many wallets at once, extracting about $1.5 million,
with roughly another $300,000 rendered inaccessible. Gnosis covered the losses
and restored service for over 99% of users within six days.

The Delay Module exists for a good reason. Card authorization and onchain
settlement have incompatible timing, so a delay on non-card transactions gives
the card side a window in which the money it just authorized cannot be moved.
It is a reasonable answer to exactly the problem this repository is about.

The lesson is not that delay modules are bad. It is that **the component you add
to reconcile card timing with onchain state becomes the most attractive thing in
the system to attack**, because by construction it has authority over user funds
and by construction it is reachable from an internet-facing service. That
component in this repository is the delegate, and most of what follows is about
bounding it.

Sources at the end.

## What is being protected

1. Cardholder funds in the vault.
2. Card numbers, which must not exist anywhere except in transit.
3. The switch's ability to answer, since a switch that cannot answer declines
   everything.
4. The truth of the reconciliation report, since it is the only evidence the
   other three are intact.

## Attack tree

```
Take cardholder funds
├── through the delegate key
│   ├── redirect settlement ................. no destination parameter exists
│   ├── capture more than authorized ........ tolerance ceiling, snapshotted
│   ├── lock funds forever .................. MAX_HOLD_DURATION, 30 days
│   ├── withdraw on a user's behalf ......... withdraw is msg.sender only
│   └── capture an expired hold ............. block.timestamp > expiry reverts
├── through the policy owner key
│   └── raise tolerance without limit ....... setter ceiling, 10000 bps
├── through the switch
│   ├── approve without balance ............. cache, holds, inflight all subtract
│   ├── replay an authorization ............. authId is the vault's primary key
│   └── crash it into approving ............. no panics; every decline is typed
├── through the codec
│   ├── panic the parser .................... 857M fuzz executions, no findings
│   ├── exhaust memory ...................... length validated before allocation
│   └── desynchronise the link .............. framing error closes the link
└── through the vault directly
    └── withdraw somebody else's balance .... balanceOf is per msg.sender

Take card numbers
├── read them from a log .................... redaction is a type, not a habit
├── read them from the database ............. no column can hold one
├── read them from an error message ......... errors name fields, never values
└── reverse the token ....................... salt is env only, never printed
```

## The delegate key

Assume it is stolen outright. This is the case the whole design is arranged
around, and `contracts/test/unit/DelegateDrain.t.sol` is eleven tests of an
attacker trying things and being told no.

**Where the money can go.** Nowhere except `settlementRecipient`, which is
immutable and set at deployment. There is no destination parameter anywhere in
the delegate's surface. The most a stolen key can do is pay the merchant who was
going to be paid anyway.

**How much.** Bounded per authorization by the tolerance ceiling, which is
snapshotted into the hold when it is taken, so changing the policy afterwards
cannot widen an authorization retroactively. Bounded per account by what the
cardholder deposited. A hundred small captures hit the same ceiling as one large
one, which is tested.

**For how long.** `MAX_HOLD_DURATION` caps a hold at thirty days. Without that
bound an attacker could set an expiry a century out and the user's escape hatch
would never open, which would make the self-custody claim technically true and
practically false.

**Whether the user can get out.** Yes, and without the delegate's cooperation.
`expire()` is permissionless once a hold is past its expiry. Invariant I7 states
this as a property and proves it with an actor-based handler: after warping past
every expiry, a passing stranger clears every stale hold and each user withdraws
their whole balance.

**What is not defended.** A stolen key can still lock and capture legitimately
authorized-looking transactions up to each user's balance, paying the merchant
address. If the attacker controls the merchant, that is theft, bounded by
deposits. Defending it needs a second signer or a rate limit, and neither is
here. This is the residual risk and it is the largest one in the system.

## The policy owner key

A second key, controlling MCC tolerances. Owning it lets an attacker raise a
tolerance to at most 10,000 basis points, so at worst a capture can double. It
cannot go higher: the ceiling is enforced in the setter and the owner cannot
raise the ceiling.

Combined with a stolen delegate key, the reachable amount roughly doubles,
still bounded by each user's balance, still only payable to the immutable
recipient. And because tolerance is snapshotted at lock time, raising it does
not touch holds that already exist.

## The codec

This is where untrusted bytes enter, so it is treated as hostile input rather
than as a parsing convenience.

No indexing, no slicing, no `unwrap`, no `expect`, no `panic`, all enforced by
workspace lints that are denied rather than warned. Every length calculation is
checked arithmetic. Length prefixes are validated against the remaining buffer
**before** anything is allocated, so a message claiming 999 bytes and carrying
none costs nothing.

**Evidence:** 857,332,237 fuzz executions over one hour with no crashes and no
artifacts. A 1024-case property test that decoding any encoding returns the
original. Nineteen negative tests, one per malformed shape. A test that every
single-byte prefix of a valid message is rejected cleanly.

**What the fuzzer also checks:** that anything which decodes can be re-encoded
and decoded again to the same value, so the parser cannot invent state; and that
a message containing a redacted field always prints redacted, whatever the input
was.

## Card numbers

The threat is not sophisticated. It is that somebody writes `debug!("{msg:?}")`
and a PAN lands in a log aggregator with a two year retention policy.

**The defence is that there is no way to do it.** `Message`'s `Debug` and
`Display` both route field contents through one function that drops DE 2 and
DE 52. That set is a constant in code, not a config value, because a config file
that can turn redaction off is a config file that eventually will. The TOML
carries matching flags for readability and `Spec::load` refuses to start if they
disagree.

Errors name fields and never quote values, tested by feeding a malformed PAN
through the decoder and asserting the error text contains no part of it.

**This has already gone wrong once here.** Phase 4 lifted the PAN out of the
message into a plain `String` inside a struct with a derived `Debug`, which
handed the whole guarantee back. Nothing logged it, which is exactly why it
survived review. It is now a type that redacts itself. The same audit found the
tokenization salt sitting behind a derived `Debug` on the context; a salt in a
log turns the token map into a lookup table, since there are only so many card
numbers.

**Storage.** `keccak256(pan || salt)`, salt from the environment only. The schema
has no column a PAN could go in and a test walks every table asserting so.

## The switch as a service

**Resource exhaustion.** Sixty four messages in flight per link, with the permit
taken before the task is spawned so backpressure reaches the socket. The replay
memory is bounded and evicts oldest first. Frames are capped at what a u16 header
can describe. Unbounded task spawning was a real finding here, not a
hypothetical.

**Availability as an attack.** A switch that cannot answer declines everything,
so denial of service is a business attack rather than only an operational one.
The accept loop survives per-connection errors rather than returning, because
returning would take the switch down silently, which is worse than the errors.

**Configuration.** The switch refuses to start against a non-loopback RPC
endpoint, and so does the chain client independently. Two checks because this is
a simulation and pointing it at real money would be the single worst outcome
available.

## What an attacker cannot reach

**Reordering the response and the chain write.** Not a discipline question. The
handler returns a response and a separate description of work to do afterwards,
and has no means of submitting anything itself. Reordering them would not
compile.

**Making a decline approve.** Every response code is a variant of one enum and a
test walks every construction path asserting only the approve branch produces
`00`.

**Hiding an exposure.** The gauge saturates rather than wrapping, because a
counter that reads zero after a catastrophe looks like a clean day.

## Assumptions

- Anvil only, single operator, no adversarial validators.
- The settlement recipient is honest, or at least not colluding with a stolen
  delegate key.
- No PCI scope, because no real card data ever exists.
- The acquirer link is trusted transport. There is no message authentication on
  it, which a real deployment would need.
- The event watcher reports the truth. A lying balance feed would let the switch
  authorize against money that is not there, and nothing here detects that except
  reconciliation, after the fact.

## Sources

- [Post-Mortem: Gnosis Pay Vulnerability Exploit](https://www.gnosis.io/blog/post-mortem-gnosis-pay-vulnerability-exploit), Gnosis
- [Delay Module Trick Costs GnosisPay $265K, Reports CertiK](https://www.cryptotimes.io/2026/06/05/delay-module-trick-costs-gnosispay-265k-reports-certik/), Crypto Times
- [Gnosis Pay Restores Card Services for 99% of Users After Exploit](https://www.cryptotimes.io/2026/06/07/gnosis-pay-restores-card-services-for-99-of-users-after-exploit/), Crypto Times
- [Gnosis Pay Exploit Hits Delay Module, Users Reimbursed](https://etherworld.co/gnosis-pay-exploit-hits-delay-module-users-reimbursed/), EtherWorld

Reported figures for the amount taken vary between sources. The Gnosis
post-mortem is the one to trust on totals.
