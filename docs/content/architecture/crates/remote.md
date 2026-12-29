---
title: remote
description: The replication driver, Convex's sync protocol over the device store as a state machine of inputs and effects.
---

`crates/remote` replicates the device store with a Convex deployment. It speaks Convex's sync
protocol (the same messages `convex/browser`'s [`BaseConvexClient`](https://github.com/convex/convex-js/blob/main/src/browser/sync/client.ts) sends) and the three embedded
endpoints. It is a state machine: the core gives it an `Input` and drains the `Effect`s it
answers with. It owns no socket, keeps no timer, holds no thread, lock or channel, and runs
`async` nowhere; every wait is a state that a named input ends.

## The idea

A replication client has to talk to a network, keep state across reconnects, and react to
timers, and the usual way to write one is around an async runtime: a task per socket, a timeout
per request, a channel between them. That shape puts the protocol's decisions inside whatever
executor the host provides, so it differs between the browser, Node, iOS and Android, and its
behaviour depends on how loaded each one is.

The driver takes the other classic shape, the **[sans-I/O](https://sans-io.readthedocs.io/)** protocol implementation: the protocol
is a pure state machine that consumes events (bytes received, a connection opened or closed, a
completion) and emits actions (send these bytes, open a socket, wake me at this instant), and the
host does the I/O. `crates/remote` became this in the lane that made the driver synchronous
(`Driver::input` replacing its async loop); the host loop and the core follow the same rule
(`docs/engineering/shape.yaml`, Waits). What we added to the pattern is the Events principle: every wait in the
state machine is a state that one named input ends, and only four clocks exist, each one of
Convex's own.

The protocol itself is Convex's. The messages are the ones `convex/browser`'s `BaseConvexClient`
sends, and the reconnect behaviour is [`WebSocketManager`](https://github.com/convex/convex-js/blob/main/src/browser/sync/web_socket_manager.ts)'s: the first backoff chosen by how the
socket closed (`nextBackoff`), doubling to a cap, reset only after the session has synced past
its last reconnect (`hasSyncedPastLastReconnect`). A paused socket during a token change follows
convex-js's [`AuthenticationManager`](https://github.com/convex/convex-js/blob/main/src/browser/sync/authentication_manager.ts). Inbound backpressure leans on the deployment's own bound,
convex-backend's [`SYNC_MAX_SEND_TRANSITION_COUNT`](https://github.com/convex/convex-backend/blob/main/crates/common/src/knobs.rs): a device that reads slowly gets fewer, coarser
transitions and loses nothing (`docs/spec/sync/frames.yaml`, Browser).

## Where it sits

- **Depends on:** `storage`, `sequence`, `seal` (keyrings and sealed fields), `endpoint` (peer
  links), `value`.
- **Used by:** `kernel` (which builds the driver, feeds it and supervises it), `binding` (its
  options and tick conversions), the bench crates and `tools/derive`.

## Main types

| Type                     | Role                                                                                                                                                                       |
| ------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Driver`                 | `open`, `input(input, now, names, effects, out)`, `wake`, `connected`                                                                                                      |
| `Input`                  | a command, a socket's connection, frame or close, a token, a completion, the network, what the core tells it                                                               |
| `Effect`                 | the host's work: connect, send, receive (one frame of credit), mark, close, auth, upload, download, cancel                                                                 |
| `Output`                 | for the caller: a landing, a call's answer, the status, the end, a refusal, query results, a log line                                                                      |
| `Command`                | pull (push and re-run what is owed), authenticate, scope, action, mutation, subscribe, unsubscribe, close                                                                  |
| `Operations`             | the in-flight round trips by op id, one waiter per lane; it outlives a driver and owns the reconnect clock                                                                 |
| `Session`                | the link, the token and its confirmation, the session id, request numbering, close and silence                                                                             |
| `PushLane`, `Settlement` | queued records out, one a call; one record's answer applied in one store transaction                                                                                       |
| `RowsLane`               | the deployment's copies of replicated queries: open, re-run, watch, let go                                                                                                 |
| `Feeds`                  | one feed per collaborative field a held page discloses                                                                                                                     |
| `held`                   | one writer's held collaborative fields and the one call it has on the wire (`docs/spec/sync/push.yaml`, Serial)                                                            |
| `link`                   | the peer link machine: a session's links to its other members, inputs in and effects out like the driver (`docs/spec/sync/peers.yaml`)                                     |
| `link::room`             | one room's stream: its order, its members' links, its wire (signed frames, signed deletes, proofs), withholding, heads and the witness (`docs/spec/sync/peers.yaml`, Room) |
| `Uploads`, `Downloads`   | file transfers, which the host performs as HTTP                                                                                                                            |
| `Hosted`                 | the application's own deployment queries, mutations and actions on the same socket                                                                                         |
| `Reconnect`, `Silence`   | two of the four clocks                                                                                                                                                     |
| `Store`                  | the store, fenced to the session's identity partition                                                                                                                      |
| `Claims`                 | which auth provider holds the session: ranked by whether its source is fresh or its identity served, then by the latest set (used by the core)                             |
| `RemoteError`            | the crate's error, with its lexicon code                                                                                                                                   |

## The endpoints

| Endpoint        | Kind            | What the driver asks                                                                                                                                                                                |
| --------------- | --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `embedded:push` | public mutation | a record to replay (`push`); an upload's reservation (`upload`) and binding (`uploaded`); a held field's `open`; a deployment-decided mutation's `forward`; the device's `directory` row; a `reset` |
| `embedded:pull` | public query    | `identity` (the contract check) and `contract`; a followed field's `tail`; a held field's `chunks`, `status` and `markers`; `resolve`, `owed` rows; the `directory`                                 |

They are built in `packages/embedded/src/server` (`push.ts`, `pull.ts`) and exported by
the application. A page's open is one call of its query's public `_embedded/read` entry with the
query's own arguments, whose answer lands the page under an id the device mints; that open is the
page's watch, which Convex runs again when a row it read changes, so the deployment keeps no
page.

## A turn

Each input is one turn. The driver applies it, then runs its lanes in a fixed order: settle and
dispatch the push lane, write the scope, reconcile held pages, land changed page results, take the
held fields' turn, then uploads and downloads, the directory, keyrings and carried records, and
finally release the turn's tick (the rows and tables it changed, the settlements it made) for the
core's watches.

The push lane keeps at most one call on the wire, carrying its writer's next record, sends the next
on its answer, and settles in counter order (`docs/spec/sync/push.yaml`, Batch, Serial). A record is re-sent on each new connection, and the
deployment answers one it already settled with its receipt, so it runs once.

## The clocks

The rule comes from Replicate, the project before this one, which let time decide in ten
places and paid in each: a sync debounce made clients miss changes, a cursor on `_creationTime`
could skip a mutation still committing
([Replicate #2](https://github.com/trestleinc/replicate/issues/2), Ian Macartney), and
last-write-wins by device clock, heartbeat timeouts, time-based retention and fixed retry delays
decided what the application's events should have. This repository put every deferred callback
behind one seam and ratcheted raw timers shut on 2026-08-28 (`2b76380151`), wrote the Events principle on
2026-10-06 (`9a24ab7399`), and on 2026-10-17 cut the clocks to the three below. The
[history](../decisions.md#history) tells it in full.

The deployment link runs four clocks, each Convex's own. Three are here, in `driver/clock.rs` and the
session's token state:

- **Reconnect backoff**, while the network is up and the deployment unreachable: a first wait
  chosen by how the socket closed, doubling to 16 s, with ±50% jitter from the device's entropy;
  stopped while offline, reset once synced.
- **The 60 s silence close** of a socket that hears nothing, counted only while listening and held
  while a frame waits in the host's queue.
- **The token refetch**, as Convex's `AuthenticationManager` schedules it: once the deployment
  confirms a token, its lifetime less `authRefreshTokenLeewaySeconds` (10 s) later the provider is
  asked again, forced, and a new token goes as `Authenticate` on the open socket.

The fourth, a wake at the store's next deadline (a scheduled job, a sleeping action), is the
core's (`crates/kernel/src/lib.rs`); `Driver::wake` answers the earliest of its three and the
core combines them.

## Invariants

- **No timer, every wait ends on its input** (`docs/spec/sync/driver.yaml`; enforced by `crates/remote/clippy.toml`).
- **One push call at a time; settlements in order, each one store transaction**
  (`docs/spec/sync/push.yaml`; `docs/spec/mutations/admission.yaml`).
- **The session is fenced to its identity partition**: a job for an old partition is refused
  (`docs/spec/sync/auth/partitions.yaml`, Session).
- **A field is held while a held page discloses it or an own record is pending in it**
  (`docs/spec/fields/log.yaml`, Followed; `docs/spec/fields/disclosure.yaml`).
- **An upload POST outlives the driver**: a close answers once none is unanswered
  (`docs/spec/files/upload.yaml`, Answer).

## Where the cost lives

- A push call carries one record. An open or
  a re-run goes one page a request, tiled in that request however many pieces it holds, since a
  page's run seeks its index and spends none of Convex's one paginated read a query; settled rows
  are released 256 a turn.
- The scope and the re-run backlog are keyed maps, so a change finds the pages it reaches by
  lookup, not by walking every held page. Reconciling watches costs only the pages that came and
  went.
- What grows with data: held pages, one watch subscription per held page of a query the app
  subscribes, one feed subscription per field such a page discloses. A reopened store watches the
  pages of the queries the app opens, never every page it holds.
- Push arguments are written as JSON once, from borrowed values.
- `Claims` keeps an ordered index of the providers that can hold the session, by rank then by
  the stamp of their latest source, so finding the holder or moving one claim costs a logarithm of
  the claims; the latest set of the highest rank holds the session, never the lowest provider
  number, so after a failover the latest carried source wins (`docs/spec/sync/auth/claims.yaml`, Latest).

## Further reading

- [Network protocols, sans I/O](https://sans-io.readthedocs.io/), Sans-I/O documentation: the pattern the driver follows.
- [BaseConvexClient](https://github.com/convex/convex-js/blob/main/src/browser/sync/client.ts), convex-js; [WebSocketManager](https://github.com/convex/convex-js/blob/main/src/browser/sync/web_socket_manager.ts), convex-js; [AuthenticationManager](https://github.com/convex/convex-js/blob/main/src/browser/sync/authentication_manager.ts), convex-js: the reference for every wait and clock here.
- [knobs.rs](https://github.com/convex/convex-backend/blob/main/crates/common/src/knobs.rs), convex-backend: where `SYNC_MAX_SEND_TRANSITION_COUNT` bounds the transitions a sync worker queues.
- [How Convex Works](https://stack.convex.dev/how-convex-works), Convex: the sync protocol from the deployment's side.
- [Influences](../influences.md) maps every outside design to where it shows up here.
