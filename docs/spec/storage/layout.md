# Layout

A store's physical layout is no contract: the store derives its identity at runtime and empties a
store of another.

## Identity

The layout identity digests the keyspaces' manifests (each table's name and tag, key and record
encodings, and the `wire` identity) and the bytes the record codecs write.

## Samples

The product's own writers sample every record kind, enum variant, optional branch and bootstrap
state a codec writes differently, from fixed values, so a new one does not compile unsampled.

## Pinned

`tools/generate.ts` writes the samples to `crates/storage/src/keyspace/records.txt`, digested at
compile time, so a codec change moves the identity and `--check` refuses a stale file.

## Emptied

A store of another layout or another key (storage/cipher.md, Foreign), bytes holding no store, or
bytes a tag refuses (storage/end.md, Corrupt),
is emptied at open; its outbox carries every
unsent write (storage/outbox.md), and nothing else survives: what only the store held is kept only
from a store this build reads (storage/outbox.md, Kept).
