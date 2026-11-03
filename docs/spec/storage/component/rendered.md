# Rendered

What a hosted read of a row renders (`rendered`), and how hosted reads read fields.

## Copy

For a field of any kind but text, `rendered` holds its `fieldRef`, head seq and value under its row's
table, hosted id and field name.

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

## Hosted

A hosted read (a query, a page run) reads a batch of rows a call, each row's heads and manifests as
storage/component/heads.md, Ranged states. Its lineage is the one its heads and manifests keep
(storage/component/heads.md, Head, Manifest), its hosted id where they keep none, and for a row
holding no head the one its insertion carries (fields/lineage.yaml, Carried); a field it declares
with no head has not started, and a head past seq 0 is a started field, its `field` the
`fieldRef`, as its manifest also answers.

## Built

A built non-text field is its head and, past a root leaf, one range of `rendered` (Root); a text is one range of `heads` and its view pages by
exact keys from its tops a level at a time, past those its head carries (storage/component/heads.md, Carried), a rich text's marks also reading each order page their
ends stand in once.

## Outline

A page's run that outlines a field of a list, tree, set or map kind reads its value as Built does,
but for each node whose scalars lie inside the value's one container (a list, tree or set) or inside
one member of a map that holds a list, tree, set or map, as the shapes of the node above it show:
that node is passed over unread, and its container answers `null`, named by its pointer and whether
it is a list. The read goes a level at a time from the head, each node it takes by its part, so it
reads the nodes holding the ends of the value's members, a logarithmic path each, never the value's
size (fields/disclosure.yaml, Outlined).

## Answers

A hosted read answers each field's `fieldRef`, and for a built one its seq, value and the page's
capability; an unbuilt one answers seq 0 and its capability until its start, and from then its
`fieldRef` alone, a manifest, each read off its manifest where the read does not show it.

## Base

A mutation's reads answer each field's `B` (fields/base.yaml), read ahead for a batch's records in
the call admitting them.

## Seqs

A push names the seq of every field its device's run read (every field of each row read) or wrote
blindly, read at that seq from immutable documents; a field only the deployment's run reads is read at
its head.

## Rerun

A page whose run read a row reruns whenever a collaborative field of the row that it shows (built,
returned or outlined) moves, or any field of the row starts or goes; a field it neither read nor
returned moves under it rerunning nothing (fields/disclosure.yaml, Lazy), its manifest the same at
every seq (sync/pages.yaml, Fingerprint).
