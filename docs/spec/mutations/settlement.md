# Settlement

How a replicated mutation's outcome is decided, kept, reported and ordered
(`docs/content/features/guarantees/+page.md` is the normative matrix).

## Outcomes

A settlement keeps its decisions apart: applied as `merge`, `head` or `none` (fields/merge.md);
`EMBEDDED_INADMISSIBLE` with its `refusal`, a crossed bound, in the refusal vocabulary both languages
share; `EMBEDDED_REJECTED`, its handler threw; `EMBEDDED_REPLAY_RECLAIMED`, another store copy pushed
the counter (sync/reclaim.yaml).

## Event

A refused record is a `settled` event with its `outcome` on the `remote.tick` span; its writer is
unchanged.

## Disposition

A write's durable lifecycle is its `Disposition`: `absent`, `failed`, `queued`, `committed`, or
`rejected` with its `Rejection` code and, for `EMBEDDED_REJECTED`, the thrown `ConvexError` data
(errors/redaction.md, Settlement), which a same-id retry answers as `EmbeddedError.data`.

## Oversized

A rejection whose data would carry either side's receipt past Convex's document bounds (16 levels,
1 MiB, by `Value.measure` and `storage::DocumentSize`; the ledger's `_id` read off its first row only
when the bound depends on it; the receipt's the shortest) settles `EMBEDDED_INADMISSIBLE`
`limitExceeded` with Convex's text and no data, so no commit fails untyped.

## Local

Mutations resolve locally; nothing waits on a verdict.

## Logged

Every client of a store logs a refused write through its `logger` as Convex logs a failed mutation
(`[CONVEX M(<function>)]`, the code and words of its `ConvexError` data, which redaction leaves out of
the reason, else code and reason).

## Answered

When a write resolves, every subscribed watch it changed has answered at or after it and no older
answer follows, on every runner, a browser leader's followers included.

## Outbox

The core holds that order (`outbox.rs`): a commit reaches the watches it hits, each reruns at the
commit or later, a run a later commit reached is dropped and rerun, and one queue releases publications
and settlements, a settlement only behind its watches' publications.

## Forwarded

A leader forwards publications to each follower in that queue's order.

## Urls

A host delivering an answer after minting its files' local URLs holds every settlement released behind
it until that answer, or a superseding one, is delivered.

## Started

A write committed before or during a remote's start, on any leader the store passes to, is pushed
exactly once after the start completes.
