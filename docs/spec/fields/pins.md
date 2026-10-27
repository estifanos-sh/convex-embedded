# Pins

How a replica holds a field's floor at what it may still push (`pins`, `component/sequenced/pins.ts`).

## Carried

Every push carries, per field whose pin the deployment holds otherwise, the lowest floor of the
device's unresolved records of it and of its queued mutations' reads, else the seq the device holds
it at, so nothing the device may still push stands below it.

## RecordFloor

A record's floor is the lowest of its base and the floors of its writer's records pending when
authored, at which its `B` places them (the device's `floor`, the deployment's `Folds.resume`).

## Bases

A queued mutation's read floor is its envelope's `bases`, the lowest pin of the field's pending
records when it ran, held until the mutation is answered, whether or not those records resolved on
the device since.

## Table

Only the replica's pushes write its pins, and a batch reads them only below where its floor would
move, so no push meets a batch.

## Up

A pin moves only up, by an event: raised once the feed's `kept` (the oldest seq kept but for pins)
passes it, released when the field leaves the device.

## Retired

A replica that will never push again loses every pin: one answered `reclaimed` or `acked`, and one its
device retired (a cleared store), whose `rows.remove` the store keeps sending until taken.

## Disclosed

A first pin shows the capability a page or feed handed the device.

## Taken

A push takes as many pins as half its remaining room holds, answering each in order: taken, or refused
for its capability (`EMBEDDED_INVALID_ARGUMENT`, a `CAPABILITY_CODES` refusal), pinning nothing; the
rest go again.

## Follow

A push answering a record merged or Head'ed pins, in its transaction, each field of its `follow` at the
record's seq where none is held, and the device keeps it taken (`Pins.follow`); one a later record of
the push detached keeps the record's entry until the device resolves it.

## Kept

The device keeps only the pins taken (`FieldPins`), so a reopened replica raises or releases what it
no longer holds; a replica the store takes on (a clear, a partition move) pins every field afresh.

## Refused

A refused first pin is held nowhere: the device rereads the disclosing pages and pins once one
discloses under another capability.

## Offline

An offline replica holds the floor where it left it: the field keeps everything past its pin until it
returns.

## Own

A `B` reads its writer's own records from their rows, kept while its device may still name them, and a
batch places a writer's consecutive records on one branch, replaying the log past it once.

## Floored

A branch never loads below the floor: an entry or record on a lost pin stands on the floor's state, so
a device naming its records wrongly changes only its own outcome.

## Holds

A snapshot hold (`snapshots`) pins its version's rows until its device's `close`, its next `open`, a
reset, or its replica's retirement (`sequencer.unpin`, a slice at a time).
