--------------------------- MODULE FingerprintRBC ---------------------------
(***************************************************************************)
(* Bracha reliable broadcast with pairwise fingerprints and content pulls  *)
(* (docs/consensus.md), for one round.                                     *)
(*                                                                         *)
(* Assumption under test elsewhere: fingerprints of different contents     *)
(* never collide between two correct parties. So "a fingerprint from q     *)
(* supports c at p" is modelled as "q echoed (or readied) c".              *)
(*                                                                         *)
(* Only correct parties are modelled. Byzantine parties may add h, 0 or all *)
(* of them, to any support count. Safety is checked with their help;       *)
(* totality must hold without it, so only the h = 0 steps are fair.        *)
(* A Byzantine party may also hand any content to anyone at any time       *)
(* (action Learn), which covers every dishonest answer to a pull.          *)
(***************************************************************************)
EXTENDS Naturals, FiniteSets

CONSTANTS Correct, F, Byzantine, Values, LeaderValue, None
\* F: the number of Byzantine parties the thresholds are built for.
\* Byzantine: how many there really are. Equal, except in the negative control.
\* LeaderValue: the value a correct leader sends, or None if the leader is
\* Byzantine and may send different contents to different parties.

N          == Cardinality(Correct) + Byzantine
EchoQuorum == (N + F + 2) \div 2     \* ceil((N + F + 1) / 2)

VARIABLES known,     \* known[p]: contents p holds
          echoed,    \* echoed[p]: content p echoed, or None
          readied,   \* readied[p]: content p sent Ready for, or None
          delivered  \* delivered[p]: content p delivered, or None
vars == <<known, echoed, readied, delivered>>

Support(S, c) == Cardinality({q \in Correct : S[q] = c})

(* Readies from correct parties that match nothing p holds. *)
Unmatched(p) == Cardinality({q \in Correct : readied[q] # None /\ readied[q] \notin known[p]})

Init ==
    /\ known = [p \in Correct |-> {}]
    /\ echoed = [p \in Correct |-> None]
    /\ readied = [p \in Correct |-> None]
    /\ delivered = [p \in Correct |-> None]

(* p receives its first Init and echoes it. *)
Echo(p, c) ==
    /\ echoed[p] = None
    /\ LeaderValue # None => c = LeaderValue
    /\ echoed' = [echoed EXCEPT ![p] = c]
    /\ known' = [known EXCEPT ![p] = @ \cup {c}]
    /\ UNCHANGED <<readied, delivered>>

Ready(p, c, h) ==
    /\ readied[p] = None
    /\ c \in known[p]
    /\ \/ Support(echoed, c) + h >= EchoQuorum
       \/ Support(readied, c) + h >= F + 1
    /\ readied' = [readied EXCEPT ![p] = c]
    /\ UNCHANGED <<known, echoed, delivered>>

Deliver(p, c, h) ==
    /\ delivered[p] = None
    /\ c \in known[p]
    /\ Support(readied, c) + h >= 2 * F + 1
    /\ delivered' = [delivered EXCEPT ![p] = c]
    /\ UNCHANGED <<known, echoed, readied>>

(* p sees F + 1 Readies it cannot match, pulls, and correct q answers. *)
Pull(p, q, h) ==
    /\ readied[q] # None
    /\ readied[q] \notin known[p]
    /\ Unmatched(p) + h >= F + 1
    /\ known' = [known EXCEPT ![p] = @ \cup {readied[q]}]
    /\ UNCHANGED <<echoed, readied, delivered>>

(* A Byzantine party supplies some content. *)
Learn(p, c) ==
    /\ c \notin known[p]
    /\ known' = [known EXCEPT ![p] = @ \cup {c}]
    /\ UNCHANGED <<echoed, readied, delivered>>

Next ==
    \E p \in Correct :
        \/ \E c \in Values : Echo(p, c) \/ Learn(p, c)
        \/ \E c \in Values, h \in {0, Byzantine} : Ready(p, c, h) \/ Deliver(p, c, h)
        \/ \E q \in Correct, h \in {0, Byzantine} : Pull(p, q, h)

Fairness ==
    \A p \in Correct :
        /\ \A c \in Values : WF_vars(Ready(p, c, 0)) /\ WF_vars(Deliver(p, c, 0))
        /\ \A q \in Correct : WF_vars(Pull(p, q, 0))
        /\ LeaderValue # None => WF_vars(Echo(p, LeaderValue))

Spec == Init /\ [][Next]_vars /\ Fairness

-----------------------------------------------------------------------------
TypeOK ==
    /\ known \in [Correct -> SUBSET Values]
    /\ echoed \in [Correct -> Values \cup {None}]
    /\ readied \in [Correct -> Values \cup {None}]
    /\ delivered \in [Correct -> Values \cup {None}]

(* Uniqueness: correct parties never deliver different contents. *)
Agreement ==
    \A p, q \in Correct :
        (delivered[p] # None /\ delivered[q] # None) => delivered[p] = delivered[q]

(* Correct parties never send Ready for different contents. *)
ReadyAgreement ==
    \A p, q \in Correct :
        (readied[p] # None /\ readied[q] # None) => readied[p] = readied[q]

(* With a correct leader, nothing but its value is delivered. *)
Integrity ==
    LeaderValue # None => \A p \in Correct : delivered[p] \in {None, LeaderValue}

(* Totality: once one correct party delivers, all do. *)
Totality ==
    \A c \in Values :
        (\E p \in Correct : delivered[p] = c) ~> (\A q \in Correct : delivered[q] = c)

(* Validity: a correct leader's value is delivered by all. *)
Validity ==
    LeaderValue # None => <>(\A p \in Correct : delivered[p] = LeaderValue)
=============================================================================
