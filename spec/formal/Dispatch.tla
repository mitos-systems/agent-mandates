------------------------------ MODULE Dispatch ------------------------------
EXTENDS Naturals
VARIABLES phase, attempts, held
vars == <<phase, attempts, held>>
Init == /\ phase = "Planned" /\ attempts = 0 /\ held = FALSE
Commit == /\ phase = "Planned" /\ phase' = "Authorized" /\ held' = TRUE
          /\ UNCHANGED attempts
Send == /\ phase = "Authorized" /\ phase' = "Dispatching"
        /\ attempts' = attempts + 1 /\ UNCHANGED held
Cancel == /\ phase \in {"Planned", "Authorized"} /\ phase' = "Cancelled"
          /\ held' = FALSE /\ UNCHANGED attempts
Pending == phase \in {"Dispatching", "UnknownDelivery"}
Unknown == /\ Pending /\ phase' = "UnknownDelivery" /\ UNCHANGED <<held,attempts>>
Success == /\ Pending /\ phase' = "Succeeded" /\ UNCHANGED <<held,attempts>>
Failure == /\ Pending /\ phase' = "Failed" /\ held' = FALSE /\ UNCHANGED attempts
Next == Commit \/ Send \/ Cancel \/ Unknown \/ Success \/ Failure \/ UNCHANGED vars
Once == attempts \in 0..1
Reserved == held <=> (Pending \/ phase \in {"Authorized", "Succeeded"})
=============================================================================
