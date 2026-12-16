# Invariants and host responsibilities

## Authority and work

A principal funds the registry. A representative binds an actor to a mandate issued for that principal. A child names the exact parent mandate version, reduces remaining delegation depth, keeps the principal, and can only narrow scope, time and ceilings. Required approvals carry forward. Revisions invalidate work pinned to earlier versions. Revoking a root revokes its live descendants. Pausing any ancestor blocks use below it.

Within a registry, for each principal, original funding equals available principal units plus available units across its representatives plus principal spend. Allocating to a child subtracts from its parent. Terminal cleanup returns unused units once. Work units are separate from domain resource reservations.

Time uses a named domain and cannot move backwards within a store. The host supplies current time, authenticated identity, issuance versions and freshness. Recheck before each protected operation. An old receipt or restored state never authorizes fresh work.

## Atomicity and replay

A rejected lifecycle command leaves the registry, clock and receipts unchanged. The retry identity is the caller, operation and request key. A payload mismatch conflicts. A successful retry returns the old receipt without spending again. Retained receipt capacity is a hard bound.

For replay, store one `RegistryEvent` per newly applied command, with its caller, time, key, command, receipt and contract version. Keep authoritative historical issuance data independently. Supply events in order with those historical authority snapshots to `Registry::replay` on a known starting registry. It checks receipts and rejects duplicate entries. The host protects journal integrity, order and completeness. Replay cannot reconstruct an omitted history from receipts alone.

## Disclosure, evidence and agreement

Read permission and permission to disclose to a recipient are separate checks. Serving a prepared context rechecks mandate lineage, permitted purpose, sources and policy versions. A correction propagates through the dependency graph. Historical decisions are retained for review.

In a bilateral session, participants must accept the same current proposal version. A counterproposal clears previous acceptances. The last acceptance revalidates the earlier ones. An agreement records consent. Resource reservation, human approval and connector delivery each require their own transition.

## Effects

The host resolves exact terms, evidence and current policy. The library checks funding across all representatives of the same principal. Commitment reserves units. Cancellation before dispatch or verified failure releases them. Unknown delivery holds them pending reconciliation. A successful delivery consumes them.

The host must atomically persist each transition and any associated outbox data. Persist dispatch intent, revalidate under the host's authority lock, then contact the connector. Never initiate a second dispatch to resolve uncertainty. The library cannot guarantee exactly-once external delivery across a host or connector failure.
