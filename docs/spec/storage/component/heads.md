# Heads

A collaborative field's head row (`heads`) and the standing entries beside it.

## Head

A head holds the field's kind and seq, the row and name it renders under, the row's lineage id where
a replica minted it (fields/lineage.yaml, Row), which the write starting the field hands it, its version's tops (any
other kind's with its root, as the placement writing the version took it, and its rendered copy's root
node, storage/component/rendered.md, Root), and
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

## Carried

A head of any kind carries its version's pages, each as its row holds it (`carried`), while together they
fit one stored page's budget (24 KiB, storage/component/trees.md, Budget), as a container lives in its entry while its
pages fit it (storage/component/trees.md, Inline); a version past it carries none. The placement moving the head writes
them from the pages it wrote and read and those its opened head carried, walking them as a snapshot
does (a text's trees from its tops; any other kind's directory and the containers it names), and reads
none for a text whose scalars alone pass the budget, a view page holding a byte at least a scalar. Every store the
component opens on a head it holds takes them before reading any row, the one path a page is read by:
a row at a key is written once (storage/component/versions.md, Immutable), so its copy is the row; a
store opened on a version's row (a branch's, a snapshot's later answer pages) reads its pages' rows.
A head a hosted `B` hands through the application leaves them behind. So a text whose version fits
the budget is read whole from its head.

## Manifest

Beside each head is its field's manifest (`manifests`): its `fieldRef`, its row, name and lineage as
the head keeps them, and whether the head stands past seq 0. It is written in the transaction that
inserts the head, rewritten only by the placement first moving the head past seq 0, and deleted
with the head, so it changes only when the field starts or goes, never as it moves. It is one a
field, not one a row: a row's fields first move in placements of their own, which one document they
shared would make conflict.

## Ranged

A hosted read of a row showing every field it is asked (built, returned or outlined) reads the
row's heads in one index range; one asked a field it does not show reads the heads it shows each by
its name and the row's manifests from the first name it does not show to the last in one index
range, which alone answer those (storage/component/rendered.md, Answers), so a shown field's manifest
outside them is not read: its start and end reach the read through its head, read by its name
whether it stands or not, which the field's start and end write (Manifest). A field name is
non-control ASCII (Convex's field names), so its order by UTF-16 code unit is the index's by UTF-8
byte. There are two shapes because each answers a bound from
outside: a head of a field the read does not show must stay out of its read set, so its edits
rerun nothing (fields/disclosure.yaml, Lazy), and a row showing all it is asked must cost one range,
for a read of more ranges than Convex's 4,096 a transaction stops where a plain Convex query would
answer; heads keyed by name are adjacent only by name, so no one range covers the shown fields
alone. So its page reruns when a field it shows moves or any field of the row starts or goes, never
when one it does not show moves (storage/component/rendered.md, Rerun). Above Convex's 4,096
ranges a transaction, a read stops on that limit.

## Twice

A render of rows an earlier render in the same transaction read (a field only the run's result
holds, fields/disclosure.yaml, Again) is asked only the fields it did not yet answer as now asked,
on the lineage the earlier one answered, and reads the heads of those it shows, each by its name,
and where it does not show one the row's manifests as Ranged states, so a row costs the fields its
result builds, not its heads again.

## Tracks

A text's standing overrides and own-authored-delete marks are rows (`tracks`), each with the seq it
was placed at, its floor and an override's ids: written by the placement placing it, deleted or
rewritten by the one whose floor expires it or a reclaim renaming it.

## Expires

Each writer with tracks has one row more, its `expiry`: the least floor at which a batch expires
any of its entries, the least seq of an override at or above which every later override's floor
stands (fields/conflicts.yaml, Expiry), or its least mark's seq. The placement writing a writer's
tracks rewrites its expiry, and a batch reads for expiry only the writers whose expiry its floor
reaches, and those whole, so a writer whose own frame holds its entries is read again only once its
floor expires some. A writer's expiry at or below the seq its placement loaded from stands, for
every entry placed past it was placed on a floor at or above it; above it, its entries loaded
answer it whole.

## Placed

A placement reads of each writer it places only the entries placed past the floor its branch
stands on for the least floor of its records there (fields/conflicts.yaml, Expiry): from that
floor, lowered while an entry placed past it was placed on a lower one. Its later records stand on
floors no lower, and so does each entry it adds, so its branch reads nothing below.

## Least

A writer's expiry row holds the least floor its overrides were placed on, which a placement keeps
from the entries it loaded and, for a writer it loaded in part, the row's own: a writer loaded in
part only gains entries. The least floor across the writers a batch has not loaded whole is the
first such row, by that floor, of a writer it has not loaded whole.

## Outside

A placement reads the entries of the writers it places that their branches read (Placed) and the
writers its floor expires (Expires), and of other entries only the ids they name, read on each of
the two id indexes per writer whose runs a purge asks about, covering the clocks of those runs and
no more, a page at a time as the batch's meter leaves room for, so a walk its meter cuts decides
only the runs the pages read answer (fields/drops.yaml, Cut), and their least override floor
(Least): so a batch costs the entries it changes and those its branches stand on, and no head read
carries them.

## Own

A `B` reads its own writer's entries placed at or below its version.

## Placement

Only a placement moves a head and writes versions past seq 0: a sequencer batch, a hosted write in its
own transaction, a push placing a write of a field its run starts, writing its field's head
(storage/component/records.md, Start), or a restore's write, the first writing its field's head (sync/reset.md,
Restored).
