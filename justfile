set dotenv-load := true
set dotenv-filename := ".env"

_default:
    @just --list

# Install the pre-commit hook. Hooks aren't cloned, so run this once per checkout.
hooks:
    ln -sf ../../scripts/pre-commit .git/hooks/pre-commit
    @echo "pre-commit hook installed"

# Start Anvil, deploy the vault, run the switch against it.
# `just dev --demo` also serves the protocol explainer. Read what that does first.
dev *args:
    ./scripts/dev.sh {{args}}

# Everything CI runs, minus the fuzzer.
test:
    cargo nextest run --workspace --no-tests=pass
    cd contracts && forge test -vv

lint:
    cargo fmt --all --check
    cargo clippy --all-targets --all-features -- -D warnings
    cd contracts && forge fmt --check

fmt:
    cargo fmt --all
    cd contracts && forge fmt

# The codec is the untrusted input boundary. Default is the 1 hour the spec asks for.
# fuzz/seeds is checked in, fuzz/corpus is whatever libFuzzer discovers on top.
fuzz secs="3600":
    mkdir -p fuzz/corpus/decode
    cp -n fuzz/seeds/* fuzz/corpus/decode/ 2>/dev/null || true
    cargo +nightly fuzz run decode -- -max_total_time={{secs}} -rss_limit_mb=2048

scenario name:
    cargo run -q -p terminal-sim -- scenario {{name}}

bench:
    cargo bench -p switch

recon:
    cargo run -q -p recon -- report

# Tap to reconciliation, against a switch started by `just dev`.
demo:
    ./scripts/demo.sh

# Same, recorded. Needs asciinema.
demo-record:
    asciinema rec docs/demo.cast --overwrite --command ./scripts/demo.sh

# Record one explainer fixture off a private switch.
record name:
    cargo run -q -p terminal-sim -- record {{name}}

# Regenerate every fixture the explainer ships with.
record-all:
    cargo run -q -p terminal-sim -- record

# Serve the explainer without a switch. Replay mode, which is all a reader needs.
explainer:
    @echo "http://127.0.0.1:8081/explainer.html"
    cd web && python3 -m http.server 8081

# Fails if anything internal or key-shaped is tracked.
guard:
    ./scripts/check-internal.sh
