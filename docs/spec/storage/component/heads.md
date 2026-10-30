# Heads

A collaborative field's head row (`heads`) and the standing entries beside it.

## Head

A head holds the field's kind and seq, the row and name it renders under, its version's tops, and
`pages`, the stored pages a `B` at the head reads whole (a text's view pages; any other kind's every
page its tops reach); and two counts of rows with their bytes as Convex counts them, kept by each
placement from the rows it adds and takes out: `stored`, every row its version reaches (its pages,
`ids` rows, standing tracks and rendered nodes), and `shown`, its rendered copy's (a text's view
pages, any other kind's rendered nodes), which a reset admits its steps by (sync/reset.md, Cost).

## Tops

A text's tops are `roots`: the order's, the view's, a rich text's mark view's and starts', and its
aliases. Any other kind's are `tops` (its directory's top and next page container) and `lists` (the
reclaims it took, and each history container's overrides and own-authored-delete marks by its order's
page container).

## Tracks

A text's standing overrides and own-authored-delete marks are rows (`tracks`), each with the seq it
was placed at, its floor and an override's ids: written by the placement placing it, deleted or
rewritten by the one whose floor expires it or a reclaim renaming it.

## Outside

A placement reads the writers it places and those its floor may expire, and of other writers only
the ids their entries name, read on each of the two id indexes per writer whose runs a purge
asks about, covering the clocks of those runs and no more, a page at a time as the batch's meter
leaves room for, so a walk its meter cuts decides only the runs the pages read answer
(fields/drops.yaml, Cut), and their least override floor (one range): every entry of a writer a batch
has not loaded was placed past its floor, so a batch costs the entries it changes and those
standing, and no head read carries them.

## Own

A `B` reads its own writer's entries placed at or below its version.

## Placement

Only a placement moves a head and writes versions past seq 0: a sequencer batch, a hosted write in its
own transaction, a push placing a write of a field its run starts, writing its field's head
(records.md, Start), or a restore's write, the first writing its field's head (sync/reset.md,
Restored).
