---
title: remote
description: The replication driver, Convex's sync protocol over the device store as a state machine of inputs and effects.
---

`crates/remote` replicates the device store with a Convex deployment. It speaks Convex's sync
protocol (the same messages `convex/browser`'s `BaseConvexClient` sends) and the three embedded
endpoints. It is a state machine: the core gives it an `Input` and drains the `Effect`s it
answers with. It owns no socket, keeps no timer, holds no thread, lock or channel, and runs
`async` nowhere; every wait is a state that a named input ends.

## Where it sits

- **Depends on:** `storage`, `sequence`, `value`.
- **Used by:** `kernel` (which builds the driver, feeds it and supervises it), `binding` (its
  options and tick conversions), `bench`.

## Main types

| Type                     | Role                                                                                                                                           |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `RemoteDriver`           | `open`, `input(now, Input)`, `effects()`, `wake`, `connected`                                                                                  |
| `Input`                  | a command, a socket's connection, frame or close, a token, an upload or download completion, the network                                       |
| `Effect`                 | connect, send, receive (one frame of credit), close, auth, upload, download, cancel, and the turn's tick                                       |
| `Command`                | pull (push and re-run what is owed), identity, authenticate, scope, action, mutation, subscribe, close                                         |
| `Operations`             | the in-flight round trips by op id, one waiter per lane; it outlives a driver and owns the reconnect clock                                     |
| `Session`                | the link, the token and its confirmation, the session id, request numbering, close and silence                                                 |
| `PushLane`, `Settlement` | queued records out as batches; one record's answer applied in one store transaction                                                            |
| `RowsLane`               | the deployment's copies of replicated queries: open, re-run, hold, watch, close, the inbox                                                     |
| `Feeds`                  | one feed per collaborative field a held page discloses, and snapshot installs                                                                  |
| `Uploads`, `Downloads`   | file transfers, which the host performs as HTTP                                                                                                |
| `Hosted`                 | the application's own deployment queries, mutations and actions on the same socket                                                             |
| `Reconnect`, `Silence`   | two of the three clocks                                                                                                                        |
| `Store`                  | the store, fenced to the session's identity partition                                                                                          |
| `Claims`                 | which auth provider holds the session: ranked by whether its source is fresh or its identity served, then by the latest set (used by the core) |
| `RemoteError`            | the crate's error, with its lexicon code                                                                                                       |

## The endpoints

| Endpoint        | Kind            | What the driver asks                                                                                             |
| --------------- | --------------- | ---------------------------------------------------------------------------------------------------------------- |
| `embedded:push` | public mutation | a `batch` of records to replay; an upload's reservation and binding; a snapshot's open and close                 |
| `embedded:pull` | public query    | `identity` (the contract check), `open` and `rerun` of a page, `watch`, the `inbox`, a `feed`, a `snapshot` read |
| `embedded:page` | public mutation | `hold`, `close`, `ack` and `remove` of a held page                                                               |

They are built in `packages/embedded/src/server` (`push.ts`, `pull.ts`, `page.ts`) and exported by
the application. A page open is first a `pull` query (the answer), then a `page` mutation that
holds it, so the deployment fans later changes to it.

## A turn

Each input is one turn. The driver applies it, then runs its lanes in a fixed order: settle and
dispatch the push lane, write the scope, reconcile held pages, land changed page results, then
uploads and downloads, and finally release the turn's tick (the rows and tables it changed, the
settlements it made) for the core's watches.

The push lane keeps at most one batch on the wire, sends it only when no merged record awaits its
feed, and settles in counter order. A record is re-sent on each new connection under the store's
one session id, so the deployment runs it once.

## The clocks

The Principles allow three clocks, each Convex's own. Two are here, in `driver/clock.rs`:

- **Reconnect backoff**, while the network is up and the deployment unreachable: a first wait
  chosen by how the socket closed, doubling to 16 s, with ±50% jitter from the device's entropy;
  stopped while offline, reset once synced.
- **The 60 s silence close** of a socket that hears nothing, counted only while listening and held
  while a frame waits in the host's queue.

The third, a wake at the store's next deadline (a scheduled job, a sleeping action), is the
core's (`crates/kernel/src/lib.rs`); `RemoteDriver::wake` answers the earlier of its two and the
core combines them.

## Invariants

- **No timer, every wait ends on its input** (Settlement and durability, its paragraph on
  replication as a state machine; enforced by `crates/remote/clippy.toml`).
- **One push batch at a time; settlements in order, each one store transaction**
  (Settlement and durability; Admission, `docs/laws/admission.md`).
- **The session is fenced to its identity partition**: a job for an old partition is refused
  (Identity and lifecycle, "Identity partition", "Partition switch").
- **A field is held while a held page discloses it or an own record is pending in it**
  (Pages, "Held"; Disclosure).
- **An upload POST outlives the driver**: a close answers once none is unanswered (Files,
  "Durable").

## Where the cost lives

- Push batches carry up to Convex's array bound of records, or one after a failure. Page re-runs
  go six pages a request; settled rows are released 256 a turn.
- The scope and the re-run backlog are keyed maps, so a change finds the pages it reaches by
  lookup, not by walking every held page. Reconciling watches costs only the pages that came and
  went.
- What grows with data: held pages, one watch subscription per held page, one feed subscription
  per disclosed field.
- Push arguments are written as JSON once, from borrowed values.
- `Claims` keeps an ordered index of the providers that can hold the session, by rank then by
  the stamp of their latest source, so finding the holder or moving one claim costs a logarithm of
  the claims; the latest set of the highest rank holds the session, never the lowest provider
  number, so after a failover the latest carried source wins (Identity and lifecycle).
