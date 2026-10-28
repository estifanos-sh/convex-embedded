# Handles

How the component reaches versions through function handles a deploy may move.

## Kept

A handle may name a function the next deploy moves, so the component keeps none: heads and
settlements keep `table`, `id` and `field`.

## Passed

Each app call that may reach a version (`enqueue`, `begin`, a hosted `write`, `version`, `detach`, a
snapshot `close`, `unpin`, `remove`, `contracts.reset`) hands its module's handles
(`SearchCopy.handed`), passed as arguments to each job scheduled for it (`wake`, `drive`, `sequence`,
`relay`, `retire`, `reap`, the reset's `step`, the next `unpin`), so only a pre-deploy job holds a
moved one.

## Moved

Only `FunctionHandleNotFound`, Convex's catchable refusal of a moved handle, is
`EMBEDDED_DEFINITION`; other failures of `version` or `retire` (a document past Convex's size) fail
the call as they are, a batch's being its field's alone (fields/sequencer.yaml, Halve).

## Refused

A refused job writes nothing and never reruns itself: `retire` and `reap` record what they owed
(`owed`); a sequencer term stops.

## Wake

A push's `wake` starts a term with its handles, as does any wake whose handles differ from the
running term's (`sequencers.handles`).

## Revive

A call handing handles but queueing nothing (`begin`, snapshot `open` and `close`, `unpin`,
`remove`, `contracts.reset`) checks on a conflict-free stale view whether a term is due with records
queued, and transactionally whether anything is `owed`, then schedules `revive`, which wakes a due
term and reruns each owed settlement and pass, each step within Convex's limits. Only a refused job
and `revive` write `owed`, never a push.

## Unrecognised

A refusal not recognised as `FunctionHandleNotFound` fails its batch: the field shrinks to one
record, which fails and stays queued, two failed calls a term. Meanwhile an ended `retire` is adopted
(`search/versions.md`, Adoption), an ended `reap` rescheduled by its pass's wake (`detached.job`), and
a reset slice reads `stalled` (sync/reset.md, Moved).

## None

A schema searching no collaborative text hands no handles and needs no `version` or `retire`:
placements write no version, settlements and collections delete marks only, leaving the versions
they named to the application.
