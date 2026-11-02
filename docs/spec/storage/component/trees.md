# Trees

How the deployment stores and opens a field of any kind but text.

## Directory

The field is its containers' trees under a directory, a view tree of one entry a container or sibling
list, keyed by path; a tree adds an entry a run of placement keys naming their sibling list (keyed by
the tree's path, `0x03` and the run's first key), filed as placed and cut as a purge removes keys.

## Budget

Level-0 pages close at about 24 KiB of entry bytes.

## Inline

A container whose level-0 pages fit the budget lives in its entry (a map's or set's leaves and top
digest, a text's or sibling list's pages), taking rows of its own past it and moving back as it
shrinks.

## Leaves

A view leaf is stored with its bytes, nested slot roots and tree children among them, so a page read
alone rehashes without opening the containers other leaves name.

## Lazy

The deployment opens the field in part: the directory from its top, a container restored off its
entry when a step first reaches it (one body for every clone), trees read only where a walk steps, a
missing page a signal its caller reads before retrying the step, into the container the field holds
(its own copy once a change made one, a load copying any slot a clone shares), and an unloaded id
found through `ids`. A batch reads the directory pages to the containers its records' edits name before it places
them, a level a round, so a placement is not run again for each of those pages; a whole read of a list's view (a
render, or the write law's read of a list no window holds) signals every page of it the field lacks together and its
caller reads those below them a level a round, so the read runs again once and not once a page.

## Paged

A tree is read in part: a sibling list is restored off its directory entry (`path ‖ 0x02 ‖
opt(parent)`) when a step first reaches it, and the sibling list holding a placement key found off
the run entry the directory files for it (`path ‖ 0x03 ‖ first`). A list or run a step needs and the
tree has not read is a signal its caller reads, with every other the step reached, before retrying
the step, never an empty list: a holder lookup, a move's cycle check up the parents, a placement
under a node and a locate each signal, and a walk of every item (a render, a reset, a reclaim) reads
the rest of the tree first. A batch's placements read every list and run their edits name, and
every ancestor a settle walks, in one signal, the reader chasing a walk's next level without
running the step again; a write files its containers before its directory, so the directory's
persist reads every row a changed group holds unread in one signal. A list the tree made since it was read, and a key a purge took, signal
nothing. A version's lists name each sibling list holding history by its directory key, so a pass
over history restores only those, its overrides and marks theirs rather than its order's; a sweep
returns them by path and parent, never in the order the tree read them.

## Whole

A rich text's trees are read whole.

## History

A history container's overrides and marks are its `lists`', so a pass over history restores only the
containers they name. They name only a container holding history (a tombstone, a dropped run, an
override or a mark): a settled one is left out, so a write restores none its last write settled.

## Cost

A write reads its own path, never the field: a batch changing `t` containers of a `P`-page field
reads the directory path to each entry, each tree's path to its change (the sibling lists and runs
its steps reach, and the pages of each above it) and each container's above it: O(t · log P)
documents and decoded pages. A walk of every item reads what it walks.

## Reclaim

A reclaim restores every container once; the field keeps the reclaims it took and takes none again.
