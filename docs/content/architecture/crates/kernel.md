---
title: kernel
description: The core, the device runtime that owns the store, the replication client, the handlers and every watch on one thread.
---

`crates/kernel` is the core every host drives. `Core` owns the store, the replication driver and
its supervisor, the application's handlers (a warm [QuickJS](https://bellard.org/quickjs/) engine over the installed pack), the
call gate and identity admission, the watches and the fan of their subscribers, the
deployment-hosted calls on the session, the scheduler, upload URLs, schema setup, sealed fields
and the device's key, the peer session, and the journal that replays a host's requests into a
reopened store.

## The idea

A Convex deployment is a reactive database: every query function records what it read (its read
set), every commit is checked against the read sets of live subscriptions, and only the queries a
write reaches run again. The kernel brings that model onto the device. Each watch keeps the read
set its last run recorded (`handlers/tracker.rs`), `Readers` indexes those sets by row and by index
range, and a commit reruns only the watches it reaches, publishing the edits between the old and
new answers. Like the deployment, it runs a mutation as one serial transaction against one
store, so no handler sees another's partial writes.

The second idea is ownership by one thread. Rather than locks around shared state, the core is
not `Sync`, and its clippy configuration bans mutexes, channels, threads and sleeping: the host
hands it a turn's inputs and takes the effects back, the [sans-I/O shape](/architecture/crates/remote#the-idea) `crates/remote` also has.
That makes every host drive the same code the same way, and it makes a turn's outcome a function
of its inputs, its time and its entropy alone (`docs/engineering/shape.yaml`, Waits).

Index ranges a watch read sit in an interval tree built as a [treap](https://doi.org/10.1007/BF01940876) ordered by lower end, each
node keeping the highest upper end beneath it (`watches/intervals.rs`), so a written key finds the
watches whose ranges hold it in O(log readers + hits). Its priorities are the readers' ids mixed,
so the tree's shape is a function of its contents.

## Where it sits

- **Depends on:** `storage`, `remote`, `runtime`, `pack`, `binding`, `seal`, `endpoint`, `value`.
- **Used by:** `node` (the addon and the browser module), `host` (the native loop and its ABIs),
  `bench/core` and `bench/peer`.

## The two entry points

- **`Core::call(now, request)`** answers one call of the table at once: store operations through
  `binding::run`, reads through `answer_reads`, the address book's entry for a peer, and transfer
  chunks and appends.
- **`Core::exchange(now, inputs)`** takes one turn: it decodes the queued `CoreInput`s, applies
  them (frames go to the driver, everything else to the core), admits identities, serves calls,
  runs owed watches, wakes sleeping actions, supervises the replication client and runs its turn,
  runs due scheduled jobs, and does at most one bounded unit of store maintenance, migration or
  close. It answers a `Step` (`Busy`, or `Idle` with the instant of its earliest clock) followed by
  the effects the turn released. `Core::run` is the same for a host that already holds the inputs
  decoded.

## Main types

| Type                    | Role                                                                                                             |
| ----------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `Core`, `Step`          | the core and what it owes after a turn                                                                           |
| `Handlers`              | opens the pack, runs queries, mutations and actions, finishes a mutation into the store                          |
| `handlers::Session`     | the core's half of the runtime port: `ctx.db`, ids, files, scheduling, nested calls                              |
| `Meter`                 | Convex's transaction limits, for replicated runs only                                                            |
| `Calls`                 | the call gate: serve, wait for a provider, refuse offline                                                        |
| `Identity`              | auth providers, their tokens, and which identity partition is current                                            |
| `Scope`                 | the workers of a browser or Node storage scope as the leader's core sees them: terms, carried requests, receipts |
| `Watches`, `Readers`    | each watch's read set, and the index from rows and index ranges to the watches that read them                    |
| `Fan`                   | one watch per provider and request, shared by every subscriber                                                   |
| `Outbox`                | the effect queue: answers, publications and settlements leave in order                                           |
| `Syncer`                | what syncs a fence the core asks: `Inline` on the browser module, the host's sync thread elsewhere               |
| `Hosted`                | the deployment's own functions, called over the session                                                          |
| `Replication`, `Client` | the driver's supervisor, and the driver wrapped for the core                                                     |
| `Schedule`              | scheduled jobs and their fenced runs; a replicated mutation's job for a hosted function is held, never leased    |
| `Setup`                 | the schema migration of a newly installed pack, in bounded units                                                 |
| `Journal`               | the inputs a reopened store is asked again                                                                       |
| `Sealer`                | sealed fields: the partition's keyrings, verified once; a call's sealed arguments sealed, an answer's opened     |
| `Slot`                  | the device's key, kept in the host's secret slot for the deployment's principal                                  |
| `Peers`, `Session`      | the device's session members and the book, and the link machine over the store's session                         |
| `Rooms`                 | the device's rooms, seated from the verified logs, framing each record's projection at its commit                |

## A mutation

A `Call` input passes the gate for the current identity. `Handlers` mints the mutation id from
the device's entropy, validates the arguments, and opens a store run, which holds the store's gate
until it ends. The engine runs the handler, seeded from the mutation id, over the `Session` port.
`finish_mutation` checks the result against its validator and Convex's result bound, then one
store transaction commits the rows and the push record. The core marks a pull owed, tells the
watches what changed, and holds the call's answer in the outbox until every watch that change
reaches has published.

## A watch

A `Watch` input joins the fan: a request already watched is shared, and its held answer handed
over. Otherwise the watch is routed: a deployment query becomes a hosted subscription, a
replicated or local query is queued. Running it records its read set in `Readers`. Online, a
replicated query's answer is the deployment's retained copy, loading until that lands; offline,
the local run is the answer. The outbox publishes the answer with the edits from the previous one
(`edits.rs`). A query call (not a watch) is answered by a short-lived watch the core owns.

## Workers and terms

In the browser and in Node, several workers can share one store: every tab's worker, or a thread's.
The host only carries messages; every decision is the leader's core's, in `scope.rs`. A worker
that attaches (`CoreInput::Attach`) brings every request its page has not settled, each marked
with whether it reached a term before; the core judges each one's fate (run it, answer it from
its receipt, report it done, or settle it indeterminate) and keeps as receipts only the answers a
worker still awaits, until that worker acknowledges them (`Ack`) or ends (`Gone`). When the core
hears of a newer or conflicting term (`Heard`), it deposes itself (`CoreEffect::Deposed`); it asks
the host to tell it when a worker ends (`Attend`). Nothing in it waits: a worker's end and a
lock's release arrive as inputs (`docs/spec/runtime/tabs.yaml`, Judge).

## Invariants

- **Order of answers**: one FIFO, and a commit's settlement leaves after the publications it
  caused (`docs/spec/queries/watches.yaml`, Publish; enforced by `.ast-grep/rules/outbox-only.yml`).
- **One watch per provider and request**, closed with its last subscriber (`docs/spec/queries/watches.yaml`, Fan).
- **A query or mutation runs to its end within the turn; a mutation holds the gate; an action
  holds none between effects** (`docs/spec/runtime/handlers.yaml`).
- **Replicated runs are metered to Convex's limits; local runs are not** (`docs/spec/runtime/limits/transactions.yaml`; `docs/spec/runtime/limits/local.yaml`; `docs/spec/runtime/meta.yaml`).
- **A call runs only against an admitted identity** (`docs/spec/sync/auth/partitions.yaml`, Answered, Exclusive).
- **A store instance that ends is reopened on its path**, and the journal asks it again
  (`docs/spec/storage/end.md`, Reopen).
- **A close waits for every upload POST's receipt** (`docs/spec/files/upload.yaml`, Answer, Receipt).
- **One term leads a scope**, its fence above every term its workers heard, and a carried
  request's fate is decided once, by the leader's core (`docs/spec/runtime/tabs.yaml`, Judge).
- **Time comes from the host**: the core's only clocks are the three the Principles name; it
  computes the store's next deadline and the host wakes it there.

## Where the cost lives

- **A commit's reach:** `Readers` finds the watches a changed row reaches by lookup; index
  windows sit in an interval tree, O(log readers + hits) per index.
- **Settlement order:** owed watches and held answers are ordered maps, O(log watches).
- **Publish:** the edits are O(size of both answers); each subscriber is named once.
- **Sleeping actions and upload URLs** are kept in time order, so waking costs the due ones.
- **Scheduling a hosted function** from a replicated mutation checks the name against the pack's
  list of hosted functions, stages the job with the record, and leaves it pending for the replay to
  schedule.
- **Re-reading on an identity change** is O(watches).
- Query rows cost what the store's executor touches (`crates/storage`).

## Further reading

- [How Convex Works](https://stack.convex.dev/how-convex-works), Convex: read sets, subscriptions and serial transactions on the deployment, which the core reproduces on the device.
- [Randomized Search Trees](https://doi.org/10.1007/BF01940876), Seidel and Aragon, Algorithmica 1996: the treap under the index-range interval tree.
- [remote](/architecture/crates/remote#the-idea): the sans-I/O shape `Core::exchange` shares with the driver.
- [execution_size.rs](https://github.com/convex/convex-backend/blob/main/crates/database/src/execution_size.rs), convex-backend: `TransactionLimits`, the meter on replicated runs.
- [Design history](/architecture/decisions) and [influences](/architecture/influences).
