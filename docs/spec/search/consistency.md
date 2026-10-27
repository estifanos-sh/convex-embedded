# Consistency

How a device search answers one store state, in a query and in a mutation.

## Postings

Postings are written in the row's commit, merged by the engine's compaction, never rebuilt on open.

## Staged

A mutation's search reads its staged writes as a later query would (`TransactionTextSnapshot`),
encoded once at the stream's first read; every chunk ranks those rows (`SearchQuery` ranks at its
first `next`), so a write between chunks reaches only a later stream.

## State

An answer is one store state's: the ranking reads its rows' bodies in the same read, and each later
chunk, twice as many, only while the engine stands at the ranking's version (`Engine::version`, its
commit count; it keeps no older state).

## Rerank

A chunk the store moved under ranks again up to it and continues only if the taken rows stand; else a
query that handed none out starts over, and one that did runs again (`Disclosure.stale`), answering
nothing. In a mutation a taken row that does not stand is `EMBEDDED_INVARIANT`.

## Gate

A mutation holds the store's gate from start to finish (`store.run`, `crates/storage/src/store/run.rs`;
`views/gate.rs`), all of it in one exchange on the core's thread (docs/laws/engine.md, "Handlers"):
replication inputs wait in order in the core's queue, maintenance until the finish, and the waiting
inputs run in the exchange the finish releases.

## Queue

Every other table write queues behind the mutation in the runner, so only its own staged writes
change a table under its search; a tableless commit (a receipt, a cached result, a leader fence)
moves the version, and the re-rank finds its rows standing.

## Reads

A `take`, page or `collect` is one read, a short one re-ranking a logarithmic number of times, and an
iteration stopping at its first match reads one body, in query and mutation alike.

## Watch

A watch of a search re-runs on every write to its table.
