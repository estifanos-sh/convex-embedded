# Open

A field opens at its tops and reads where a walk steps; a render, a diff or a searched field's chunks
read every page.

## Tops

The order tree of a plain text, and of each list and text another kind holds in rows, is read where a
walk steps; an item lookup goes through the run index (`FieldRuns`); overrides and own-delete marks
sit beside the tops (`Meta::lists`), decoded once read.

## Directory

A list-declaring field's directory is read where a lookup steps (`View::lazy`): an item is restored
only when a walk names it or a diff (`Field::whole`) or render reads it, a render reading leaf-only
items (map or set leaves, a count, a cell) off their entries without restoring them and restoring
one holding a text or a list.

## History

An item holding map or set rows, or a text or list that may hold history (tombstone, dropped run,
override, own-delete mark), named beside the tops (`Field::lists`), is restored at open, so expiry,
collection and reclaim reach it (fields/conflicts.yaml, Expiry; fields/floor.yaml; sync/reclaim.yaml). An item
restored after a reclaim reads the reclaims of the list holding it.

## Items

An edit of one item of a list of texts reads that item; a list's view in rows opens at its top; a
moved item keeps its rendered leaf, rebuilt only when its containers changed.

## Canonical

With a kept overlay, the canonical version is read only when needed, so an overlay operation opens
one version.

## Tree

A tree opens at its root list, others waiting in the directory, which also files each placement's
list as runs of keys (`List::run`, a purge taking its keys out of the run). A node lookup reads its
run and list and those above (`Field::climb`); a sibling list holding history is restored at open. A
root rebuilds a node whose children changed off the slot its leaf holds while its containers wait.

## Replay

The older version a pending record's after-image replays is read whole.

## Paths

A text's view tree opens at its top, a page read where a walk or edit steps (`Held::Stub`,
`crates/sequence/src/v2/view.rs`), the rope holding read chunks and unread holes, each a subtree's scalar range an edit
splits or trims unread, so a keystroke or
answer entry costs its paths; a text in an item's rows likewise (`Text::paged`, whole by
`Field::read`).
