# Bounded state: explicit collection of dead CRDT state

> **Status: design, not registered law.** `AGENTS.md` is authoritative and currently forbids this;
> the amendments it requires are drafted in [`LAW-AMENDMENTS.md`](./LAW-AMENDMENTS.md) §10. Every
> number below is model-derived from ten research models under
> `packages/convex-crdt/tests/*.research.test.ts`. Real Convex meters, schema execution, and OCC
> behaviour remain external gates, and the `remote` lane that would measure them is quarantined.

## 1 · What this solves

Four things grow without bound in a CRDT kernel. Two are representation and were already solvable —
physical logical-node versions are reclaimed proportionally to the COW working set, and feed rows
plus superseded checkpoints are fixed by the fold-budget amendment (`LAW-AMENDMENTS.md` §9). The
other two are canonical state, which no removal budget reaches: candidate history grows `O(writes)`
permanently, and causal metadata grows with every writer session.

That is the wall Classic Jazz hit. Each of its transactions was signed by its author over a
per-session hash chain, so merging any two required a key only that author held; compaction was
excluded by construction and the successor abandoned the model. Our host recomputes a fingerprint
and derives roots itself, and no operation carries an author signature — which is the branch that
makes collection available at all.

## 2 · The unlock

In a peer-to-peer CRDT, collecting causal state requires proving no replica anywhere will ever
reference it. With offline participants that is undecidable, which is why no system on the
local-first landscape has principled collection.

This kernel has no such obligation, because **no operation exists until the host admits it.** The
question is therefore not _will anyone reference this_ but _what happens when someone does_ — a
settlement classification, which this design already knows how to express.

> Adjudication converts collection from an undecidable liveness problem into a decidable safety one.

## 3 · The mechanism

### 3.1 Trigger and extent

Collection is an **explicit application call** — never scheduled, never threshold-triggered, never
started by the kernel — taking as its extent **a revision the application already holds**. It sits
beside `crdt.remove` and `rev.remove`: idempotent, paged, cron-composable.

This is not a stylistic choice. A write-count horizon would violate `law:no-removal-policy`, which
forbids removal "because of a write count, byte threshold, timer, cron, or background heuristic,"
and `law:threshold-maintenance`. Independently it could never have worked: the in-push fold may
self-start only because it reads nothing the push did not already read, and collection _rewrites
pages_, so it always needed its own transaction.

### 3.2 Visibility retirement — what makes anything collectable

Without this, yield is **structurally zero**. `law:noun-crdt` gives visibility "no retirement horizon
after which an older group ceases to be a legal target," so `group.visibility.assign(g, false)` names
a _live_ group, is legal forever, and its correct outcome requires that group's losing candidates,
overlapping retractors, and fallback placements. Nothing can be refused, because the dependency is on
state rather than on the operation's arguments — so every applied group is a standing root.

> Collecting through revision R permanently freezes the visibility of every group settled at or below
> R's recorded cut. Anything hidden there can never be revealed again and is discarded; anything
> visible there can never be undone; any later operation targeting or anchoring into that region is
> refused terminally.

Retirement is _frozen_, not merely untargetable, and the predicate is `counter <= cutClock[actor]`
against the collected base's clock — total, and computable **without any settlement row**. No new
durable record: the cut already is the predicate. The freeze is taken at collection time rather than
at R, so flips applied between R and the call are honoured. A control group below the cut folds into
the per-fact eligibility flags the page codec already carries (`bit0` hidden, `bit1` retracted) and
then collects; a control group above the cut aiming at a retired group is inert.

### 3.3 The collection predicate

Let `V` be the retained facts, `E ⊆ V×V` the reference edges, `R ⊆ V` the roots the current
materialized view and pinned cuts need. With `F(X) = R ∪ { v : ∃u ∈ X, (u,v) ∈ E }`:

> **Retained = lfp(F) = reach(R).** The maximal collectible set is `V ∖ reach(R)`, unique because
> admissible sets are closed under union, and computable in `O(V+E)`.

The least fixed point is the only usable reading, and this is not a formality: the codec has genuine
reference cycles — a moved element and its move fact reference each other — so under a greatest-fixed-
point reading a retracted moved element is self-supporting and nothing with move history ever
collects.

The reference set is **complete or the predicate resurrects deleted content**. It is: placement
anchors; fallback and superseded placements; move targets; frozen retraction coverage; suppression
dependencies (retained retracted content depends on its _retractors_ — omitting this edge un-deletes
text); mark boundary anchors and provenance; visibility targets; sibling candidates; and revision
cuts.

### 3.4 Boundary stubs, and the collected base

Placement is a chain: a survivor names an anchor, that anchor names its own origin. Retaining
transitively runs to document start and collects nothing; not retaining leaves a dangling fact.
Collection therefore **rewrites** the survivor's placement into a self-contained form:

```text
PlacementStub = anchor (nearest surviving position/scalar id, 25–27 B)
             || head PriorityKey[33]   (priority of the collected link adjacent to the anchor)
             || rank (vu32 per collection generation survived)
```

`head` is load-bearing rather than provenance: a future insert at the anchor with priority `p` must
order against the stub exactly as it would have against the collected span — before it iff `p > head`.
Depth-1 truncation suffices, because anything ordering on a deeper collected priority must anchor
_inside_ the span, and those are refused. `rank` freezes the order of survivors that shared one
collected span, safely, because nothing can author into that span again.

Rewriting a _settled_ placement is not the prohibited semantic guess: no-guessing governs an
_incoming_ operation whose referent is gone, where author intent is genuinely unknowable. A settled
placement has no intent left to interpret, and the rewrite carries the same future-suffix equivalence
proof the fold law already requires.

Growth is the inverse of a dense-key scheme: ~1 component per collection generation survived at a
hotspot, **independent of run length and document volume** — 8 stubs against 3,200 collected elements
in a paragraph-deletion trace.

The output publishes as a **collected `FullFoldBase`**: `baseKind` gains `collected` beside
`genesis | confirmed | restored`, with `CollectedCutBytes` on the `RestoreOriginBytes` template,
verified once at publication and axiomatic thereafter — exactly as a restored base already is. This
is what distributes the result (pull already installs the greatest complete base before its tail) and
what makes admission decidable. `baseKind` is a storage column and is hashed nowhere, so the member
costs one schema-contract amendment and re-derives no node hashes.

### 3.5 Refusal, and the vacuity carve-out

An operation referencing collected content is **refused terminally**, in all seven containers, under
a registered `retiredTarget` disposition. Relocation is rejected on evidence rather than taste: two
individually deterministic boundary rules run against one authored intent produce two different
documents.

The cascade this creates is real and total — but only for one actor's field session. It does not
cross fields, and a rejected counter below an already-applied frontier is a sealed gap rather than a
dependency. Left alone it is catastrophic, because the common trigger is semantically vacuous: two
people deleting the same sentence.

> A retraction whose entire referent set lies below the cut is **provably future-vacuous** —
> collected bytes can never return, so authoring absence against permanent absence is
> observation-equivalent to applying it. It settles `applied` with a `noEffect` record.

No intent is interpreted, so this is not a guess. Because an applied semantic no-op advances the
causal root, every later context leaf stays resolvable and the cascade never starts. Measured on a
40-group offline session: survival **14 → 40** on the common trigger, and 14 → 39 on a genuinely
dependent one under an explicit application-invoked rebase of the non-dependent suffix.

`CHECKPOINT.md` currently restricts `noEffect` emitters to `countAdd(0)` and empty-coverage
retractions; extending that list is pre-freeze work.

### 3.6 Metadata

**Settlements.** Collectible is _below cut ∧ acknowledged ∧ not revision-pinned_. Both qualifiers are
load-bearing: rejection does not advance the applied clock, so a trailing rejected group sits above
it and collecting its row lets an exact retry be re-executed against current state — a disposition
flip; and the only client that retries is one still holding unacknowledged bytes. Everything else
collapses to an 8-byte per-actor `settledThrough` watermark riding the existing clock leaf —
**over 600× against `O(writes)` rows**. Because `FullFoldBase` already commits `NodeRef(clockRoot)`,
the cut commits to those watermarks transitively, at zero additional hashed bytes.

**Actors.** The term is `O(unrecovered writer sessions)`, not `O(devices)` — `law:crdt-actor-session`
mints on unrecoverable state, concurrent writers, and restore, so it grows with _time_. A 200-user
five-year field reaches ~12,900 actors ≈ 5.8 MB in one field. Two levers, which compose:

- **Leased reclamation** — the same principal reclaims through the existing actor→`IdentityKey`
  binding at `settledThrough + 1`. One law amendment, no semantic change for any device, ~2×.
- **Retirement** — retire any bound actor with no retained settlement row; leaf, watermark, guard and
  binding collapse, and a later group answers `actorRetired`, outer-only on the `identityConflict`
  shape, needing no new wire disposition. 16 bytes of membership evidence per session, exact.

Retirement rests on a result worth stating: **never-submitted work is free to re-author**, because
`law:doc-reoffer`'s divergence requires two holders of the same operations under different
identities. Four exceptions are registered — dispatched-but-unacknowledged is not never-submitted; a
never-submitted child of a rejected prerequisite is already dead; byte-copied writer state forfeits
fingerprint dedup; and position tokens on never-submitted content must refuse.

Zero membership evidence is unsound: a retired ghost at counter 0 is indistinguishable from a fresh
device's first contact, admits, and resurrects collected content. Approximate evidence is available
at ~2 B but is rejected here as inconsistent with a design whose every identity is exact and
verifiable.

**Position tokens.** A token naming collected content refuses under `positionCollected` — a fourth
legal unavailability cause beside corruption and epoch/field removal. There is no pin-my-tokens
argument: a token is an accelerator sealed to a physical state, not a durable reference, and an
application needing a durable anchor should anchor on content it controls.

## 4 · The API

```ts
crdt.collect(ctx, { table, rowId, field, revId, numItems? })
// → { isDone: boolean,
//     collected: { items: number, bytes: number },
//     discarded: { facts: number, bytes: number } }
```

Paging state is a **durable component-owned cursor**, never a client cursor — which is what makes the
call idempotent and composable with crons, `ctx.scheduler`, Workpool, and retries for free. Each call
independently revalidates that `revId` still exists and still pins the claimed cut.

`numItems` is an optional **ceiling, not the sizing mechanism.** One item is one logical-node version
spanning ~100 B to 32 KiB, so a count is a budget in a unit the caller cannot convert to bytes,
latency, or cost: `numItems: 64` burns ~16× more round trips than necessary, and 1,024 against
worst-case nodes would read ~96 MiB and be overridden anyway. Sizing is headroom-driven from
`getTransactionMetrics()`. The ceiling survives because it buys three real things — predictable
per-call latency, a narrower OCC window, and cost shaping.

`discarded` reports content lost to visibility retirement, and `crdt.get` / `crdt.list` report
hidden-below-cut counts _before_ the call. Discarding authored work is never silent.

**Declared limits:** ≤ 1,024 versions, ≤ 3,072 index ranges, ≤ 12 MiB read, ≤ 12 MiB written per
call — ¾ of each Convex budget, self-enforced by headroom.

**Cost shape.** A component call is a _nested transaction of the caller's_ — Convex's `TransactionLimits`
can only lower the parent's limits, never raise them — so intra-transaction crossings share one
budget and batching buys nothing. The expensive unit is the **top-level mutation**. A first
collection on a 10⁶-version backlog is ~977 calls; steady state is typically one, because closed-
version garbage accumulates only under pins.

**OCC.** Interior pages read and delete _closed_ versions below a retired cut while live pushes create
new rows and replace _current_ versions — disjoint key classes, so collecting through an old revision
is conflict-free by construction. Exactly one transaction contends: the final publication page, which
is the reason to cap it small even while interior pages run headroom-sized.

```ts
export const collectField = internalMutation({
  args: { table: v.string(), rowId: v.string(), field: v.string(), revId: v.string() },
  returns: v.null(),
  handler: async (ctx, args) => {
    const step = await crdt.collect(ctx, args);
    if (!step.isDone) await ctx.scheduler.runAfter(0, internal.maintenance.collectField, args);
    return null;
  },
});
```

The application owns the loop and the schedule; Embedded schedules nothing.

## 5 · The bound

```text
S(field) = live + stubs + delta + unacked + revisions + actorsLive + retiredSet + O(1)
```

| term            | order                                 | released by     |
| --------------- | ------------------------------------- | --------------- |
| `live`, `stubs` | `O(live)`                             | —               |
| `delta`         | `O(writes since last collect)`        | `crdt.collect`  |
| `unacked`       | `O(in-flight clients)`                | acknowledgement |
| `revisions`     | `O(retained cuts)`                    | `rev.remove`    |
| `actorsLive`    | `O(handles + sessions since collect)` | the next sweep  |
| `retiredSet`    | `Θ(sessions ever)` × 16 B             | **nothing**     |

Every term but the last has an explicit application-owned release. `retiredSet` is the honest
residue: retirement does not change the growth order, it compresses the term ~45× to its
information-theoretic floor, because distinguishing an arbitrary set of random 16-byte ids from its
complement requires per-member evidence. **`S(field)` is bounded in every term except ~16 bytes per
writer session, forever** — the price of soundness, not a gap left open.

Measured content yield, seven workloads, against a 0.0% baseline without retirement:

| workload                      | retirement alone | + stubs  |
| ----------------------------- | ---------------- | -------- |
| typing + middle delete        | 4.8%             | **100%** |
| rich text, 3 actors, marks    | 53.5%            | **100%** |
| sequence, 200 moves           | 94.5%            | **100%** |
| register churn                | 100%             | **100%** |
| undo session, stack forfeited | 20.8%            | **100%** |

Neither half works alone.

## 6 · What an application must tell its users

> Compacting history up to snapshot R makes everything before R final. You can no longer undo or redo
> anything from before that point; anything you had undone and not redone before compacting is gone
> for good, and the app is told exactly how much before it happens. Bookmarks and shared cursors
> pointing into deleted-then-compacted text stop working, and edits made offline against
> since-compacted content are rejected when that device reconnects — though a redundant delete of the
> same text still merges fine. Everything visible in the document, every kept snapshot, and all undo
> history after R are untouched.

Auditability below a collected cut is also gone, since losing candidates are precisely what is
removed. An application needing "who proposed what and lost" keeps its own record.

## 7 · Status

Amendments are drafted in `LAW-AMENDMENTS.md` §10 — eight laws plus six companions. Two are
**wire-visible and therefore pre-freeze**: `retiredTarget`'s disposition byte, which extends the
closed domain hashed into `EntryDigest`; and the `law:crdt-binding-positions` amendment, which is
load-bearing rather than cosmetic — without it, unregistered position tokens force retention of the
order skeleton of all history and yield returns to zero.

Untouched on purpose: `law:no-removal-policy`, `law:threshold-maintenance`,
`law:maintenance-no-scheduler`, and `law:crdt-binding-recovery`. The call is explicit, unscheduled,
and threshold-free, and a refusal flows into the existing recovery machinery with no new client
concept.

## Appendix · Rejected, and why

Kept so nobody reopens these. Each was proposed, taken seriously, and killed by argument or
measurement.

| rejected                                    | why                                                                                                                                                                                                                                                                                                                                                          |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Automatic / threshold-triggered collection  | Violates `law:no-removal-policy` (a write-count horizon _is_ a write count) and `law:threshold-maintenance`; and rewriting pages could never ride a push.                                                                                                                                                                                                    |
| A feed-distance horizon `W`                 | Consequence of the above; the explicit cut replaces it.                                                                                                                                                                                                                                                                                                      |
| Per-field `relocate` / `refuse` disposition | The same call returning different outcomes by configuration — the conditional this design exists to avoid.                                                                                                                                                                                                                                                   |
| Relocation to a gap boundary                | Two individually deterministic boundary rules produce two different documents from one authored intent.                                                                                                                                                                                                                                                      |
| Gap markers as addressable anchors          | Needed identity resolution that has no cheap mechanism; superseded by refusal.                                                                                                                                                                                                                                                                               |
| Per-actor counter-interval footprints       | Sound and provably exact, but only needed if collected ids must resolve. Refusal removes the need. Its premise that counters are contiguous is also false — abandoned attempts leave permanent gaps.                                                                                                                                                         |
| Dense order keys (LSEQ family)              | Measured 1.2× worse than the 25 B origin reference at `BASE0=16`, direction flips with tuning, the 2-byte actor intern is likely unbuildable in a content-addressed store, adversarial newest-gap splitting is Θ(n) at ~2 KB/key, and that exceeds the 160-byte position-token cap. Fixes transitivity and nothing else — still 0% yield without retirement. |
| Transitive retention                        | Origin chains span the document; collects nothing.                                                                                                                                                                                                                                                                                                           |
| Order directory as merge authority          | Available but strictly dominated: needs convergent canonical pagination on every fold and still needs stub material for dead-span interleaving.                                                                                                                                                                                                              |
| A `horizonRoot` reservation                 | Superseded by `baseKind: collected` plus the retention origin.                                                                                                                                                                                                                                                                                               |
| Replica leases / `min(confirmedPrefix)`     | Existed only to guarantee no live replica is refused; refusal is now the design.                                                                                                                                                                                                                                                                             |
| `retain: Position[]`                        | Bounded, it is a data-loss trap — a paged collect pinning only a slice kills the rest. Unbounded, it is the array shape the boundary limits exist to prevent. Tokens refuse instead.                                                                                                                                                                         |
| Approximate retired-set membership          | ~2 B against 16 B, but the only lossy structure in a design whose every identity is exact and verifiable.                                                                                                                                                                                                                                                    |
