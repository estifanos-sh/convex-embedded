# Tabs

The tabs of one origin share one store.

## Leader

One dedicated worker leads the store under a term (fence and id); every other tab's worker follows.

## Channels

A `BroadcastChannel` frame reaches every open channel of its name in every worker, so each name
carries only what its hearers need (`Channel`, `src/browser/coordinator/protocol.ts`, the `browser`
contract): `control`, heard by all, a term's `lead` and `resetting` and each worker's one `seek`;
`door`, heard by the leader, an `attach` on a handle closed in its opening task; each follower's pair
(`worker:<id>`, one per term), everything else.

## Named

Pairs are named channels: a `MessagePort` cannot cross a `BroadcastChannel`, and a `SharedWorker` hub
would need a fallback. A `SharedWorker` cannot hold the store (2026-10-08: Chromium gives it no
`Worker`; WebKit's nested worker dies with its starting page).

## Failover

Delivered linearly however long promotion takes: one `lead` per worker, then each follower's one
`attach` and replay; no beacons, a follower waiting for the next `lead`.

## Request

A request and its answer each reach one worker. A follower closing before its request began ends it
(`Input::Abandon`): a query, route or action never runs; a mutation commits, its answer dropped.

## Watch

An answer reaches each subscriber once and no other worker, in release order; a page's watch is one
subscriber of the core's one watch per query (`queries/watches.yaml`, Publish).

## Handoff

Every request settles once: under its answering term, replayed to the next when safe, else
indeterminate.

## Judge

Workers are pipes; the leader's core judges (`crates/kernel/src/scope.rs`). Each unsettled request
goes to the next term marked if sent before: unsent runs; a sent mutation with an id replays under its
receipt; another sent mutation or unsafe call is indeterminate; a reset whose term ended in it is
done.

## Receipt

A term keeps each mutation's answer as the asking worker's receipt, which a replay of its id answers
until that worker acknowledges or ends; an `attach` keeps only awaited receipts.

## Departure

A worker's departure reaches the core after its calls, so each is admitted; its receipts go once its
last replayed call settled.

## Tokens

A token source no core took keeps its freshness; one taken is fresh only for the worker whose page
held the session.

## Push

A replicated record is authored in its receipt's commit, so its push is the store's: the successor's
driver resends unanswered records from its counter, answered by receipt if settled.

## Hosted

A sent deployment mutation replays `EMBEDDED_HOSTED_INDETERMINATE`: only the ended term's Convex
session could resend it under its request id, and a store holds no session.

## Term

Every frame but `seek` carries its term: a stale one drops, a newer one moves a follower at once, and
one fence under two leaders, or a higher term, deposes the leader and fails the scope. A promotion's
fence exceeds every term its worker heard, so a reset store repeats none.

## Build

A frame of another coordination contract fails the scope closed; a `seek` reaches another build's
leader.
