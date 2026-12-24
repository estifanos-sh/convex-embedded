---
title: Design history
description: How the project came to be, from Replicate to one Rust core, then why the device store is our own log-structured engine, why handlers run in QuickJS-ng, and why the device runs a pack compiled ahead of time, with the numbers each decision was made on.
---

This page tells how the project came to be, then the three choices that shape the device more
than any other: the storage engine under the store, the JavaScript engine that runs an
application's functions, and the pack that engine runs. Each choice was settled the way the
project settles design questions: a spike that measures the candidates on the real workload,
counting the work each does (allocations, bytes, blocks read, milliseconds on an idle machine),
and the simplest candidate that wins. The numbers below are the ones recorded when each decision
was made. For the systems these designs borrow from, see [influences](./influences.md).

## History

Convex Embedded is, as its author puts it, "basically a master's thesis of research into
local-first systems, and then high-throughput databases". It went through four stages in a little
over a year, each asking the question the one before left open. Commit ids in backticks are this
repository's; the earlier repositories' are linked.

### The thesis

In the author's words:

> With CRDTs you have to know what the semantics are of the application when you implement them
> (using Yjs or another library), but Embedded is the platform people build on top of, which means
> we don't know what the semantics are for everything, so we have to provide the durable storage
> layer in order for our users to easily encode their own semantics.

That is why the revisions model, and then [the CAS model](./cas.md), came to be. The
argument runs in four steps:

1. **A CRDT library fixes merge semantics in advance.** Replicate's applications had to fight
   them: plain fields went to the last writer by device clock, a status field needed a
   hand-written `resolve` function the library called, deletes were settled by sequence numbers
   outside the CRDT, and a delete the server refused left a tombstone that "simply merging an
   older Yjs snapshot could not undo"
   ([Replicate #9](https://github.com/trestleinc/replicate/pull/9)).
2. **A platform cannot know an application's semantics, so it keeps every write.** The device's
   store keeps each write it made, whether applied, replaced by the deployment or refused
   (`docs/spec/principles.yaml`, NoLoss; `docs/spec/mutations/revisions.yaml`, Archive).
3. **Revisions are that record, in the application's reach**: it lists, reads and restores them
   through its own mutations.
4. **The comparison in the compare-and-swap is the application's own handler.** The deployment
   runs the application's mutation again; where its run writes what the device's run wrote, the
   device's edits go in as authored, and otherwise the deployment's run stands and the device's
   version is kept as a `rejected` revision (`docs/spec/fields/merge.yaml`, Merged, Head, Refused).

The idea is older than its final form. The first durable store (`cdc6e3f336`, 2026-06-23) already
kept "a losing local CAS edit retained for conflict recovery", on top of Loro. What changed over
the next four months was what stood underneath it: Loro, then a CRDT of our own, then a merge
engine, then the application's handler as the only judge.

### Replicate: local-first with CRDTs (2025-09 to 2026-02)

**The question.** Can a sync engine built on CRDTs make a Convex app local-first?
[Replicate](https://github.com/trestleinc/replicate) kept a full copy of the data in client-side
SQLite and synced it through Convex with CRDTs, the application reading through a TanStack DB
collection rather than its Convex queries. In almost half a year of research it went through three
CRDT stacks: RxDB replication
([`5c237737f4`](https://github.com/trestleinc/replicate/commit/5c237737f4), 2025-09-14), Automerge
([`3f0bef7166`](https://github.com/trestleinc/replicate/commit/3f0bef7166), 2025-10-24) and Yjs
([`2e012e7b6d`](https://github.com/trestleinc/replicate/commit/2e012e7b6d), 2025-11-04), over
IndexedDB, LevelDB, SQLite, PGlite and finally wa-sqlite in a worker.

**What it found.** Beside the semantics above, it found that clocks lie. Time decided an outcome
in ten places, and each one broke or had to be tuned:

- a 150 ms debounce on sync "was causing clients to miss intermediate changes" and was removed
  ([`a295b24dbc`](https://github.com/trestleinc/replicate/commit/a295b24dbc));
- ordering by `updatedTime`, which "changed on every update and made stable sorting impossible"
  ([`94aa6e5009`](https://github.com/trestleinc/replicate/commit/94aa6e5009));
- a sync cursor on `_creationTime`, which Ian Macartney of Convex showed can skip a mutation still
  committing, since `_creationTime` can be out of order by up to a theoretical four minutes
  ([Replicate #2](https://github.com/trestleinc/replicate/issues/2)); it became a monotonic
  sequence ([`f62500d9e3`](https://github.com/trestleinc/replicate/commit/f62500d9e3)), then an
  atomic sequence table because `max(seq)` raced
  ([`99cdbf5ae0`](https://github.com/trestleinc/replicate/commit/99cdbf5ae0));
- last-write-wins by device timestamp for plain fields and registers;
- a sync timestamp field injected into every application table;
- presence by heartbeat timeouts
  ([`4cdcf16147`](https://github.com/trestleinc/replicate/commit/4cdcf16147));
- version history with time-based retention periods
  ([`71a49a6a66`](https://github.com/trestleinc/replicate/commit/71a49a6a66));
- debounce and throttle knobs tuned by hand
  ([`ef4e541e24`](https://github.com/trestleinc/replicate/commit/ef4e541e24));
- polling every 10 ms with a 10 s deadline;
- retries on fixed 1, 2 and 3 s delays after recovery flooded the mutation queue
  ([`d15fc2dfe9`](https://github.com/trestleinc/replicate/commit/d15fc2dfe9)).

It found, too, that the developer experience, performance, pagination and scaling all suffered
from the second read path and the full replica. An author defined a separate schema, wired a
component, exported generated endpoints and read through a collection; an application's own
queries could not use Convex's `paginate` or `usePaginatedQuery`, so it loaded whole collections;
and compaction occupied November to January. Convex staff shaped it on record: besides Ian
Macartney's issue, a gap analysis answered Jamie Turner's questions on long histories, schema
migrations, protocol evolution, resets and authorization
([`6880edfc9f`](https://github.com/trestleinc/replicate/commit/6880edfc9f)).

**What it handed on.** A Convex component as the home of sync state. Replicate's was first
"cloned from @convex-dev/sharded-counter"
([`c8f37c4a25`](https://github.com/trestleinc/replicate/commit/c8f37c4a25)), then rebuilt
"following the pattern established by @convex-dev/r2"
([`480da8fef3`](https://github.com/trestleinc/replicate/commit/480da8fef3)), and published as
`@trestleinc/replicate` on 2025-11-06, one of the first third-party Convex components, a month
before Convex opened component authoring to third parties on 2025-12-02 ([Components authoring](https://news.convex.dev/components-authoring/)). It
also handed on typed field kinds, wa-sqlite, and the conviction that the device must run Convex
itself.

### The TypeScript original (2026-03 to 2026-05)

**The question.** Can the device run the application's own Convex functions, unchanged? The first
[convex-embedded](https://github.com/robelest/convex-embedded), written in TypeScript, was inspired
by [Concave](https://concave.dev/), a Convex-compatible backend that runs the same `convex/` folder
self-hosted or embedded in an app; Concave's code was never open, and the runtime was the
project's own. It began on 2026-03-06 as `convex-resolve`, a Yjs sync library that named Concave
and Convex as its two ends
([`49f53a8594`](https://github.com/robelest/convex-embedded/commit/49f53a8594)). Three days later
it had its runtime, a "pure-TypeScript Convex runtime that runs entirely in the browser",
"Ported from convex-test"
([`61f5cbe4c8`](https://github.com/robelest/convex-embedded/commit/61f5cbe4c8)), over a wa-sqlite
worker ([`8b00d6058c`](https://github.com/robelest/convex-embedded/commit/8b00d6058c)).

**What it found.** Yes: a standard `ConvexClient` pointed at the local runtime ran queries,
mutations and pagination on the device, and by May with Convex's pagination
([`ccf93fa2e1`](https://github.com/robelest/convex-embedded/commit/ccf93fa2e1)). Yjs fields still
rode on top, and time still decided things: a deferred scheduler with an "optimistic protection
window" ([`3cc06348e0`](https://github.com/robelest/convex-embedded/commit/3cc06348e0)) and a
replay grace period ([`bf95379d73`](https://github.com/robelest/convex-embedded/commit/bf95379d73)).

**What it handed on.** Plain Convex as the surface (the first Principle), Convex pagination on the
device, bundler plugins in place of a CLI
([`2acc32db99`](https://github.com/robelest/convex-embedded/commit/2acc32db99)), and the need for a
faster engine. Its last commit is
[`8c90895477`](https://github.com/robelest/convex-embedded/commit/8c90895477) (2026-05-28); the
repository is archived.

### Turso and Convex's Rust client on WebAssembly (2026-06 to 2026-09)

**The question.** Can the engine be Rust, one engine everywhere, with the browser on WebAssembly?
This repository began on 2026-06-08 as TypeScript over Turso (`b192608eab`), with a Rust storage
crate the same night (`acfd457a7a`); by 2026-06-13 storage was Rust on SeaQuery and Turso, behind
native and WebAssembly boundaries, over OPFS (`b9ff3449d1`). On 2026-06-23 Convex's Rust client
was vendored (`d810e9649a`) and the replication crate ran its `convex` 0.10.4 `base-client` on
`wasm32` (`d3fe0bd645`): the Convex client, though not its runtime, on WebAssembly. The TypeScript
original had already run WebAssembly (wa-sqlite); what moved was the engine, store and sync client
together, into Rust, and Turso was what made a Rust store in the browser possible. The same day
brought the durable store with its revisions (`cdc6e3f336`) and the Embedded component
(`b12803fdb8`).

**What it found.** Loro replaced Yjs for fields at the restart. On 2026-08-23 Loro, compiled to
WebAssembly, ran inside the hosted component (`0da8c977cc`); a CRDT of our own was specified on
2026-08-31 (`1837c9eba0`). On 2026-09-07 the component moved to TypeScript "instead of
WebAssembly", since "a Loro update is opaque" to it (`d04752f7fe`), and Loro left with 2,792,334
bytes of WebAssembly (`72113ee8e5`); on 2026-09-12 the CRDT engine gave way to merge
(`38e0df6276`). Rust in WebAssembly inside Convex was rejected for good, since it reloads the
whole module on every function call. Clocks were cut here too: on 2026-08-28 every deferred
callback went behind one scheduler seam and raw timers were ratcheted shut (`2b76380151`).

**What it handed on.** A Rust core, the store behind a port, typed refusal codes, and the
realization that the store needs no SQL.

### High-throughput databases and runtimes (2026-09 to today)

**The question.** What would the fastest correct system look like if the whole stack is ours? The
goal to beat IndexedDB on every workload, and the question "why does the engine need SQL at all?",
led to `crates/lsm` on 2026-09-25 (`109fe01b44`) and Turso's departure the next day (`f143ffe314`,
`e80fb471e1`), told in [the store's section](#why-the-store-is-its-own-log-structured-engine). On
the same day the vendored Rust client gave way to our own sans-I/O sync client, "the state machine
BaseConvexClient was" (`3501859303`). The sources now came from the RocksDB, LevelDB, WiscKey and
Pebble line, TigerBeetle's pacing and sans-I/O protocol libraries
([influences](./influences.md)).

**What it found.** On 2026-10-03 plain fields became plain Convex: the deployment's run of the
mutation is the truth, and the refusing plain-field CAS with `EMBEDDED_CONFLICT` went away
(`926c4c8145`). On 2026-10-11 the merge model was chosen over an explicit edit API and a CRDT
protocol, because Convex is the specification: permission checks run on current data and there is
no new API. It still decides every write; what changed in November is where most fields are kept
and which state their handler reads (below). Eg-walker (`9e99e22ba4`) and FugueMax (`479d891ea4`) placed text,
and by 2026-10-14 the sequencer component (`8ee26ec600`) and `crates/sequence` (`d951a51cd4`)
replaced the old engines (`81ba0f56d7`, `78a4915d4e`). On 2026-10-17 handlers moved to
[QuickJS-ng](#why-handlers-run-in-quickjs-ng) (`04c0e75b53`); on 2026-10-19 the core took over
running every handler (`61ba8162fe`) under one native host loop (`3b73eaf987`), for Swift
(`f16b44ea26`), Kotlin (`1cc1e90ee7`) and React Native without Expo (`9fa772d821`).

**What it handed on.** The product as it stands: one Rust core, thin hosts, the CAS and revisions
model, and a typed specification (`99d3e9f6e3`, `cd8225c65c`).

**November.** The same stage went on to settle what a beta needs. From 2026-11-15 the fields the
chunk core can hold (texts, sets, counts, lists and trees of plain values, maps of them) moved off
the field log onto chunks, "hybrid H" (`cdc58b40a6`, `ac1296fafb`): a held field's record replays
at the head, its handler reading the field as the writes before it left it, as Convex's queued
mutations do, and the field log remains for rich texts and nested lists
([the CAS model](./cas.md)). From 2026-11-17 devices of one principal share writes
directly, as signed effects over an iroh-compatible endpoint with no I/O of its own
(`7118fe26b4`, `0ec4f4e791`), on every host by 2026-11-21 (`08aa847ee7`). The same week brought
end-to-end sealed fields: the sealing crate and its frozen layouts (`9b08e45f29`), keyrings in the
component (`4fb48807bf`), envelopes under AES-256-GCM-SIV (`242080f3e9`) and the `e.sealed` and
`e.readers` schema surface (`cad7410bc8`); and on 2026-11-19 every store was sealed at rest under
AES-256-GCM (`ec008e5dd2`). On 2026-11-25 the outbox became the store's log, one file and one
write a commit (`dd36d73ce5`); on 2026-11-26 the npm package split into a main package and its
platform and React Native packages (`fda5038c9e`), and validation became executable models in
Lean and one seeded whole-system oracle (`21d78473e3`, `e109b807e5`).

### The pauses, and the turn

The gaps between the stages, such as 2026-05-28 to 2026-06-08, are pauses, not missing records.
In the author's words, "each iteration felt like hitting a brick wall; I so desperately wanted
something that just felt perfect". Replicate, the TypeScript version, and the first Rust version
without QuickJS and the log-structured engine "just felt so bad"; "without QuickJS we would have
had to create so much more work, and each task felt daunting without a clear way to come up with
an incredible design."

QuickJS-ng and the log-structured engine are where the design came together, because each removed
a whole category of work. One JavaScript engine replaced four, and moved the handler's `ctx`,
entropy and clock out of each host's code into the core
([QuickJS-ng](#why-handlers-run-in-quickjs-ng)). And the store took the shape of the system: ordered
keys, point reads, range scans, range deletes and atomic batches, with no query planner
([the store](#why-the-store-is-its-own-log-structured-engine)).

### Timeline

| Date       | Stage      | Event                                                                     | Commit                                                                                                                                                       |
| ---------- | ---------- | ------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 2024-09-20 | Convex     | Components in beta (convex 1.16.1)                                        | —                                                                                                                                                            |
| 2025-09-14 | Replicate  | Starts on TanStack DB, RxDB and Convex; the sync debounce removed         | [`66e1ba9a84`](https://github.com/trestleinc/replicate/commit/66e1ba9a84), [`a295b24dbc`](https://github.com/trestleinc/replicate/commit/a295b24dbc)         |
| 2025-10-24 | Replicate  | Its own component, from sharded-counter; Automerge replaces RxDB          | [`c8f37c4a25`](https://github.com/trestleinc/replicate/commit/c8f37c4a25), [`3f0bef7166`](https://github.com/trestleinc/replicate/commit/3f0bef7166)         |
| 2025-11-04 | Replicate  | Yjs replaces Automerge; the component follows r2's pattern                | [`2e012e7b6d`](https://github.com/trestleinc/replicate/commit/2e012e7b6d), [`480da8fef3`](https://github.com/trestleinc/replicate/commit/480da8fef3)         |
| 2025-11-06 | Replicate  | `@trestleinc/replicate` on npm; Jamie Turner's questions answered         | [`6880edfc9f`](https://github.com/trestleinc/replicate/commit/6880edfc9f)                                                                                    |
| 2025-12-02 | Convex     | Component authoring opened to third parties                               | —                                                                                                                                                            |
| 2025-12-05 | Replicate  | Ian Macartney: the `_creationTime` cursor can miss commits                | [#2](https://github.com/trestleinc/replicate/issues/2)                                                                                                       |
| 2025-12-23 | Replicate  | The timestamp cursor becomes a monotonic sequence                         | [`f62500d9e3`](https://github.com/trestleinc/replicate/commit/f62500d9e3)                                                                                    |
| 2026-02-03 | Replicate  | Last design commit: counter, register and set fields                      | [`f21c275126`](https://github.com/trestleinc/replicate/commit/f21c275126)                                                                                    |
| 2026-03-06 | TypeScript | `convex-resolve`, inspired by Concave                                     | [`49f53a8594`](https://github.com/robelest/convex-embedded/commit/49f53a8594)                                                                                |
| 2026-03-09 | TypeScript | Its own TypeScript runtime, ported from convex-test, over wa-sqlite       | [`61f5cbe4c8`](https://github.com/robelest/convex-embedded/commit/61f5cbe4c8), [`8b00d6058c`](https://github.com/robelest/convex-embedded/commit/8b00d6058c) |
| 2026-05-25 | TypeScript | Convex pagination on the device                                           | [`ccf93fa2e1`](https://github.com/robelest/convex-embedded/commit/ccf93fa2e1)                                                                                |
| 2026-06-08 | Turso      | This repository: TypeScript over Turso, then a Rust storage crate         | `b192608eab`, `acfd457a7a`                                                                                                                                   |
| 2026-06-23 | Turso      | Convex's Rust client on `wasm32`; the durable store with revisions        | `d3fe0bd645`, `cdc6e3f336`                                                                                                                                   |
| 2026-08-23 | Turso      | Loro as WebAssembly inside the hosted component                           | `0da8c977cc`                                                                                                                                                 |
| 2026-08-28 | Turso      | One scheduler seam; raw timers ratcheted shut                             | `2b76380151`                                                                                                                                                 |
| 2026-09-07 | Turso      | The component in TypeScript; Loro deleted                                 | `d04752f7fe`, `72113ee8e5`                                                                                                                                   |
| 2026-09-25 | Databases  | The log-structured engine; the store runs only on it                      | `109fe01b44`, `f59505af9e`                                                                                                                                   |
| 2026-09-26 | Databases  | The SQL layer and Turso deleted; our own sans-I/O sync client             | `f143ffe314`, `e80fb471e1`, `3501859303`                                                                                                                     |
| 2026-10-03 | Databases  | Plain fields are plain Convex                                             | `926c4c8145`                                                                                                                                                 |
| 2026-10-06 | Databases  | The Principles, the third "Events, never elapsed time"                    | `9a24ab7399`                                                                                                                                                 |
| 2026-10-12 | Databases  | The sequencer component and `crates/sequence`                             | `8ee26ec600`, `d951a51cd4`                                                                                                                                   |
| 2026-10-17 | Databases  | QuickJS-ng; the device's clocks cut to Convex's three                     | `04c0e75b53`                                                                                                                                                 |
| 2026-10-19 | Databases  | The core runs every handler; Swift, Kotlin, React Native on one host loop | `61ba8162fe`, `3b73eaf987`                                                                                                                                   |
| 2026-10-22 | Databases  | The CAS model written down                                                | `532cf1a7ab`                                                                                                                                                 |
| 2026-10-28 | Databases  | The specification as typed YAML rules                                     | `cd8225c65c`                                                                                                                                                 |
| 2026-11-15 | Databases  | Held fields on chunks ("hybrid H")                                        | `cdc58b40a6`, `ac1296fafb`                                                                                                                                   |
| 2026-11-17 | Databases  | The peer endpoint; the sealing crate                                      | `7118fe26b4`, `9b08e45f29`                                                                                                                                   |
| 2026-11-19 | Databases  | Every store sealed at rest under AES-256-GCM                              | `ec008e5dd2`                                                                                                                                                 |
| 2026-11-20 | Databases  | Sealed envelopes under AES-256-GCM-SIV; `e.sealed` and `e.readers`        | `242080f3e9`, `cad7410bc8`                                                                                                                                   |
| 2026-11-21 | Databases  | Peer sessions on every host                                               | `08aa847ee7`                                                                                                                                                 |
| 2026-11-25 | Databases  | The outbox is the store's log, in one file                                | `dd36d73ce5`                                                                                                                                                 |
| 2026-11-26 | Databases  | The npm package split by platform; the Lean oracle                        | `fda5038c9e`, `21d78473e3`                                                                                                                                   |

### Convex primitives

Convex's own releases made a faster Embedded possible over time, and since 2026-10-16 the rule is
to use what Convex gives rather than hand-roll it. Each primitive below is named as convex-js's
[changelog](https://github.com/convex/convex-js/blob/main/CHANGELOG.md) names it, dated by its npm
release where the date is recorded.

| Primitive                                                    | Convex release                                              | Adopted                                                           | What it replaced or made possible                                                                 |
| ------------------------------------------------------------ | ----------------------------------------------------------- | ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------------- |
| Components                                                   | 1.16.1, 2024-09-20 (beta); third-party authoring 2025-12-02 | Replicate 2025-10-24; this repository 2026-06-23 (`b12803fdb8`)   | sync state kept in the component, out of the application's tables                                 |
| `maximumRowsRead`, `maximumBytesRead` on `PaginationOptions` | 1.32.0, 2026-02-18                                          | 2026-06-23 (`b12803fdb8`)                                         | a page's read budget as Convex counts it, on the device as on the deployment                      |
| `ctx.meta.getFunctionMetadata()`                             | 1.36.0, 2026-04-22                                          | 2026-06-23 (`b12803fdb8`)                                         | the component knows its own path                                                                  |
| `ctx.meta.getTransactionMetrics()`                           | 1.36.0, 2026-04-22                                          | 2026-08-28 (`331c65c32d`)                                         | the component's meter reads the capacity left instead of estimating it                            |
| `ctx.meta.getRequestMetadata()`                              | 1.38.0, 2026-05-08                                          | 2026-06-23 (`d5a2fba3ad`); every member 2026-10-16 (`3c0f611f5e`) | the device answers every `ctx.meta` member Convex does                                            |
| `transactionLimits` on nested `runQuery` and `runMutation`   | 1.41.0, 2026-06-09                                          | 2026-06-23 (`d5a2fba3ad`)                                         | nested calls bounded by Convex itself                                                             |
| `useStaleSnapshot` on `runQuery`                             | 1.42.0, 2026-06-24                                          | 2026-10-16 (`3c0f611f5e`)                                         | reads outside a mutation's conflict set, on the device and in the component's search              |
| `ctx.db.vars.commitTs`, `v.commitTs()`                       | 1.43.0, 2026-07-31                                          | 2026-08-05 (`534e542f27`)                                         | order by commit, which "strictly follow[s] commit order, unlike the `_creationTime` system field" |
| `docValidator`                                               | 1.44.0, 2026-08-13                                          | 2026-09-21 (`dddc99f427`)                                         | —                                                                                                 |
| `FunctionReference_future`                                   | 1.46.0, 2026-09-16                                          | 2026-10-13 (`d38187aeb3`)                                         | typed push batch callbacks                                                                        |
| `ctx.meta.getSnapshotTs()`                                   | 1.47.0, 2026-10-15                                          | 2026-10-16 (`15c3868cfb`)                                         | a run's snapshot on Convex's commit clock, on the device and in the sequencer                     |
| `ctx.storage.store()` and `ctx.storage.get()` in mutations   | 1.48.0, 2026-10-22                                          | 2026-10-23 (`303713ac85`)                                         | a replicated mutation stores a file on the device, offline included                               |
| `v.function()`                                               | 1.49.0                                                      | 2026-10-30 (`996bd4621f`)                                         | function handles validated on the device and the deployment                                       |
| `ScheduledFunctionCancelingItself`                           | 1.50.0                                                      | 2026-11-17 (`4fbb13abc4`)                                         | a mutation cannot cancel its own scheduled function, on the device as on the deployment           |

Adoption followed release closely: `transactionLimits` two weeks after it shipped, `commitTs` five
days after, `getSnapshotTs` the next day.

Every module Embedded registers functions from, and each replicated module of the notes demo,
exports `experimental_reuseContext` (docs/engineering/shape.yaml, State), so a push evaluates none
of the runtime: on the pinned local backend on 2026-12-23, an empty mutation that imports the server
runtime and a transport took 1.13 ms p50 against 1.15 for a bare one while its context was reused,
and 6.76 ms against 3.34 when it was not. A deployment quiet long enough for Convex to drop its
contexts pays that evaluation again on its next push, in each of the four contexts an insert's push
starts: about 3.4 ms for the 1,482 KiB the server entries load, and unmeasured for the 1,807 KiB the
component's `fields` module loads.

## Why the store is its own log-structured engine

**Where it started.** Until late September 2026 the device store was built on [Turso](https://github.com/tursodatabase/turso), a Rust
rewrite of [SQLite](https://sqlite.org/), vendored into the tree (285,780 lines of `turso_core`). The store wrote its
documents, indexes, ledger and replication state as SQL tables, and in the browser Turso ran as
WebAssembly over [OPFS](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system) inside the store's worker.

**What the measurements showed.** The goal set for the browser store was to beat [IndexedDB](https://www.w3.org/TR/IndexedDB/) on
every workload and to be much faster at hydration. Measured in Chromium against IndexedDB and a
prototype of the engine that replaced Turso, in milliseconds:

| Workload            | IndexedDB | Turso                    | New engine |
| ------------------- | --------- | ------------------------ | ---------- |
| Load 10k rows       | 2,103     | 2,747                    | 284        |
| Load 100k rows      | 25,001    | 45,325                   | 4,007      |
| Open                | 0.1–2     | about 70 (WebKit 200)    | 6–7        |
| Hydrate 10k         | 40        | 72                       | 22         |
| Hydrate 100k        | 372       | 589                      | 261        |
| Filter, 200 queries | 136       | 68                       | 37         |
| Point read, 200     | 12        | 9.6                      | 6.3        |
| Durable write, 200  | 77        | 63 (no flush per commit) | 57         |

Four costs stood behind those numbers:

- **Size.** The Turso artifact was 6.69 MB (1.83 MB [brotli](https://www.rfc-editor.org/rfc/rfc7932)). Turso's own code was 1.50 MB of a
  6.14 MB module, almost all of it SQL machinery: its bytecode VM 191 KB, translation and the
  optimizer about 550 KB. The engine that replaced it was
  105 KB (39 KB brotli). The artifact's size was most of the gap in open time and in WebKit's
  compile of the module.
- **Space.** The bench's issue-tracker workload (`packages/embedded/bench/linear`) at 10k issues
  stored a 95.1 MiB file, 5.4 times the application's JSON, where IndexedDB held 20.6 MiB. One
  bookkeeping table alone was 49.0 MiB.
- **Write path.** SQLite's write-ahead log is checkpointed back into the database file: Turso's
  automatic checkpoint backfilled about 150 log pages inside a commit about every 21 commits, so a
  commit's latency depended on which commit it was. Opening wrote the log again (2.4–2.6 ms, 4
  writes and 5 flushes).
- **A planner the store did not need.** Every query a Convex function runs is a range of one
  index. The planner added cost without choice: a cold pull of 10 pages took 9.5 s until every
  statement named its index (`INDEXED BY`), because the planner mis-costed a composite key.

The question "why does the store need SQL at all?" settled it. The store needs ordered keys,
point reads, range scans, range deletes and atomic batches, which is what an LSM engine is.

**The move.** `crates/lsm` was written as an ordered key-value engine with transactions over an
abstract file interface. For one day the store ran a transitional SQL layer over it; then every
area moved to typed keyspaces and the SQL layer (parser, planner, executor and catalog) was
deleted on 2026-09-26, 81 files changed, 1,162 lines added and 5,063 removed. Turso left the build
the same day. There was no switch between the two backends and no migration: a store written by
the old layout opens empty, as every layout change does before release (`docs/spec/storage/layout.md`,
Emptied).

**What it gave.** Measured after the move:

- The shipped browser module is 1,046,901 bytes brotli without Turso's crates (about 1.77 MB of
  them); the engine adds 45,883 bytes.
- The issue-tracker workload at 10k stores 7.4 MiB, against IndexedDB's 13.7 MiB.
- Barrier syncs for maintenance on Apple platforms and values kept in the memtable took a
  keystroke from 754 to 599 µs, and a hot memtable read from 0.46 to 0.26 µs.
- Folding at the backlog and syncing only at fences took a 50 MiB file's write from 2.2–2.6 s to
  0.52–0.67 s.

The engine's own measurements (its Bloom filters, block cache, compaction pacing and barriers) are
on the [lsm page](./crates/lsm.md), with the designs they come from.

**Since.** Two later changes went through the same engine. On 2026-11-19 every unit it writes (a
log frame, a segment block, a manifest slot, an arena record) became one AES-256-GCM message under
a key the host keeps in its secret slot, the tag replacing the unit's checksum
(`docs/spec/storage/cipher.md`). On 2026-11-25 the store's log moved into the outbox: each commit
is one frame holding the calls it committed and the engine's batch, one write and one seal a
commit, where the store had written its log and the outbox apart (`docs/spec/storage/outbox.md`,
Batch).

**What it cost.** The engine is ours to keep: `crates/lsm` was about 6,800 lines at the move and
the typed keyspaces about 8,900; today they are about 11,200 and 14,300. Open is 6–7 ms where IndexedDB opens in under 2. Block compression bought
space (19.9 to 7.4 MiB) but cost load time (1,028 to 1,358 ms), and was removed again in favour of
raw blocks and fewer syncs. [LZ4](https://github.com/lz4/lz4/blob/dev/doc/lz4_Block_format.md) blocks came back once device storage was the larger cost: a
narrow row keeps 44% of its bytes and a wide one 77%, for 0 to 15% more ingest time
(`docs/engineering/size.yaml`, Blocks). Some designs were tried and reversed on measurement, such
as WiscKey's key-value separation ([lsm](./crates/lsm.md)).

**What was not chosen.** [redb](https://github.com/cberner/redb) pays a copy-on-write path per commit: a six-key commit took
135–231 µs against the engine's 14–24 µs. [LMDB](http://www.lmdb.tech/doc/) needs `mmap`, which WebAssembly does not have. [sled](https://github.com/spacejam/sled)
had high space amplification. SQLite in any form is a closed question: what it adds is a query
planner the store does not use. The engine's own design is on the [lsm page](./crates/lsm.md).

## Why handlers run in QuickJS-ng

**Where it started.** At first each host ran an application's functions in its own JavaScript
engine: [V8](https://v8.dev/) in Chromium and Node, [JavaScriptCore](https://docs.webkit.org/Deep%20Dive/JSC/JavaScriptCore.html) in Safari and Bun, [Hermes](https://github.com/facebook/hermes) in React Native. That
gave the device four engines whose answers differed from Convex's V8 wherever their built-ins did
(Hermes's `Intl`, Safari's ICU), and it put the handler, its `ctx`, its entropy and its clock in
each host's code rather than the core's.

**The spike.** Four engines ran the same workloads embedded in the core, on the iOS simulator
with JIT off (as Hermes and iOS's JavaScriptCore always run on device):

| Engine         | Cold start | Footprint | Summed p50 per operation | Peak on the items workload |
| -------------- | ---------- | --------- | ------------------------ | -------------------------- |
| QuickJS-ng     | 0.637 ms   | 9.13 MiB  | 1,050 µs                 | 9.3 MiB                    |
| Hermes         | 1.53 ms    | 10.2 MiB  | 1,680 µs                 | 17.7 MiB                   |
| V8             | 1.68 ms    | 11.9 MiB  | 2,100 µs                 | 34.5 MiB                   |
| JavaScriptCore | 6.17 ms    | 12.5 MiB  | 3,150 µs                 |                            |

Cold start and memory were the criteria, then per-operation cost; [QuickJS-ng](https://github.com/quickjs-ng/quickjs) led on each. It also
builds as C for every target the core does, `wasm32-wasip1` included, so one engine runs inside
the core on every host, and V8's Rust embedding had no prebuilt for Android's aarch64. QuickJS-ng was
chosen on 2026-10-17, and two days later the core took over running every handler: the hosts hold
no realm of the application's, no `ctx` and no entropy or clock swap (`docs/spec/runtime/handlers.yaml`,
Owned).

**What we changed in QuickJS-ng.** The engine is QuickJS-ng 0.17.0, fetched by digest
(`tools/sources.ts`) and patched by `crates/runtime/quickjs/convex-embedded.patch`, the ports
below, `crates/runtime/quickjs/prototype-marks.patch`, `crates/runtime/quickjs/json.patch` and
`crates/runtime/quickjs/lazy-atoms.patch`. The patches make it answer as Convex's V8 does and run
the core's workloads cheaply:

- V8's error messages and callee names, and code generation from strings and dynamic `import`
  refused with V8's text.
- Time in UTC, as Convex runs every function with `TZ=UTC`; `Date`, `performance.now`,
  `Math.random` and `crypto.getRandomValues` read the run's time and seed, so a replay on the
  deployment draws what the device drew.
- An interrupt counter, so a replicated run's 1 s limit is counted in polls rather than wall time:
  10⁹ polls a second, the highest rate measured across six workloads against V8's seconds.
- Continuation data, as V8 keeps for [`AsyncLocalStorage`](https://nodejs.org/api/async_context.html).
- A shorter await path. Measured in instructions: an `await` went from 5,720 to 1,162, an awaited
  read from 13,393 to 9,156, and an empty handler from 9,150 to 7,573; 16 awaits went from 3.64 to
  1.00 µs, where V8 takes 1.4 µs.
- Each allocation size class keeps its last emptied arena, and a run collects no cycle garbage:
  a keystroke's run 25.8% faster with peak memory 441 KB to 350 KB, a 500-row page's peak 2.17 MB
  to 411 KB.
- Two of [Bellard's](https://github.com/bellard/quickjs) 2026 interpreter commits, each a patch of
  its own after ours: `set_loc_check` (31ef02b), which drops the `dup` and `drop` around a `let`
  local's assignment, and `slice`/`splice` on a plain array (42d08be), which moves a spliced tail
  with `memmove` instead of a property get and set per element. Counted on the merge engine: 1.8%
  fewer instructions replaying an editing trace, 8.1% on a three-writer race, and 12.5% on a race
  ten times as long. His inlined equality and float comparisons measured no win on our code and
  were left out; his global variables as closure references measured at most 1.9% even as a
  ceiling and were not ported.
- The interpreter loop calls the helpers of its cold opcodes, its throws and the collector's
  phases out of line (`crates/runtime/quickjs/interpreter.patch`), so V8's optimizing tier
  compiles a 48 KB loop of the hot opcodes in 9.9 MiB instead of a 76 KB one in 18.4 MiB
  (`docs/engineering/size.yaml`, Compiles).
- The pack compiler specialises the code it writes (`crates/runtime/quickjs/specialise.patch`): a
  definite-initialisation pass drops every temporal-dead-zone check it proves, a local's or an
  argument's property read and a comparison with its branch each become one opcode, Math's
  number functions are called in place while `Math` still holds them, and a global read hits a
  per-context slot cache. Counted in instructions: an editing trace's replay 32.54 G to 28.88 G
  (11.3% fewer) and a three-writer race 150.49 G to 137.58 G (8.6% fewer), on top of the ports
  above.
- `JSON.stringify` writes keys, strings and numbers straight into its output, reads a plain
  object's keys and values from its shape, and keeps its cycle stack in C; `JSON.parse` builds an
  object from the shape the previous object at its depth took while the keys follow it, and
  defines the rest in place; a number's string takes Schubfach's shortest digits, which V8's
  agree with on 20 M doubles where QuickJS's own search printed 34,761 of them longer. Each
  nesting level costs no more stack than before. Measured in instructions on 2,000 handler rows:
  stringify 64.5 M to 17.0 M, parse 38.4 M to 27.2 M, `String` of a double 2,951 to 1,713.
- `Object.prototype` and `Array.prototype` are marked as prototypes when a context is created, as
  Bellard's QuickJS marks them, so an index property added to either takes arrays off their fast
  path (`crates/runtime/quickjs/prototype-marks.patch`).
- A pack's atoms are interned at first touch rather than at install
  (`crates/runtime/quickjs/lazy-atoms.patch`): the pack carries a hash index of its atom table, and
  an atom is interned the first time a lookup, a bytecode read or a function body names it. On a
  returning launch's first query the atoms interned went from 9,118 to 3,915 and QuickJS's heap
  from 2,290,144 to 2,053,200 bytes.

Around the patch: application modules evaluate at their first call, as Convex loads only the
called function's module graph, which took the engine's heap at 400 modules from 15.38 MB to
1.59 MB. WebAssembly was removed from the device (1.50 MB raw of the browser module). A nested call
reuses the value its caller already decoded, and is metered to Convex's limits. The compatibility
gate runs every function of a gate application on both engines and compares the answers row by
row (`node tools/build.ts runtime --gate`).

**`Intl`.** The device's `Intl` is [ICU4C](https://icu.unicode.org/) 77.1 over the exact ICU data file Convex's runtime hands
V8, pinned by digest; the rule was that [ICU4X](https://github.com/unicode-org/icu4x) would replace it only if it differed on no gate
row. ICU4C is called from Rust through its C API, the C++ glue (2,210 lines) deleted, and
patched only to read its data an item at a time from the pack ([icu](./crates/icu.md)).

## Why the device runs a pack

**What a pack is.** The device pack is everything the engine reads, compiled at build time: the
application's module bytecode, the runtime's JavaScript as bytecode, and Convex's ICU data
(10,822,192 bytes), each a section named by its digest beside a manifest. Its format is on the
[pack page](./crates/pack.md).

**Why bytecode ahead of time.** [QuickJS](https://bellard.org/quickjs/) can load serialized bytecode without parsing, so the
shipped engine is built without its parser (`QJS_DISABLE_PARSER`), 158 KB less object code, and a
cold start skips the parse: loading bytecode saved 1.24 ms of the 1.88 ms that parsing source
took in the engine spike. Recording each function's metadata at build time too took install from
11.71 to 11.18 ms. The cost moves to the build machine.

**The pack compiler.** The bundler runs the `pack` binary, the runtime crate built with its
`compile` feature (`node tools/build.ts packer`), so the compiler is the same engine the device
runs, with its parser. It ships beside the Node addon in each platform package
(`@estifanos-sh/convex-embedded-darwin-arm64`, `@estifanos-sh/convex-embedded-linux-x64-gnu`).
Because a project's CI may be Linux, `node tools/build.ts linux` builds the linux-x64-gnu compiler
in Docker (`tools/linux.Dockerfile`, Debian bookworm, glibc 2.36). The bundler refuses a compiler
built for another engine than the package's.

**Verification and installation.** QuickJS reads bytecode without checking it, so a manifest
naming another engine is refused before anything is read, and a host verifies each file once, as
it places it ([pack](./crates/pack.md); `docs/spec/runtime/pack/manifest.yaml`,
Verified). A build given a signing key signs the manifest with Ed25519, and the core verifies it
under the public key the build wrote into the application's code at every open, before any byte of
the pack runs; a schema with a sealed field requires a signed pack
(`docs/spec/runtime/pack/signature.yaml`, Signed, Verify).
