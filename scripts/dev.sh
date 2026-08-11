#!/usr/bin/env bash
# Anvil, deploy, fund a test account, run the switch. Ctrl-C tears it all down.

set -uo pipefail
cd "$(git rev-parse --show-toplevel)" || exit 1

PORT=${ANVIL_PORT:-8545}
RPC="http://127.0.0.1:$PORT"
MN="test test test test test test test test test test test junk"
mkdir -p run

cleanup() { [ -n "${ANVIL_PID:-}" ] && kill "$ANVIL_PID" 2>/dev/null; }
trap cleanup EXIT INT TERM

if lsof -i ":$PORT" >/dev/null 2>&1; then
  echo "something is already listening on $PORT"
  exit 1
fi

echo "starting anvil on $PORT"
anvil --port "$PORT" --silent &
ANVIL_PID=$!
for _ in $(seq 1 60); do
  cast block-number --rpc-url "$RPC" >/dev/null 2>&1 && break
  sleep 0.1
done
if ! cast block-number --rpc-url "$RPC" >/dev/null 2>&1; then
  echo "anvil never came up"
  exit 1
fi

# Anvil's published test accounts. Public knowledge, worthless, and they never
# touch a config file: the switch reads its key from the environment only.
DEPLOYER=$(cast wallet address --mnemonic "$MN" --mnemonic-index 0)
DELEGATE=$(cast wallet address --mnemonic "$MN" --mnemonic-index 1)
MERCHANT=$(cast wallet address --mnemonic "$MN" --mnemonic-index 2)
USER_ADDR=$(cast wallet address --mnemonic "$MN" --mnemonic-index 3)
USER_KEY=$(cast wallet private-key --mnemonic "$MN" --mnemonic-index 3)

echo "deploying"
OUT=$(cd contracts && INTERCHANGE_DELEGATE="$DELEGATE" \
  INTERCHANGE_SETTLEMENT_RECIPIENT="$MERCHANT" \
  forge script script/Deploy.s.sol:Deploy --rpc-url "$RPC" --broadcast \
  --mnemonics "$MN" --sender "$DEPLOYER" 2>&1)
TOKEN=$(echo "$OUT" | grep 'MockUSDC' | awk '{print $2}')
VAULT=$(echo "$OUT" | grep 'SettlementVault' | awk '{print $2}')
if [ -z "$VAULT" ]; then
  echo "deploy failed"
  echo "$OUT" | tail -20
  exit 1
fi

echo "funding $USER_ADDR with 1000 USDC"
cast send -q --rpc-url "$RPC" --private-key "$USER_KEY" "$TOKEN" \
  "mint(address,uint256)" "$USER_ADDR" 1000000000 >/dev/null
cast send -q --rpc-url "$RPC" --private-key "$USER_KEY" "$TOKEN" \
  "approve(address,uint256)" "$VAULT" 1000000000 >/dev/null
cast send -q --rpc-url "$RPC" --private-key "$USER_KEY" "$VAULT" \
  "deposit(uint256)" 1000000000 >/dev/null

cat > run/deployment.env <<ENV
INTERCHANGE_VAULT=$VAULT
INTERCHANGE_TOKEN=$TOKEN
INTERCHANGE_DELEGATE=$DELEGATE
INTERCHANGE_SETTLEMENT_RECIPIENT=$MERCHANT
INTERCHANGE_USER=$USER_ADDR
ENV

cat <<INFO

  vault      $VAULT
  token      $TOKEN
  delegate   $DELEGATE
  merchant   $MERCHANT
  cardholder $USER_ADDR  (1000.00 deposited)

  addresses written to run/deployment.env

  in another terminal:
    just scenario happy-path
    just scenario tip-adjust
    cargo run -q -p terminal-sim -- flood --count 2000

INFO

# The delegate key reaches the switch through the environment and nowhere else.
export INTERCHANGE_DELEGATE_KEY
INTERCHANGE_DELEGATE_KEY=$(cast wallet private-key --mnemonic "$MN" --mnemonic-index 1)
export INTERCHANGE_PAN_SALT=${INTERCHANGE_PAN_SALT:-$(openssl rand -hex 32)}

echo "starting the switch on 127.0.0.1:8583"
cargo run -q --release -p switch -- --config config/switch.toml
