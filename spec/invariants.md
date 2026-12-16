# Invariants and host responsibilities

## Authority and work

A principal funds the registry. A representative binds an actor to a mandate issued for that principal. A child names the exact parent mandate version, reduces remaining delegation depth, keeps the principal, and can only narrow scope, time and ceilings. Required approvals carry forward. Revisions invalidate work pinned to earlier versions. Revoking a root revokes its live descendants. Pausing any ancestor blocks use below it.

Within a registry, for each principal, original funding equals available principal units plus available units across its representatives plus principal spend. Allocating to a child subtracts from its parent. Terminal cleanup returns unused units once. Work units are separate from domain resource reservations.

Time uses a named domain and cannot move backwards within a store. The host supplies current time, authenticated identity, issuance versions and freshness. Recheck before each protected operation. An old receipt or restored state never authorizes fresh work.

## Atomicity and replay

A rejected lifecycle command leaves the registry, clock and receipts unchanged. The retry identity is the caller, operation and request key. A payload mismatch conflicts. A successful retry returns the old receipt without spending again. Retained receipt capacity is a hard bound.

Use `Registry::apply_with_event` to distinguish a new event from a retry. Use `InvestigationBook::apply_with_event` for investigations. Opening a pledge, charging work and releasing a pledge each emit one registry event. Even at zero cost, opening and closing use a zero-unit spend that advances the representative revision and clears prepared work. Other free actions and successful retries emit no registry event. Persist both stores and any event atomically.

Monitor `Registry::usage` against `Registry::limits`. Each new command takes one receipt, including a command to close a representative. The registry reserves one slot per live representative and one per outstanding task pledge. Add `Registry::reserved_receipts()` to current usage when planning admissions. The information store holds a slot per unerased source and unrevoked review. Each investigation book holds one per live task. Regular writes may therefore return a capacity error before the log is full. Existing retries still work. Terminal representatives still occupy identity slots.

To extend retention, stop concurrent writers, call `Registry::grow_retention` with the new absolute identity and receipt limits, and durably checkpoint the resulting registry before resuming. The checkpoint begins the next replay interval. Retain the prior interval and its configuration for historical replay. Changing these host limits creates no command event. No keys or identities are evicted. With fixed storage, stop admitting work early enough to close outstanding representatives and archive the registry. Use a distinct registry namespace and reconcile funding in the host ledger before starting a new registry.

For a bounded retry horizon, `checkpoint_receipts(retain)` on the registry, information store or investigation book keeps the newest `retain` records in insertion order and returns the count removed. First stop writers and ensure the host can reject retries for all retired keys. A forgotten key may otherwise execute as new. Persist the updated stores together as the next replay baseline before resuming. This operation never removes representatives, messages, tasks or active pledges.

For replay, store one `RegistryEvent` per newly applied command, including any optional `funding` metadata. Ordinary events omit this field. Keep authoritative historical issuance data independently. Supply events in order with those historical authority snapshots to `Registry::replay` on a known starting registry. It checks receipts and rejects duplicate entries. The host protects journal integrity, order and completeness. Replay cannot reconstruct an omitted history from receipts alone.

## Disclosure, evidence and agreement

Read permission and permission to disclose to a recipient are separate checks. Serving a prepared context rechecks mandate lineage, permitted purpose, sources and policy versions. A correction propagates through the dependency graph. Historical decisions are retained for review.

To change authors, have the successor publish the next revision with their own current permissions. The host obtains the case owner's approval of that exact publication and calls `CaseWorkspace::import_successor` with the authenticated owner, current case pin (including roster and policy revision) and previous artifact pin. This only works for recommendations and same-principal assessments. Existing revisions retain their attribution. A new recommendation requires fresh assessments.

In a bilateral session, participants must accept the same current proposal version. A counterproposal clears previous acceptances. The last acceptance revalidates the earlier ones. An agreement records consent. Resource reservation, human approval and connector delivery each require their own transition.

`ExchangeBook` enforces the session's message count, query count, queue depth and context byte limit. The byte bound applies to each notice text and separately to the entire compact JSON encoding of `ExchangeStrategyInput`, including context, offers, published objects, metadata and legal operations. Oversized input returns `Limit` without truncating terms. The host runs the strategy loop and enforces `SessionLimits.spend`, `retries`, `backoff` and `no_progress`. Count actual work against the spend limit and use the original request key for a retry.

Mailbox sequence numbers are stable. Acknowledging a visible delivery also retires earlier hidden deliveries for the same purpose. A readable delivery or another purpose blocks that advance. A trusted host can call `InformationSpace::retire_hidden` to permanently discard the hidden prefix, including when the queue is full. A paused sender can make a delivery temporarily unavailable. Wait for recovery if that mail must be retained.

## Investigation accounting and upgrade

New task IDs derive from the case ID and exact plan pin. Books sharing a registry must use distinct case IDs for independent cases. The registry checks outstanding pledges across all books when opening a plan. As before, ordinary work may spend from the same balance and every charge rechecks available funds. Allow at least 36 bytes in the registry key limit for internal investigation charges.

When upgrading legacy snapshots, stop writers and run `book.migrate_pledges(&mut registry)` once for each pre-upgrade investigation book before processing work. This preserves old task pins and prior spend. Persist the combined checkpoint before accepting requests. Grow registry retention first if needed. Old registry events still replay. Upgrade journal readers before writing events with funding metadata. Registry replay restores the ledger, while the host restores the investigation books from their own snapshots.

Investigation timers must fire before the task deadline. Polling drops expired timers, subscriptions and queued wakes before admitting live events. If a plan publication is erased, its owner can still cancel the task with the current case and mandate permissions. Cancellation frees the unspent pledge. It does not refund prior work.

## Effects

The host resolves exact terms, evidence and current policy. The library checks funding across all representatives of the same principal. Commitment reserves units. Cancellation before dispatch or verified failure releases them. Unknown delivery holds them pending reconciliation. A successful delivery consumes them.

When commitment requires approval, approve the planned action first. When only dispatch requires approval, the human may also review and approve the reserved action before dispatch. A review prepared before commitment must be refreshed if the action version has changed.

The host must atomically persist each transition and any associated outbox data. Persist dispatch intent, revalidate under the host's authority lock, then contact the connector. Never initiate a second dispatch to resolve uncertainty. The library cannot guarantee exactly-once external delivery across a host or connector failure.
