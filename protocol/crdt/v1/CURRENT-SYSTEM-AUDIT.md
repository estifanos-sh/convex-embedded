# Current CRDT path audit

> **Status: historical, non-normative.** This recorded the Loro/Wasm path as it was shipped. That
> path has since been removed — the vendored engine, the compactor crate and its three Wasm
> artifacts are deleted, and the hosted component reads through the TypeScript kernel. It is kept
> as a record of what the measurements below were taken against. It records the path and the
> direction visible in recent repository history. It changes no public API, durable token, protocol
> law, or production implementation gate.

## What is actually shipped

The hosted component statically includes three purpose-built Wasm artifacts. They are not three
complete copies of Loro, and dead-code elimination has already removed much of Loro's optional API.

| Artifact      |         Bytes | Selected for                                                                  |
| ------------- | ------------: | ----------------------------------------------------------------------------- |
| `scalar.wasm` |     1,270,125 | `text`, `count`, and `set`; every initializer; verification and materializing |
| `loro.wasm`   |     1,115,231 | Materializing structural `doc` fields                                         |
| `verify.wasm` |       406,978 | Verifying non-initial structural `doc` updates                                |
| **Total**     | **2,792,334** | Three statically reachable component assets                                   |

The public structural handle deliberately exposes the caller's real `loro-crdt` document because
editor bindings must share that exact runtime instance. The server artifacts do not expose Loro's
tree API, awareness, undo manager, subscriptions/events, JSONPath, or time-travel UI. The generic
causal document representation, import/export, materialization, and structural-update validation are
the expensive remaining parts.

The client runtime has a separate Wasm storage artifact. Replacing hosted validation with pure
TypeScript removes the three component artifacts; it does not by itself remove the browser storage
engine or prove that a new Rust client kernel is smaller.

## Current push and validation transaction

One pushed application mutation follows this path:

1. The outer public push authenticates the current caller, computes a full replay fingerprint and a
   logical mutation fingerprint, and calls component `replayWrite`.
2. `replayWrite` validates bounded envelope counts, writes the request-bound replay header, and
   stages exact CRDT payload rows and revision capture data. This is transport state, not admission.
3. The outer push invokes the application's generated replicated mutation as a Convex nested
   mutation. That wrapper consumes the staged replay, checks read witnesses, and executes the real
   application handler under the recorded time and random seed.
4. `WriteCapture`, `EffectCursor`, `ScheduleCapture`, `UploadCapture`, and `RevisionCapture` ensure
   the handler consumes exactly the authored intent and effect sequence. They compare the hosted
   result, inserts, schedules, uploads, revisions, after-images, and return hash with the device's
   recorded mutation. `WriteCapture` calls the real `ctx.db.insert` inside this child transaction;
   component commit does not defer the insert. A provisional CRDT lineage is needed because client
   authoring preceded the deployment-specific hosted id, not because the insert was postponed.
5. The generated wrapper calls component `commit`. The component rechecks mutation idempotency,
   witness state, field kind and active epoch, payload hash, effect identity, replay staging, and
   peer admission before publishing the captured ordinary and CRDT effects atomically.
6. For each new CRDT effect, `effectVerify` reads the highest ready checkpoint and every applied
   effect after its `throughCursor` for that one field and epoch. It imports those sources into the
   selected Wasm instance, then asks whether the candidate causal bytes exactly implement the
   application-authorized intent.
7. The append obtains a gap-free field cursor from the current log tail. The last effect for a field
   may export a replacement checkpoint when the tail/checkpoint cost formula says a fold pays for
   itself and the transaction retains enough write headroom.
8. The terminal mutation settlement stores the application result, inserted ids, schedules,
   uploads, revisions, CRDT effect identities/cursors, and authoritative row changes. Exact retries
   reproduce that settlement while it remains. Current acknowledgement cleanup deletes the full
   row, leaving no whole-mutation skeleton; any replacement design must specify that deletion as an
   irreversible idempotency horizon while preserving established per-group identity separately.

This validation is the security boundary that a custom kernel must preserve. The server does not
trust a client materialization or accept opaque bytes solely because their SHA-256 matches the
request. The expected optimization is to validate typed canonical operations directly and update
normalized facts, avoiding reconstruction of a generic Loro document.

## Properties already worth keeping

- Whole application mutation atomicity across ordinary rows, CRDT fields, revisions, files,
  schedules, and the cached result.
- Exact replay bytes and logical/full fingerprints, including lost-response recovery.
- Immutable field kind while causal state exists and generation changes on restore.
- Field-scoped checkpoint plus append tail, rather than one unbounded Convex document.
- Same-field serialization from reading the log tail, without a contended mutable cursor row.
- Checkpoint identity by `(epoch, throughCursor)` and bounded in-push folding.
- Independent local ids and hosted ids with explicit translation seams.
- Application intent verification rather than a raw public CRDT import escape hatch.

## Semantics the current path does not provide

The current scalar kinds are four isolated Loro layouts (`text`, `count`, `set`, and structural
`loro`). They do not provide the proposed kernel's first-class `register`, `map`, `sequence`, `tree`,
owned dynamic composition, atomic cross-container group, or `group.actor-scoped-visibility`
semantics.
Structural `doc` can express some of those shapes through generic Loro containers, but Embedded has
not registered their precise storage, restore, undo, or bounded-work contract.

The current hosted capture also does not speculatively apply a consumed CRDT update to its
transaction-local materialized overlay. A handler that performs CRDT write -> read -> write in one
mutation therefore needs an explicit proof in the replacement design.

## Current correctness and scale mismatches

These are findings, not reasons to weaken the replacement contract:

1. **Bare errors become verdicts.** The outer push catches every failure from the generated nested
   mutation. An unclassified `Error` becomes `EMBEDDED_REJECTED`, after which a component failure
   commit stores a terminal settlement. That contradicts the handle law's distinction between an
   authoritative `ConvexError` and a crash, timeout, terminated worker, or unknown infrastructure
   failure. The replacement must let nonverdict failures roll the outer transaction back and retain
   the exact local bundle.
2. **Peer admission is not durable ownership.** `peerAssert` keeps one primary peer plus at most 64
   recent peers on a client and evicts oldest-first. Re-admission is intentionally allowed. This is
   sufficient for the current self-authored-tail optimization, but it is not an immutable
   `(field lineage, actor) -> principal` authorization record and cannot authorize permanent group
   ledger reads or writes.
3. **Effects multiply full reconstruction.** A multi-effect bundle reimports checkpoint plus tail
   once per effect. Only the final effect for a field may fold, so batching reduces network calls but
   does not make validation incremental within `commit`.
4. **The count cap is above Convex query limits.** `MAX_VERIFY_EFFECTS` is 8,191. A measured minimal
   valid replay row can hold about 6,284 references, still above Convex's 4,096 index-range ceiling
   and 1,000 concurrent-I/O ceiling because staged hydration starts one indexed lookup per effect.
5. **Replay cleanup has an unchecked product.** `REPLAY_SWEEP_SLICE = 8` selects eight envelopes but
   recursively deletes each one's child records without a child cursor. Declared maxima multiply to
   90,112 deletes, and a document-size-realizable envelope set still exceeds roughly 67,000.
6. **Envelope and settlement size are not aggregate-metered.** Individual arrays and CRDT bytes are
   bounded, but the complete replay header and terminal `mutations.settlement` documents are not
   measured against Convex's 1 MiB document ceiling before insertion.
7. **Current dispatch is not dependency-aware.** The Rust remote driver fills a bounded in-flight
   window from durable envelopes without consulting CRDT dependency provenance. A custom kernel
   whose clients author optimistic descendants must withhold a dependent bundle until the earlier
   local bundle has a durable hosted-terminal receipt; submission order is not settlement order.
8. **The current settlement cache has a real deletion horizon.** Acknowledgement removes the full
   settlement row. There is no permanent per-replay owner skeleton, so documentation must not claim
   a deleted ordinary-only or mixed mutation can later reproduce its whole result instead of
   executing again. Persistent CRDT group rows can reproduce only their own member disposition.

9. **A cold pull open is dominated by per-field round trips, and this list was push-side only.**
   The eight findings above are all push-side. Measured against the workspace deployment on
   2026-09-03, a fresh replica opening one `documents:read { limit: 40 }` watch emitted its first
   page tick at **12,785 ms** — `rows=40, snap=1`, nothing before it. The cause is that CRDT history
   transfer is one hosted round trip per `(table, rowId, field, epoch, checkpointId, cursor)`, which
   is exactly `CrdtRequestKey` in `crates/remote/src/driver.rs`, and
   `MAX_CONCURRENT_HISTORY_REQUESTS` bounds the in-flight window at 8. A 40-row page of a table
   declaring two collaborative fields is 80 requests in ten sequential waves. It is latency, not
   server compute: `causalRead` does one `.unique()` on `crdtFields` and one bounded `.take()` on
   `crdtPayloads`. Re-measure before relying on the figure — the `disclosedCrdtRow` fix landed in the
   same window.

   **The replacement removes the round trips rather than making them faster, and the distinction is
   the whole point.** A hosted read captures its cut from three descending `take(1)` index queries
   plus one bounded `(B, U]` range — and, per the hosted-read section of `DESIGN.md`, it does so
   **in one query snapshot**. Forty rows with one collaborative field each is therefore forty
   independent read cuts but **one round trip**: roughly 160 index queries inside a single query
   function execution, not 40 network exchanges. A reader who assumes the bound is per round trip
   will conclude the new design has the old shape of problem, and it does not.

   What that trades, and it should be stated as a limit rather than discovered: the cost moves onto
   the transaction's index-range budget. At four index queries per field read, a single query
   transaction admits on the order of a thousand field reads before that budget binds — the same
   _shape_ of ceiling as `MAX_MATERIALIZE_FIELDS` and its 64-row consequence for a two-field table,
   but roughly an order of magnitude larger and, unlike the current one, paid in one round trip. No
   page-scoped or batched read form exists, and none is needed for this case; what would need one is
   a read whose fields span more rows than a single transaction's budget allows.

## Direction in the recent history

The changes from August 21 through August 31 converge on a stricter architecture rather than a
generic document wrapper:

- the causal CRDT/Wasm redesign made checkpoints and tails field-scoped and fixed verifier
  selection;
- ordered batches of distinct effects were added without abandoning whole-mutation settlement;
- revision removal, restore, checkpoint identity, and active/dormant field behavior were tightened;
- public Loro vocabulary was renamed to implementation-neutral `doc`, while the durable `"loro"`
  discriminator remained data;
- local/hosted id translation, pull disclosure, and page-commit recovery were made explicit laws;
- required empty CRDT fields, kind-change refusal, setup placement, and discarded-text reporting
  became closed semantics; and
- the current worktree adds an independent language-neutral semantic suite before any production
  merge engine.

That direction supports a small opinionated kernel, but it also raises the bar: the replacement is
not allowed to regain simplicity by exposing raw imports, trusting client projections, silently
dropping causal state, or delegating hard lifecycle decisions to every application.

## Replacement boundary

The clean cut is a new durable kind and codec for new fields:

```text
Rust client author/merge kernel
        | canonical group bytes + typed intent
        v
durable local outbox and causal repository
        | causally complete application bundle
        v
pure TypeScript Convex admission/merge kernel
        | normalized facts + settlement + projection
        v
ordinary Convex rows, subscriptions, revisions, and indexes
```

The existing `"loro"` field history remains readable through the current path. A migration may
materialize its value into a newly named custom-CRDT field, but it cannot translate Loro's causal
history or silently reinterpret the discriminator. Production work remains blocked on the semantic,
identity, replay-bundle, normalized-checkpoint, aggregate-limit, and migration gates.
