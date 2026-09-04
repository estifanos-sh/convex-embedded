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
> immutable `(field lineage, actor id) -> IdentityKey` binding. There is no hosted authoring-session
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
>   transplanted under unequal `OuterOwner` even with equal group bytes; hosted group equality is
>   `(field lineage, group id, fingerprint, OuterOwner)`, identity is classified before epoch,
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
  delivery-index entry proven dominated by a retained self-contained `FullFoldBase`; every base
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

## 9. The fold's removal budget is sub-critical

**Existing laws affected:** `law:fold-single-removal`, `law:compaction-internal`,
`law:physical-node-reclamation-not-fold`, `law:compact-not-public`, `law:maintenance-no-scheduler`.

The fold's *safety* predicates are sound and are not questioned here. Its *rate* is not, and the
shortfall is structural rather than a tuning constant.

**The read bound pins the fold period.** A hosted read selects base `B` and queries `(B, U]` with
`take(bound + 1)`; the extra row returns catch-up and no materialized result. So the feed tail after
`B` must stay at or under `bound`, and a fold — which is what advances `B` — must occur at least
once every `bound` pushes. Write that period `F`, with `F <= bound`.

**The accounting over one period, for one field.** Each outer mutation touching the field writes
exactly one `crdtFeedEntries` row, so `F` pushes produce `F` feed rows. The one fold in that period
produces exactly one superseded checkpoint. Removable records produced: `F + 1`. Removal capacity
under `law:fold-single-removal`: one record per push, and choices cannot be combined, so `F`.

> Net growth is `+1` record per `F` pushes, with `F <= bound`. The deficit rate is therefore at
> least `1/bound` records per push and is strictly positive for every finite bound. Bounded reads
> and bounded representation storage are mutually exclusive under a one-record budget: folding often
> enough to keep reads materializable is precisely what guarantees the backlog grows.

**A multiplier on top of it.** A bundle admits up to 64 distinct lineage keys. A mutation touching
`k` fields writes `k` feed rows and may supersede `k` checkpoints, while the budget stays at one
record for the whole transaction. The deficit scales as roughly `k - 1` records per push — up to 63×
at the bundle maximum.

**A hole no per-push budget reaches.** Removal opportunities arrive only with future pushes to the
same field, while the garbage was produced by past ones. `law:compaction-internal` forbids running
outside a mutation the application called and `law:maintenance-no-scheduler` forbids a timer, so a
field whose write rate decays to zero — the ordinary life of a document — keeps its accumulated
backlog permanently, not merely asymptotically.

**What is load-bearing in the current law, and what is not.** Every per-category predicate is
load-bearing and must not move: a checkpoint removal skipped when a revision references it or its
blob is shared; a feed entry removable only once the dominating base resolves with no ahead members,
the same transaction has point-read that row, and every member settlement remains; a node removal
allowed only against a second copy verified in the same transaction; deterministic selection with no
application choice; and base publication atomic with deletion. None of those is weakened below.

The two clauses that carry no safety content are `at most one representation record` and
`It cannot combine choices`. Both exist to bound transaction work, and a budget proportional to the
push's own working set bounds it more tightly while preserving `law:compaction-internal`'s stated
justification verbatim — every removal still concerns a field the push already read and verified.

**Required implementation direction:**

> The fold's budget is one proved removal per touched lineage per category, not one per
> transaction. A mutation touching `k` lineages may perform at most `3k` removals, each
> independently satisfying its own existing predicate; the categories no longer exclude one another,
> because their proof obligations are disjoint and none of them reads a row the transaction has not
> already proved. Transaction work stays bounded: `k` is capped at 64 by the bundle frame, and every
> removal is a point delete against a row this transaction already point-read or verified.

That restores balance in both canonical categories — `k` feed rows produced against up to `k`
removed, and at most `k` superseded checkpoints against up to `k` removed — driving the deficit to
zero and making bounded reads and bounded storage simultaneously achievable.

**The cold-field hole needs a second call site, not a larger budget.** `law:compact-not-public`
forbids one, but its stated rationale is that compaction is internal work with one call site, which
describes the present design rather than arguing a safety property. A second entry point relaxes no
predicate above. The consistent shape already exists twice in the public surface: an explicit,
idempotent, paged, cron-composable command that Embedded never schedules for itself, exactly as
`crdt.remove` and `rev.remove` are. `law:no-removal-policy` stays intact under it, because the
application still decides when.

**What no budget change can reach.** `law:fold-single-removal` removes no causal effect, normalized
fact, settlement, payload, revision, or document row, and history pages retain every candidate. A
register written `N` times therefore stores `O(N)` candidates for the life of the lineage regardless
of compaction. That is canonical merge state, not representation, and it is the separate codec
decision the canvas review priced at canonical bytes — not a fold defect.


## 10. Explicit collection of dead CRDT state

**Existing laws affected:** `law:noun-crdt`, `law:crdt-v1-no-session-retirement`,
`law:causal-gc-private`, `law:removal-explicit-call`, `law:maintenance-vocabulary`,
`law:domain-verb-registry`, `law:crdt-binding-positions`, `law:crdt-group-rejections`,
`law:crdt-settlement-fingerprint`, `law:crdt-full-fold-base-codec`.

The design these amend is [`COLLECTION.md`](./COLLECTION.md). Two of them are wire-visible and
therefore pre-freeze: `retiredTarget`'s disposition byte, and the `law:crdt-binding-positions`
change, without which yield returns to zero.

## Amendment 1 — `law:noun-crdt`: the no-retirement-horizon sentence

**Current text** (`AGENTS.md:199–202`, inside the `crdt` bullet anchored `law:noun-crdt` at 203;
the bullet runs from line 184):

> `group.actor-scoped-visibility` is the registered semantic name for replicated visibility state
> whose authority and target are restricted to one actor session. V1 retains every such visibility
> fact for the field lineage; it has no retirement horizon after which an older group ceases to be
> a legal target. Call only device-local policy such as an application history stack `local`.

**Proposed replacement** (only the middle sentence changes; the surrounding bullet is unchanged):

> `group.actor-scoped-visibility` is the registered semantic name for replicated visibility state
> whose authority and target are restricted to one actor session. V1 retains every such visibility
> fact for the field lineage. Its one retirement horizon is the cut an explicit `crdt.collect`
> records: at or below a collected cut, visibility is permanently frozen and an older group ceases
> to be a legal target; above every collected cut, and on a field never collected, no horizon
> exists — time, write count, inactivity, and acknowledgement never create one. Call only
> device-local policy such as an application history stack `local`.

**Effect:** newly legal — a retirement horizon, but only the one an explicit application call
records; still forbidden — any implicit, automatic, or time-derived horizon.

**Registry:** no new anchor. The existing `noun-crdt` entry (`laws.ts:148`, `prose`, "A noun
definition.") survives unchanged — the sentence remains definitional.

**Flag — companion required.** `law:crdt-normalized-root-split` (`AGENTS.md:689–690`) states the
same fact a second time: "Visibility facts remain in merge state for the retained v1 lineage and
have no retirement horizon." Amending `law:noun-crdt` alone leaves the two laws contradicting each
other. The companion replacement, inside that law's passage:

> Visibility facts remain in merge state for the retained v1 lineage above every collected cut; at
> or below a collected cut they are frozen into the per-fact eligibility flags of the collected
> base and have no other retirement horizon.

This companion was on neither §18's nor §19's amendment list; it is required nonetheless.

---

## Amendment 2 — `law:crdt-v1-no-session-retirement`: the carve-out, the scoped fold clause, and the isolated actor clause

**Current text** (`AGENTS.md:438–449`, one paragraph, previous anchor `law:crdt-actor-session`
at 436):

> Version-one actors and replicas are never semantically retired. Handle close and active-writer
> lease expiry release only local concurrency; time, inactivity, acknowledgement, checkpoint
> publication, subscription loss, and replica eviction cannot prove that unseen authored work no
> longer exists. Immutable hosted actor bindings and terminal group identities therefore remain for
> the retained field lineage. A normalized fold may remove only representation bytes whose
> source-free future-suffix equivalence is proved; it must retain settlement membership,
> sparse-clock state, visibility facts, and every historical placement/scalar anchor needed by an
> older replica or stable position. Destructive active-epoch causal collapse is forbidden in v1.
> Superseded-epoch and detached-field removal remain explicit application-owned operations and
> retain the registered tombstones. <!-- law:crdt-v1-no-session-retirement -->

**Proposed replacement** — split into two paragraphs so the actor clause is isolated (per §18:
"actors stay never-retired", and per the instruction that this clause must be easy to revise if a
separate result changes it). The actor clause takes a **new anchor**; the rest keeps the original
anchor so every existing `law:crdt-v1-no-session-retirement` citation stays valid:

> Version-one actors and replicas are never semantically retired. Handle close and active-writer
> lease expiry release only local concurrency; time, inactivity, acknowledgement, checkpoint
> publication, subscription loss, and replica eviction cannot prove that unseen authored work no
> longer exists. Immutable hosted actor bindings therefore remain for the retained field lineage,
> and `crdt.collect` retires group targetability, never an actor: every clock leaf survives every
> collection. <!-- law:crdt-v1-actors-never-retired -->
>
> Terminal group identities likewise remain for the retained field lineage above the field's
> collected cut. A normalized fold may remove only representation bytes whose source-free
> future-suffix equivalence is proved; at or above the collected cut it must retain settlement
> membership, sparse-clock state, visibility facts, and every historical placement/scalar anchor
> needed by an older replica or stable position, while below that cut the collected base's
> published stubs, frozen eligibility flags, and per-actor `settledThrough` watermark stand in for
> them — except that an applied-but-unacknowledged settlement is retained wherever it sits.
> Destructive active-epoch causal collapse is forbidden in v1 except through the explicit
> `crdt.collect` call, which collapses only at or below the recorded cut of a retained revision the
> application named; no other path — fold, threshold, schedule, or heuristic — may collapse
> active-epoch causal state. Superseded-epoch and detached-field removal remain explicit
> application-owned operations and retain the registered tombstones.
> <!-- law:crdt-v1-no-session-retirement -->

**Effect:** newly legal — active-epoch causal collapse at or below an explicitly named revision's
cut; still forbidden — actor retirement, and collapse by any path other than the explicit call.

**Registry entry for the new anchor:**

```ts
{
  id: "crdt-v1-actors-never-retired",
  class: "unchecked",
  checks: [],
  reason:
    "Split from crdt-v1-no-session-retirement so the actor clause can be revised independently. No production fold or collection implementation exists to prove that every clock leaf survives every collection.",
},
```

The existing `crdt-v1-no-session-retirement` entry (`laws.ts:1089`) keeps its id; its `reason`
should be updated in the same change to say the law now names the one legal collapse path
(unimplemented) rather than closing retirement outright.

**Flag — the unacknowledged-settlement exception rests on §19's finding** ("an
applied-but-unacknowledged row cannot be collected"), which itself depends on the acknowledgement
machinery in `law:replay-member-phases`. The drafted clause states the constraint; where the
*acknowledged* predicate is checked (component-side, against the acknowledgement-intent horizon) is
implementation direction the owner has not yet placed in any law.

---

## Amendment 3 — `law:causal-gc-private`: amend, not strike

**Current text** (`AGENTS.md:1391`, one sentence, previous anchor `law:threshold-maintenance`
at 1390):

> True causal garbage collection is not part of the public surface. <!-- law:causal-gc-private -->

**Proposed replacement:**

> True causal garbage collection has exactly one public entry point, `crdt.collect`; no other
> surface performs it, and no automatic path exists. <!-- law:causal-gc-private -->

**Which and why: amend.** The sentence as written is falsified outright by the new call — §18's
primitive is a public call that collects causal state, so the law cannot stand. But striking it
would delete the part that is still doing work: this law is what forbids the in-push fold, a
`ctx` namespace, a devtools action, or a future convenience wrapper from quietly growing collection
powers, and what forbids a *second* collection surface with different semantics. The amended
sentence preserves exactly that prohibition while naming the one exception. Striking would also
orphan the existing registry entry and its `covers` pin ("exports its exact declaration surface",
`laws.ts:342`), which continues to hold the amended law's "no other surface" half.

**Effect:** newly legal — one named public collection entry point; still forbidden — every other
route to causal collection, automatic or manual.

**Registry:** no new anchor. Update the existing entry's `uncovered` text to note the pin now also
leaves the *semantics* of the one legal export unrefused, not just unenumerated namespaces.

---

## Amendment 4 — the fourth destructive call and the `collect` verb

Three existing laws change and two new law paragraphs are added.

### 4a. `law:removal-explicit-call`

**Current text** (`AGENTS.md:1385–1386`):

> Only an explicit application call may start `crdt.remove`, `rev.restore`, or `rev.remove`.
> <!-- law:removal-explicit-call -->

**Proposed replacement:**

> Only an explicit application call may start `crdt.remove`, `crdt.collect`, `rev.restore`, or
> `rev.remove`. <!-- law:removal-explicit-call -->

**Effect:** newly legal — nothing; the closed list of application-started destructive operations
grows to four, and `crdt.collect` inherits the explicit-call-only constraint from birth.

### 4b. `law:maintenance-vocabulary`

**Current text** (`AGENTS.md:1357`, anchor on the introducer line; the fenced block at 1359–1369
is its exhibit):

> The canonical public maintenance vocabulary is: <!-- law:maintenance-vocabulary -->
>
> ```text
> crdt.get
> crdt.list
> crdt.remove
>
> rev.create
> rev.get
> rev.list
> rev.restore
> rev.remove
> ```

**Proposed replacement** (introducer unchanged; exhibit gains one line):

> ```text
> crdt.get
> crdt.list
> crdt.remove
> crdt.collect
>
> rev.create
> rev.get
> rev.list
> rev.restore
> rev.remove
> ```

**Effect:** newly legal — `crdt.collect` is a canonical maintenance operation under the existing
`crdt` namespace (no new namespace, satisfying `law:namespace-grammar`).

**Registry:** no new anchor for either 4a or 4b. The `maintenance-vocabulary` entry's `uncovered`
line and the `removal-explicit-call` entry's `reason` (`laws.ts:276, 318`) should each be extended
to name `crdt.collect` among the operations no gate lane can call.

### 4c. `law:domain-verb-registry` and the verb registration

**Current text** (`AGENTS.md:133–136`, previous anchor `law:compact-not-public` at 131):

> Add a new domain verb here before exposing it. `squash` is not a synonym for revision removal.
> `checkpoint`, `payload`, `blob`, and similar representation terms do not become public operations
> merely because the implementation uses them. <!-- law:domain-verb-registry -->

This law's own text needs no change — it is the rule that *requires* the registration below. The
registration is a new bullet placed beside `restore` (after `law:restore-semantics`,
`AGENTS.md:127–128`, and before `law:compact-not-public`), with a **new anchor**:

> - `collect`: permanently remove one CRDT field's causal state at or below one retained revision's
>   recorded cut, freezing visibility there and reporting what was discarded. It is destructive by
>   explicit request; it is not entity `remove`, storage `delete`, revision removal, or internal
>   compaction, and it never runs implicitly. Inside code operating on Convex query primitives,
>   `collect` keeps its Convex-native meaning per `law:convex-native-vocabulary`.
>   <!-- law:collect-semantics -->

The final sentence is required, not decorative: `law:convex-native-vocabulary` (`AGENTS.md:180`)
already lists `collect` as Convex query terminology, so the registration must state that the two
vocabularies coexist across the boundary `law:native-spellings` draws, or the lexicon carries a
homonym with no rule for reading it.

**Registry entry:**

```ts
{
  id: "collect-semantics",
  class: "unchecked",
  checks: [],
  reason:
    "No production crdt.collect exists; the verb's registered meaning, and its coexistence with Convex-native .collect(), are held by review alone until the maintenance operation is implemented.",
},
```

### 4d. The `crdt.collect` contract — two new law paragraphs

Placed in the maintenance section directly after `law:crdt-remove-epoch` (`AGENTS.md:1371–1374`),
so the destructive `crdt` operations sit together. Two paragraphs, two anchors, per
`law:anchor-coverage`.

**New text, paragraph one — the call:**

> `crdt.collect` takes `{ table, rowId, field, revId, retain?, numItems? }` and returns
> `{ isDone, collected: { items, bytes }, discarded: { facts, bytes } }`. It collects exactly one
> field's causal state at or below the recorded cut of the retained revision `revId` names, and
> every page independently revalidates that the revision still exists and still pins that cut.
> Paging state is a durable component-owned cursor, never a client cursor, so the call is
> idempotent and composes with crons, `ctx.scheduler`, Workpool, and retries; each page self-bounds
> by transaction headroom, with `numItems` an optional ceiling rather than the sizing mechanism.
> `retain` lists position tokens whose anchor facts are pinned as ordinary surviving state before
> anything is removed. `crdt.get` and `crdt.list` report the field's referenced, collectable, and
> hidden-below-cut sizes and its pinned cuts, so the discard is visible before it happens.
> Collection removes and refuses; it never rewrites an operation's meaning, relocates content, or
> resolves a reference by guess. <!-- law:crdt-collect -->

**New text, paragraph two — the retirement rule:**

> Collecting through revision R permanently freezes, at the collected base's clock, the visibility
> of every group settled at or below R's recorded cut: anything hidden there can never be revealed
> again and is discarded, and anything visible there can never be undone. The freeze is taken at
> collection time, so visibility flips applied between R and the call are honoured, and the
> retirement predicate is exactly `counter <= cutClock[actor]` against the collected base's clock,
> computable with no settlement row. A later operation that targets or anchors into the frozen
> region settles the terminal `retiredTarget` disposition, while a retraction whose entire referent
> set lies below the cut is future-vacuous and settles `applied` with a `noEffect` record.
> <!-- law:crdt-collect-retirement -->

**Effect:** newly legal — the call itself, its freeze, and its refusal; still forbidden — any
collection outcome the application cannot see coming (`discarded` and the pre-call reads are
mandatory, per `law:doc-discarded`'s principle) and any guessed resolution.

**Registry entries:**

```ts
{
  id: "crdt-collect",
  class: "unchecked",
  checks: [],
  reason:
    "The call is design only. No component implements the durable cursor, per-page revalidation, headroom bounding, retain pinning, or discarded reporting, so nothing refuses a violation.",
},
{
  id: "crdt-collect-retirement",
  class: "unchecked",
  checks: [],
  reason:
    "The freeze predicate, retiredTarget settlement, and vacuous-retraction noEffect path are executed only by research models under protocol/crdt/v1/research; no gate lane or production admission boundary holds them.",
},
```

**Flag — the `noEffect` sentence has its own pre-freeze dependency.** §16 records that
`CHECKPOINT.md:335` restricts `noEffect` emitters to `countAdd(0)` and empty-coverage retractions;
a redundant delete of observed content has non-empty coverage, so the emitter registry in
`CHECKPOINT.md` (and its reflection in `law:crdt-normalized-capsule-codec`'s "narrowly registered
`noEffect` records") must be extended in the same change or paragraph two promises a settlement the
capsule codec refuses to encode.

**Flag — owner decisions in paragraph one.** Whether `retain` is bounded (a count or byte cap per
call) is unchosen; §19 gives no number. The `collected`/`discarded` field shapes are taken verbatim
from §17/§18 and are drafted as final.

---

## Amendment 5 — `law:crdt-binding-positions`: collection as a legal cause, rejecting `positionCollected`

**Current text** (the two affected sentences, `AGENTS.md:291–293`; the full passage runs 280–305):

> Malformed, cross-scope, unknown, physically unavailable, and wrong-parent tokens reject.
> Physical unavailability is corruption or explicit epoch/field removal, never active-epoch
> collection.

**Proposed replacement** (only these sentences change within the passage):

> Malformed, cross-scope, unknown, physically unavailable, collected, and wrong-parent tokens
> reject. Physical unavailability is corruption or explicit epoch/field removal. Explicit
> active-epoch collection is a distinct legal cause with its own closed rejection: a token whose
> anchor sits at or below the field's collected cut rejects as `positionCollected`, never resolves
> to a gap, boundary, or nearest survivor, and never reads as unknown or corrupt. The resolver is
> total and deterministic over resolved, `staleEpoch`, unknown, `positionCollected`, and unarrived.
> A token the application must keep valid across a collection is named in `crdt.collect`'s `retain`
> list, which pins its anchor fact as ordinary surviving state.

**Effect:** newly legal — active-epoch collection as a cause of physical unavailability; newly
forbidden — a collected token resolving anywhere (the §6/§12 relocate-to-boundary behaviour is
rejected law, per §16: "two individually deterministic boundary rules run against one authored
intent produce two different documents").

**Registry:** no new anchor — the passage keeps its single anchor. The existing entry
(`laws.ts:1012`) `reason` should be extended to name the untested `positionCollected` disposition.

**Load-bearing note (from §18):** this amendment is not cosmetic. Without it, unregistered external
position tokens force retention of the order skeleton of all history and yield returns to §16's
0.0%.

---

## Amendment 6 — `retiredTarget`: `law:crdt-group-rejections` and the wire disposition domain

### 6a. `law:crdt-group-rejections`

**Current text** (opening and the sentence that changes; the passage runs `AGENTS.md:1604–1618`):

> The closed terminal member-claim rejection union is `identityConflict`, `staleEpoch`,
> `limitExceeded`, `dependencyRejected`, `dependencyExcluded`, `invalidGroup`, and
> `bundleRejected`. `identityConflict` is an outer-only pre-admission result: it is never written
> to a newly durable group, capsule, or feed settlement. After handler authorization and identity
> admission, a newly durable rejected group uses exactly one of the remaining six codes.

**Proposed replacement** (the rest of the passage, from "Detailed diagnosis travels…" through the
anchor, is unchanged):

> The closed terminal member-claim rejection union is `identityConflict`, `staleEpoch`,
> `limitExceeded`, `dependencyRejected`, `dependencyExcluded`, `invalidGroup`, `bundleRejected`,
> and `retiredTarget`. `identityConflict` is an outer-only pre-admission result: it is never
> written to a newly durable group, capsule, or feed settlement. After handler authorization and
> identity admission, a newly durable rejected group uses exactly one of the remaining seven codes.
> `retiredTarget` is the disposition for a well-formed, identity-admitted group that targets or
> anchors into a region frozen by a collected cut; it is not `staleEpoch` (the epoch matches), not
> `invalidGroup` (the group is well-formed; the dependency is on state), and not a dependency code
> (the target was applied).

**Effect:** newly legal — an eighth terminal disposition; the distinguishing sentence is required
because §18 established a post-retirement flip fits none of the six existing durable codes.

### 6b. The wire domain — and a correction to §18's citation

§18 says the new disposition "extends the closed disposition domain hashed into `EntryDigest`", and
the task brief attributes that domain to `law:crdt-full-fold-base-codec`. **That attribution is
wrong.** `EntryDigest` and the disposition byte enumeration belong to `law:crdt-feed-prefix`
(anchor `AGENTS.md:680`; the enumeration at 652–654). Reading back from the
`crdt-full-fold-base-codec` anchor at line 730 reaches only the retention/settlement-root prose
starting at line 713 — the disposition domain is not in it.

**Current text** (`AGENTS.md:652–654`, inside `law:crdt-feed-prefix`):

> A durable feed/settlement disposition is exactly `0 = applied`, `1 = staleEpoch`,
> `2 = limitExceeded`, `3 = dependencyRejected`, `4 = dependencyExcluded`, `5 = invalidGroup`, or
> `6 = bundleRejected`.

**Proposed replacement:**

> A durable feed/settlement disposition is exactly `0 = applied`, `1 = staleEpoch`,
> `2 = limitExceeded`, `3 = dependencyRejected`, `4 = dependencyExcluded`, `5 = invalidGroup`,
> `6 = bundleRejected`, or `7 = retiredTarget`.

**Effect:** the `disposition:u8` inside every `EntryDigest` member, every settlement page payload,
and every capsule delta gains one value. **This is wire-visible and therefore pre-freeze**: once
any published feed prefix, settlement root, or corpus hash is frozen, adding value `7` becomes a
codec-two change. This amendment and 6a must land together — a durable code the union does not
name, or a union member the wire cannot carry, each break the other law.

**Registry:** no new anchors. The `crdt-group-rejections` and `crdt-feed-prefix` entries
(`laws.ts:1313, 1145`) keep their ids; both `reason` texts should name the eighth code among what
no gate lane yet proves.

**Flag — knock-on:** `law:crdt-durability-reference` / the hosted reference corpus
(`law:crdt-native-component-corpus`) enumerate dispositions in executable fixtures; every fixture
that spells the closed set must be regenerated with the eighth value in the same change, or the
corpus certifies the old domain.

---

## Amendment 7 — `law:crdt-settlement-fingerprint`: exact-retry reproduction scoped to retained rows

**Current text** (the affected sentence, `AGENTS.md:504–507`; the passage runs 498–511):

> …an equal settled identity is classified before epoch and reproduces its stored applied or
> rejected disposition, so an exact old-epoch retry reproduces its settlement while only an unseen
> old-epoch group is `staleEpoch`.

**Proposed replacement:**

> …an equal settled identity is classified before epoch and reproduces its stored applied or
> rejected disposition for as long as its settlement row is retained. A settlement row is
> collectible only when it is below the field's collected cut, acknowledged, and pinned by no
> retained revision; each actor's clock leaf then carries `settledThrough`, the greatest counter
> carrying any terminal settlement, and every unsettled counter beneath it is a permanent gap. A
> retry at or below `settledThrough` whose row was collected is answered with a nonpersisted
> outer-only claim, on the retired-lineage tombstone precedent — it is never re-executed against
> current state and re-establishes no durable row. So an exact old-epoch retry reproduces its
> settlement while retained, and only an unseen old-epoch group above every `settledThrough`
> watermark is `staleEpoch`.

**Effect:** newly legal — collecting acknowledged, unpinned, below-cut settlement rows; newly
forbidden — the disposition flip §19 measured (a collected `limitExceeded` retry re-executing as
`applied`), which the watermark rule exists to prevent.

**Registry:** no new anchor; the existing entry (`laws.ts:1110`) `reason` extends to name the
watermark and the outer-only answer as unproved.

**Flag — owner decision: the code the nonpersisted claim carries.** §19 fixes that the answer is a
nonpersisted outer-only claim but not which member-claim code it reports. The candidates are
`retiredTarget` (consistent — the group's counter is inside a retired region) or reproducing the
tombstone precedent's `staleEpoch`/`bundleRejected` pairing from `law:crdt-remove-hosted-lineage`.
This draft deliberately does not choose; the sentence above is written so either code slots in
without restructuring.

**Flag — this amendment cannot land alone.** `settledThrough` rides the clock leaf, and
`law:crdt-receipt-clock-transition` (`AGENTS.md:885`) fixes the physical leaf as exactly
`actor[16] || counter:u64_be || height:u64_be`, with the 4,096-actor fixture's node counts and hash
bounds derived from that width. Adding 8 bytes per leaf is a clock-node grammar change that amends
that law and regenerates its durability fixture — wire-visible through every `NodeRef(clockRoot)`,
therefore pre-freeze. Relatedly, §19's observation that today's sealed-gap rule "writes a durable
`invalidGroup` row per ghost arrival" means the below-watermark nonpersisted answer also narrows
the durable-row behaviour currently implied by `law:crdt-frontier-heads`' sealed-gap clause; that
law's text survives as written (it names the classification, not the row), but its registry
`reason` should record the changed persistence.

---

## Amendment 8 — `law:crdt-full-fold-base-codec` (and `law:crdt-full-fold-base-shape`): the collected base is distinguishable

All three review passes require the collected cut recorded (§16: "§14.H3 is dead three times
over"), and §18's retirement predicate is "the collected base's clock" — so a reader must be able
to tell a collected base from an ordinary confirmed checkpoint, and recover the cut from it, from
the base alone.

### 8a. `law:crdt-full-fold-base-shape`

**Current text** (the affected sentences, `AGENTS.md:705–706`; the passage runs 702–711):

> Epoch retention is the one schema root's `rootKind` and an optional restore origin. A restore
> origin commits to the revision id and the captured source base's epoch, feed cut/count/digest,
> context and clock witness, merge-state roots, settlement root, retention root, and semantic root.

**Proposed replacement:**

> Epoch retention is the one schema root's `rootKind`, an optional restore origin, and an optional
> collection origin. A restore origin commits to the revision id and the captured source base's
> epoch, feed cut/count/digest, context and clock witness, merge-state roots, settlement root,
> retention root, and semantic root. A collection origin commits to the collecting revision id and
> the collected cut's context digest, clock witness, and derived maximum height, so a collected
> base is distinguishable from an ordinary confirmed checkpoint by its retention root alone and the
> retirement predicate resolves from the base with no other record.

### 8b. `law:crdt-full-fold-base-codec`

**Current text** (the affected opening sentence, `AGENTS.md:713–714`, and the exhibit at 732–746;
the passage runs 713–730):

> Every custom field has exactly one reserved root address (`00`), so the retention input is only
> its `rootKind:u8`.

> ```text
> RetentionRoot = SHA256(
>   UTF8("convex-crdt/epoch-retention/v1\0") || CausalScope || rootKind:u8 ||
>   restoreTag:u8 || RestoreOriginBytes?
> )
> ```

**Proposed replacement** (opening sentence, plus a `CollectedCutBytes` definition beside the
existing `RestoreOriginBytes` one at 715–720, plus the exhibit; `SemanticRoot` is unchanged — it
already folds `RetentionRoot[32]`, which is what makes this the minimal distinguishing slot):

> Every custom field has exactly one reserved root address (`00`), so the retention input is its
> `rootKind:u8` plus the optional restore and collection origins. […] Let `CollectedCutBytes` be
> the collecting revision id as `byteLength:u16_be || UTF8(revId)`, then the cut context digest
> `[32]`, the cut clock `NodeRef`, and the cut's derived maximum height `u64_be`, in that order.

> ```text
> RetentionRoot = SHA256(
>   UTF8("convex-crdt/epoch-retention/v1\0") || CausalScope || rootKind:u8 ||
>   restoreTag:u8 || RestoreOriginBytes? ||
>   collectedTag:u8 || CollectedCutBytes?
> )
> ```

with `collectedTag:u8` exactly `0 = never collected` or `1 = collected`, and `CollectedCutBytes`
present exactly when the tag is `1`. A later collection through a higher cut replaces the
collection origin; the tag never returns to zero within an epoch.

**Effect:** newly legal — a base that records its collected cut in its retention root; newly
forbidden — publishing a collected base an ordinary reader cannot distinguish from a confirmed
checkpoint, which is what made §14.H3 fail at admission (collected-versus-unarrived would be
undecidable).

**Registry:** no new anchors; the `crdt-full-fold-base-codec` and `crdt-full-fold-base-shape`
entries (`laws.ts:1166, 1159`) keep their ids, with `reason` texts extended to name the collection
origin as unencoded by the vectors.

**Flags — this amendment's knock-ons, none of which it can avoid:**

- **Every corpus hash re-derives.** `RetentionRoot`'s preimage changes for every base ever encoded,
  collected or not (the mandatory `collectedTag` byte), so every `SemanticRoot`, every fixture in
  `protocol/crdt/v1/hosted/`, and both independent subjects regenerate. Legal only pre-freeze; this
  is the deadline §18 names.
- **`law:crdt-native-schema-v1`** (`AGENTS.md:578`) fixes `crdtCheckpoints.baseKind` as exactly
  `genesis | confirmed | restored`. A collected base either adds a fourth `collected` value or is
  stored as `confirmed` with the retention root carrying the distinction. This draft recommends the
  fourth value (the schema column exists to make bases discoverable without decoding roots), but
  the choice — and the 15-table/26-index contract hash it changes — is the owner's.
- **The boundary-stub payload is unregistered.** §16's collected base carries T5 boundary stubs
  (`anchor || head PriorityKey[33] || rank`) in merge state, and
  `law:crdt-family-payloads-v1` (`AGENTS.md:1089`) is a closed payload registry. Registering the
  stub record is a required companion amendment this document does not draft, because the stub
  grammar is still research-stage (`placement.research.test.ts`), not a settled codec.
- **Publication verification is unplaced.** §16 requires the collected base "verified
  future-suffix-equivalent against the origin base it names, once, at publication". Which law owns
  that obligation (the fold-base laws, `law:crdt-collect`, or a new one) is an owner decision; no
  existing law states it and this draft does not smuggle it into any of the eight.

---

## Consolidated list of owner decisions this draft cannot make

1. **Amendment 7:** the member-claim code carried by the below-`settledThrough` nonpersisted answer.
2. **Amendment 8:** `baseKind` gains `collected` versus reusing `confirmed`; and the exact
   `CollectedCutBytes` composition (this draft includes revision id, cut context digest, clock
   witness, and maximum height — whether the per-actor `settledThrough` watermark is additionally
   committed here or lives only in the clock leaves is undecided).
3. **Amendment 4:** whether `retain` is bounded per call, and by what.
4. **Companions outside the eight:** the `noEffect` emitter extension in `CHECKPOINT.md` /
   `law:crdt-normalized-capsule-codec`; the boundary-stub payload registration in
   `law:crdt-family-payloads-v1`; the clock-leaf grammar change in
   `law:crdt-receipt-clock-transition`; the `law:crdt-normalized-root-split` no-retirement
   sentence (drafted under Amendment 1); the placement of collected-base publication verification;
   and PRIMITIVES.md's `group.visibility.assign` contract and history-policy section, which §18
   names and which are outside `AGENTS.md` and outside this document's scope.

## What every amendment leaves untouched, on purpose

`law:no-removal-policy`, `law:threshold-maintenance`, and `law:maintenance-no-scheduler` need no
carve-out: the call is explicit, unscheduled, and threshold-free, which is exactly the shape those
laws demand of a maintenance operation. `law:crdt-binding-recovery` is untouched — a `retiredTarget`
refusal flows into the existing refusal machinery (retained, inspectable, removable only by
explicit `refusal.remove`) with no new client concept, which is the property §2 of `COLLECTION.md`
identified as already built.
