# Commit timestamps

`db.vars.commitTs` and `ctx.meta.getSnapshotTs()` read one clock per store, in nanoseconds, its
floor kept durably (`commit_ts_floor_ns`, `store/documents.rs`). A commit that writes
`db.vars.commitTs` takes `max(wall, floor + 1)` and raises the floor to it, and a page that
lands rows, and every settlement, raises it to the newest deployment timestamp its session has seen (a
transition's or mutation response's), which no row it lands was committed after; so every row the
store holds, a hosted one included, carries a commit timestamp at or below the floor, and the next
one allocated follows it. A query's or mutation's `getSnapshotTs()` is the floor, read on its first
call and shared with every query and mutation it nests (`runtime/snapshot.ts`): a mutation runs in
the store's queue behind its gate, so nothing moves the floor under it, and its own commit allocates
past it. Convex's law holds on the device: every row a run reads carries a `commitTs` at or below
its snapshot, and no commit after it, its own included, allocates one at or below it. A replicated
function's run on the deployment reads Convex's own. A table's `.staged()` validator is the
deployment's: the hosted projection stages it reduced to the row's server fields, and the device
enforces the table's own validator, as Convex does until the staged one is moved into
`defineTable`.
