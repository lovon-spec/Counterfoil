# Formal models

TLA+ specifications of the consensus protocol in `docs/consensus.md`,
checked with the TLC model checker.

| Module | What it models | What is checked |
|---|---|---|
| `SimpleIT.tla` | Round logic over abstract reliable broadcast and notification | No correct party both votes and times out in a round; no round is both committed and disabled; committed rounds lie on one chain; a committed round is an ancestor of every later safe round |
| `FingerprintRBC.tla` | Reliable broadcast with fingerprints and content pulls, one round | Agreement on delivered and on readied content; integrity with a correct leader; totality and validity as liveness properties |
| `ReliableNotification.tla` | Notification of one timeout flag | A confirmed flag was raised by at least N - 2F correct parties |

`SimpleIT.tla` assumes exactly the two properties the other modules check:
uniqueness of broadcast and validity of notification. `FingerprintRBC.tla`
in turn assumes that fingerprints of different contents do not collide
between correct parties, which is the probabilistic argument in
`docs/consensus.md`, tested against the real hash in `crates/primitives`.

All models fold the F Byzantine parties into the thresholds: they may add F
to any count, for any receiver, at any time. Timers are fully asynchronous.

## Running

```
./check.sh            # standard set
DEEP=1 ./check.sh     # also four rounds; much longer
```

Needs Java and `tla2tools.jar` (`brew install openjdk`, then download the jar
from the tlaplus/tlaplus releases page into `~/.local/share/tla/`).

Each configuration is listed with whether it is expected to pass. Two are
negative controls, which must fail with a named violation: the round logic
with a committee of three (N = 3, F = 1), and the broadcast with two
Byzantine parties against thresholds built for one. A third checks that the
round-logic model can actually commit.

## Results (2026-12-03, TLC 2.19)

| Configuration | Result | Distinct states |
|---|---|---|
| `ReliableNotification_4`, `_7` | pass | 148; 8,464 |
| `FingerprintRBC_ByzLeader`, `_CorrectLeader` | pass, including liveness | 4,024; 1,480 |
| `FingerprintRBC_TooManyByzantine` | Agreement violated, as intended | 765 |
| `SimpleIT_2_ByzFirst`, `_ByzSecond`, `_ByzNever` | pass, exhaustive | 287,597; 421,058; 277,605 |
| `SimpleIT_3_ByzSecond` | pass, exhaustive (about 8 minutes) | 41,186,010 |
| `SimpleIT_3_TooFewParties` | NoCommitAndDisable violated, as intended | 139 |
| `SimpleIT_3_Reachability` | last round commits, as intended | 98,804 |

Not yet run to completion: the other three-round leader placements and the
four-round configurations (`DEEP=1`).
