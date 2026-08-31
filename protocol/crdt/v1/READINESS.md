# Hosted readiness design rejection

> **Status: archival, rejected for implementation and conformance.** This document preserves the
> root-poisoning proof and the reasons a hosted waiting queue was rejected. It defines no v1 state,
> fixture, public API, internal table, error code, maintenance operation, or implementation task.
> Normative-looking queue requirements from the earlier draft are intentionally removed.

The accepted replacement design is
[`REPLAY-BUNDLE.md`](./REPLAY-BUNDLE.md): causally complete bundle admission. The local outbox orders
unacknowledged causal work, remote referenced contributors originate in terminal hosted pulls, and
Convex stores no missing-context group. An absent author context or referenced contributor is a
transport/store invariant fault with one recovery pass, not a CRDT waiting state.

## Root-poisoning proof

Let `R` be a valid group that has not reached the hosted field. Before `R` arrives, an actor sends
groups `P1 … Pn`, each depending on `R`. A hosted engine that accepts unknown-dependency groups
stores the `Pi` as pending.

If delivering `R` provisionally evaluates `R` and every pending descendant that becomes reachable,
their combined activation, decode, tree, or write work can exceed the delivery budget. Rejecting or
rolling back `R` then gives the preauthored descendants control over `R`'s disposition even though:

- `R` is valid independently of the `Pi`;
- none of the `Pi` are part of `R`'s authored atomic group;
- `R` did not observe or authorize the `Pi`; and
- rejection leaves every `Pi` unresolved because their named dependency can no longer apply.

The attack needs no oversized group. Bounded groups with enough fan-out, or fewer groups with high
aggregate structural work, are sufficient. Raising a per-delivery activation limit raises only the
attack cost. A field-wide pending count bounds storage but does not restore isolation: every admitted
descendant inside that count still participates in the root's verdict.

Therefore descendant work must never be part of the root's semantic admission budget. A transport
that admits a child before its missing parent needs a separate bounded readiness mechanism; a
transport that refuses missing-dependency children removes the poisoned graph entirely.

## Rejected hosted-queue direction

The first replacement attempted three hosted nonterminal states:

```text
waiting group -> ready group -> exact authorized reoffer -> terminal settlement
```

It proposed one indexed waiter edge per missing dependency, durable settlement events, bounded edge
cursors, iterative rejection propagation, and a private continuation bit on ordinary pushes. A
ready group would never apply under another caller; the original mutation would still need an exact
reauthorized reoffer.

That direction is rejected. It solved the narrow root-poisoning problem but not the actual atomic
unit or lifecycle of Embedded replication.

### The atomic unit is the application mutation

One replay can contain ordinary database writes, schedules, uploads, revisions, file-reference
changes, result validation, and several CRDT groups across several fields. Waiting, applying, or
rejecting one member independently would split the mutation.

Making the complete mutation a durable hosted waiting bundle does not solve authorization. The
server still cannot execute arbitrary application code later without the original caller, and every
reoffer must rerun current authorization. A lost caller leaves an unusable reservation forever.

### Waiting bytes have no safe expiry

Current request-bound replay rows, staged CRDT payloads, and revision blobs expire. A waiting bundle
could not reference them. It would need a new non-expiring owner for exact bytes or a ratified
cryptographic fingerprint assumption plus retained source bodies.

Automatic TTL, age, threshold, timer, scheduler, or background removal would violate the repository
maintenance laws and could destroy authored work. Explicit application retirement would create new
surface and policy. Without retirement, abandoned bundles permanently consume field and principal
quotas.

### A fingerprint reservation keeps the worst half

Retaining only identity, digest, dependency, and ownership rows still needs epoch cleanup,
waiter edges, rejection events, quotas, fairness, and current-authorized reoffer. It saves source
bytes but cannot recover without the client, so it combines the hosted queue's lifecycle costs with
client-owned availability.

### Graph safety becomes hosted maintenance

Accepting unknown dependencies requires all of:

- bounded cross-delivery cycle detection before any edge publishes;
- atomic edge creation versus dependency settlement;
- idempotent decrement and terminal event creation;
- separate cleanup cursors for a rejected child's remaining edges;
- durable fairness across fields and epochs;
- epoch-scoped quota release after restore;
- authenticated-principal rather than actor-only quotas; and
- an answer for which application-called pushes drain a quiet field.

These are transport-correctness structures, but they are still substantial persistent machinery.
They also require repository-law amendments because the current laws name compaction as the only
self-started internal operation and forbid a parallel request/status system.

### Convex bounds reject the naive shape

The draft allowed 256 groups with 64 dependencies each. The 16,384 dependency occurrences exceed
Convex's 4,096 index-range limit for naive point classification and a hosted-edge design's 16,000
document-write limit before the handler or terminal commit runs. Record-count bounds also fail to
bound waiting bytes, normalized causal expansion, index cost, or the one-second user-code budget.

Adding an aggregate dependency cap helps transaction size but does not resolve permanent quota
capture, current authorization, or mutation-level atomicity.

## Why causally complete admission is different

The accepted design does not improve or optimize the queue. It removes the hosted
nonterminal graph:

- an internal dependency resolves within the same field lineage and same atomic bundle;
- an earlier local dependency remains in the durable outbox and must settle before its child is
  dispatched;
- a remote dependency is authorable only after a pull installs its terminal applied provenance; and
- no public binding imports unhosted peer operations.

Consequently a valid root never drains descendant work, a child never occupies hosted quota before
its parent, and a lost local bundle leaves no server reservation. This is deliberately specific to
Convex as the replication transport rather than a generic peer-to-peer CRDT protocol.

## Historical tests that must not be added

Do not add corpus cases, reference subjects, Rust tests, or manifest entries for:

- `waiting` or `ready` hosted group states;
- waiter edges or dependency settlement events;
- continuation/drain cursors;
- automatic ready-group application;
- cross-delivery pending-graph cycles;
- queue fairness or rejection cleanup; or
- hosted pending quotas and retirement.

The useful adversarial properties moved to the bundle-admission tranche:

- descendants cannot poison a root because they are not admitted;
- author-context-aware local dispatch prevents same-actor or referenced-contributor races;
- absent contexts or referenced contributors abort the whole outer push without staging or handler execution;
- later/self-derived context roots and cross-lineage references reject atomically; and
- terminal referenced-contributor rejection settles the complete application bundle without publishing a
  sibling or ordinary-write prefix.

The manifest-listed durability and hosted-transaction fixtures execute those properties through
independent TypeScript and Rust reference subjects. Real local-store and Convex integration remains
gated by `REPLAY-BUNDLE.md`. This archival note must not be cited as an alternate implementation
contract.
