# Overlay

When a field's overlay and canonical version are written again, so no operation folds every pending
record or logged step.

## Rewritten

The overlay's pages are rewritten at a canonical checkpoint once the records folded past them, summed
over every operation, weigh what the pages did: a record's page bytes may far exceed its own (a set
member's), so pages written stay a constant share of the folding saved and the records past them as many as
one page write pays for. Pages the new overlay stops
reaching are deleted in the same step.

## Answer

An answer page moves overlay and canonical version entry by entry: another writer's entry applies to
both, the replica's own placed record lands where its fold stands taking the entry's tags
(docs/spec/fields/conflicts.yaml, Commutes), costing its entries and a log factor; the moved overlay
is rewritten in the same step past every page its checkpoint retired.

## Waiting

A container waiting in the directory names no retired page: a checkpoint retires only pages its steps
rewrote, each of whose entries the overlay took, or it was refolded.

## Steps

Each logged canonical step weighs its bytes plus the page bytes its answer read replaying and
projecting; the next checkpoint comes once steps weigh what the last checkpoint wrote, or for a field
of another kind what it wrote per covered step (its steps write pages many times their weight). A
first checkpoint writes every page and sets no weight, so the next step checkpoints too, once per field.

## Refold

What removes a record other than its own entry (Head, refusal, reclaim, snapshot), or an entry the
fold cannot take (another writer moving an item a pending record placed, another writer's insert
after an item a pending record took out, between an overridden run and the item its override names
(docs/spec/fields/conflicts.yaml, Commutes), a
count past 2^53, an own entry whose tags the fold lacks), refolds the pending records once in counter
order, at what their writes cost (a failure of the page store, or a page a tree names that it does
not hold, is no entry the fold cannot take: it refuses the step as itself, and a snapshot whose staged
pages lack one its tops name is refused as one whose root does not check); the next step writes the changed pages. With none pending the overlay is the canonical version, its pages cleared.
