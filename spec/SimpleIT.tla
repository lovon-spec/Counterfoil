------------------------------ MODULE SimpleIT ------------------------------
(***************************************************************************)
(* Safety of the Simple-IT round logic (docs/consensus.md), over abstract  *)
(* reliable broadcast and reliable notification.                           *)
(*                                                                         *)
(* Only correct parties are modelled. The F Byzantine parties are folded   *)
(* into every threshold: they may add F to any count, for any receiver, at *)
(* any time. Timers are fully asynchronous: a timeout may fire whenever    *)
(* the party has not voted.                                                *)
(*                                                                         *)
(* Reliable broadcast is abstracted by its uniqueness property: prop[r] is *)
(* the one proposal that correct parties can ever deliver for round r. A   *)
(* Byzantine leader may fix it to any parent, at any time. Block contents  *)
(* do not matter for safety, so a proposal is just its parent round.       *)
(* FingerprintRBC.tla checks uniqueness for the concrete broadcast.        *)
(*                                                                         *)
(* Reliable notification is abstracted by its validity property: a flag    *)
(* can be confirmed only if at least N - 2F correct parties raised it.     *)
(* ReliableNotification.tla checks that for the concrete protocol.         *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS Correct,   \* the correct parties
          F,         \* number of Byzantine parties
          MaxRound,  \* rounds are 1..MaxRound; round 0 is genesis
          Leader,    \* Leader[r] is a correct party, or Byz
          Byz, NoProp

N      == Cardinality(Correct) + F
Rounds == 1..MaxRound

VARIABLES curr,      \* curr[p]: current round of p
          prop,      \* prop[r]: parent of the round-r proposal, or NoProp
          safe,      \* safe[p]: rounds p has marked safe
          voted,     \* voted[p]: rounds p sent Commit for
          raised,    \* raised[p]: rounds whose timeout flag p raised
          disabled   \* disabled[p]: rounds p has confirmed disabled
vars == <<curr, prop, safe, voted, raised, disabled>>

Count(S, r) == Cardinality({q \in Correct : r \in S[q]})

SafeParent(p, r, rp) ==
    /\ rp < r
    /\ rp \in safe[p]
    /\ \A x \in (rp + 1)..(r - 1) : x \in disabled[p]

HighestSafeParent(p, r) ==
    CHOOSE rp \in 0..(r - 1) :
        /\ SafeParent(p, r, rp)
        /\ \A y \in 0..(r - 1) : SafeParent(p, r, y) => y <= rp

Init ==
    /\ curr = [p \in Correct |-> 1]
    /\ prop = [r \in Rounds |-> IF r = 1 /\ Leader[1] \in Correct THEN 0 ELSE NoProp]
    /\ safe = [p \in Correct |-> {0}]
    /\ voted = [p \in Correct |-> {}]
    /\ raised = [p \in Correct |-> {}]
    /\ disabled = [p \in Correct |-> {}]

(* A Byzantine leader's broadcast can settle on any parent. *)
ByzPropose(r, rp) ==
    /\ Leader[r] = Byz
    /\ prop[r] = NoProp
    /\ rp \in 0..(r - 1)
    /\ prop' = [prop EXCEPT ![r] = rp]
    /\ UNCHANGED <<curr, safe, voted, raised, disabled>>

(* p delivers the round-r proposal and finds its parent safe. *)
MarkSafe(p, r) ==
    /\ prop[r] # NoProp
    /\ r \notin safe[p]
    /\ SafeParent(p, r, prop[r])
    /\ safe' = [safe EXCEPT ![p] = @ \cup {r}]
    /\ UNCHANGED <<curr, prop, voted, raised, disabled>>

EnterEffect(p, r) ==
    IF r \in Rounds /\ Leader[r] = p
    THEN [prop EXCEPT ![r] = HighestSafeParent(p, r)]
    ELSE prop

(* A party that votes leaves the round in the same step: nothing else is   *)
(* needed to advance once it has voted, and the implementation does both   *)
(* at once. Entering a round and, for its leader, proposing are one step.  *)
Vote(p) ==
    LET r == curr[p] IN
    /\ r \in Rounds
    /\ r \in safe[p]
    /\ r \notin raised[p]
    /\ r \notin voted[p]
    /\ voted' = [voted EXCEPT ![p] = @ \cup {r}]
    /\ curr' = [curr EXCEPT ![p] = r + 1]
    /\ prop' = EnterEffect(p, r + 1)
    /\ UNCHANGED <<safe, raised, disabled>>

Timeout(p) ==
    LET r == curr[p] IN
    /\ r \in Rounds
    /\ r \notin voted[p]
    /\ r \notin raised[p]
    /\ raised' = [raised EXCEPT ![p] = @ \cup {r}]
    /\ UNCHANGED <<curr, prop, safe, voted, disabled>>

Confirm(p, r) ==
    /\ r \notin disabled[p]
    /\ Count(raised, r) >= N - 2 * F
    /\ disabled' = [disabled EXCEPT ![p] = @ \cup {r}]
    /\ UNCHANGED <<curr, prop, safe, voted, raised>>

(* Leaving a round without a vote: timed out and now safe, or disabled. *)
Advance(p) ==
    LET r == curr[p] IN
    /\ r \in Rounds
    /\ \/ r \in safe[p] /\ r \in raised[p]
       \/ r \in disabled[p]
    /\ curr' = [curr EXCEPT ![p] = r + 1]
    /\ prop' = EnterEffect(p, r + 1)
    /\ UNCHANGED <<safe, voted, raised, disabled>>

Next ==
    \/ \E r \in Rounds : \E rp \in 0..(r - 1) : ByzPropose(r, rp)
    \/ \E p \in Correct :
        \/ Vote(p) \/ Timeout(p) \/ Advance(p)
        \/ \E r \in Rounds :
            MarkSafe(p, r) \/ Confirm(p, r)

Spec == Init /\ [][Next]_vars

-----------------------------------------------------------------------------
(* A round is committed once some correct party could see a commit quorum. *)
Committed(r) == Count(voted, r) + F >= N - F

RECURSIVE Chain(_)
Chain(r) == IF r = 0 THEN {0}
            ELSE IF prop[r] = NoProp THEN {r}
            ELSE {r} \cup Chain(prop[r])

TypeOK ==
    /\ curr \in [Correct -> 1..(MaxRound + 1)]
    /\ prop \in [Rounds -> (0..(MaxRound - 1)) \cup {NoProp}]
    /\ \A p \in Correct :
        /\ safe[p] \subseteq 0..MaxRound
        /\ voted[p] \subseteq Rounds
        /\ raised[p] \subseteq Rounds
        /\ disabled[p] \subseteq Rounds

(* The exclusion every correct party maintains locally. *)
VoteExcludesRaise == \A p \in Correct : voted[p] \cap raised[p] = {}

(* No round is both committed and disabled anywhere. *)
NoCommitAndDisable ==
    \A r \in Rounds : Committed(r) => \A p \in Correct : r \notin disabled[p]

(* Committed rounds lie on a single chain of parents. *)
OneChain ==
    \A r1, r2 \in Rounds :
        (r1 < r2 /\ Committed(r1) /\ Committed(r2)) => r1 \in Chain(r2)

(* A committed round is an ancestor of every later round that any correct  *)
(* party marks safe (Lemma 3 of the paper). OneChain follows from this.    *)
CommittedIsAncestorOfLaterSafe ==
    \A r, r2 \in Rounds : \A p \in Correct :
        (r < r2 /\ Committed(r) /\ r2 \in safe[p]) => r \in Chain(r2)

(* Sanity: these are expected to be VIOLATED, showing the model can commit. *)
NeverCommitsLastRound == ~Committed(MaxRound)
NeverSkipsARound == \A r \in Rounds : prop[r] = NoProp \/ prop[r] = r - 1
=============================================================================
