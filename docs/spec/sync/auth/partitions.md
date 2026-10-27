# Partitions

One partition per identity, and the fence that keeps calls, jobs and sessions in theirs.

## Partition

A device keeps a partition per authenticated user and one signed out, each its own replica
(`replicaId`: durable, replaced by a reclaim), rows, id mappings and field copies; a reset drops its
fields and records with its rows.

## Converge

Each partition authors under its replica's writer and follows its fields' feeds, so all converge with
the deployment.

## Reopen

Signing in, switching or signing out moves the store to that identity's partition, the others
untouched, leaving the client as an open there: watches and pages reread, nothing of the left
partition is served, and an application drops state held across the move.

## Unpushed

The left partition's unpushed writes stay there and land once, under their own identity.

## Answered

The core answers a call or watch only while the store stands in its identity's partition; until then
a call waits and a watch neither runs nor answers.

## Exclusive

Writes and anything that moves the store run alone in arrival order, the grant rechecking the
partition; a query call is a watch's first answer, so no move lands under it.

## Moved

The core compares the partition with the one it last judged at every exchange, granting nothing
against an unjudged one; a move rejudges every provider (admitted when the store holds its token's
identity, or signed out for one naming no one; else waiting), reruns every watch and tells the host
(`Effect::Moved`), which lets go what the runtime scoped to the left partition. The driver is fed
only while no exclusive call is granted.

## Fenced

Uploads, devtools' rows, a local action's `runMutation`, `runQuery`, `ctx.storage` and
`ctx.scheduler` (to the action's first partition) and scheduled jobs check and work under one grant;
one whose partition was left is refused before it begins, an action at its next effect. An upload URL
keeps its partition; a move spends the left one's URLs and revokes its object URLs.

## Jobs

A job is leased while no exclusive call runs, in the current partition; its completion or failure
after a move is dropped, the job left to that partition's next lease.

## Session

A replication session is bound to its first store job's partition, or the one its own negotiation
moved to (an in-place authentication's move ends it); none of its jobs runs once anything else moved
the store.

## Post

A POST's answer is the one store write crossing a move: it settles only its own upload, in that
upload's partition and claim (docs/spec/files/upload.md, Orphan).
