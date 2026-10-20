# Commit timestamps

`db.vars.commitTs` and `ctx.meta.getSnapshotTs()` read one clock per store, in nanoseconds, its
floor kept durably (`commit_ts_floor_ns`, `store/documents.rs`). A commit that writes
`db.vars.commitTs` takes `max(wall, floor + 1)` from the host reading supplied to the core call
and raises the floor to it, and a page that
lands rows, and every settlement, raises it to the newest deployment timestamp its session has seen (a
transition's or mutation response's), which no row it lands was committed after; so every row the
store holds, a hosted one included, carries a commit timestamp at or below the floor, and the next
one allocated follows it. A query's or mutation's `getSnapshotTs()` is the floor, read on its first
call and shared with every query and mutation it nests (`crates/kernel/src/handlers/session.rs`): a mutation runs
behind the store's gate, so nothing moves the floor under it, and its own commit allocates
past it. Convex's law holds on the device: every row a run reads carries a `commitTs` at or below
its snapshot, and no commit after it, its own included, allocates one at or below it. A replicated
function's run on the deployment reads Convex's own. A table's `.staged()` validator is the
deployment's: the hosted projection stages it reduced to the row's server fields, and the device
enforces the table's own validator, as Convex does until the staged one is moved into
`defineTable`.

`db.vars.commitTs` is legal where Convex takes it, and refused where Convex refuses it. A mutation
writes it into a row; an index range bound holds it as `Int64(i64::MAX)` (convex-backend
`range_value`, `crates/common/src/json/query.rs`), so `q.eq(field, db.vars.commitTs)` inside the
mutation matches the rows it wrote with it and nothing committed; a query or mutation a mutation
calls takes it in its arguments (`PendingArgsPolicy::Allow`), a stale-snapshot query included, and
a query that query calls does not; any function inside a mutation may return it
(`deserialize_udf_result_pending`). A validator checks it as `Int64(i64::MAX)` (`check_pending_args`,
`to_document_with_max_commit_ts`): `v.int64()` and `v.commitTs()` hold it, in arguments, return
values and documents alike. A client's or scheduled call's arguments, a `.filter` literal and a
search filter value refuse it (`EMBEDDED_INVALID_ARGUMENT`; convex-backend parses each as a settled
`ConvexValue`), as does the return of a query no mutation called.
