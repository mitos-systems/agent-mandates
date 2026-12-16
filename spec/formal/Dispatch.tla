------------------------------ MODULE Dispatch ------------------------------
EXTENDS Naturals
VARIABLES phase, attempts, held, approved
vars == <<phase, attempts, held, approved>>
Init == /\ phase = "Planned" /\ attempts = 0 /\ held = FALSE /\ approved = FALSE
Approve == /\ phase \in {"Planned", "Authorized"} /\ ~approved
           /\ approved' = TRUE /\ UNCHANGED <<phase, attempts, held>>
Commit == /\ phase = "Planned" /\ phase' = "Authorized" /\ held' = TRUE
          /\ UNCHANGED <<attempts, approved>>
Send == /\ phase = "Authorized" /\ approved /\ phase' = "Dispatching"
        /\ attempts' = attempts + 1 /\ UNCHANGED <<held, approved>>
Cancel == /\ phase \in {"Planned", "Authorized"} /\ phase' = "Cancelled"
          /\ held' = FALSE /\ UNCHANGED <<attempts, approved>>
Pending == phase \in {"Dispatching", "UnknownDelivery"}
Unknown == /\ Pending /\ phase' = "UnknownDelivery" /\ UNCHANGED <<held, attempts, approved>>
Success == /\ Pending /\ phase' = "Succeeded" /\ UNCHANGED <<held, attempts, approved>>
Failure == /\ Pending /\ phase' = "Failed" /\ held' = FALSE /\ UNCHANGED <<attempts, approved>>
Next == Approve \/ Commit \/ Send \/ Cancel \/ Unknown \/ Success \/ Failure \/ UNCHANGED vars
Once == attempts \in 0..1
Reserved == held <=> (Pending \/ phase \in {"Authorized", "Succeeded"})
Reviewed == attempts = 1 => approved
=============================================================================
