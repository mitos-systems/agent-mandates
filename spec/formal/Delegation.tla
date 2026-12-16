----------------------------- MODULE Delegation -----------------------------
EXTENDS Naturals
VARIABLES root, child, pool, free, reserved, spent, scope
vars == <<root, child, pool, free, reserved, spent, scope>>
Init == /\ root = TRUE /\ child = "absent" /\ pool = 0
        /\ free = 3 /\ reserved = 0 /\ spent = 0 /\ scope = {}
Delegate == /\ root /\ child = "absent" /\ free >= 2
            /\ child' = "live" /\ free' = free - 2 /\ reserved' = 2
            /\ scope' = {"read"} /\ UNCHANGED <<root, pool, spent>>
Spend == /\ child = "live" /\ reserved > 0
         /\ reserved' = reserved - 1 /\ spent' = spent + 1
         /\ UNCHANGED <<root, child, pool, free, scope>>
Release == /\ child = "live" /\ child' = "closed"
           /\ free' = free + reserved /\ reserved' = 0
           /\ UNCHANGED <<root, pool, spent, scope>>
Revoke == /\ root /\ root' = FALSE
          /\ child' = IF child = "live" THEN "revoked" ELSE child
          /\ pool' = free + reserved /\ free' = 0 /\ reserved' = 0
          /\ UNCHANGED <<spent, scope>>
Next == Delegate \/ Spend \/ Release \/ Revoke \/ UNCHANGED vars
Conservation == /\ pool + free + reserved + spent = 3
                /\ {pool,free,reserved,spent} \subseteq 0..3
Attenuation == child = "live" => (root /\ scope \subseteq {"read","propose"})
Revocation == ~root => (child # "live" /\ reserved = 0 /\ free = 0)
=============================================================================
