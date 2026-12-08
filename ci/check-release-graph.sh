#!/usr/bin/env bash
# Guards the dependency graph of every crate that ships in a validator or
# client binary. Fails if such a crate can reach, through normal or build
# dependencies:
#
#   * the deterministic test RNG or the simulator, or
#   * any crate that is not on the allowlist below.
#
# The second rule is how the hard rule is enforced mechanically: no cipher,
# hash, signature or TLS library can enter a security path without someone
# editing this file. Add a release crate to RELEASE_CRATES when it is created.
#
# counterfoil-demo is deliberately not on the list: it generates its pads with
# the test RNG and exists only to show the system running on one machine.
set -euo pipefail
cd "$(dirname "$0")/.."

RELEASE_CRATES=(itl-primitives itl-pad itl-consensus itl-ledger itl-node)
ALLOWED='^(itl-primitives|itl-pad|itl-consensus|itl-ledger|itl-node) '

status=0
for crate in "${RELEASE_CRATES[@]}"; do
  # Every feature and every target, so nothing can hide behind a flag or a cfg.
  deps=$(cargo tree -p "$crate" -e normal,build --all-features --target all --prefix none | sort -u)
  bad=$(grep -Ev "$ALLOWED" <<<"$deps" || true)
  if [[ -n "$bad" ]]; then
    echo "error: $crate has dependencies that are not allowed in a release build:" >&2
    sed 's/^/    /' <<<"$bad" >&2
    status=1
  fi
done
[[ $status -eq 0 ]] && echo "release dependency graph is clean: ${RELEASE_CRATES[*]}"
exit $status
