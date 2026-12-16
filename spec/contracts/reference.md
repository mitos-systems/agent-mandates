# Agent Mandates v1

Generated from the contract files by `tools/generate.py`.

## Requests

- **AccessRequest** — operation, resources, recipients, purpose, amounts
- **Command** — Spawn, Transition, Revise, Prepare, Spend
- **OpenExchange** — id, case, owner, creator, participants, profile, resource, purpose, policy, expires_at, limits
- **ExchangeCommand** — Join, Propose, Accept, Reject, Withdraw, Ask, Disclose, RequestAuthority, Publish
- **ExchangeRequest** — session, representative, mandate, command
- **HostExchangeCommand** — Membership, Hold, Expire, ResolveAuthority
- **SourceWrite** — pin, resource, policy, text, dependencies, kind
- **SendMessage** — id, sender, recipients, resource, purpose, route, content
- **ReviewDraft** — pin, representative, recipients, resource, purpose, route, text, sources, attribution, expires_at
- **InvestigationAction** — Start, Wait, Resume, Finish, Fail, Cancel
- **InvestigationCommand** — Open, Advance
- **InvestigationRequest** — representative, key, command
- **MakeDecision** — review, rationale, supersedes
- **ExplanationRequest** — depth, terms, explore
- **CaseDocument** — artifact, relationships
- **CaseDefinition** — owner, resource, purpose, header

## Refusals

- **Denied** — operation unavailable
- **Stale** — stale authorized state
- **Conflict** — idempotency key reused with a different command
- **Invalid** — invalid contract or transition
- **Limit** — bounded capacity exhausted
- **Clock** — clock domain mismatch or time moved backwards

## Lifecycle

A dash means rejection. Transitions also require the applicable guards.

| State | Created | Active | Paused | Completed | Cancelled | Expired | Revoked |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Created | — | Active | — | Completed | Cancelled | Expired | Revoked |
| Active | — | — | Paused | Completed | Cancelled | Expired | Revoked |
| Paused | — | Active | — | Completed | Cancelled | Expired | Revoked |
| Completed | — | — | — | — | — | — | — |
| Cancelled | — | — | — | — | — | — | — |
| Expired | — | — | — | — | — | — | — |
| Revoked | — | — | — | — | — | — | — |

## SessionState

A dash means rejection. Transitions also require the applicable guards.

| State | Join | Agree | Close | Expire |
| --- | --- | --- | --- | --- |
| Invited | Active | — | Closed | Expired |
| Active | Active | Agreed | Closed | Expired |
| Agreed | — | — | — | — |
| Closed | — | — | — | — |
| Expired | — | — | — | — |

## ActionState

A dash means rejection. Transitions also require the applicable guards.

| State | Commit | Dispatch | Cancel | Success | Failure | Uncertain |
| --- | --- | --- | --- | --- | --- | --- |
| Planned | Authorized | — | Cancelled | — | — | — |
| Authorized | — | Dispatching | Cancelled | — | — | — |
| Dispatching | — | — | — | Succeeded | Failed | UnknownDelivery |
| UnknownDelivery | — | — | — | Succeeded | Failed | UnknownDelivery |
| Succeeded | — | — | — | — | — | — |
| Failed | — | — | — | — | — | — |
| Cancelled | — | — | — | — | — | — |
