#!/usr/bin/env bash
# Anvil, deploy, switch. Ctrl-C tears all of it down.

set -uo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 1

ANVIL_PORT=8545
mkdir -p run

cleanup() {
  [ -n "${ANVIL_PID:-}" ] && kill "$ANVIL_PID" 2>/dev/null
}
trap cleanup EXIT INT TERM

if lsof -i ":$ANVIL_PORT" >/dev/null 2>&1; then
  echo "something is already on port $ANVIL_PORT"
  exit 1
fi

echo "starting anvil on $ANVIL_PORT"
anvil --port "$ANVIL_PORT" --silent &
ANVIL_PID=$!

for _ in $(seq 1 50); do
  cast block-number --rpc-url "http://127.0.0.1:$ANVIL_PORT" >/dev/null 2>&1 && break
  sleep 0.1
done

if ! cast block-number --rpc-url "http://127.0.0.1:$ANVIL_PORT" >/dev/null 2>&1; then
  echo "anvil never came up"
  exit 1
fi

if [ -z "${INTERCHANGE_DELEGATE_KEY:-}" ]; then
  echo
  echo "INTERCHANGE_DELEGATE_KEY is not set. Anvil account 1 is:"
  cast wallet address --mnemonic "test test test test test test test test test test test junk" --mnemonic-index 1
  echo "Put its key in .env. Anvil prints the keys when run without --silent."
  echo
fi

echo "deploy and switch startup land in phase 3 and 4"
wait "$ANVIL_PID"
