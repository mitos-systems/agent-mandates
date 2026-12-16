# Invariants and host responsibilities

## Authority and work

A principal funds the registry. A representative binds an actor to a mandate issued for that principal. A child names the exact parent mandate version, reduces remaining delegation depth, keeps the principal, and can only narrow scope, time and ceilings. Required approvals carry forward. Revisions invalidate work pinned to earlier versions. Revoking a root revokes its live descendants. Pausing any ancestor blocks use below it.

Within a registry, for each principal, original funding equals available principal units plus available units across its representatives plus principal spend. Allocating to a child subtracts from its parent. Terminal cleanup returns unused units once. Work units are separate from domain resource reservations.

Time uses a named domain and cannot move backwards within a store. The host supplies current time, authenticated identity, issuance versions and freshness. Recheck before each protected operation. An old receipt or restored state never authorizes fresh work.

## Atomicity and replay

A rejected lifecycle command leaves the registry, clock and receipts unchanged. The retry identity is the caller, operation and request key. A payload mismatch conflicts. A successful retry returns the old receipt without spending again. Retained receipt capacity is a hard bound.

Use `Registry::apply_with_event` to distinguish a new event from a retry. For investigations, use `InvestigationBook::apply_with_event` to capture any registry spend. A zero-cost action can change the investigation book without changing the registry.

Monitor `Registry::usage` against `Registry::limits`. Each new command takes one receipt, including a command to close a representative. Budget room for at least one terminal transition per live representative. Exhaustion blocks new commands while existing retries remain available. Terminal representatives still occupy identity slots.

To extend retention, stop concurrent writers, call `Registry::grow_retention` with the new absolute identity and receipt limits, and durably checkpoint the resulting registry before resuming. The checkpoint begins the next replay interval. Retain the prior interval and its configuration for historical replay. Changing these host limits creates no command event. No keys or identities are evicted. With fixed storage, stop admitting work early enough to close outstanding representatives and archive the registry. Use a distinct registry namespace and reconcile funding in the host ledger before starting a new registry.

For replay, store one `RegistryEvent` per newly applied command, with its caller, time, key, command, receipt and contract version. Keep authoritative historical issuance data independently. Supply events in order with those historical authority snapshots to `Registry::replay` on a known starting registry. It checks receipts and rejects duplicate entries. The host protects journal integrity, order and completeness. Replay cannot reconstruct an omitted history from receipts alone.

## Disclosure, evidence and agreement

Read permission and permission to disclose to a recipient are separate checks. Serving a prepared context rechecks mandate lineage, permitted purpose, sources and policy versions. A correction propagates through the dependency graph. Historical decisions are retained for review.

In a bilateral session, participants must accept the same current proposal version. A counterproposal clears previous acceptances. The last acceptance revalidates the earlier ones. An agreement records consent. Resource reservation, human approval and connector delivery each require their own transition.

`ExchangeBook` enforces the session's message count, query count, queue depth and context byte limit. The host runs the strategy loop and enforces `SessionLimits.spend`, `retries`, `backoff` and `no_progress`. Count actual work against the spend limit and use the original request key for a retry.

Mailbox sequence numbers are stable. Acknowledging a visible delivery also retires earlier hidden deliveries for the same purpose. A readable delivery or another purpose blocks that advance. A trusted host can call `InformationSpace::retire_hidden` to permanently discard the hidden prefix, including when the queue is full. A paused sender can make a delivery temporarily unavailable. Wait for recovery if that mail must be retained.

Investigation timers must fire before the task deadline. If a plan publication is erased, its owner can still cancel the task with the current case and mandate permissions. Cancellation frees the unspent pledge. It does not refund prior work.

## Effects

The host resolves exact terms, evidence and current policy. The library checks funding across all representatives of the same principal. Commitment reserves units. Cancellation before dispatch or verified failure releases them. Unknown delivery holds them pending reconciliation. A successful delivery consumes them.

When commitment requires approval, approve the planned action first. When only dispatch requires approval, the human may also review and approve the reserved action before dispatch. A review prepared before commitment must be refreshed if the action version has changed.

The host must atomically persist each transition and any associated outbox data. Persist dispatch intent, revalidate under the host's authority lock, then contact the connector. Never initiate a second dispatch to resolve uncertainty. The library cannot guarantee exactly-once external delivery across a host or connector failure.
