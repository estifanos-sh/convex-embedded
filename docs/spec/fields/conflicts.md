# Conflicts

A read returns a field's merged value alone, never its concurrent writes, a `basis` or a resolution;
an application keeps conflict facts in its own rows. The value follows from the field's log, ordered
by `seq`.

## Keyed

A cell, map key or set member renders the last write placed on it (`Assign`, `Unset`, `Add`,
`Remove`, `Cell`, `Clear`), whoever wrote it; unset and cleared render absent. A count sums its
differences, alike in any order while each sum is an integer within 2^53.

## Slot

On an overlay a pending record's fold claims its slot at its fold seq against entries placed before
it and applied after; a count entry that would then pass 2^53 folds again; the record's own entry
releases the claim.

## Positions

Text scalars and list or tree placements integrate from the left origin their record resolved: the
visible item before the insertion point, the only origin a record names.

## Gap

One gap orders by placed seq: canonical entries by `seq`, the replica's unsequenced records after
them (`FOLD` plus counter) in author order, an own record once answered at its `seq`.

## Pass

From the item after its left origin on its writer's branch, a placement passes the items its record
did not know (another writer's, placed past its base) within the left origin's subtree, stopping at
the first known item or the subtree's end; items a drop at or before its base took out are absent.

## Descent

The stop is found by descents over summaries of least depth and least placement seq (`earliest`),
and the writer's own runs past its base (`Order::own`, kept with the order's top, expiring with its
overrides) by id; the record stops at the first of these, past the last present item before it, at a
cost of the tree's depth, never the siblings.

## Commutes

A placement never reads a later item's origins, so an entry placed before a record but applied after
lands where the record would have passed it: a fold is the same either way, and an overlay is kept by
applying each entry to it.

## Rekey

A replica may re-key a record as it learns its place, never reorder two.

## Tombstone

A deleted scalar or item renders nothing and anchors its neighbours until collection drops it.

## Branches

A writer's branch is the shared order plus its overrides: its item placed after a tombstone the
shared order puts after it carries its branch place (`under`), its own deletes stay on the runs they
took (`authored`) even where another's came first, and its later records resolve and place there.

## Expiry

Overrides expire at the reading record's floor, the lowest base of its writer's records pending when
it was authored, so both sides frame alike; a run an override carries or names is never purged while
it stands.

## Placements

Fixups in the same entry (`fixup`) render an item two moves placed at the newest placement only.

## Retracted

At the head, a retracted item leaves every placement for good, a node with its subtree and any later
move.

## Cycle

At the head, a tree move that closes a cycle is reverted to where the node stood (the root when that
is now under it).

## Fix

A device's view makes the same repairs to its own records, kept with each (`Fix`), so a replay stands
where its record did.

## Fold

A fold of pending records (past `FOLD`) is a view that keeps what the head-only rules repair, which
an entry applied in place could not repeat.

## Marks

A mark covers exactly the scalars visible in its `B` between its ends, none deleted since or inserted
later; per scalar and key the canonically latest renders, a valueless one rendering the key absent,
held as a view tree of runs beside the text's.

## Claimed

On an overlay a pending record's mark claims its scalars and key at its fold seq, as a fold claims a
slot (Slot).

## Retired

An edit of a retracted item's fields applies to its kept container and renders nothing; a plain list
item keeps its value for life and a move carries it, so an item retracted in a list opened from pages
takes its value from the move that places it again.
