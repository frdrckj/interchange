# Every way this breaks

A switch that only works when everything else does is not a switch. This is the
list of what goes wrong, what the system does about it, and where the honest
answer is that somebody loses money.

## The one that matters: approved and not backed

The switch answers the terminal in about thirty microseconds and submits the
chain write afterwards. If that write fails, the acquirer is holding an approval
code for a transaction nothing is backing, and there is no mechanism anywhere in
card networks for taking an approval back.

This is not an edge case. It is the direct consequence of the design, and the
design is still right, because the alternative is not answering inside the
window at all.

**What happens:**

1. The hold is marked exposed with the shortfall.
2. A `0420` reversal advice goes back down the same link, carrying DE 90 so the
   acquirer can match it to the original authorization. This is the only message
   the switch originates rather than answers.
3. `exposure_total` goes up and an ERROR is logged with the auth id.
4. If the failure was transient, the lock is retried with backoff. If it was a
   revert, it is not: the contract will say the same thing again and the retries
   are time the exposure report could have had instead.
5. The in memory reservation is released, because the speculation lost and
   holding the room would starve the account for a transaction that never
   happened. The replay record is deliberately kept, so the same RRN cannot be
   approved a second time. Those are two different jobs and conflating them was
   a real bug in this codebase, caught by a test.
6. The exposure stands. Reconciliation reports it as B08.

**What the acquirer does with the 0420** is out of our hands. In a real network
they would not present the transaction for clearing. Here, the advice is sent
because sending it is the only honest thing available.

**Tested by** `crates/terminal-sim/tests/e2e_failure.rs`, which arms a revert
against one specific authorization, watches the `0110` go out approved, watches
the `0420` come back with the right DE 90, and checks the exposure carries the
amount and the revert reason.

## The withdrawal race

The switch reads a balance, decides, answers, and submits. Between the read and
the submission the user can move their own money.

**What we do not do:** freeze the user's wallet. Gnosis Pay solves this with a
delay on all non-card transactions, which works and costs the user the use of
their own money for three minutes. The alternative here is a reserved balance
model: `withdraw` reverts if it would drop the balance below what is currently
held, so the withdrawal is **capped rather than delayed**. Whatever is not
reserved stays liquid, immediately.

**What that leaves:** the race is not eliminated. The user can withdraw
everything that is free, and a lock submitted a moment earlier against that same
free balance will revert. That degrades into the exposure path above.

**Why that is the better trade:** the failure is rare, bounded by the size of one
authorization, visible in a gauge, and reported as a break. The alternative is a
guaranteed cost to every user on every transaction, forever, to prevent it. A
rare measured loss beats a universal certain tax.

**What bounds the loss:** the switch subtracts both confirmed holds and
in flight locks from the available balance, so it can never double spend against
itself. Only a user initiated withdrawal can create the gap.

**Tested by** a scenario where the chain has almost nothing and the cache still
says otherwise. Nothing locks, every unbacked approval is recorded, and every
reservation is released. Separately, six concurrent authorizations against thirty
dollars of room approve exactly two.

**Not solved:** an opportunistic onchain soft reserve, or an EIP-7702 style
pre-authorization, would close the window properly. Both are real work and
neither is here.

## Stale balance state

The authorization path reads a cached balance maintained by an event watcher. If
the watcher falls behind, the switch is deciding against a view of the world that
has moved on.

**The obvious answer is a cutoff:** decline with `91` past N blocks of staleness.
The spec suggests fifty. The problem is that a flat cutoff is wrong in both
directions at once. It declines a two dollar coffee on state that is one block
old and approves a two thousand dollar purchase on state that is forty nine
blocks old, and those are not the same risk.

**What this does instead:** the risk of stale state scales with the size of the
ticket, so the usable balance is discounted in proportion to how stale the view
is.

| Staleness | Usable fraction of the cached balance |
|---|---|
| 0 blocks | 100% |
| 25 blocks | 87.5% |
| 50 blocks | 75% |
| 51 blocks | nothing, decline with `91` |

The discount runs linearly from zero to `staleness_haircut_max_bps`, default
2500, reaching it at `max_staleness_blocks`, default 50. Both are in
`config/switch.toml`. Everything is in basis points because this feeds a money
decision and floating point does not belong in one.

**The response code matters.** If the amount exceeds the raw cached balance, that
is `51`, insufficient funds, and it is true. If it fits the raw balance but not
the discounted one, that is `91`, issuer inoperative, because the funds do appear
to be there and we are declining because we do not trust our own view. Telling a
cardholder they have insufficient funds when they do not is a support call and a
lie.

**The trade-off, stated plainly.** Declining too eagerly kills approval rates,
which is the number a card programme lives or dies by. Declining too late means
authorizing against money that is gone, which is the exposure path. The
size-aware rule is an attempt to pay the approval rate cost only where the
exposure risk actually is. It is a defensible default and not a proof; the right
constants for a real programme would come from its own loss data.

**An unknown account is `91`, not `51`.** Not knowing what somebody's balance is
differs from knowing it is zero, and the codes say different things to a
cardholder.

## Clearing that does not match

**Above tolerance.** A presentment beyond what the authorization stretches to
settles nothing at all. Settling the part that fits and dropping the rest would
be quieter, and would also mean taking money the cardholder never approved. It
becomes a B03 break instead.

**No matching authorization.** A force post or a very late presentment. The
switch answers `12` and nothing settles. B02.

**Wrong currency.** Authorized in yen, presented in dollars. There is no exchange
rate anywhere in this system and inventing one would be worse than declining.
B07.

**Already settled.** A presentment against a hold that has closed. Refused, and
if the acquirer really is owed more, that needs a new authorization.

## Capture that does not land

Distinct from a lock that does not land, and treated differently on purpose. The
money is already reserved onchain and the merchant has not been paid, so nothing
is over committed and nobody has been told a lie. It retries. If it gives up, the
in memory capture is rolled back so a later presentment is not refused as already
settled, and the mismatch surfaces as B05.

## The switch stops

**Mid authorization.** In memory reservations are lost. The chain still holds
whatever locks landed, and those expire on their own. Anything approved but not
yet locked becomes an exposure nobody recorded, which is the worst version of
this failure and the argument for persisting reservations before responding. That
is not done here: the ledger exists but the authorization path does not write to
it, because a disk flush inside the issuer window is the same mistake as the
chain write in a smaller costume. A real deployment would need a fast durable
write, probably an append only log on a separate device.

**Permanently.** Every hold expires within `MAX_HOLD_DURATION`, thirty days, and
`expire()` is permissionless. The user does not need the switch to come back, and
does not need to trust it to come back honest. This is the whole self custody
argument and it is invariant I7.

## The link misbehaves

**Framing desynchronises.** No safe way to resume mid stream, so the link closes.
A partial message would otherwise be interpreted as the start of the next one.

**A peer pipelines and never reads.** Bounded at sixty four messages in flight
per link, with the permit taken before the task is spawned, so backpressure lands
on the socket where the peer can see it. Unbounded here was a real finding.

**Undecodable bytes.** Dropped with a warning. Without a valid MTI and STAN there
is nothing an acquirer could match a reply against.

**A duplicate authorization.** Refused. The hold book remembers every
authorization it has answered, separately from whether the reservation still
exists, in a bounded set that evicts oldest first.

## The delegate key is stolen

Covered properly in `04-threat-model.md`. In short: captured funds only ever move
to one immutable address, a hold cannot outlive thirty days, and anyone can free
an expired hold. The blast radius is bounded by what users have deposited and by
the tolerance ceiling, and it does not include redirecting settlement.

## Chargebacks

A dispute can arrive months after the cardholder has withdrawn everything. There
is nothing to claw back and no mechanism here to claw it with.

**This is not solved.** The options are a rolling reserve, which costs the user
liquidity permanently for a risk that mostly does not happen; a withdrawal
cooldown, which costs them self custody, which is the point of the product; or a
credit line, which makes the operator a lender with everything that implies.

For v1 the loss is accepted and named. Pretending otherwise would be the least
honest thing in this repository.

## Volatile collateral

The vault holds a six decimal stablecoin. If it held ETH, a hold taken at one
price could be worth less than the clearing amount by the time it settles, which
means haircuts, and haircuts mean liquidation, and at that point this is a
lending protocol wearing a card programme as a hat. Out of scope, and noted so
nobody thinks it was overlooked.

## Several holds on one account

Hotels and car rentals produce them routinely. Every capture names its own
`authId`, so there is no implicit ordering across overlapping holds and no
question about which one a payment applies to.

The one interaction that exists: a capture reaching into the tolerance band draws
the excess from free balance, because the hold only ever reserved the authorized
amount. If a sibling hold has taken that free balance, the capture fails. That
surfaces as a break rather than as silent misallocation, and it is a real
scenario in the test suite because it was a real bug found by the invariant
fuzzer.
