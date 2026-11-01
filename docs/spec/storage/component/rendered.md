# Rendered

What a hosted read of a row renders (`rendered`), and how hosted reads read fields.

## Copy

For a field of any kind but text, `rendered` holds its `fieldRef`, head seq and value under its row's
table, hosted id and field name; for a row a replica inserted, whatever its fields, the lineage id it
minted.

## Json

The value is its Convex JSON in canonical order: a map's members by key, a list item's `_id` after its
map's members, a tree node's `children` after that.

## Rope

It is held as a tree of documents, leaves of at most 1,024 scalars at one depth under nodes of at most
32 children with their scalar counts and JSON shapes, so no value is bounded by a document.

## Root

The tree's root node is held by the field's head (`rendered`), which every placement moving the field
rewrites with it in its transaction, and only the nodes below it are `rendered` documents: so a value
of one leaf is read from its head alone, and a read of the field's value reads its head first.

## Shapes

A child's shape is, for each string state a scan enters it in, the state and depth it leaves in, its
least bracket or comma level and the commas at that level.

## Edits

A field's start writes its first value, empty at seq 0, or, for a field a push's write or a
restore's first write starts, the value that write places, whole; every placement moving it applies, in its
transaction, the edits of each container its head changed, read off the view pages it changed
against the head it opened (a shared container one node, passed over).

## Spliced

Each edit, a stretch of members or a value replaced, is found by commas along one rope path, the
shapes skipping children that cannot hold it: a batch writes what it changed and a logarithmic path,
never the value whole.

## Filed

A minted row's insert files its lineage, and a field's first move past seq 0 (a batch's or a hosted
write's) files its start (name and `fieldRef`) under its row, of any kind, never rewritten; no push
reads them, so only their field's placements and hosted reads meet them.

## Hosted

A hosted read (a query, a page run) reads a batch of rows a call, each row's lineage and starts in one
range of `rendered`, and the head of each field the run shows. A row whose every field the run shows
and that holds a head of one of them reads no range of `rendered`: its lineage is the one its heads
keep (storage/component/heads.md, Head), each head's `field` the `Lineage.ref` of it, a field it shows
with no head has not started, and its heads answer its starts (a head past seq 0 is a started field,
its `field` the `fieldRef`), for every starter takes a field's ref from its row's lineage, and the
transaction filing a start moves the head the read already holds.

## Built

A built non-text field is its head and, past a root leaf, one range of `rendered` (Root); a text is one range of `heads` and its view pages by
exact keys from its tops a level at a time, past those its head carries (storage/component/heads.md, Carried), a rich text's marks also reading each order page their
ends stand in once.

## Answers

A hosted read answers each field's `fieldRef`, and for a built one its seq, value and the page's
capability; an unbuilt one answers seq 0 and its capability until its start, and from then its
`fieldRef` alone, a manifest.

## Base

A mutation's reads answer each field's `B` (fields/base.yaml), read ahead for a batch's records in
the call admitting them.

## Seqs

A push names the seq of every field its device's run read (every field of each row read) or wrote
blindly, read at that seq from immutable documents; a field only the deployment's run reads is read at
its head.

## Rerun

A page whose run read a field reruns whenever the field's sequencer moves it; otherwise the field moves
it only at its start.
