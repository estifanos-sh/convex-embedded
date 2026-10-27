# Parity

The same rows and queries answer the same rows in the same order on device and deployment, once the
device holds what the deployment does (`bench/run.ts --host node --venue backend --workloads search`),
but where these rules part them.

## Subset

A device holding part of a table (its sync scope) ranks by that part's `N`, `avg` and `df`; the match
set is the same.

## Dead

Convex's memory index counts a term held only by rows deleted or rewritten since its last flush, so
past `64 − spelled − filters` prefixed terms a dead one can take one of the 64 places; the device
counts live terms only.

## Additions

A sum of three or more terms is added in an order Convex's history decides (memory index: term-table
slab keys reused since the last flush, `memory_index/term_list.rs`; disk segment: first term, then
the rest last to first as `swap_remove` refills, `query/union.rs`), so a flush can change a score's
bits; the device sums in byte order. Each term's `f32` part is the same; 229,225 of 638,280 drawn
three-term sums differ between those orders.

## Ties

One- and two-term sums are exact, and equal scores order newest creation first, then by internal id
(`PostingListMatch`), however rows arrived (`bench/run.ts --host node --venue backend --workloads ties`).
