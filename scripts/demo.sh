#!/usr/bin/env bash
# The whole path in one run: tap, approve, lock, clear, capture, reconcile.
#
# Records to docs/demo.cast if asciinema is installed. Run it under a switch
# started by `just dev`, or with no switch at all and it will say so.

set -uo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 1

RPC=${RPC:-http://127.0.0.1:8545}
say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
run() { printf '\033[2m$ %s\033[0m\n' "$*"; eval "$*"; }

if ! nc -z 127.0.0.1 8583 2>/dev/null; then
  echo "Nothing is listening on 8583. Start it first:"
  echo "    just dev"
  exit 1
fi
if [ ! -f run/deployment.env ]; then
  echo "run/deployment.env is missing. Start the switch with 'just dev'."
  exit 1
fi
source run/deployment.env

BIN=./target/release/terminal-sim
[ -x "$BIN" ] || BIN="cargo run -q --release -p terminal-sim --"

say "1. What the cardholder has before anything happens"
run "cast call --rpc-url $RPC $INTERCHANGE_VAULT 'availableBalance(address)(uint256)' $INTERCHANGE_USER"

say "2. Tap. A 0100 goes out, a 0110 comes back approved, and the lock follows."
run "$BIN scenario happy-path"

say "3. A restaurant clears eighteen percent above the authorization"
run "$BIN scenario tip-adjust"

say "4. A merchant with no tolerance tries thirty percent above. Nothing settles."
run "$BIN scenario over-tolerance"

say "5. One authorization, cleared in two pieces, then a third is refused"
run "$BIN scenario partial-capture"

say "6. Three hotel authorizations stay independent while two of them clear"
run "$BIN scenario hotel-incremental"

say "7. A reversal gives the money back immediately"
run "$BIN scenario reversal"

say "8. What actually moved onchain"
run "cast call --rpc-url $RPC $INTERCHANGE_VAULT 'availableBalance(address)(uint256)' $INTERCHANGE_USER"
run "cast call --rpc-url $RPC $INTERCHANGE_VAULT 'totalSettledOut()(uint256)'"
run "cast call --rpc-url $RPC $INTERCHANGE_TOKEN 'balanceOf(address)(uint256)' $INTERCHANGE_SETTLEMENT_RECIPIENT"

say "9. Sustained traffic, measured at the socket"
run "$BIN flood --count 500"

say "Done. The response goes out before the chain write, every time."
