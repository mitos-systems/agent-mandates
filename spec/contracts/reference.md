# Agent Mandates v1

Generated from the contract files by `tools/generate.py`.

## Requests

- **AccessRequest** — One structured access/effect request. Text cannot add a resource or audience. `operation`, `resources`, `recipients`, `purpose`, `amounts`
- **Command** — Lifecycle mutation submitted to a registry. `Spawn`, `Transition`, `Revise`, `Prepare`, `Spend`
- **OpenExchange** — Host-authored session configuration. Creation needs current issuance authority for `owner` and a current invitation mandate for `creator`. `id`, `case`, `owner`, `creator`, `participants`, `profile`, `resource`, `purpose`, `policy`, `expires_at`, `limits`
- **ExchangeCommand** — Participant operation on a conversation. `Join`, `Propose`, `Accept`, `Reject`, `Withdraw`, `Ask`, `Disclose`, `RequestAuthority`, `Publish`
- **ExchangeRequest** — Participant command bound to a session and mandate revision. `session`, `representative`, `mandate`, `command`
- **HostExchangeCommand** — Administrative change to a session by the trusted host. `Membership`, `Hold`, `Expire`, `ResolveAuthority`
- **SourceWrite** — New source revision with disclosure policy and dependencies. `pin`, `resource`, `policy`, `text`, `dependencies`, `kind`
- **SendMessage** — Request to disclose governed content to selected representatives. `id`, `sender`, `recipients`, `resource`, `purpose`, `route`, `content`
- **ReviewDraft** — Exact outbound text and audience submitted for review. `pin`, `representative`, `recipients`, `resource`, `purpose`, `route`, `text`, `sources`, `attribution`, `expires_at`
- **InvestigationAction** — Requested progress on an existing investigation. `Start`, `Wait`, `Resume`, `Finish`, `Fail`, `Cancel`
- **InvestigationCommand** — Open a plan or advance a task at its current revision. `Open`, `Advance`
- **InvestigationRequest** — Keyed investigation operation on behalf of a representative. `representative`, `key`, `command`
- **MakeDecision** — An explicit human submission, not an agent-publication or text-egress review. `review`, `rationale`, `supersedes`
- **ExplanationRequest** — Requested detail, vocabulary and areas to explore. `depth`, `terms`, `explore`
- **CaseDocument** — Exact JSON document disclosed through ExchangeCommand::Publish. References here name case artifacts; InformationSpace source lineage remains in the publication's separately checked context ticket. `artifact`, `relationships`
- **CaseDefinition** — Authored by an authenticated issuer for the case owner. Header text is explicitly shared with the roster; private source text belongs in InformationSpace. `owner`, `resource`, `purpose`, `header`

## Refusals

- **Denied** — operation unavailable
- **Stale** — stale authorized state
- **Conflict** — request conflicts with existing state or retry history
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
