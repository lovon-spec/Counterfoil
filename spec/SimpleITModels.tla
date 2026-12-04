--------------------------- MODULE SimpleITModels ---------------------------
(* Leader schedules for the TLC configurations. Byz marks a round led by   *)
(* the Byzantine party.                                                    *)
EXTENDS SimpleIT
CONSTANTS p1, p2, p3
Leader2ByzFirst  == <<Byz, p1>>
Leader2ByzSecond == <<p1, Byz>>
Leader2ByzNever  == <<p1, p2>>
Leader3ByzFirst  == <<Byz, p1, p2>>
Leader3ByzSecond == <<p1, Byz, p2>>
Leader3ByzThird  == <<p1, p2, Byz>>
Leader3ByzNever  == <<p1, p2, p3>>
Leader4ByzSecond == <<p1, Byz, p2, p3>>
Leader4ByzTwice  == <<Byz, p1, Byz, p2>>
Leader3TwoOnly   == <<Byz, p1, p2>>
=============================================================================
