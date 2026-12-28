# Reads

Store reads outside a collaborative field.

## System

A virtual system table query (`_storage`, `_scheduled_functions`) walks `by_creation_time` or `by_id` from
its range's near end in query order and stops at the first row past the far end, reading its records in
doubling chunks from the rows asked (`Position::seek`, `crates/storage/src/store/system.rs`).

## Counts

The engine and core count reads as integers (`Read::Counts`): engine lookups and scans, entries
stepped, segment blocks cached and decoded, and the reads, pages and page bytes answered. Size is
reported and never gated, while growth is gated (`docs/spec/principles.yaml`, Typed). The engine
also counts the entries its scans and merges parse from blocks, which a
scan rebuilds only as it reaches them, and the deletions its folds and merges write.
