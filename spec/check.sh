#!/usr/bin/env bash
# Model-check every configuration in this directory with TLC.
#
#   ./check.sh            the standard set (about a minute)
#   DEEP=1 ./check.sh     also three and four rounds (minutes to hours each)
#
# Needs Java and tla2tools.jar. Override the locations with JAVA and TLA_JAR,
# and the per-configuration time limit in seconds with LIMIT. ONLY=<config>
# runs a single configuration.
set -uo pipefail
cd "$(dirname "$0")"
JAVA=${JAVA:-$( (brew --prefix openjdk 2>/dev/null || echo /usr) )/bin/java}
TLA_JAR=${TLA_JAR:-$HOME/.local/share/tla/tla2tools.jar}
LIMIT=${LIMIT:-900}
META=$(mktemp -d)
status=0
run() { # config, module, expectation (pass|fail), and for fail: the violation expected
  if [[ -n ${ONLY:-} && $1 != "$ONLY" ]]; then return; fi
  local log="$META/$1.log"
  # -deadlock: behaviours of these models end, which is not an error.
  "$JAVA" -XX:+UseParallelGC -cp "$TLA_JAR" tlc2.TLC -deadlock -workers auto \
      -metadir "$META/$1" -config "$1.cfg" "$2" >"$log" 2>&1 &
  local pid=$! waited=0
  while kill -0 $pid 2>/dev/null && (( waited < LIMIT )); do sleep 1; waited=$((waited + 1)); done
  local result
  if kill -0 $pid 2>/dev/null; then kill $pid; result=timeout
  elif grep -q 'No error has been found' "$log"; then result=pass
  else result=fail; fi
  local states what mark
  states=$(grep -Eo '[0-9,]+ distinct states found' "$log" | tail -1)
  what=$(grep -Eo '(Invariant [A-Za-z]+ is violated|Temporal properties were violated|Error: [^.]*)' "$log" | head -1)
  if [[ $result == "$3" && ( $3 == pass || $what == *"${4:-}"* ) ]]; then mark=ok; else mark=UNEXPECTED; status=1; fi
  printf '%-33s expected %-4s got %-7s %-10s %s %s\n' "$1" "$3" "$result" "$mark" "$states" "$what"
}
run ReliableNotification_4          ReliableNotification pass
run ReliableNotification_7          ReliableNotification pass
run FingerprintRBC_ByzLeader        FingerprintRBC pass
run FingerprintRBC_CorrectLeader    FingerprintRBC pass
run FingerprintRBC_TooManyByzantine FingerprintRBC fail "Invariant Agreement is violated"   # negative control: two Byzantine, thresholds for one
run SimpleIT_2_ByzFirst             SimpleITModels pass
run SimpleIT_2_ByzSecond            SimpleITModels pass
run SimpleIT_2_ByzNever             SimpleITModels pass
run SimpleIT_3_TooFewParties        SimpleITModels fail "Invariant NoCommitAndDisable is violated"   # negative control: n = 3, f = 1
run SimpleIT_3_Reachability         SimpleITModels fail "Invariant NeverCommitsLastRound is violated"   # the model can commit its last round
if [[ ${DEEP:-0} == 1 ]]; then      # three and four rounds: tens of millions of states and more
  run SimpleIT_3_ByzFirst           SimpleITModels pass
  run SimpleIT_3_ByzSecond          SimpleITModels pass
  run SimpleIT_3_ByzThird           SimpleITModels pass
  run SimpleIT_3_ByzNever           SimpleITModels pass
  run SimpleIT_4_ByzSecond          SimpleITModels pass
  run SimpleIT_4_ByzTwice           SimpleITModels pass
fi
rm -rf "$META"
exit $status
