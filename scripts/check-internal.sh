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

# An EVM private key. Bare 64-hex is not enough on its own: keccak hashes,
# storage slots and transaction hashes all look like that, and a check that
# fires on every one of them is a check somebody eventually disables. What
# matters is 64 hex assigned to something key shaped.
KEYISH='(private[_-]?key|privkey|secret[_-]?key|signing[_-]?key|mnemonic|deployer[_-]?key)'
offenders=$(git grep -lIiE "${KEYISH}[\"'[:space:]]*[:=][[:space:]]*[\"']?(0x)?[0-9a-fA-F]{64}" 2>/dev/null)
[ -n "$offenders" ] && report "private key assigned in a tracked file:" "$offenders"

offenders=$(git grep -lIiE -- "--private-key[[:space:]]+(0x)?[0-9a-fA-F]{64}" 2>/dev/null)
[ -n "$offenders" ] && report "private key on a command line:" "$offenders"

# Known blind spot: 64 hex assigned to a variable with a neutral name reads
# exactly like a keccak hash and is not flagged. The paths that actually carry
# key material are covered instead. The delegate key only ever arrives through
# INTERCHANGE_DELEGATE_KEY in the environment, .env is ignored and checked
# above, and no code in this repo reads a key from a tracked file.

offenders=$(git grep -lI 'BEGIN [A-Z ]*PRIVATE KEY' 2>/dev/null)
[ -n "$offenders" ] && report "PEM private key:" "$offenders"

[ "$fail" -eq 0 ] && echo "check-internal: ok ($(git ls-files | grep -c .) tracked, none internal)"
exit "$fail"
