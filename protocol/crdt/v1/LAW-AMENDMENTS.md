# Replay-bundle law rationale and implementation gates

> **Status: explanatory companion to registered law.** `AGENTS.md` is authoritative and now
> registers the identity, member-phase, settlement-horizon, private-abort, lineage, actor-binding,
> removal, and closed-code decisions summarized here. This file does not authorize production
> implementation or add normative corpus cases. [`READINESS.md`](./READINESS.md) remains an archival
> rejection of hosted waiting queues.

The registered law summarized below is deliberately narrow. It governs only replay-bundle transport and the
local durable outbox. It does not add a public editor API, maintenance operation, status resource,
dependency query, or causal-collection policy.

## 1. Causally complete context and reference provenance

**Existing laws affected:** `law:noun-crdt`, `law:pull-commit`, `law:doc-reoffer`.

Those laws preserve causal state and exact authored identities, but do not say which causal sources
may become authorable input. Without a source rule, a binding could import an unhosted group and
offer a child whose author context or operation reference Convex has never admitted.

**Required implementation direction under the registered replay laws:**

> A CRDT group offered to Convex carries exactly one opaque `authorContextRoot`. That root must be
> registered for the exact field-lineage/epoch scope or derived from earlier official members of the
> same application-mutation bundle on that lineage. Every container, element, scalar, position,
> node, visibility target, or frozen contributor referenced by an operation must likewise be an
> earlier official member or a hosted terminal-applied group whose receipt and causal source were
> installed atomically in the local store by pull or terminal push settlement. That source is either
> its canonical tail group or normalized facts plus the settlement skeleton sufficient to
> reconstruct the authored view. Submission order, an in-flight request, a caller-supplied id, and
> locally materialized value equality are not provenance. Public bindings expose no import of
> unhosted causal groups. `CGRP/v1` carries no dependency array, residual heads, or caller-selected
> frontier.
>
> `replayWrite` is context-free transport staging and decides no field or group outcome. It may
> validate canonical framing, aggregate bounds, and member uniqueness without consulting field
> state. Each official CRDT apply then authorizes and admits only the member the application handler
> reached: before that member enters the speculative overlay, admission checks its immutable actor
> authority, hosted identity and outer owner, known-or-derived author context, operation-referenced
> contributors, exact epoch or restore-origin membership, and typed operation. An earlier official
> member may derive the root used by a later member in canonical member order; a later or cyclic root
> cannot establish its own prerequisite. Reaching one field's apply never authorizes a sibling.
> Final commit requires every carried member to have been consumed and repeats the complete bundle
> checks before atomic publication. An absent author context or operation-referenced contributor is
> a nonterminal transport invariant failure; it rolls back all staging and earlier speculative
> work, publishes no settlement or canonical row, and grants no permission to reuse an authored
> identity.

**Acceptance fixtures:**

- A remote group cannot become an author context or operation-reference contributor until one pull
  transaction installs its terminal-applied receipt plus canonical tail group or sufficient
  normalized facts and settlement skeleton.
- A same-bundle operation reference to another field lineage is rejected atomically.
- An absent author context or referenced contributor leaves every hosted table and speculative
  overlay unchanged even though application authorization may already have run.
- An applied old-epoch referenced contributor in the restore origin is accepted; one excluded from
  that origin rejects as `dependencyExcluded` before speculative overlay or durable effects.

The registered restore-origin membership predicate is exact: for a group already scoped by lineage,
`settlement == applied && counter <= clock[actor]` in the selected origin context. The sparse actor
clock and settlement page tree provide bounded point proofs, and the manifest-listed checkpoint and
hosted fixtures execute the predicate. Production adapters must still prove those same lookups over
their real Convex records; epoch equality or an asserted frontier is never a substitute.

## 2. Dependency-aware local dispatch

**Existing laws affected:** `law:doc-reoffer`, `law:doc-discarded`, `law:no-parallel-status`.

Exact reoffer does not by itself stop a bounded parallel push window from submitting a child while
its parent is merely in flight. The scheduler rule must be causal, not FIFO-by-network timing.

**Required local implementation direction under `law:doc-reoffer`:**

> The durable local outbox is the only readiness engine. A bundle may enter the push lane only when
> every authored-context prerequisite has a durable hosted-terminal receipt. An earlier local or
> in-flight bundle is not such a receipt. A terminal applied receipt publishes the derived context
> and unblocks local descendants; a terminal refusal makes descendants authored from that state
> permanently nondispatchable. Causally independent bundles may remain concurrently in flight. A
> bounded eligible scan derives this relation from decoded roots and local causal provenance, skips
> an ineligible child, and may fill the window from an independent later envelope. It never treats
> outbox position as a causal edge or relies on a wire dependency array. Network submission and
> response order never substitute for causal settlement.
>
> The exact envelope and authored identities remain durable across ambiguous failure, replay-envelope
> expiry, process death, and reopen. Reoffer changes only `requestId` and the secret attempt nonce; it
> never changes authored `replayId`, mutation, group, operation, actor, counter, or canonical bytes.

This is not a parallel status system: it is an internal eligibility predicate over the existing
outbox, so `law:no-parallel-status` remains unchanged.

**Acceptance fixtures:**

- Parent and child offered in both network orders never place the child in flight first.
- A lost parent response is recovered from its cached settlement before the child becomes eligible.
- Reopen preserves the exact blocked child and resumes only after installing the parent's terminal
  receipt.
- Two causally independent bundles still use the bounded parallel window.

## 3. Immutable actor authority and active-writer leases

**Existing laws affected:** `law:envelope-expiry`, `law:id-currency`.

An actor id is random protocol identity, not authentication. Existing client and id laws do not
authorize field-ledger reads or terminal group writes, and an expiring session must not make an old
actor claimable by another principal.

The current `MAX_CLIENT_PEERS` / `peerAssert` registry is not this authority: it is client-scoped,
not field-lineage/principal-scoped, and oldest-first eviction permits a peer to be admitted again.

**Registered law — `law:crdt-hosted-actor-binding`:**

> V1 admits CRDT authoring only for an authenticated principal unless a real server-minted field
> capability and its revocation contract are separately registered. On the first official
> handler-authorized CRDT apply, before speculative overlay, Embedded lazily creates or verifies the
> immutable `(field lineage, actor id) -> IdentityKeyV1` binding. There is no hosted authoring-session
> value. Caller-supplied
> client, field, row, actor, or hosted ids never establish that authority. The binding authorizes
> only protocol identity classification and terminal metadata for a handler-authorized bundle;
> every application mutation still runs current application authorization. Cached outer settlement
> lookup is scoped to the authenticated principal.

Exclusive writer and complete-state actor recovery are local-store invariants. Two concurrent
writers that copy one actor under the same authenticated identity are not claimed detectable by the
host; their work must still converge or refuse under the causal and group-identity rules.

**Existing-law interaction — `law:crdt-actor-session`, `law:envelope-expiry`:**

> The immutable historical actor binding is distinct from its active-writer lease. Closing a writer
> or transport-lease expiry may release active quotas, but it must not reassign the actor, alter
> terminal identity classification, or make an exact retained retry conflict with a new owner.
> Active leases are bounded per client, principal, and field. V1 deliberately retains a linear,
> packable historical actor and settlement ledger for the lifetime of the lineage; it has no
> collapsed-frontier or session-retirement transition. An active cap is not a historical-retention
> proof. Expiry of an active lease removes no canonical CRDT, terminal settlement, revision,
> document, or authored local envelope.

The separately ratified `law:crdt-provisional-lineage` selects a domain-separated `pf1_` alias. The
hosted lineage key is an explicit sum of final-addressed lineage or retained alias; actor and group
ledgers never promote between sum members. Successful commit installs only the immutable alias to
`crdtFields._id` mapping, so prior alias-keyed terminal invalid groups remain classifiable. Mapping
races serialize or roll back. A later mapping after an alias-keyed invalid group requires a matching
insert whose complete authenticated alias preimage derives that still-unbound alias; a CRDT-only
attempt cannot create the first mapping. This amendment still requires real Convex collision, rollback, retry,
read-after-write, and restore proofs. Refusal retains attempt claims only in the outer settlement and
creates no alias mapping, field, group, or actor row.

This uses the transport-lease exception already allowed by `law:envelope-expiry`; it does not create
automatic removal of application data.

**Acceptance fixtures:**

- A caller cannot use another principal's actor to probe a group ledger or write a terminal row.
- Rotating a client id does not rotate an authenticated principal's actor ownership.
- Lease expiry releases active quota but an exact old retry retains its original owner and outcome.
- A refused provisional insert creates neither a hosted field lineage nor an actor registration.

## 4. Verdicts and the private internal abort

**Existing laws amended:** `law:doc-verdict`, `law:doc-reoffer`.

`law:doc-verdict` currently describes terminal settlements and `ConvexError` as the complete verdict
set. Replay admission needs one authenticated internal abort that must cross nested transactional
boundaries without becoming an application refusal.

The current `buildPush` catch demonstrates the conflict: it catches every failure from the child
`ctx.runMutation`, maps an unclassified bare `Error` to `EMBEDDED_REJECTED`, and writes a terminal
failure settlement. Adoption must replace that fallback rather than layer the new rule after it.

**Registered narrowing within `law:doc-verdict`:**

> Exactly two **application-visible** things are verdicts on authored operations: a terminal mutation
> settlement, and an application or component `ConvexError` raised as its own authoritative answer.
> A bare `Error`, crashed or terminated handler, timeout, OCC exhaustion, dynamic transaction
> headroom failure, and unclassified failure are not verdicts. They publish no settlement, preserve
> the exact envelope and authored operations, report the existing nonterminal error state, and retry
> through the same authorized mutation.

**Registered direction — `law:replay-private-abort`:**

> The replay transport has one private structured child-signal channel with two disjoint variants.
> Missing author-context or referenced-contributor provenance is a non-verdict abort.
> Terminal-member handoff is not itself a public error;
> only the outer terminal commit it authorizes becomes a verdict. Each outer attempt mints a fresh
> secret nonce bound to the full replay fingerprint. The adapter exposes a sanitized ordinary error
> to application code and poisons capture. After handler completion the generated wrapper rethrows
> the authenticated private signal even if application code caught the sanitized error and
> continued. Only the outer lexical catch may recognize either variant after validating nonce and
> full fingerprint. The nonce never reaches application arguments, results, logs, settlements, or
> durable replay identity. A matching message, public code, client id, replay id, request id, or
> fingerprint without that nonce is not provenance. An application-thrown `ConvexError` remains
> authoritative and cannot imitate this channel.

The missing-context or missing-contributor abort must escape the outer push. Trusted
terminal-member handoff may be
caught only to publish the one terminal outer failure after child rollback. Catching a nonterminal
abort and returning normally would commit request-bound staging even though the child transaction
rolled back. The signal representation remains unratified until a real Convex test proves nonce
secrecy, application forgery refusal, nested rollback, and outer rollback across actual serialization.

Only `requestId` and the attempt nonce are fresh. Authored `replayId`, mutation id, actor, group,
operation, counter, and canonical bytes remain stable across exact reoffer.

**Acceptance fixtures:**

- An application `ConvexError` produces one terminal outer refusal and is not retried as ambiguous.
- A bare `Error`, crash, timeout, and simulated OCC failure publish nothing and exact-retry.
- A genuine internal abort rolls back replay headers, staged CRDT bytes, revision staging, files,
  schedules, ordinary rows, and client metadata.
- Application code throwing the same message or public-shaped data cannot enter the private branch.
- A private abort that reaches the handle fails the test; it must never discard authored work.

## 5. Missing hosted provenance remains nonterminal

**Existing laws reinforced:** `law:doc-verdict`, `law:doc-reoffer`.

**Registered consequence of `law:replay-private-abort` and `law:crdt-group-rejections`:**

> An absent author-context publication or operation-referenced contributor is a private nonterminal
> abort on every attempt. It publishes no
> settlement, outer claim, group row, actor binding, alias mapping, or application effect. A local
> driver may record bounded recovery bookkeeping and perform pull/reprocess before exact reoffer, but
> repeated absence does not invent a persisted group code or convert the attempt into application
> refusal. The unchanged envelope remains durable.

**Acceptance fixtures:**

- First and repeated missing-context or missing-contributor attempts leave every hosted table
  unchanged.
- Recovery bookkeeping survives reopen but is neither a hosted verdict nor a public group status.
- Installing valid provenance permits the unchanged envelope to proceed.

## 6. Terminal outer member claims and bounded local cascade

**Existing laws affected:** `law:doc-verdict`, `law:doc-reoffer`, `law:doc-discarded`.

A terminal application refusal must close every local member claim for that outer attempt without
establishing a hosted group identity or authorizing permanent field writes for a caller whom current
application authorization refused. It also cannot scan an unbounded dependent closure in one local
transaction.

**Registered laws — `law:replay-member-phases`, `law:replay-settlement-horizon`:**

> The complete application bundle, not an isolated group, is the atomic publication unit. A terminal
> outer mutation settlement carries the complete bounded canonical order of its member
> identity and fingerprint claims. An authoritative application `ConvexError` and any failed
> provisional insert claim those identities only for that outer attempt; they never establish hosted
> group identity and create no field-ledger row. The honest local author permanently spends their
> counters. An exact retry reproduces only while the full outer settlement remains. There is no
> permanent outer skeleton. Before explicit acknowledgement, one local atomic transition installs
> the terminal outcome and exact-fingerprint acknowledgement intent while permanently retiring the
> envelope from reoffer. Authenticated hosted compare-deletion distinguishes deleted, proven absent,
> and owner/fingerprint conflict; only the first two retire the local intent. Deletion is an irreversible whole-mutation
> idempotency horizon. A later manually reconstructed mutation is a new application execution,
> whether ordinary-only or mixed. Exact applied groups are admitted CRDT no-ops, exact rejected
> groups reproduce their stored code, and ordinary effects plus unseen groups execute again under
> current authorization and create a new full settlement. No old result or insert result is
> reconstructed. While a full settlement remains, the same owner with a different full fingerprint
> is an outer replay conflict before handler execution. Persistent group rows continue to classify
> only their own owner/fingerprint identity.
>
> On a handler-authorized terminal CRDT failure, only prior newly identity-admitted members and a
> newly identity-admitted failing member establish actor/group rows: prior members store
> `bundleRejected`, the failing member stores its exact code, and later/unreached members remain outer
> claims. Actor and existing-group conflicts are outer-only and mutate neither primary row. Existing
> applied members remain applied when a sibling fails; existing rejected members reproduce their row
> and code. An application `ConvexError`,
> including handler omission/reorder/mismatch, rolls back all speculative group/actor/alias state and
> leaves every claim outer-only. A nonterminal private abort publishes nothing.

**Required local implementation direction under `law:doc-discarded`:**

> Installing a terminal outer refusal atomically marks its root and members refused and makes every
> dependent outbox envelope nondispatchable. Descendants are then classified in bounded durable
> outbox order; no transaction walks an unbounded transitive closure. The existing `DocHandle` reports
> its retiring structural session through `discarded` under `law:doc-discarded`. No equivalent public
> notification contract currently exists for the other primitives, so their refused authored state
> remains durable until one is designed. Embedded never silently reauthors or re-derives a
> replacement. Only a new ordinary application mutation may mint replacement identities.

This cascade is terminal settlement handling, not an age-, byte-, timer-, or threshold-based removal
policy. It therefore does not widen `law:no-removal-policy`.

**Acceptance fixtures:**

- Application refusal consumes every bounded member in the cached settlement and creates no field
  group row, including for a provisional insert.
- A member semantic failure records its exact code, gives valid siblings `bundleRejected`, and rolls
  back every application effect.
- A long locally known causal-descendant chain becomes nondispatchable immediately but is reported
  in bounded pages across reopen.
- Every structural session removed through the existing handle is observed through `discarded`; no
  non-handle primitive is removed until its notification/recovery contract is registered.

## 7. Closed terminal group rejection vocabulary

**Existing laws amended:** `law:error-code-closed`, `law:error-code-registry`.

Those laws close application-visible error codes but do not register the smaller internal vocabulary
stored in terminal group rows. Group codes must not be widened into diagnoses or used as synonyms for
unrelated bundle failures.

**Registered direction — `law:crdt-group-rejections`:**

> A terminal member claim has exactly one closed rejection disposition. `identityConflict` is an
> outer-only claim classified before identity admission; it is never written to a newly durable
> group, capsule, or feed settlement. After handler authorization and identity admission, a newly
> durable rejected group uses exactly one of the six remaining dispositions below. Existing-group
> and actor conflicts, and failures before that boundary, remain outer member claims:
>
> - `identityConflict`: a lineage-scoped group id is reused with different canonical identity, or is
>   transplanted under unequal `OuterOwnerV1` even with equal group bytes; hosted group equality is
>   `(field lineage, group id, fingerprint, OuterOwnerV1)`, identity is classified before epoch,
>   and an existing terminal row is never overwritten.
> - `staleEpoch`: a previously unseen member was authored for an epoch that is no longer active.
>   An active lineage stores this as a terminal hosted group row. A provisional alias retired by
>   explicit `crdt.remove` instead stores only a bounded outer-attempt member claim and establishes
>   no hosted group identity; this exception prevents retries against a tombstone from recreating
>   removed state or growing an unbounded permanent group ledger.
> - `limitExceeded`: a ratified deterministic input or work meter is exceeded; timeout, OCC, and
>   dynamic remaining headroom are nonterminal instead.
> - `dependencyRejected`: an operation-referenced contributor has a terminal rejected outcome.
> - `dependencyExcluded`: an applied operation-referenced contributor from an older epoch is
>   outside the active restore origin or normalized causal state.
> - `invalidGroup`: an established identity fails an exact semantic decoder or validator rule not
>   represented by another disposition. The durable row stores only `invalidGroup`; the exact typed
>   semantic failure is reported as a bounded, nonpersisted `cause`.
> - `bundleRejected`: this otherwise-valid sibling could not commit because another member failed in
>   the same atomic application bundle.
>
> `dependencyRejected` never names an unknown or self-establishing context root, absence, stale
> epoch, excluded restore branch,
> application refusal, capacity failure, or sibling failure. `bundleRejected` never replaces the
> failing member's exact code. A raw protocol failure with no established group identity creates no
> terminal group disposition. There is no hosted `dependencyCycle`: the root-only production format
> cannot establish a later, self-derived, or cyclic prerequisite, so that case takes the private
> missing-context abort without establishing identity. The readable `CCRD` structural-cycle oracle
> remains a test-only `SemanticProtocolError`; it is not a production disposition. Group
> dispositions remain internal settlement vocabulary unless a separately registered public error
> explicitly maps one.

An application `ConvexError` is not a group rejection and establishes no hosted group row. Its
member list belongs only to the cached outer attempt.

**Acceptance fixtures:**

- Every durable disposition above has an exact retry fixture and a one-field/two-sibling atomicity
  fixture; outer-only `identityConflict` has its own no-new-row fixture.
- Identity conflict wins over stale epoch; contributor rejection wins only for a terminal rejected
  operation-reference contributor.
- Missing context or contributor provenance produces the private recovery path, not a terminal
  group code.
- Application refusal produces outer member claims only, not `dependencyRejected` or group rows.

## 8. No hosted pending graph or parallel status surface

**Existing laws reinforced:** `law:no-parallel-status`, `law:envelope-expiry`,
`law:compaction-internal`, `law:maintenance-no-scheduler`.

The current laws prohibit a public parallel status system, but do not explicitly prevent a private
hosted waiting graph from accumulating behind ordinary pushes.

**Required architecture under `law:no-parallel-status` and `law:envelope-expiry`:**

> Convex stores no missing-context or missing-contributor CRDT group, waiting or ready bundle,
> nonterminal identity
> reservation, waiter edge, readiness event, drain cursor, continuation, or dependency watch. It
> exposes no corresponding public or private polling/status API and schedules no readiness work.
> Hosted replay rows remain request-bound transport state only; an absent author context or
> referenced contributor aborts the outer
> transaction, so expiry never becomes ownership of pending causal work. Hosted causal state consists
> only of canonical applied state and terminal group or outer settlements.
>
> The durable local outbox may retain unresolved authored work, but it is not a hosted status resource
> and creates no application maintenance operation. Reoffer occurs only through the same application-
> called mutation.

**Acceptance fixtures:**

- Repeated missing-context or missing-contributor attempts create no hosted row, edge, event,
  cursor, token, or scheduled function.
- Surface and schema assertions find no waiting, watch, drain, cancel, or readiness API/table.
- Replay-envelope expiry removes only uncommitted request transport and never a local envelope,
  terminal settlement, canonical CRDT fact, revision, file, or document.

## Maintenance and removal compatibility

These amendments do not change `law:maintenance-vocabulary`, `law:no-removal-policy`,
`law:removal-explicit-call`, `law:maintenance-no-scheduler`, `law:threshold-maintenance`,
`law:causal-gc-private`, `law:compaction-internal`, or `law:fold-single-removal`:

- They add no public operation. `crdt.remove`, `rev.restore`, and `rev.remove` remain explicit
  application calls with their existing preconditions.
- Current-field removal is tombstone-first. Its first bounded page atomically marks removal and
  retires the alias; retained full outer settlement may reproduce first, then the tombstone blocks
  new and exact group admission. Uncached retries run current authorization, return deterministic
  nonpersisted `staleEpoch` / `bundleRejected` claims, and create no outer/group/actor rows. Later
  bounded pages delete lineage rows and finally field/mapping while one tombstone remains.
- Removing only a superseded epoch retains lineage identity. Custom structural state is removable
  only when active restore state is self-contained without the superseded causal rows; otherwise the
  operation refuses.
- Active-writer lease expiry is transport lease cleanup under `law:envelope-expiry`; it cannot remove
  immutable actor ownership needed for retry classification or any canonical application state.
- At the existing structural `DocHandle` seam, library-controlled local removal after terminal
  refusal is allowed only after `discarded` reports the authored session. Other primitives retain
  refused authored state until their own notification/recovery contract is registered. This is
  verdict handling, not automatic retention policy.
- No timer, cron, scheduler, byte threshold, write threshold, or background task dispatches causal
  work or removes application data.
- Nothing here authorizes terminal-ledger collection. The one-record push fold may remove one feed
  delivery-index entry proven dominated by a retained self-contained `FullFoldBaseV1`; every base
  root and separate member settlement remains, pull installs the greatest complete base before its
  tail, and the feed deletion is mutually exclusive with checkpoint or duplicate-node removal.
  Explicit detached-field or superseded-epoch
  removal stays governed by the registered maintenance laws; active-epoch causal GC, checkpoint
  widening, and removal beyond the single representation-record choice allowed by
  `law:fold-single-removal` remain forbidden. V1 deliberately has no session-retirement or
  collapsed-frontier transition and accepts the irreducible linear actor and settlement ledgers for
  a retained lineage.

## Implementation condition

The relevant semantics and closed group-code mapping are registered in `AGENTS.md`. The accepted
`REPLAY-BUNDLE.md` design is now exercised by the manifest-listed hosted transaction and durability
fixtures through independent TypeScript and Rust subjects. The current Loro path remains active and
production adoption stays blocked until the real local-store and Convex
rollback/removal/serialization/OCC cases above pass. The quarantined research model must not be
cited as that evidence.
