# ISO 8583 for protocol engineers

If you have written a blockchain client, you already understand most of what
follows. The unfamiliar part is not the encoding. It is that a card transaction
is not one event, and the gap between its halves is where everything interesting
lives.

## A transaction is at least two messages, often more

Tapping a card produces an **authorization**. The terminal asks the issuer "is
this person good for twelve dollars and thirty four cents", the issuer answers
yes or no in about two seconds, and no money moves. What the issuer has done is
set aside twelve thirty four so nobody else can spend it.

Days later, the merchant sends a **clearing** message, also called a
presentment, saying "that twelve thirty four, I would like it now please, and
actually make it fourteen because the customer left a tip". Money moves at this
point, in a batch, with thousands of other transactions.

In between, any of the following can happen. The merchant can cancel and send a
**reversal**. The customer can walk out and the authorization can sit there
until it **expires**. The merchant can clear less than was authorized, or more,
or in two pieces. A hotel can take a new authorization every night of your stay
and clear one bill at the end.

An onchain transfer is one message. It happens or it does not, and when it has
happened it has happened. Mapping the first thing onto the second is the entire
problem this repository exists to work on.

## The message format

Every message is a four digit type indicator, a bitmap saying which fields are
present, and then those fields in ascending order.

```
0100  7220040008008000  164111111111111111  000000  ...
MTI   bitmap            DE 2 (LLVAR)        DE 3
```

### The MTI

Four digits: version, class, function, origin.

```
0 1 0 0
│ │ │ └── origin: acquirer
│ │ └──── function: request
│ └────── class: authorization
└──────── version: 1987
```

The useful trick is that a response is the request plus ten. `0100` is answered
by `0110`, `0400` by `0410`. An **advice** is a request that has already
happened and is being reported rather than asked: `0120` is an authorization
advice, `0420` is a reversal advice. Advices get responses too, function digit
three.

The ones this switch speaks:

| MTI | What it is |
|---|---|
| `0800` / `0810` | Network echo. Are you there. Yes. |
| `0100` / `0110` | Authorization request and response |
| `0220` / `0230` | Presentment and its acknowledgement |
| `0400` / `0410` | Reversal request and response |
| `0420` | Reversal advice, the one we originate |

### The bitmap

A 128 bit field saying which data elements follow. Bit 1 is not a data element:
it says a second bitmap follows covering elements 65 to 128.

This repository sends bitmaps as hex ASCII, sixteen characters per sixty four
bits, rather than as raw binary. Real switches do both and you have to know
which one you are talking to. Hex was chosen here because it keeps the whole
message printable, which makes a packet capture readable by eye, and eight bytes
per message is not a cost worth optimising in a simulation.

Only one field above 64 is in scope, DE 90, and it only appears on reversals. So
in practice the secondary bitmap is the reversal bitmap, and if you see a message
starting with `8`, `9`, `A` through `F`, something is being undone.

### Data elements

Fixed length or length prefixed. `LLVAR` means a two digit length comes first,
`LLLVAR` means three. A PAN is `LLVAR n..19`, so sixteen digits go on the wire as
`16` followed by the digits.

Padding is by type: numeric pads left with zeros so the magnitude survives, alpha
pads right with spaces. This codec does not strip padding when decoding, because
`051` and `51` are different POS entry modes and quietly turning one into the
other is the sort of bug that takes a week to find.

## The fields that matter

Twenty three data elements are in scope. Six of them carry the plot.

**DE 2, the PAN.** The card number. It exists on the wire and nowhere else: this
system stores `keccak256(pan || salt)` and has no column a PAN could be written
to. It is redacted in every log, and that is enforced by the type rather than by
discipline.

**DE 4, the amount.** Twelve digits, in the minor units of the currency in DE 49.
This is the field that catches people out and it gets its own section below.

**DE 11, the STAN.** A rolling counter per acquirer link, wrapping at 999999. It
is a correlation key, not an identity: the response carries it back so you can
match a reply to a request on a link with several messages in flight. Because it
wraps, it is not safe to use as a unique reference for anything that outlives a
day.

**DE 37, the RRN.** Twelve alphanumerics, and the key that actually matters. It
is the only field that appears on both the authorization and the clearing
message days later, which makes it the join key for the entire reconciliation
process. Everything downstream matches on this.

**DE 39, the response code.** Two characters. `00` is approved and everything
else is not. This codebase has a test that walks every path capable of producing
a response and asserts only the approve branch can emit `00`, because a decline
that accidentally says yes is the worst bug available.

**DE 90, original data elements.** Forty two digits on a reversal, being the
original message's MTI, STAN, transmission time and two institution codes glued
together. A reversal does not carry the RRN, so this concatenation is the whole
matching key. It is why the reversal path needs the switch to have remembered
DE 7 from the authorization.

## Minor units, or why dividing by 100 is wrong

DE 4 is an integer in the minor units of DE 49. Most people write `amount / 100`
and are right most of the time, which is the worst possible situation.

| Currency | ISO 4217 | Exponent | `1234` in DE 4 means |
|---|---|---|---|
| USD | 840 | 2 | $12.34 |
| EUR | 978 | 2 | 12.34 euro |
| JPY | 392 | 0 | 1234 yen |
| KWD | 414 | 3 | 1.234 dinar |

The same twelve digits are worth a hundred times more in yen than in dollars and
a thousand times less in dinar. This repository routes every conversion through
a table loaded from `config/currencies.toml` and there is no fallback for an
unknown currency: an unrecognised DE 49 declines the transaction rather than
guessing at two.

The settlement token is deliberately six decimals rather than eighteen, so
converting a USD amount into token units is a real conversion (two places to
six) and a wrong exponent cannot accidentally look right.

## Capture tolerance, or why the amounts differ on purpose

The clearing amount frequently does not equal the authorized amount, and this is
normal rather than fraud. A restaurant authorizes the meal and clears the meal
plus a tip. A fuel pump authorizes a nominal amount before it knows how much you
are going to pump.

How much difference is acceptable depends on the merchant category code in
DE 18:

| MCC | Merchant | Tolerance |
|---|---|---|
| 5812, 5813, 5814 | Restaurants, bars, fast food | 20% |
| 5541, 5542 | Service stations, fuel dispensers | 100% |
| 7011 | Hotels | 15% |
| 7512 | Car rental | 15% |
| everything else | | 0% |

A hundred percent for fuel looks alarming until you remember the pre-auth is
frequently a placeholder dollar.

Two details this implementation is careful about. The tolerance that applies
comes from the **authorization's** merchant category, not from what the clearing
message claims to be, because otherwise a clearing message could buy itself a
tolerance the cardholder never agreed to. And the tolerance is fixed when the
hold is taken, so changing the table later cannot re-price an authorization that
already exists.

## The vocabulary, briefly

**Acquirer.** The merchant's bank. The other end of the socket in this
repository.

**Issuer.** The cardholder's bank. What this switch pretends to be.

**Authorization.** The two second question. Reserves money, moves none.

**Clearing / presentment.** The batch that moves the money, days later.

**Reversal.** Cancelling an authorization that has not cleared. Not a refund: a
refund is a new transaction going the other way, and this system does not do
them because there is nowhere for the money to come from.

**Advice.** A message reporting something that already happened rather than
asking permission. The switch sends one when it has approved something it turns
out it cannot back.

**Stand-in.** Answering on behalf of an issuer that cannot be reached. Out of
scope here, but it is the same shape as authorizing against a stale cache, which
is very much in scope. See `03-failure-modes.md`.
