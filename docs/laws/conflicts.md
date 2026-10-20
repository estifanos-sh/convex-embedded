# Conflicts

There is no conflict inspection surface. A read of a collaborative field returns its merged value
and nothing else: no listing of concurrent writes, no `basis` and no resolution that names one. An
application that wants to show or settle a conflict keeps the facts it needs in its own rows. A
field's sequencer orders every record it places once, in the field's log (the canonical order, by
`seq`), and these laws decide the merged value from it (`crates/sequence/src/v2`,
`src/sequence/v2`):

- Keyed slots: a cell, a map key and a set member render the last write the canonical order places
  on them, an `Assign`, `Unset`, `Add`, `Remove`, `Cell` or `Clear`, whichever writer authored it;
  an unset key and a cleared nested cell render absent. A count sums the differences its records
  carry: each is placed at the head as the count it reaches there.
- Positions: a text's scalars and a list's or tree's placements are integrated into the field's
  order tree from the left origin their records resolved (the visible item before the insertion
  point; a record names no other), and two writes into one gap are ordered by the seq they are
  placed at (`sequence/v2/integrate.ts`): canonical entries by `seq`, a replica's own unsequenced
  records after every sequenced entry (at `FOLD` plus their counter), in their author's order, and
  an own record once answered at its `seq`. A placement's scan, from the item after its left origin
  on its writer's branch, passes every item its record did not know (another writer's, placed past
  its base) that stands in the left origin's subtree, and stops at the first item it knew or at the
  first outside that subtree; an item a drop at or before its base took out is absent from it. It
  never reads a later item's origins, so an entry placed before a record and applied after it lands
  where the record would have passed it: a fold of pending records is the same whichever of it and
  an entry came first, and a device keeps its overlay by applying each entry to it. A replica may re-key a record as it learns its place and never reorders two. A
  scalar or item deleted renders nothing and still anchors its neighbours, a tombstone in the order
  until collection drops it ("Retention and recovery").
- Branches: a writer's branch is the shared order with its own overrides. Where integration put one of
  its items after a tombstone the shared order puts after it, the item's run carries its place in
  its author's branch (`under`), and a delete the writer authored is kept on the runs it took
  (`authored`), even one another writer's delete got to first; its later records resolve and place
  on that branch (`sequence/v2/frame.ts`). Both expire at the floor of the record that reads them,
  the lowest base among its writer's records pending when it was authored, so the device and the
  deployment frame every record alike, and a run an override carries or names is never purged while
  the override stands.
- Placements: the sequencer then applies the laws no position states, as fixup ops of the same
  entry (`fixup`): an item two moves placed renders at the newest placement and the others are
  taken out; a retracted item is taken out of every placement and never renders again, a tree node
  with its subtree, a later move of it included; and at the head a tree move that closes a cycle is
  reverted, the node placed back where it stood before it (at the root when that is now under it).
  A device's view makes the same repairs on its own records and keeps each with the record it
  authored on it (`Fix`), so a later replay stands where the record did.
- Marks: a mark covers exactly the scalars visible in its `B` between its range's first and last:
  a scalar deleted since renders nowhere, and one any writer inserts among them later is not
  covered. Per scalar and key, the mark latest in canonical order renders, and one of no value
  renders the key absent. A rich text holds them as a view tree of runs beside its text's
  (`sequence/v2/marks.ts`). On a device's overlay a mark a pending record folded on claims its
  scalars and key with its fold seq, so an entry applied after it, placed before it, leaves them as
  the record set them; the record's own entry releases the claim (`crates/sequence/src/v2/marks.rs`).
- Retired containers: an edit of a retracted item's fields applies to its container, which is kept
  for its life, and renders nothing, as the item does not.
