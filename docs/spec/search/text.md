# Text

How a device indexes a searched collaborative text (`e.text()` as a search field; filters stay
plain).

## Rendered

The index holds exactly the terms of the overlay's rendered text, moved in the transaction that moves
it (`store/fields.rs` `index`): a record placed, an answer page applied, a refused record leaving, a
snapshot installed. A plain-field write moves the creation time and filter values and keeps the terms.

## Rows

A row written where the index holds none takes its rendered terms; a deleted row and a released field
(`fields/feeds.yaml`, HeldFields) drop them; a row refiled under its hosted id leaves its minted id
before its field moves.

## Window

A plain text's edit is indexed by the window between the rope before and after it, walked from either
end a shared subtree at a time and widened to the nearest non-alphanumeric character
(`Rope::window`, `crates/sequence/src/v2/rope.rs`): it reads and writes the row's number, the moved
terms' postings, the length and the totals, bounded by the changed words, never the text.

## Rebuilt

A text built whole (a snapshot, a repaired prediction) is compared whole; only changed frequencies
move.
