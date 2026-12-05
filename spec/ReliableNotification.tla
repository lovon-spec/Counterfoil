------------------------ MODULE ReliableNotification ------------------------
(***************************************************************************)
(* The reliable notification protocol for one flag (docs/consensus.md).    *)
(* Checks its validity property, which SimpleIT.tla assumes: a correct     *)
(* party confirms the flag only if at least N - 2F correct parties raised  *)
(* it. Byzantine parties may add F to any count.                           *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS Correct, F
N == Cardinality(Correct) + F

VARIABLES raised, accepted, confirmed
vars == <<raised, accepted, confirmed>>

Init == raised = {} /\ accepted = {} /\ confirmed = {}

Raise(p) == p \notin raised /\ raised' = raised \cup {p} /\ UNCHANGED <<accepted, confirmed>>

Accept(p) ==
    /\ p \notin accepted
    /\ \/ Cardinality(raised) + F >= N - F
       \/ Cardinality(accepted) + F >= F + 1
    /\ accepted' = accepted \cup {p}
    /\ UNCHANGED <<raised, confirmed>>

Confirm(p) ==
    /\ p \notin confirmed
    /\ Cardinality(accepted) + F >= 2 * F + 1
    /\ confirmed' = confirmed \cup {p}
    /\ UNCHANGED <<raised, accepted>>

Next == \E p \in Correct : Raise(p) \/ Accept(p) \/ Confirm(p)
Spec == Init /\ [][Next]_vars /\ WF_vars(\E p \in Correct : Accept(p) \/ Confirm(p))

Validity == confirmed # {} => Cardinality(raised) >= N - 2 * F

(* Totality: once one correct party confirms, all do, without Byzantine    *)
(* help beyond what was already counted.                                   *)
Totality == (confirmed # {}) ~> (confirmed = Correct)
=============================================================================
