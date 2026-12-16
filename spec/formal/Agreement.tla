----------------------------- MODULE Agreement ------------------------------
EXTENDS Naturals
VARIABLES offer, a, b, agreed
vars == <<offer, a, b, agreed>>
Init == /\ offer = 0 /\ a = 0 /\ b = 0 /\ agreed = 0
Propose == /\ offer = 0 /\ offer' = 1 /\ UNCHANGED <<a,b,agreed>>
Counter == /\ offer = 1 /\ agreed = 0
           /\ offer' = 2 /\ a' = 0 /\ b' = 0 /\ UNCHANGED agreed
AcceptA == /\ offer > 0 /\ a = 0 /\ a' = offer
           /\ agreed' = IF b = offer THEN offer ELSE 0
           /\ UNCHANGED <<b,offer>>
AcceptB == /\ offer > 0 /\ b = 0 /\ b' = offer
           /\ agreed' = IF a = offer THEN offer ELSE 0
           /\ UNCHANGED <<a,offer>>
Next == Propose \/ Counter \/ AcceptA \/ AcceptB \/ UNCHANGED vars
Current == {a,b,agreed} \subseteq {0,offer}
Exact == (agreed > 0) <=> (offer > 0 /\ a = offer /\ b = offer)
=============================================================================
