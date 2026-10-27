# Reclaim

A replica restored from an older copy of its store (`driver/dispatch.rs` `reclaim`,
`store/fields.rs` `fields_rotate`): each record it holds unresolved under the old writer ends one
way, none lost or pushed twice.

## Refused

A push below the replica's reclaimed sequence is refused `EMBEDDED_REPLAY_RECLAIMED`; the replica
settles those records rejected, takes a fresh `replicaId`, and pushes the rest.

## Session

A store's files hold no session, so a reopened copy never reuses a request id its original sent,
which the deployment would answer with the original's outcome (sync/hosted.md,
Unwritten).

## Settled

At or below `readyThrough` a record goes under the old writer until answered: a receipt if the copy
pushed it as held (its true outcome), else `reclaimed`, or `acked` once its receipt retired, both
`EMBEDDED_REPLAY_RECLAIMED`: settled rejected, archived, never sent again.

## Marked

The counter is marked on the stored replica (`reclaimed`), so a restart before rotating takes it.

## Past

Past it, a record the batch carried is answered `out-of-order`, unsettled, and one it did not carry is
held.

## Rotate

Once nothing at or below the counter is unanswered and no answered record awaits its entries, the
store rotates in one transaction (`Replica::rotate`): a fresh id under the kept root
(`ReplicaRecord`), its writer, and every unresolved record moved to it, clocks kept, minted ids
renamed in records and pending field state, and held for the next batch.

## Base

The device keeps counting its records; the wire counts the fresh writer's from 0 (`Replica.base`, by
which pushes, a snapshot's `pending` and `held`, and feed entries are translated).

## Moved

A moved record whose renamed ids resolve otherwise on the deployment settles Head, archiving its
after-image.

## Aliases

The fresh writer takes the old one's frame: a field's reclaims map each retired writer to its frame's
holder (`Aliases`, `aliases.ts`, `aliases.rs`), resolved as pairs are added so a chain is one lookup;
own-run tests read authors through it, and a version's tops carry it forward.

## Directory

On the device a reclaim reaches the containers held, not an item or sibling list waiting in the
directory: those restore reading authors through their list's (`Field::aliased`) or the tree root
list's reclaims.

## Frame

The retired writer's overrides and marks become the fresh writer's.

## Pairs

The device adds its pair at rotation to each field holding a moved record (one holding none keeps
nothing of the retired writer, its pin there the seq it holds); the deployment adds it to a field's
head at the first batch placing the fresh writer, and to its every `B`, from the writers its root
pushed as (`ancestry`, filed by each writer's first admitted push).

## Cost

A reclaim costs its overrides, marks and pairs, never the order.

## Left

The old replica is retired: the rows lane reopens every page under the fresh one and asks the
deployment to remove the old one's pages and pins (`rows.remove`), already released at the reclaimed
answer (`sequencer.unpin`); `FieldPins` cleared, every held field is pinned again.

## Wait

Until answered the device cannot tell its record from the copy's, so a feed page with an entry of its
writer for an unanswered record waits (`Fed::Wait`), and a snapshot whose `pending` would name one is
not opened; pushes go on meanwhile.

## Copies

Two live copies of one store each rotate on their first reclaimed answer.
