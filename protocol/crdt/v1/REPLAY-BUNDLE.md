# Causally complete replay-bundle design

> **Status: accepted v1 design contract; production integration pending.** This replaces the hosted
> waiting-queue direction in [`READINESS.md`](./READINESS.md). The identity and lifecycle constraints
> are registered in `AGENTS.md`. The manifest-listed
> [`hosted/durability.json`](./hosted/durability.json) and
> [`hosted/transaction.json`](./hosted/transaction.json) fixtures execute the language-neutral
> state-machine contract through independent TypeScript and Rust subjects. They do not execute a
> Convex deployment and do not authorize a production engine. The older executable model under
> `research/` remains quarantined and provides no additional evidence.

The shared fixture [`hosted/transaction.json`](./hosted/transaction.json) is a stricter
**reference-contract** model for the hosted transaction decisions in this document. Independent
test-only TypeScript and Rust subjects execute its identity derivation, actor binding, settlement
horizon, member-phase, provisional-lineage, reference abort branches, and removal transitions. It deliberately
labels its proof `test-only-not-real-convex`: it neither exercises `ctx.auth` nor proves Convex
subtransaction error serialization, rollback, OCC, document sizing, or transaction limits.
`authenticatedAs` is harness metadata standing for the identity supplied by `ctx.auth`; it is not a
bundle field or write argument, and strict decoding refuses an auth/identity field in a bundle.

The v2 fixture recomputes every `{ length, digest }` from decoded bytes, requires group ids to embed
their actor, and retains every settlement's complete bounded ordered member identity, actor, and
fingerprint claims. Only a retained settlement is classified before the handler. Every other
sensitive check is staged when the handler reaches that exact member; omission, reorder, and
application failure roll the staged facts back.

The hosted transaction fixture makes two narrow outcomes exact. A losing attempt to map an already-mapped retained
alias to a different final field settles outer-only `identityConflict` and publishes no speculative
rows. Its legacy acknowledgement result `{ deleted: boolean }` is not the v1 acknowledgement
contract. `hosted/durability.json` supersedes that isolated step with the crash-atomic local
`TerminalOutcome`/`AcknowledgementIntent`/`Envelope` transition, complete-intent-keyed batches, and
authenticated owner/fingerprint compare-delete outcomes `deleted`, `absent`,
`fingerprintConflict`, `ownerConflict`, and `unauthenticated`.

The reference removal subject admits exactly `1..64` deletions per page. That closes TS/Rust fixture
parity and proves bounded retry behavior; it does not ratify a production transaction budget, which
remains gated on the real Convex implementation and measured aggregate reads/writes.

The durability fixture uses actual canonical `CGRP/v1` members. Its independent subjects derive the
actor, counter, epoch, one author-context root, canonical byte length, and touched-container scope from those
bytes; a caller- or fixture-supplied metrics/container description is rejected. The fixture's
`fixtureLimits` are deliberately small branch-exercising thresholds, not protocol ceilings. The
subjects independently recompute the exact sparse roots from structured lineage-registry rows and
actor clocks; neither an envelope nor a logical fixture field supplies a duplicate prior/result root.

## Decision

Convex accepts only a causally complete application-mutation bundle. It never stores a pending CRDT
group, waiting bundle, identity reservation, waiter edge, readiness event, drain cursor, or watch.

Every authored context root offered to Convex must already be registered for its exact scope or be
derived from earlier official members of the same bundle. The root commits the complete sparse actor
clock; `CGRP/v1` carries no dependency count, dependency array, residual head list, or caller-selected
frontier. An operation that references a prior container, element, scalar, position, node, visibility
target, or frozen contributor is validated against the referenced contributor's settlement and its
membership in that one context.

A client may author a later local mutation from optimistic state that includes an earlier local
bundle. The durable outbox keeps the exact body and its author-context root. It may pipeline a
dependent after every local prerequisite envelope was durably submitted earlier in topological
order; it need not wait one network round trip for terminal receipt. The host either observes the
prerequisite, OCC-retries against its concurrent insert, or private-aborts the dependent with zero
identity/state writes. After one such abort the driver parks the dependent until prerequisite
progress, so reordering cannot spin. A later terminal refusal blocks its descendants. Same-actor
counters use the same submission-order rule. A remote operation becomes authorable input only after
it came from a hosted pull and therefore already has a terminal applied ledger entry.

The public bindings do not expose an import operation for unhosted causal groups. Peer-to-peer
exchange of unadmitted operations is outside this Convex transport contract. Adding it later would
require a different admission protocol; it cannot silently weaken this invariant.

An absent author-context publication or absent operation-referenced contributor is consequently a transport/store invariant fault, not normal CRDT
state. Every hosted attempt publishes nothing and returns no settlement. The driver may perform a
bounded pull/reprocess recovery and retry the unchanged durable envelope, but repeated absence stays
nonterminal. It is never a persisted group code, never `dependencyRejected`, never a public waiting
status, and never permission to reuse operation identities.

## Why this removes readiness

The root-poisoning proof in `READINESS.md` remains valid: preauthored descendants must not decide
whether a legitimate root applies. Causally complete admission removes the premise of that attack.
Convex stores neither the descendant nor its fan-out before the root is terminal.

A durable hosted queue would not let the server execute an arbitrary application mutation after it
became ready. Current authorization, schema, deterministic result validation, and application code
still require an authorized caller to reoffer it. If that caller is lost, queued bytes and quotas
remain forever without gaining execution authority.

Rejecting hosted pending state also removes:

- waiting-byte ownership beyond the replay TTL;
- waiter edges, fan-out quotas, readiness events, cursors, fairness, and cleanup races;
- old-epoch waiting-state cleanup after `rev.restore`;
- a private dependency-watch surface and its authorization problem;
- a continuation, polling, timer, scheduler, or background drain; and
- an application-data retirement policy for abandoned hosted work.

The tradeoff is explicit: Embedded does not cloud-back up a mutation that never reached terminal
admission. The local store must not silently discard it, and `law:doc-discarded` still governs any
library-controlled refusal. Exogenous loss of every local copy is unrecoverable, but it cannot
poison a hosted field.

## Whole-mutation atomicity

The admission unit is the complete application mutation, not one group. One bundle includes its
ordinary Convex writes, schedules, uploads, revisions, file-reference changes, expected public
result, and every CRDT group across every addressed field.

The current implementation already has the outer shape:

1. the local store keeps a mutation-level `PushEnvelope` and separately referenced exact CRDT and
   revision bytes;
2. hosted `replayWrite` stages a short-lived request-bound envelope;
3. the replicated application mutation consumes it and runs the real handler under deterministic
   time and entropy; and
4. component `commit` validates and publishes captured application effects, CRDT effects, and one
   terminal mutation settlement in one Convex transaction.

`replayWrite` is context-free transport staging. It may authenticate the remote invocation, enforce
raw framing and aggregate declared limits, compute the full fingerprint, classify the exact cached
outer attempt, and store request-bound bytes. It may not read field state, group settlements,
restore origins, actor bindings, or application authorization, and it may not decide a group
outcome. It may validate context-free canonical framing, aggregate limits, and member uniqueness.
Sensitive checks occur member by member only after application code reaches that
member's official CRDT apply and before that member enters the speculative overlay. Reaching an
apply authorized for one field is not authority for sibling fields. Final component commit requires
every carried member to have been consumed in canonical official order and rechecks the complete
bundle before atomic publication.

The captures are real transactional effects, not a serializable plan. A missing-context,
missing-contributor, or other nonterminal causal admission failure must therefore escape the
**outer** push as a private structured
abort. If the outer mutation caught the signal and returned normally, its replay header, staged CRDT
rows, revision staging, blobs, and chunks would commit even though the child application transaction
rolled back. Repeated attempts would accumulate ephemeral hosted state until the current broken
expiry sweep caught up.

The driver interprets this specific transport abort as nonterminal. It is outside public results,
settlement hashes, `EMBEDDED_ERROR_CODES`, and the handle verdict rules. Every outer attempt mints a
fresh secret nonce and binds it to the full replay fingerprint. The adapter exposes only a sanitized
ordinary error to application code and poisons the capture. After handler completion the generated
wrapper rethrows the authenticated nonce-bearing private signal even if application code caught the
sanitized error and continued. Only the outer lexical catch may recognize it, and only after checking
the nonce and full fingerprint; the broad application-error classifier may not. A
missing-context or missing-contributor abort, once recognized, escapes the outer push entirely.
Terminal member handoff
may be caught only to write the one terminal outer settlement after child rollback. A matching
string, public code, client id, replay id, request id, or fingerprint without the fresh secret is not
provenance.

This nonce/error paragraph is a production design obligation, not a claim established by the
reference fixture. The fixture can distinguish named model branches and their expected zero-state
result, but it cannot prove nonce provenance, Convex error serialization, catch/continue poisoning,
or crash rollback.

The secret is per attempt and never enters application arguments, public results, durable settlement
hashes, logs, or reusable replay identity. It is also never the error delivered to application
catch/capture code. `requestId` and this attempt nonce are fresh; authored
`replayId`, mutation id, group ids, operation ids, actors, counters, and canonical bytes remain
stable across exact reoffer. The serializable shape and unforgeability of this signal remain gated on
a real Convex subtransaction test; prose cannot prove what survives error serialization.

## Admission order

The hosted order must be explicit because identity, epoch, malformed input, authorization, and
infrastructure failures have different dispositions.

### Context-free staging

Before the handler, `replayWrite` performs only bounded transport work independent of application and
field state:

1. authenticate the outer remote invocation;
2. enforce canonical bundle framing and aggregate raw/declared limits before semantic decoding or
   proportional allocation;
3. compute and bind the full replay fingerprint to the fresh attempt nonce;
4. classify only an exact cached outer settlement under the authenticated principal; and
5. stage request-bound transport bytes for the child mutation.

V1 is authenticated-only. Caller-supplied client identity never widens cached lookup. This design
does not invent an unauthenticated author namespace; doing so requires a later protocol version with
a server-minted capability and explicit revocation semantics.

### Handler-authorized member admission

Application code performs its ordinary current authorization before it invokes each official CRDT
apply. Context-free staging has already established member identities, aggregate limits, and a
deterministic official member order without reading field state. At each apply, before that
member mutates the speculative overlay, the wrapper:

1. requires the member to be the next admissible member in that canonical order;
2. lazily creates or verifies its immutable `(field lineage, actor) -> IdentityKeyV1` binding, resolving
   a ratified provisional alias transactionally when the field was inserted by this mutation;
3. looks it up by `(field lineage, group id)`, classifies exact fingerprint **and outer owner**, and
   rejects cross-outer transplantation before epoch;
4. requires the decoded `authorContextRoot` to be registered for this scope or derived by already
   admitted earlier official members on the identical lineage;
5. verifies every operation-referenced contributor is an admitted earlier official member or has
   a terminal-applied ledger row and sufficient canonical-tail or normalized-fact provenance;
6. only after identity lookup, inspects stored epoch, outcome, and exact restore-origin
   membership; and
7. validates the typed operation group against the authorized intent before installing its
   transaction-local delta.

This sequencing permits write -> read -> write: an admitted member is visible in the overlay, while
a later member remains unauthorized and absent until its own handler call. Any later failure aborts
the child transaction, so earlier speculative deltas and ordinary captured writes never publish.
If the handler omits, duplicates, reorders, or substitutes a carried member, final commit treats that
as an application rejection: all speculative actor/group/alias state rolls back and every member is
only an outer claim. It is not a new group code. Final commit repeats every sensitive check against
the same outer owner and Convex OCC read set, requires complete consumption, and publishes the bundle
atomically.

Epoch is never part of the primary group identity. An exact old-epoch retry still finds
its original row, and changed bytes under the same lineage-wide id remain `identityConflict` before
epoch classification. A newly authored member must name the active epoch. An applied group from an
older epoch remains a valid operation-reference contributor only when the current epoch's
restore origin or normalized causal state contains it; equality with the active epoch is not
required. An applied referenced contributor excluded from that origin is `dependencyExcluded`, a distinct closed group
disposition rather than `dependencyRejected` or `staleEpoch`. Membership is the registered point
predicate `settlement == applied && counter <= clock[actor]` in the active origin context. The sparse
actor-clock trie and settlement page tree provide bounded proofs; no implementation may substitute
epoch equality, frontier containment by assertion, or an unbounded traversal.

Two members of one bundle may not reuse one lineage-scoped group id. Equal bytes are a duplicate
member, not a second operation; different bytes are `identityConflict`. Hosted equality includes
the terminal row's outer owner: a member already terminal under that outer mutation is an exact
retry, while a different outer owner is `identityConflict` even when group bytes match.

If an author-context publication or operation-referenced contributor row is absent, the child aborts
before the affected member enters the overlay. The
lexical wrapper validates nonce and full fingerprint, then lets that private nonterminal abort escape
the outer push; all `replayWrite` staging, earlier speculative members, and ordinary captured writes
roll back. The transport discloses no dependency list or group status, so this seam cannot become an
arbitrary group-ledger query.

### Speculative overlay and final commit

Only after one member's sensitive admission succeeds may the hosted capture apply that member to its
transaction-local materialized overlay. A later read or intent in the same mutation then observes
earlier admitted same-mutation CRDT writes exactly as the local runtime did. This is required behavior
of the future pure TypeScript kernel; the current `WriteCapture.writeCrdt` does not provide it.

The handler runs current application authorization and captures its complete effect shape. An
application `ConvexError` is an authoritative refusal. A bare `Error`, crash, timeout, OCC
exhaustion, private transport abort, or unclassified failure is nonterminal: the whole outer push
publishes nothing and retains the exact local bundle under `law:doc-verdict`. Console output and
diagnostics may repeat, but no durable application effect publishes from an aborted attempt.

The final component commit rechecks outer identity, epoch, known author context, referenced contributors, witnesses,
and transaction-wide budgets before its first canonical CRDT/file write. Convex OCC makes a restore
or settlement race serialize to one consistent attempt.

Earlier official bundle members may derive roots used by later members; a later or cyclic root claim
cannot establish its own prerequisite and takes the nonterminal missing-context path with no group
identity. There is therefore no hosted `dependencyCycle` disposition. If an operation-referenced
contributor has a terminal rejected outcome, that member is `dependencyRejected`; if it is applied
but excluded from the authored context, the member is `dependencyExcluded`. A stale member is `staleEpoch`.
Any exact semantic decoder/validator failure not represented by another closed
group disposition settles as `invalidGroup`; its exact typed failure is reported only as a bounded,
nonpersisted `cause`. Only ratified deterministic input/work meters may produce terminal
`limitExceeded`; OCC exhaustion, timeout, remaining dynamic transaction headroom, and other
infrastructure failures publish no settlement and retain the exact local bundle.

## Terminal group ledger and outer failures

Every terminally admitted group has one compact hosted row. Identity and dependency-outcome point
checks do not load a canonical body; first admission validates the bounded request group against
the normalized fact ranges and settlement skeleton for its authored cut. Exact retry does not
repeat semantic validation. A logical row contains:

```text
field lineage and fixed-width group id (primary identity)
stored epoch
actor ownership
canonical byte length and versioned digest
applied | rejected outcome and closed group rejection code
immutable `OuterOwnerV1`
```

The identity layout and length-plus-SHA-256 equality are ratified in
[`IDENTITY.md`](./IDENTITY.md). Hosted source bodies are never durable canonical state. Admission
receives them from the local outbox, validates and normalizes them inside the outer transaction,
and commits only the compact settlement plus capsule. The ratified fingerprint is sufficient for
exact retry classification. Rejected groups use their settlement and deterministic no-delta
capsule. The local outbox removes its exact bytes only in the crash-complete terminal receipt
transition, so neither an ambiguous response nor hosted rollback can erase the last retryable copy.

The complete application bundle—not an isolated group—is the atomic publication unit. Terminal group
rows, the outer mutation settlement, and all application/CRDT effects commit atomically. A terminal
member failure cannot return normally from the child application mutation,
because that would also commit the handler's effects. The official component-commit catch instead
validates a trusted bounded member-disposition payload and aborts the child. The outer push invokes
an extended failure commit that inserts the terminal group rows and outer settlement after the child
effects have rolled back.

Only handler-reached, authorized, identity-admitted members establish actor or new group rows. An
actor-owner conflict or conflict with an existing group is outer-only and mutates neither primary
row. On terminal CRDT semantic failure, prior newly admitted members receive durable
`bundleRejected`, and the newly admitted failing member receives its exact closed group code. An
exact existing applied member remains applied when a sibling fails; that execution's
`bundleRejected` claim is outer-only. An exact existing rejected member reproduces its row and code
without rewriting it. Later or otherwise unreached members remain outer claims only. Exact semantic
decoder failures map to `invalidGroup`; their typed cause is bounded and reported but not persisted.
A malformed member whose bounded identity prelude cannot be established creates no group row. A
nonterminal private abort publishes no outer, actor, group, alias, or application state.

An authoritative application `ConvexError` creates claims only for that outer attempt. It never
establishes hosted group identity and creates no field-ledger row. This prevents a revoked actor from
growing permanent field metadata merely by invoking mutations that current application authorization
refuses. The outer failure commit stores the complete bounded ordered member identity/fingerprint set
with the mutation settlement after the child rolls back. The same rule covers a refused provisional
insert, whose field lineage never became durable.

The honest local author permanently spends every claimed group counter even though the host did not
establish that group id. The full outer settlement is the whole-mutation idempotency record; no
permanent skeleton survives it. An exact retry reproduces only while that full settlement is
retained. On an authenticated terminal response, one local atomic transition installs the
materialized outcome or refusal plus a durable acknowledgement intent bound to the replay id and
exact full fingerprint, and removes the envelope from dispatchable and reoffer state. The intent
then retries authenticated hosted compare-deletion until the response distinguishes `deleted` or
proven `absent`; `fingerprintConflict` and owner/authentication conflict retain the intent and fail
closed. Only after `deleted` or proven `absent` does a local atomic transition remove the intent.
Removal is the irreversible idempotency horizon: a manually
replayed mutation is a new application execution whether ordinary-only or mixed. Exact applied group
rows enter it as admitted CRDT no-ops, exact rejected rows reproduce their stored code, and ordinary
effects plus unseen members execute again to produce a new full settlement. No old result or insert
allocation is reconstructed. Per-group rows remain and still classify exact owner/fingerprint reuse
or conflict independently of the deleted outer record. While a full settlement remains, the same
outer owner with a different full fingerprint is an outer replay conflict before handler execution.

The local store atomically installs that root/member refusal and makes every dependent outbox bundle
nondispatchable. It then classifies descendants in bounded durable outbox order, one transaction/page
at a time; an arbitrarily long transitive chain is never walked as one closure. The existing
`DocHandle` seam reports a retiring structural session through `discarded` before removal. No such
notification API is registered for the other primitives, so their refused authored state must remain
durable until that application-visible recovery/notification contract is designed. The store never
silently reauthors or re-derives a replacement. Only a new ordinary application mutation may create
new identities.

This deliberately makes application-refused group identity knowledge local to replicas that hold
the terminal outer settlement. The source invariant keeps other replicas from depending on those
unhosted groups. A later malicious reuse by the same principal is an authorization threat model
decision, not permission for the honest binding to reuse counters; server-wide detection would
require the permanent rejected-group claims this design excludes.

## Actor ownership

Actor ids are random identifiers, not authorization. A brand-new actor cannot become trusted merely
because its first bundle reached the server.

The selected direction is lazy binding on the first handler-authorized CRDT apply. That transaction
binds exactly `(field lineage, actor id)` immutably to `IdentityKeyV1` before speculative
application. A preexisting binding must name the same identity. No hosted authoring-session value
exists. Exclusive writer and full-state actor recovery are local-store invariants; copying one actor
between concurrent writers under the same identity is not claimed host-detectable and must still
converge or refuse through causal/group identity rules. The binding grants no lasting application
write authority; every mutation still runs current handler authorization.

The immutable historical binding is distinct from an expiring active-writer lease. Lease expiry may
release active quotas but never permits reassignment or changes exact retry classification. V1 has
no semantic actor/session retirement and no destructive active-epoch collapse. Actor bindings and
terminal group identities are the irreducible linear ledger for a retained lineage; their growth is
an accepted v1 storage cost, not an unresolved maintenance promise. Only explicit detached-field or
superseded-epoch removal may delete the registered scope while retaining its tombstone. Actor
metadata is not a pending group or maintenance queue.

The ratified fixed-width identity must replace the current evicting `clients.peerId/peerIds`
mechanism before sensitive admission or terminal group-row writes are authorized. An active-writer
lease may expire; an immutable historical actor binding may not.

### Same-mutation inserts

A collaborative field on a row inserted by the same mutation has no final hosted row identity when
the client authors its group. `WriteCapture` calls the real `ctx.db.insert` inside the child
transaction; component commit does not defer that insert. The retained `pf1_` alias exists because
client authoring precedes the deployment-specific hosted id. The hosted lineage key is an explicit
sum of final-addressed lineage or retained alias. Group and actor ledgers keep that immutable key;
successful provisional commit installs only the immutable alias-to-field mapping and never promotes
the ledgers. A prior alias-keyed terminal invalid group can coexist with the later mapping. Mapping
races serialize or roll back, and application refusal creates neither mapping nor field/group/actor
row. Coexistence requires that the later authorized transaction execute a matching insert whose
authenticated identity, mutation id, insertion ordinal, table, and field derive that same still-
unbound alias. A CRDT-only attempt cannot mint the first mapping.

The implementation must authenticate the alias inputs, begin at epoch zero, and permit only author
contexts and operation references on that same provisional/final lineage. It must prove when that lineage is established
strongly enough to own an actor binding and terminal group row. Application refusal
still creates only outer-attempt claims. An exact semantic failure with an established identity must
use `invalidGroup`; if neither candidate mapping can establish such an identity after row rollback,
that candidate is invalid rather than permission to invent a third outcome.

The first bounded page of current-field `crdt.remove` atomically marks removal and installs the
retired alias tombstone. A retained full outer settlement may reproduce first; otherwise current
authorization runs and tombstone precedence blocks both new and exact group admission. The result is
deterministic nonpersisted outer `staleEpoch` / `bundleRejected` claims and creates no new outer,
group, actor, field, or mapping row, so lost-response retry has zero growth. Later bounded pages
remove group/actor/causal rows and finally the field/mapping while one tombstone remains. The normal
identity-before-epoch rule is scoped to non-retired lineages.

Removing a superseded epoch keeps the lineage and alias identity. Custom structural state may be
removed only when the active restore state is self-contained without those superseded causal rows;
otherwise `crdt.remove` refuses.

## Local causal scheduler

The outbox is the readiness engine. A bounded eligible scan fills the in-flight window with causally
independent envelopes:

- an applied earlier bundle unblocks its dependent;
- a rejected earlier bundle atomically refuses dependants according to the registered outer/group
  disposition; the existing structural handle reports its own `discarded` session, while other
  primitive notification remains gated; and
- an unresolved authored-context prerequisite makes only its local descendants ineligible; an
  independent later envelope may still fill the window. This relation is derived from decoded roots
  and locally retained causal provenance, never from a wire dependency array.

Network submission order is not causal settlement, but it is sufficient for bounded speculative
pipelining. An envelope whose decoded authored context or referenced-contributor provenance is
produced by a local prerequisite becomes pipeline-eligible after every such prerequisite envelope
has been durably submitted earlier in local topological order; it need not wait one network RTT for
terminal receipt. A terminal-applied local receipt or pulled canonical/normalized context remains
immediately eligible. This includes same-actor `c + 1` after `c` has been submitted and cross-actor
operation-reference edges. The application cannot supply or widen this graph: it is derived from
canonical bodies, opaque roots, and retained local provenance.

The host keeps no waiting row. If the dependent arrives first, its absent context/reference indexed
read either OCC-retries against the prerequisite's concurrent insert or private-aborts the whole
outer transaction with zero identity, settlement, feed, or semantic writes. After one such abort the
local scheduler removes the child from in-flight and durably parks it until prerequisite progress
(a visible terminal response or installed pull/receipt), preventing retry spin. A lost predecessor
response leaves that child parked across crash/reopen until pull or exact retry proves progress. A
rejected prerequisite deterministically refuses its descendants; independent envelopes continue to
fill the bounded window. Submission, hosted settlement, and local receipt/retirement are three
distinct durable states and may be observed in different orders.

The exact bundle and any recovery marker remain durable across process death, replay-TTL expiry,
ambiguous network failure, and reopen. Missing external provenance remains nonterminal on every
attempt; a recovery marker is local retry bookkeeping, never a hosted verdict. A replacement is a
new application-authored mutation with new identities, never a changed fingerprint under the old
bundle. Only `requestId` and the secret attempt nonce are fresh. Authored `replayId`, mutation, actor,
group, operation, counter, and canonical byte identities remain stable. The driver needs a
private-abort branch before its current terminal `ConvexError` retirement path.

Remote groups enter the local causal repository only through a pull page that atomically publishes a
terminal-applied receipt plus either the canonical tail group or normalized facts and the settlement
skeleton sufficient to reconstruct its causal semantics. The future pull framing carries the compact
receipt with that source, avoiding a separate point lookup per pulled group; its bytes and decode work
still count against pull-wide meters. The authoring layer refuses a dependency whose provenance is
neither hosted-terminal nor an earlier member/local outbox bundle. This is an invariant, not an
escape hatch offered to application code.

The terminal ledger and its indexes are irreducible linear hosted growth for a retained v1 lineage.
Rejecting hosted nonterminal state removes a second waiting copy; it does not and must not claim to
erase that correctness lower bound.

## Transaction-wide bounds

Per-group maxima cannot be multiplied silently by the bundle size. The whole Convex transaction
shares limits with the handler, nested calls, witnesses, revisions, schedules, files, terminal
settlements, normalized CRDT facts, and an optional checkpoint fold.

The following codec/workload ceilings exist in `limits.json`, but they do not by themselves ratify
one hosted transaction budget. They are distinct from
`hosted/durability.json#fixtureLimits`, whose small values exist only to execute exact-boundary
branches:

| Input meter                            | V1 ceiling |
| -------------------------------------- | ---------: |
| Canonical CRDT bytes per bundle        |      1 MiB |
| Groups per bundle                      |        256 |
| Operations per bundle                  |      1,024 |
| Referenced ids per bundle              |     16,384 |
| Distinct field lineages per bundle     |         64 |
| Distinct containers touched per bundle |         64 |

The `16,384` referenced-id codec ceiling cannot authorize `16,384` hosted point reads. A production
adapter must derive a lower transaction access plan from the decoded operations and normalized
ranges, reserve room for application work, and separately bound concurrent I/O. The combined member,
reference, actor, and field reads need both an aggregate access meter and an outstanding-operation
bound measured against real Convex limits.

The per-group 64-container decoder limit is not a transaction limit: `256 × 64` container touches
cannot be admitted. The bundle meter counts distinct touched containers across every member and
refuses container 65 before speculative application. The value is ratified v1 protocol semantics;
the real raw bundle adapter and handler-reserved transaction budget must still execute its boundary.

The executable aggregate meter must additionally cover:

- total operations and decoded value/text/tree nodes;
- referenced identities and frozen observed retraction coverage work;
- actor ownership and group-ledger reads;
- pull provenance receipts, ledger/index retention, and pull result bytes;
- source causal rows/bytes read for validation;
- tree-cycle, sequence-anchor, and text-scalar work;
- normalized causal rows/bytes and terminal ledger rows written;
- ordinary document writes, schedules and argument bytes, uploads, revisions, files, and witnesses;
- the complete outer settlement document and result/after-image bytes; and
- deterministic decoding, hashing, topological sorting, and normalization CPU.

The application handler must run under transaction limits that reserve the kernel and terminal
settlement slice. Optional checkpoint folding is skipped when its reserved slice is unavailable.
Exact-boundary and one-over tests must use maximum-width identifiers and the cross-product of
application and CRDT work; no meter resets per group, field, nested call, or retry.

## Current limit bugs discovered by this research

These exist independently of the custom kernel and must not be copied.

- `MAX_VERIFY_EFFECTS` admits 8,191 effect references in memory. The current 1 MiB replay-row limit
  makes that exact count unpersistable, but a measured minimal valid shape fits roughly 6,284
  references—still above both 4,096 total index ranges and 1,000 concurrent I/O operations because
  hydration launches one indexed query per effect.
- `REPLAY_SWEEP_SLICE = 8` recursively deletes every child of each selected replay without a cursor.
  The unchecked maxima multiply to 90,112 deletions. A document-size-realizable construction still
  exceeds roughly 67,000 deletions across eight envelopes, so later replay writes can be poisoned
  even though each individual array has a finite cap.
- the replay header embeds arrays whose combined Convex size is not checked before insert, and the
  terminal `mutations.settlement` row can independently exceed the 1 MiB document limit.

Production transport metadata must be paged or capped by measured Convex size. Expiry must use a
document/byte-bounded cursor rather than recursively deleting a whole envelope, and concurrent I/O
must be bounded separately from total range reads.

## Required conformance contract

The manifest-listed TypeScript and Rust state-machine fixtures execute the language-neutral portions
of this contract. A production local-store and Convex adapter must preserve every item below at the
ratified protocol bounds and real transaction boundaries; fixture-scale proof is not deployment
evidence:

1. the local scheduler offers a dependent only after all locally produced causal prerequisites were
   durably submitted earlier in topological order, or after terminal/pulled provenance is installed;
2. a dependent that reaches the host first OCC-retries or private-aborts with zero hosted writes,
   parks after one abort, and resumes only after prerequisite progress; submission, settlement, and
   receipt order may differ without changing terminal state;
3. remote contributors become authorable only after pull atomically records an applied settlement
   plus a canonical-tail or normalized-fact context publication;
4. an absent author context or referenced contributor aborts the whole outer push, commits no ephemeral or canonical
   hosted row, enters no speculative overlay, and triggers one pull/reprocess recovery;
5. any durable recovery key survives reopen; repeated absence remains nonterminal and never settles,
   discards, or establishes group identity for the bundle;
6. a rejected operation-referenced contributor gives its child `dependencyRejected`, otherwise-valid siblings
   `bundleRejected`, and no application/group prefix;
7. an application `ConvexError`, including handler omission/reorder/mismatch, creates only outer
   member claims after every speculative group/actor/alias write rolls back; a CRDT semantic failure
   creates rows only for newly identity-admitted prior members and a newly admitted failing member;
   actor/existing-group conflicts stay outer-only and existing rows are never rewritten; a bare `Error`, crash,
   timeout, OCC failure, private abort, or unclassified error publishes nothing;
8. earlier official members derive roots atomically, while later/self-derived unknown roots private-abort with no prefix and cross-lineage operation references reject;
9. every exact semantic decoder failure not covered by another disposition settles as `invalidGroup`
   with only a bounded nonpersisted typed cause;
10. each member's identity/fingerprint/outer-owner lookup at its handler-authorized CRDT apply
    precedes epoch and that member's speculative delta, including duplicate, conflicting, and
    cross-outer retries;
11. restored-origin referenced contributors remain valid while changed member bytes still conflict lineage-wide;
12. an applied old-epoch referenced contributor excluded from the restore origin gives its child
    `dependencyExcluded`, otherwise-valid siblings `bundleRejected`, and no speculative or durable
    effect prefix;
13. restore affecting one field in a multi-field bundle gives members on that lineage
    `staleEpoch`, otherwise-valid siblings `bundleRejected`, and one outer rejection;
14. raw malformed bytes without an established identity create no ledger row, while established
    siblings cannot remain unresolved;
15. under the ratified provisional-lineage identity rule, application-refused insert-plus-CRDT
    bundles leave no hosted field-ledger row, while an exact semantic failure with an established
    identity settles `invalidGroup`; both paths preserve the chosen lineage and retry rules;
16. after that identity gate, insert→CRDT write→read→write observes one stable lineage and
    speculative state locally and hosted;
17. current removal's first page installs tombstone/removal state atomically; cached full settlement
    may reproduce first, while every uncached retry returns nonpersisted outer `staleEpoch` claims
    without outer/group/actor growth; bounded pages delete lineage rows and retain one tombstone, and
    later field reattachment never reuses the alias;
18. a lost terminal response is recovered from the cached outer settlement without rerunning
    effects;
19. replay TTL expiry and process reopen preserve stable authored `replayId` and every authored id
    while only `requestId` and attempt nonce change;
20. deterministic limit violations are terminal, while OCC/time/dynamic-headroom failures remain
    nonterminal; and
21. every aggregate meter's exact boundary and one-over prove no partial publication or unbounded
    I/O concurrency.

Generated schedules must vary bundle order, author-context availability, referenced-contributor outcome,
handler failure, network response loss, replay expiry, reopen, restore, and transaction-boundary
interruption.

## Cross-layer durability fixtures

The hosted-only transaction fixture cannot prove the handoff between a durable local outbox and the
outer settlement it eventually acknowledges. The consolidated manifest-listed
`hosted/durability.json` executes the language-neutral two-store state machine. Its local durable
state is exactly:

```text
Envelope {
  bundle, identityKey, expectedOuterOwner, replayId, fullFingerprint
}
TerminalOutcome = Applied { resultDigest } | Refused { code, refusalIds[] }
AcknowledgementIntent {
  bundle, identityKey, expectedOuterOwner, replayId, fullFingerprint
}
```

The local terminal transition is one transaction: install `TerminalOutcome`, install the exact
`AcknowledgementIntent`, and remove `Envelope` from dispatchable/reoffer state. Fault injection after
each apparent write must roll all three back together. The invariant is
`intent => outcome && !envelope`; envelope and intent are mutually exclusive.

The hosted compare-delete receives only a durable intent. The application wrapper derives current
`IdentityKeyV1` from `ctx.auth`; the component derives `OuterOwnerV1` from that identity and the
intent's `replayId`, compares it with `expectedOuterOwner`, and compares the exact full fingerprint.
The closed internal outcome is:

```text
deleted | absent | fingerprintConflict | ownerConflict | unauthenticated
```

Only exact `deleted` or exact-key `absent` permits the local intent-retirement transaction. Every
conflict, unauthenticated call, transport failure, malformed response, or mismatched batch item
retains the intent. A batch is keyed by the complete intent identity; positional responses and a
client-wide replay high-watermark are invalid.

Group and feed rows store no physical `outerSettlementId`. Their owner, fingerprint, outcome,
capsule, and member data remain self-contained after compare-delete removes the outer settlement.

The fixture matrix covers:

1. hosted commit followed by a lost terminal response and exact envelope retry;
2. rollback after each local terminal-transition write;
3. hosted deletion followed by a lost response, reopen, `absent`, and intent retirement;
4. rollback during local intent retirement;
5. fingerprint and authenticated-owner conflicts retaining both hosted settlement and local intent;
6. the identical lifecycle for an applied result and terminal refusal;
7. reordered batch results with one conflicting item; and
8. independent exactly-once counters for ordinary writes, schedules, uploads, insert allocation,
   result publication, and unseen CRDT groups.

The independently implemented subjects derive complete group fingerprints, identity, author-context roots,
and aggregate meters from canonical `CGRP/v1` bytes; strict decoding rejects supplied metrics,
containers, identity keys, and outer owners. This proves the design state machine, not Convex
subtransaction serialization or local database transactions.

The existing local receipt containing only replay/mutation/sequence identity and the existing
standalone high-watermark acknowledgement are expected to fail this fixture. They are migration
inputs, not the new contract.

The second section of the same consolidated fixture executes causal-root scheduling directly from
the root embedded in each canonical body. With one actor at hosted counter four, group five authored
against the known through-four root, and group six authored against the through-five root, it proves:

- local eligibility exposes five and, after five is durably submitted, exposes six without waiting
  for five's durable terminal receipt;
- forcing six first private-aborts as `missingContext`, creates no hosted row, and leaves its exact
  envelope parked rather than spinning;
- a hosted five commit with a lost response keeps six parked across reopen until exact retry or pull
  installs five's receipt;
- if transactions nevertheless serialize five before an already-raced six, hosted admission may
  apply both because correctness does not depend on the local optimization;
- a known authored component behind the host settles terminal `actorChainFork`, while an unknown
  ahead component remains nonterminal;
- exact settlement and identity conflict precede both causal-root and actor classification;
- earlier members of one canonical bundle may derive a root for later members, never the reverse;
  and
- a blocked same-actor descendant does not block an independent actor's envelope.

The same fixture repeats the rule across actors, so it is a causal-DAG optimization rather than a
special same-actor counter queue. Counter gaps still follow the stored preceding-context edge, not
`counter - 1`.
Receipt installation and envelope retirement are one local transaction and are faulted at both
apparent writes. Reopen preserves eligibility exactly in both independent subjects.

The old readable `transitions/delivery.json` subject stores hosted pending children and activation
edges. It remains useful only for the legacy merge oracle until this replacement executes; it earns
no production scheduling/admission credit and must not be extended as the new fixture.

## Production integration gate

The reference cases are in `manifest.json`; the state-machine design is no longer gated on another
model. Production remains blocked on these real-adapter and real-Convex obligations:

- keep `replayWrite` context-free and prove handler-authorized member-by-member admission before each
  speculative delta, canonical internal order, complete consumption, rollback of earlier deltas on a
  later failure, and a final whole-bundle recheck;
- prove a fresh secret attempt nonce plus full fingerprint across real Convex subtransaction error
  serialization; the adapter must sanitize the application-visible error and poison capture, the
  generated wrapper must rethrow after a user catch/continue, only the outer lexical catch may
  recognize it, application forgery must fail, and private abort must roll back the entire push;
- replace the current bare-error terminalization and prove the `ConvexError` verdict split through
  the wrapper, outer push, driver, and local settlement path;
- implement and prove the explicit final-addressed/retained-alias lineage sum, immutable alias-keyed
  group and actor ledgers, mapping race rollback, prior invalid alias group coexistence, speculative
  hosted read-after-write, application refusal rollback, and immutable final mapping;
- make the local in-flight window use a bounded authored-context-aware eligible scan and persist
  hosted-terminal provenance as canonical tail source or normalized facts plus settlement skeleton;
- prove whole-outer-push rollback against real Convex rows, schedules, uploads, revisions, files,
  staging rows, and blobs;
- implement the registered source provenance and local causal scheduling without turning missing provenance into a
  persisted group code, public status, or maintenance system;
- implement the registered authenticated internal abort below the handle as a non-verdict that application
  `ConvexError` cannot imitate or receive;
- implement the complete registered group rejection vocabulary, including `invalidGroup` with an exact bounded
  nonpersisted semantic cause, and its relationship to outer-attempt-only application refusal;
- implement each member's identity/fingerprint/outer-owner classification at its authorized apply
  and final commit, and prove a different outer conflicts only after hosted group identity exists;
- prove full-settlement acknowledgement/removal as an irreversible idempotency horizon: one local
  atomic terminal transition installs outcome/refusal and a fingerprint-bound acknowledgement
  intent while retiring the envelope from reoffer; authenticated hosted compare-deletion returns
  distinct `deleted`, `absent`, `fingerprintConflict`, `ownerConflict`, and nonterminal
  `unauthenticated` outcomes; crashes at every boundary preserve either
  an envelope plus hosted settlement or an intent without an envelope; ordinary-only and mixed manual replay as new execution, exact
  applied/rejected member reproduction, and retained per-group owner classification without a
  permanent outer skeleton;
- prove current removal's tombstone-first transaction, bounded crash/retry pages, zero-growth stale
  retry, and superseded custom-state refusal unless active restore state is self-contained;
- implement the fixture-proved sparse-clock plus settlement-tree restore-origin membership lookup
  over real Convex records;
- implement the fixture-proved binding status/change subscriptions and generic
  `refusal.get` / `refusal.list` / `refusal.remove` recovery contract without widening the existing
  `discarded` handle seam;
- replace the impossible current hydration, replay-row, settlement-row, and expiry bounds;
- implement and benchmark the ratified independent input, decoded-work, normalized-state, and
  application-transaction bounds, including the bundle-wide 64-distinct-container bound, against
  real Convex transaction metrics without silently changing the v1 limits;
  and
- preserve the ratified length-plus-SHA-256 equality and domain separation from `IDENTITY.md` in
  every local and hosted adapter.

Until then, the current Loro path remains active. The legacy descendant-activation and pending-group
cases remain executable behavior of the current test oracle, but they are superseded for the hosted
design and provide no production guidance. They may be removed or rewritten only when a normative
bundle replacement covers the same general CRDT semantics and the manifest changes deliberately.
