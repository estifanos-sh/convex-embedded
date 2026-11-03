# Versions

A field's documents beside its head, written once and never changed, and its one rewritten row.

## Immutable

Versions (`versions`, one a batch: a text's `roots`, other kinds' `tops` and `lists`), order and view
pages, the id index, retirement entries and logs are never changed once written.

## First

A field's first version is its empty one at seq 0, written at its start, whether it starts empty or
by a push's write (storage/component/records.md, Start), a hosted write (fields/hosted.yaml, Write)
or a restore's first write (sync/reset.md, Restored), whose version follows it; version 0 and the
rows it reads are never collected (fields/base.yaml, Empty). Version 0 of any kind but text holds
the field's kind, which a fold reads there and not on the head a batch moves. A record standing
past 0 below a field's oldest version past 0 reads it there, as below a floor.

## Pages

Each version of an order or view node (`orderPages`, `viewPages`) is a row at
`(field, space, position, from)`, its parent naming its children's exact keys, so a reader follows
keys from a root and reads no range a batch writes.

## Ids

The id index (`ids`, for every order any version writes) is a row per writer's bucket of clocks at one
level, naming each piece's page, so an id at a version is one read a level; a placement reads each
bucket once, an empty level too, and its flush writes the bucket from that read.

## Retired

Each version's entry in `pageRetirements` names the rows it replaced.

## Log

A field's log is `logPages`, one page a sequencer batch.

## Fold

A writer's fold cursor (`folds`) is the one rewritten row: a call extending it replaces it in place,
and one of another base or `since` replaces the row, its old space's pages left to collection
(`foldSpaces`). A cursor standing below the floor is collected the same way: its row is replaced
first, so no cursor names a space partly collected.

## View

A text's value is its head's view, whose tree holds the visible content with its digest: a placement
splices the leaves it changes and rehashes their path, and nothing holds the value in another
form: a head's carried pages are its rows' bytes (storage/component/heads.md, Carried).
