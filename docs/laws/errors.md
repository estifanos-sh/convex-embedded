# Errors

Every error a caller can see is typed: an `EmbeddedError` with its `EmbeddedErrorCode` on the
device, and a `ConvexError` whose data carries the code on the deployment, which Convex forwards
where it redacts any other error. A caller branches on the code, never on a message. A write past a
bound, on the device or the deployment, is `EMBEDDED_INADMISSIBLE` with its `refusal` from the one
vocabulary both sides share (`ADMISSION_CODES`, `lib/refusal.ts`: `limitExceeded`): the device's
`EmbeddedError.refusal` and the deployment's `data.refusal` name the same bound for the same
write, a value past the inline bounds and a record past 256 commands among them; a value no
record could spell (one its kind refuses, a set member outside its validator, an `_id` its base
does not hold) is the caller's malformed input, `EMBEDDED_INVALID_ARGUMENT`. A feed read or a
snapshot whose capability the deployment did not mint for the caller, field and seq, a feed read
under one minted at a seq the field's log no longer keeps (a snapshot serves the head, not the log,
so a capability of the caller and field at any seq discloses it), and a first pin whose capability
it did not mint for the caller and field (answered beside the push, never thrown) are that too, and
carry their `refusal` from `CAPABILITY_CODES` (`capabilityMissing`, `capabilityForeign`,
`capabilityStale`, the last a feed read's alone). A write the
deployment settled without applying rejects a same-id retry with its settlement code
(`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`,
`EMBEDDED_REPLAY_RECLAIMED`). An application error the deployment catches to settle a record or
refuse a page (`redacted`) reaches the device only as Convex's production redaction gives it
(convex-backend `application/src/redaction.rs`, `into_error_payload`): every error's message
reads `[Request ID: <id>] Server Error` (a query, which cannot read its request's id, `Server
Error`), a `ConvexError` alone keeping its data beside it (an `EmbeddedError` the data of the
`ConvexError` it is hosted as) and any other error none, while the
deployment's log keeps it whole. A replay settled
`EMBEDDED_REJECTED` because its handler threw a `ConvexError` carries that error's data in its
settlement (`error.data`), as Convex sends a client `errorData`; the device keeps it on the
mutation's receipt beside its code, and the `EmbeddedError` a replay of the id fails with exposes
it as `data`, the value a Convex client reads as `ConvexError.data`. It stays a Convex value
inside the system and is JSON only on the Convex wire. A page refused because its query's handler threw a `ConvexError` carries that error's data the same way, and its watch throws the `ConvexError` a Convex client throws for the hosted query, `data` and all ("Watches", RefusalCodes). No other code carries data. A function cannot learn whether its
deployment redacts, so every deployment does. `lib/error.ts` is the one place that constructs an `Error`; `vp check` refuses one
anywhere else in the package (`shape/no-untyped-error`, `tools/lint/shape.ts`) but at a site that rebuilds
an application's own error crossing a boundary, or source that imports nothing, which carries
`// oxlint-disable-next-line shape/no-untyped-error` and its reason. Beside the runtime,
storage, replication and settlement codes, three name who is at fault:

- `EMBEDDED_INVALID_ARGUMENT`: input a developer passed that the API does not accept — a missing
  document, an ID of another table, a system field written, a value its validator or its
  collaborative kind refuses. Where Convex answers the same input with a documented
  error, the message keeps Convex's text.
  A typed error that surfaces from an API Convex itself refuses with a plain `Error` (a value
  or a page's options a `ctx.db` call refuses, a cursor, a limit) keeps its class and its `code`,
  so `instanceof` and `error.code` work, but its `name` is Convex's, `Error`: `error.name`,
  `String(error)` and the stack header read exactly as on Convex. A failure the core reports
  from a handler carries the thrown error's `name`, which the host's typed error takes; one the
  host raises itself on such input names `Error` at the throw. An error the host raises with no
  Convex counterpart (a closed client, a store's) keeps its `ConvexEmbedded...` name; so does
  one the core refuses a handler's call with (`EMBEDDED_FIELD_PENDING`), which the handler
  receives, and lets through, named `ConvexEmbeddedError`.
- `EMBEDDED_INVARIANT`: an engine or binding assumption broke; no caller can reach it, and its
  message names what broke. It is a bug to report, never a condition to handle.
- `EMBEDDED_DEFINITION`: a schema or function definition the runtime cannot use, or an
  application the bundler cannot build; on the deployment, a component job whose search handle
  names a function the deployed application no longer has ("Search", Handles).

`EMBEDDED_FIELD_PENDING` names a collaborative field whose row the device holds while it holds
only the field's manifest, because no page the device holds discloses it ("Disclosure"): a query
or a mutation reading or writing it is refused only offline, the mutation with nothing committed;
online the query loads it and the deployment runs the mutation. A field a held page discloses whose state has not landed yet is refused only offline: online, a query and a
mutation reading it wait for it to land.

`EMBEDDED_SNAPSHOT_STALE` names a stale view (`useStaleSnapshot`) that answered a snapshot below
its transaction's own (`getSnapshotTs()`), which Convex documents a stale view may choose: a
mutation's search over hosted versions, which must read what every commit before its transaction
wrote, refuses it ("Search", Hosted versions). It is neither unreachable (`EMBEDDED_INVARIANT`) nor
a bound (`EMBEDDED_INADMISSIBLE`). A `retire` job that meets such a view raises nothing: it settles
nothing, wakes a deleted row's pass that waits for it, and its settlement is adopted; no device
path reaches the code.

Two codes name an outcome the caller cannot learn from the call itself:

- `EMBEDDED_STORE_INCOMPATIBLE`: the path holds an outbox this version cannot read ("Contracts",
  The outbox): a header of another version, or a frame of another kind. Open refuses it and leaves
  every byte as it was, and it opens only after the application resets it. A store another
  physical layout wrote, or bytes no engine store holds, is not refused: it is emptied at open and
  its outbox replayed.
- `EMBEDDED_HOSTED_INDETERMINATE`: a hosted mutation or action returned no definitive result
  before the client closed: a socket took it, so the deployment may have committed it, and no
  session is left to send it again. A hosted mutation a replication session's driver ended before
  its answer (a partition move, new options, a failure the session restarts after) is not
  indeterminate: the core keeps one Convex session for its life, as Convex's client keeps one for
  its own, its id and the request id it numbers from held by the store instance it opens and taken
  over by the one it reopens (`store.remote().session()`), every request numbered before a socket
  takes it, so the next driver sends the mutation again under the same session and request id,
  and the deployment, which records each mutation's outcome by the two
  (convex-backend `crates/model/src/session_requests`), runs it once. The session is never written
  to the store: a deployment answers a request under a pair it recorded with that outcome, run or
  not, so a copy of the store's files restored and opened again, numbering from where the copy
  stood, would be answered its original's outcomes for its own writes ("Retention and recovery"). A hosted call otherwise waits as
  Convex's client does, for its reply (an action whose connection was lost fails with Convex's own
  error), and a hosted query the close ends is `EMBEDDED_CLOSED`. Every function of the
  deployment's runs on the core's replication session (`crates/kernel/src/hosted.rs`), the one
  socket an application opens to its deployment. An action goes once on the session's socket, now
  or on the connection being opened, and is never sent again. While no deployment is configured,
  or the session cannot reach it, it is refused `EMBEDDED_OFFLINE`, never queued. A local id among
  its arguments is sent as the hosted id it maps to, waiting for the commit or settlement that
  maps it, and refused `EMBEDDED_DEPENDENCY_FAILED` once no pending write can. A query joins the
  session's query set while the store stands in the identity its watch is made as, every result
  one transition moves reaching the watches together; a mutation waits for a session while none
  runs, goes in request order, is sent again on each new connection and each new driver of the
  core's session under its one request id, and answers once the session's queries read its
  commit, as Convex's `RequestManager` resolves it. A worker that may replay it ("Tabs",
  Handoff) keeps a receipt that the session took it, and a successor core's replay of it is
  `EMBEDDED_HOSTED_INDETERMINATE`: only the session that took it could send it again under its
  request id. With no deployment configured, either is refused
  `EMBEDDED_OFFLINE`.

The client is Convex's `ConvexReactClient` to an application, and refuses `EMBEDDED_UNSUPPORTED`,
when it is constructed or called, what of Convex's surface the device cannot honour, never
ignoring it: the options that configure a socket or a token clock the device does not have
(`webSocketConstructor`, `onServerDisconnectError`, `reportDebugInfoToConvex`,
`authRefreshTokenLeewaySeconds`, `expectAuth`, `initialAuthTokenReuse`; the replication socket is
opened where the store runs, and the core fetches a token when the deployment asks for one),
`prewarmQuery`'s `extendSubscriptionFor` (a prewarmed query is held until its first answer, not for
a time), and the paginated watch of `usePaginatedQuery_experimental` ("Pagination", Paginated). A browsing
context without OPFS is refused `EMBEDDED_UNSUPPORTED` naming OPFS: the store is durable or it
does not open ("Settlement and durability"). A device-only
client's `url` is `EMBEDDED_OFFLINE`: it has no deployment. A device's run of `ctx.auth.signJwt` is refused
`EMBEDDED_UNSUPPORTED` the same way: it signs with the deployment's key, which no device holds,
and the deployment's run of the same mutation signs as Convex's does (`handlers/session.rs`).

A failure crosses the core's wire as a record, never as text a host parses: `Failure` carries the
code (an application's own error has none), the `refusal`, the words, the application error's
`name`, and the `ConvexError` `data` (data without a code is a `ConvexError`); a host's failed
effect is a `HostFailure` of a `kind` (`network`, `refused`, `cancelled`, `provider`) and its
words. A refusal of a handler's port call reaches the handler as an `Error` carrying its `code` and
`refusal` as properties, which a throw that lets it through keeps; no text marks it. A native call that answers no record (open, close, delete) hands its host the same record
as one JSON object of code, refusal and message. `EMBEDDED_RUNTIME` is the code of every failure
of the device-local runtime itself, a tab running another version of the application among them:
`EMBEDDED_PROTOCOL_MISMATCH` names only a wire contract against another: a device's against a
deployment's, or, until a reset ends, the state a deployment's component holds against its code's
("Contracts", Reset), which a hosted call of the state is refused with meanwhile.
