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
missing page a signal its caller reads before retrying the step, and an unloaded id found through
`ids`. A batch reads the directory pages to the containers its records' edits name before it places
them, a level a round, so a placement is not run again for each of those pages.

## Whole

A tree's lists, a rich text's trees and a plain list's view are read whole.

## History

A history container's overrides and marks are its `lists`', so a pass over history restores only the
containers they name. They name only a container holding history (a tombstone, a dropped run, an
override or a mark): a settled one is left out, so a write restores none its last write settled.

## Cost

A batch changing `t` containers of a `P`-page field reads the directory path to each entry, each tree's
path to its change and each container's above it: O(t · log P) documents and decoded pages.

## Reclaim

A reclaim restores every container once; the field keeps the reclaims it took and takes none again.
