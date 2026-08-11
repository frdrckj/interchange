# Reconciliation

Every other component in this repository can be individually correct and the
whole thing still be wrong.

The switch's ledger says what it decided. The acquirer's clearing file says what
was presented. The chain says what actually moved. Three parties produce these
at three different times from three different vantage points, and each one is
internally consistent by construction. None of them is evidence on its own. They
become evidence by agreeing.

That is why reconciliation is not a reporting feature bolted on at the end. It
is the only thing in the system that can tell you the system works.

## Matching

**RRN first.** DE 37 is the only field that appears on both the authorization and
the clearing message days later. That is what it is for, and it is the join key
for everything.

**The acquirer's own reference as a fallback.** When a clearing record carries no
RRN, matching falls back to acquirer id plus STAN plus transmission time. A STAN
only wraps after a million messages, so within a batch it is unique enough.

**Chain events by authId.** The chain has never heard of an RRN. It knows
`keccak256(rrn || stan || acquirerId)`, which the switch derived, so events find
their way home through that. Both sides compute the hash independently and a
test in each language pins the same value, so a change to either encoding breaks
a test rather than silently orphaning every hold ever taken.

**An event that matches nothing gets its own row.** Money left the vault and the
switch has no record of why. That is the single most alarming thing this report
can find, and it must not be quietly dropped as unmatched.

## The eight breaks and what they cost

### B01, authorized and never claimed

The cardholder tapped, the merchant never presented, the hold expired and the
money went back.

Commercially this is usually nothing. A cancelled hotel booking, an abandoned
fuel pump, a merchant whose batch failed. It matters in bulk: a merchant with a
lot of B01 is either not clearing properly or is authorizing things it never
intends to sell, and both are worth a phone call.

### B02, cleared with nothing authorizing it

A presentment matching no authorization. Either a force post, where a merchant
takes a transaction offline and presents it later, or a presentment so late the
authorization has aged out of the switch's memory.

This is money leaving on somebody's say-so with no record of the issuer ever
agreeing. It is the break most likely to be fraud and the one to chase first.

### B03, cleared beyond tolerance

The presentment exceeds the authorized amount by more than the merchant category
allows. Twenty percent at a restaurant is a tip. Thirty percent at a category
with no tolerance is a merchant taking more than the cardholder approved.

The switch refuses these online, so a B03 means the acquirer's batch and the
switch disagree about what happened. Somebody is going to dispute it.

The report says how far over, not just that it is over, because the size is what
decides whether it is a rounding argument or a problem.

### B04, settled onchain with no clearing record

Money left the vault and nothing in the acquirer's file explains why.

Either the clearing file is incomplete, which is a plumbing problem, or the
delegate settled something nobody asked it to, which is not. The second reading
is why this break exists, and it is why an unmatched chain event gets reported
rather than ignored.

### B05, cleared with nothing settled onchain

The mirror image. The merchant thinks they are being paid and no money moved.

Usually a capture that failed and never recovered. Nobody has lost anything yet,
which makes this the most recoverable break on the list: submit the capture
again. Left alone it becomes a merchant who has not been paid, which becomes a
phone call, which becomes a merchant who leaves.

### B06, the same presentment twice

Two clearing records for one transaction carrying the same amount.

The judgment call here matters. Two presentments for one authorization are
routine when the amounts differ, because that is a split shipment: 400 then 600
against a 1000 authorization. Two presentments carrying the same amount are a
duplicated batch, and duplicated batches happen when someone reruns a job.

So B06 fires on equal amounts and stays quiet on unequal ones, and B03 catches
the case where a genuine split adds up to more than the authorization allows.
Nothing falls between them.

### B07, currency mismatch

Authorized in one currency, cleared in another. There is no exchange rate
anywhere in this system, so the two cannot be compared, let alone netted.

Almost always a configuration error at the terminal rather than fraud, and it is
worth catching early because every downstream number involving that transaction
is meaningless until it is fixed.

### B08, approved and never backed

The one this project exists for. The switch told the acquirer yes, the chain
write failed, and there is no way to take an approval back.

This is the only break where the operator is definitely out of pocket. Everything
else is a disagreement to resolve; this is a known loss with a known amount.

It also suppresses its own downstream symptoms. A lock that never landed means
there is no capture and nothing settled, and reporting that three more ways
buries the one line that matters. B08 is reported and the transaction stops
there.

## Reading a report

```
interchange reconciliation
5 transactions matched across three views
4 breaks

  B01     1  authorized, never cleared, the hold expired and the money went back
  B02     1  cleared with nothing authorizing it
  B03     1  cleared for more than the authorization allows
  B08     1  approved to the acquirer and never backed onchain

B03  RRNB03000001
        cleared 13.00 (840) against an authorization allowing at most 10.00 (840)
B08  RRNB08000001
        approved 12.34 (840) and the lock never landed
```

Amounts print through the currency table, so a yen figure is not shown with a
decimal point it does not have. An unknown currency prints raw minor units rather
than guessing, which is the same rule the rest of the system follows.

`--json` for a machine. `--strict` exits non-zero when there are breaks, which is
what a nightly job wants.

## The half that is easy to skip

A report that cries wolf on a normal day is a report nobody reads on the day it
matters. So the false positive side is tested as hard as the detections:

- Fifty ordinary transactions produce nothing at all.
- A tip inside tolerance is not a break.
- A split shipment is not a duplicate.
- A released hold with no clearing is not an orphan, because a reversal means
  nobody was ever going to clear it.

And the completeness side, so the report cannot lie about its own coverage: a
test constructs inputs and insists every one of the eight codes is reachable. A
code that exists and nothing can produce is worse than no code at all, because
its absence from a report reads as an assurance.

## Where the three views come from

| View | Source |
|---|---|
| What the switch decided | The SQLite ledger, double entry, every posting summing to zero |
| What was presented | The acquirer's batch, newline delimited JSON |
| What moved | Chain events, matched by authId |

The ledger balancing against itself is checked before any comparison happens.
An unbalanced entry is refused at write time rather than detected later, because
an unbalanced entry in the database is a fact nobody can undo. If the switch's
own books do not add up, comparing them to anything else is theatre.

Amounts stay in the transaction currency's own minor units all the way from DE 4
to the report. Converting at the clearing file and again at the reconciler would
be two chances to apply the wrong exponent, and section 4.6 of the spec exists
because that mistake is common enough to have a name.

## What this does not do

**No automatic resolution.** The report says what disagrees. Deciding what to do
about it is a commercial judgment, and a tool that silently "fixed" a B02 would
be moving money on its own initiative.

**No aging.** A break is a break whether it appeared today or last week. A real
operation would want an age and an owner on each one.

**One acquirer.** Matching assumes a single acquirer id namespace. Several
acquirers would need the id in the key everywhere, which it currently is only in
the fallback.

**Point in time.** It reconciles what it is given. Nothing here schedules it,
retains history, or notices that the same break has been open for a month.
