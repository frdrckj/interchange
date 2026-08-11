#!/usr/bin/env bash
# Fails if git is tracking anything internal-only or anything that looks like a key.
# .gitignore stops the accident locally. This runs in CI, where a local .gitignore
# edit can't help us.

set -uo pipefail

# Same list as .gitignore. POSIX ERE, matched against repo-relative paths.
# .env.example is filtered out separately since ERE has no lookahead.
INTERNAL_RE='^(INTERCHANGE_SPEC[A-Z0-9_]*|CLAUDE|AGENTS|GEMINI|SCRATCH|NOTES)\.md$'
INTERNAL_RE+='|^\.(claude|cursor|internal)/|^\.aider'
INTERNAL_RE+='|^docs/plans/|^plans?/|^internal/'
INTERNAL_RE+='|\.internal\.md$'
INTERNAL_RE+='|^\.env(\.|$)'
INTERNAL_RE+='|\.(key|pem|p12)$'
INTERNAL_RE+='|^delegate-key'

fail=0

report() {
  echo "ERROR: $1" >&2
  printf '  %s\n' $2 >&2
  fail=1
}

offenders=$(git ls-files | grep -v '^\.env\.example$' | grep -E "$INTERNAL_RE")
[ -n "$offenders" ] && report "internal-only paths are tracked:" "$offenders"

# A bare 64-hex blob is an EVM private key. Lockfiles and the codec's golden hex
# fixtures are legitimately long hex, so skip those.
offenders=$(git grep -lIE '(^|[^0-9a-fA-Fx])(0x)?[0-9a-fA-F]{64}([^0-9a-fA-F]|$)' -- \
  ':!*.lock' ':!*.hex' ':!*golden*' ':!contracts/out' 2>/dev/null)
[ -n "$offenders" ] && report "looks like an EVM private key:" "$offenders"

offenders=$(git grep -lI 'BEGIN [A-Z ]*PRIVATE KEY' 2>/dev/null)
[ -n "$offenders" ] && report "PEM private key:" "$offenders"

[ "$fail" -eq 0 ] && echo "check-internal: ok ($(git ls-files | grep -c .) tracked, none internal)"
exit "$fail"
