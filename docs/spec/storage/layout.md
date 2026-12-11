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

## Beside

The files a store keeps beside its path, on every host: the one declaration of them.
`tools/generate.ts` evaluates `FILES_DECLARATION`, folds it into the storage contract ID, and generates
`STORE_FILES` (`src/lib/files.ts`) and `storage::files::Files` (`crates/storage/src/files.rs`) from
it, so the browser worker that opens them and the core that names them hold no copy of their own
(storage/outbox.md, Files).

## Pool

`pool`: The engine's pool: the path itself and `pool - 1` files `path-1`, `path-2`, … beside it,
made once and reused. It holds the manifest, both logs, a fold's segment, and four segments and
merge outputs per level, so the engine's file bound covers a store of ten levels (3^9 folds of 8
MiB) before the pool caps it; the browser worker opens a sync access handle for each, well under the
about 250 WebKit grants.

## Outbox

`outbox`: The outbox's four files, each `path-<suffix>`, outside the pool so nothing the engine
writes reaches them: the two files of calls, then the two kept files (storage/outbox.md, Files).
Frozen.
