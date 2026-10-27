# Function metadata

A device's `ctx.meta` holds every member Convex's holds for the function's kind, each answering
as convex-backend does (`isolate/src/environment/udf/async_syscall.rs`):

- `getFunctionMetadata()`: the function's name as Convex prints it (no `.js`, a default export
  by its module alone), its component path (`""` for the application), its kind and visibility
  (`crates/kernel/src/handlers/session.rs`).
- `getTransactionMetrics()` (queries and mutations): each of Convex's eleven metrics, its use by
  the core's meter and what is left of the limit in force (`handlers/meter.rs`, `Meter::metrics`), `Infinity`
  in a local function, which no Convex limit binds; the four file metrics count what the
  mutation's `ctx.storage.store` and `get` move (docs/spec/files/storage.md, Counted).
- `getDeploymentMetadata()`: what the deployment answered when the store last connected to it,
  carried on `embedded:pull`'s identity answer and kept in the store (`deployment` in the
  bootstrap table); a store that has never connected refuses it `EMBEDDED_OFFLINE`.
- `getRequestMetadata()` (mutations and actions): a device's run is no HTTP request, so `ip` and
  `userAgent` are null; the request id is minted per top-level run as Convex mints one, before any
  handler runs, and every function the run calls shares it; a scheduled job's run names its job;
  and `authToken` is the token the client's provider last handed the replication session, held in
  memory alone (`Grant.token`, held in the handler's state), null when the run has no identity or the session has
  none.

A nested `runQuery` or `runMutation` takes Convex's `transactionLimits`: each metric it names may
grow that much past what the transaction has spent, never past the limit in force, until the call
ends (`Meter::within`, convex-backend `TransactionLimits::from_budget`). A mutation's
`runQuery(..., { useStaleSnapshot: true })` reads the store as the mutation found it, without the
writes it staged, on a meter of its own whose reads are never charged to the mutation
(`Meter::stale`); a device holds one store state, so its stale snapshot is the current one, and a
query refuses the option as Convex does. On the deployment, a replicated function's nested calls forward both to Convex's own, and each starts
only while its transaction holds back what a call reads before its handler runs (`Meter.CALL`,
`Meter.guard`), queries and mutations alike: one that cannot is refused `EMBEDDED_INADMISSIBLE`
`limitExceeded` with Convex's text for the limit it would cross, catchable, since Convex upgrades a
nested call that crosses a limit while it loads to a system error no caller can catch
(convex-backend `isolate/src/environment/udf/async_syscall.rs` `run_udf`), which a subscription's
sync worker retries without end, holding back every other query of its session.
