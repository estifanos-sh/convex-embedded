# Meta

`ctx.meta` on the device holds every member Convex's holds for the function's kind, answered as
convex-backend answers it.

## Members

| Member                                      | Answer                                                                                                                                                                                                                          |
| ------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `getFunctionMetadata()`                     | the name as Convex prints it (no `.js`, a default export by its module), component path (`""` for the application), kind, visibility                                                                                            |
| `getTransactionMetrics()` (query, mutation) | each of the eleven metrics' use and what is left of the limit in force, `Infinity` in a local function; file metrics count `ctx.storage.store` and `get` (docs/spec/files/storage.md, Counted)                                  |
| `getDeploymentMetadata()`                   | the deployment's answer at the last connection, kept in the store; `EMBEDDED_OFFLINE` before any                                                                                                                                |
| `getRequestMetadata()` (mutation, action)   | `ip` and `userAgent` null; a request id per top-level run, minted before any handler, shared by its calls, a scheduled run's naming its job; `authToken` the provider's last token, in memory, null without identity or session |

## Nested

A nested `runQuery` or `runMutation` may grow each metric its `transactionLimits` names that much
past the transaction's spend, never past the limit in force, until it ends.

## Stale

A mutation's `runQuery(..., { useStaleSnapshot: true })` reads without the mutation's staged writes,
on its own uncharged meter; the stale snapshot is the store's current state; a query refuses the
option.

## Load

On the deployment both forward to Convex's, and a nested call starts only while its transaction holds
back a call's pre-handler reads (`Meter.CALL`), else it is refused `EMBEDDED_INADMISSIBLE`
`limitExceeded` with Convex's text, catchable, where Convex's own is an uncatchable system error its
sync worker retries forever, stalling the session's queries.
