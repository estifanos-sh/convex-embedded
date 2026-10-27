# Storage

Convex's file storage on a device, offline included.

## Parity

`generateUploadUrl` and its upload, `ctx.storage.store`, `get`, `getUrl`, `delete`, `getMetadata`
and `ctx.db.system.get("_storage", id)` (`{ _id, _creationTime, sha256, size, contentType }`) work as
on the deployment, `store` and `get` in a mutation as in convex 1.48.

## Digest

As the deployment encodes it: base64 in a `_storage` document (`file_storage/virtual_table.rs`, convex
1.9.0 on), lowercase hex from `getMetadata` (`storage_get_metadata`), base64 in `store(blob, { sha256
})` as a `Digest: sha-256=` header (`common/src/sha256.rs`).

## Store

A stored blob answers its `Id<"_storage">` at once; `_creationTime` is the store clock.

## Publish

Bytes skip the engine's log, memtable and merges: a stage appends 1 MiB checksummed records to the
active one of two arenas (`crates/storage/src/arena.rs`), then one commit publishes metadata, pending
upload and content descriptor, so a crash keeps the file whole or not at all; an unpublished stage, a
deduped content or a torn append leaves dead bytes, never an entry.

## Stored

A mutation's `store` publishes with its commit, so a throwing mutation stores nothing; within the run
`get`, `getMetadata` and `system.get` answer it and `system.query("_storage")` lists it in order.

## Counted

Each `get` of a file not stored by the run counts once per file toward `filesRead` and
`fileReadBytes`, each `store` toward `filesWritten` and `fileWriteBytes`, at Convex's bounds and
words (docs/spec/runtime/limits/transactions.md, Device); a `sha256` the bytes lack is refused with
Convex's text.

## Replayed

A record carries its run's stored files in order and waits for their uploads (`files/upload.md`,
Order); a replay answers its k-th `store`, across nested calls, with the k-th carried file if the
replica's upload bound it with equal sha256 and size, else (or past them) Convex's `store` runs. A
carried file no upload bound rejects the record `EMBEDDED_INVALID_ARGUMENT`.

## Outbox

An outbox replay carries no files (storage/outbox.md, Dropped): a file its old store
uploaded stays bound beside the replay's copy, which its rows name; one not uploaded has only the
replay's.

## Minted

A file keeps its minted id (`_storage|…`, checked) until its upload completes; that transaction
refiles it under the hosted id, keeps the minted one as lineage, and rewrites rows naming it at any
depth (docs/spec/storage/ids.md, Files). Reads answer either id; the deployment sees only its own.

## Delete

`delete` applies at commit, reads answer `null` at once, and a row delete leaves the file. A file
deleted with its upload held still uploads, so earlier replays reach it and the
delete's own replay removes it on the deployment; its bytes leave once mapped.

## Integrity

An upload's bytes are verified against its digest at publish and by the deployment before binding.

## Url

`generateUploadUrl` answers a same-origin URL whose token the core mints in the store's partition,
good whether or not its mutation committed. Spending it, the stage's first step, refuses
`EMBEDDED_INVALID_ARGUMENT` once spent, after an hour (host time, never waited for), or once the
store moved partition, which spends every URL of the old one.
