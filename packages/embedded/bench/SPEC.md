# Linear store benchmark specification

Version: `linear-bench/3` (2026-10-15). A change to anything below that changes what a number means
bumps the version, and a report states the version it was measured under.

The benchmark compares browser stores on the same Linear-shaped data, doing the same work under the
same guarantees. It favours no subject: where a subject cannot meet a requirement, the runner says so
in the report instead of measuring it under a weaker one. `tool bench` runs it (`AGENTS.md`,
"Benchmarks"); the code is `race.ts`, `linear/*` and `tools/src/tool/bench/*`.

## Subjects

Each subject declares a certificate (`linear/subject.ts`, `Certificate`): its role, the thread its
engine runs on, whether it can acknowledge each write only after a persistence fence (and if not,
why), the fence it uses, what one stored row is, and how its code is built.

| Subject                         | Role       | Engine runs on                                              | Rows                                                         |
| ------------------------------- | ---------- | ----------------------------------------------------------- | ------------------------------------------------------------ |
| `embedded`                      | product    | a dedicated worker                                          | Convex documents in the engine's codec, the schema's indexes |
| `indexeddb`                     | product    | the page's main thread (the browser's IDB)                  | structured-clone records, one object store a table           |
| `turso`                         | product    | the page's main thread (its SQL); a worker does its OPFS IO | SQL tables and indexes                                       |
| `lsm-engine`                    | engine     | a dedicated worker                                          | hand-keyed JSON rows in the engine; no schema, no codec      |
| `hand-oracle`                   | oracle     | a dedicated worker                                          | length-prefixed JSON and an in-memory index                  |
| `embedded-dev`, `embedded-heap` | diagnostic | a dedicated worker                                          | as `embedded`                                                |

A `product` and the `engine` are ranked; the engine's column is labelled engine-level. The
hand-coded workload oracle and the diagnostic builds are never ranked and appear only in the
diagnostics tables, never in the write, durability, footprint or winner tables. A subject whose
engine runs on the main thread is labelled `main thread` in every table, and its main-thread cost is
reported (below): the embedded store never runs on the main thread, and the comparison shows what
that costs and buys.

`lsm-engine` is provisioned exactly as the browser store provisions the engine
(`crates/storage/src/driver.rs`): a 4 MiB backlog, an 8 MiB block cache and a pool of 48 OPFS files,
built through the shipped module's pipeline (`release-wasm`, size-optimized std, `wasm-opt -Oz`), and
it runs the maintenance step each commit asks for and idle steps while no request waits, as the
store's hosts do.

## Build mode

Every ranked subject and the oracle is one entry of one production Vite build (`vite build`,
minified, `linear/entries/*`), served as built files under the test page's origin with the headers
a host gives a build's hashed files (`Cache-Control: public, max-age=31536000, immutable`). The
harness imports a subject's entry only when its startup is timed. `embedded-dev` is the dev
server's graph and is a diagnostic. The embedded entry's worker carries the IO probe (`linear/worker/store.ts`),
which counts calls and so costs the embedded subject, never the others.

## Result content and order

Every read answers canonical external rows (`linear/oracle.ts`, `Canonical`): an issue is `key, team,
state, assignee, priority, sortOrder, title, description, createdAt, updatedAt` in that order; a
label `key, name, color`; a comment `issue` (the issue's key), `author, body, createdAt`. A subject
decodes its own answer into these outside the timer. The required order:

| Workload                 | Answer                                                                          |
| ------------------------ | ------------------------------------------------------------------------------- |
| `hydrate`                | every issue in creation order                                                   |
| `list`                   | 50 issues of a team in a state, by `sortOrder`, then creation                   |
| `filter`                 | 50 issues carrying a label, in the order their links were made                  |
| `point`                  | one issue                                                                       |
| `detail`                 | the issue, its labels in link order, its comments by `createdAt`, then creation |
| `assigned` (checks only) | an assignee's issues by `updatedAt`, then creation                              |

A read completes when its rows are JavaScript values on the page. After each timed pass, outside
the timer, the race compares the SHA-256 of the subject's canonical answers with the oracle's, so
IDs, order, every field and multiplicity count (`Oracle`, which applies every write the race made).
It also checks, after a reopen: the whole dataset after the load, every written row and every
written assignee's index after each write tier, and the first list after a restart. A mismatch
fails the subject: it is listed in the correctness table and `tool bench` exits non-zero.

## Transaction boundaries

The load commits exactly `Linear.batches(dataset, batch)`: each table in order (issues, labels,
issue labels, comments), `batch` rows a transaction (500 by default), no fence between them. Each
subject writes a batch the fastest way its own API offers: the embedded store one device mutation
inserting the batch's rows, IndexedDB one readwrite transaction of `add`s, the engine one commit,
and Turso one prepared `INSERT` a table run per row between `BEGIN` and `COMMIT` (its `batch` call,
which prepares every statement anew, measured slower). The hand-coded oracle writes each table
whole; it is not ranked. A write is one transaction updating one issue's `priority` and `updatedAt` (and
whatever index the subject keeps on them). The written values are deterministic (`Linear.writes`).

## Durability

| Tier      | A write is acknowledged                 | The timer ends        |
| --------- | --------------------------------------- | --------------------- |
| `strict`  | only once a persistence fence covers it | after the last write  |
| `grouped` | once its transaction commits, unfenced  | after one final fence |

The load is a grouped run whose final fence is the subject's durable close. A durable close
returns once every acknowledged write survives a power cut, and the load's timer includes it, so
the load is timed through everything the subject needs to be durable and quiescent.

| Subject      | Strict fence                               | Grouped commit / final fence                                               |
| ------------ | ------------------------------------------ | -------------------------------------------------------------------------- |
| `embedded`   | `client.flush()` after each write          | a commit / one `client.flush()`                                            |
| `indexeddb`  | `durability: "strict"` on each transaction | `"relaxed"` / one strict transaction                                       |
| `turso`      | `PRAGMA synchronous = FULL` (read back)    | `synchronous = NORMAL` (read back) / `FULL` and `wal_checkpoint(TRUNCATE)` |
| `lsm-engine` | a log sync in each commit                  | an unsynced commit / one log sync                                          |

Turso's `synchronous = OFF` is never used: it loaded 20,000 issues in 161 s where `NORMAL` and
`FULL` took 2.9 s, so it would measure a pathology rather than the engine.

A subject that cannot certify a tier is not measured under a weaker guarantee: its row is
`rejected` with the certificate's reason and shows `n/c`. The browser's own durability contract is
taken at its word (an IndexedDB `strict` transaction, an OPFS `flush()`).

## Cache states

- `cold`: the first open in a fresh browser process with a fresh profile: no HTTP or code cache, an
  empty store. Timed from before the subject's module is imported, so every subject's fetch, WASM
  compile and worker spawn are in it (Turso compiles its module and starts its worker on import).
- `storage-cold`: a store the subject holds nothing of in memory. For a startup, a new browser
  process on the profile a run left (the browser's caches as it left them, as a returning visitor
  has them; the operating system's page cache is not dropped): its files come from the HTTP cache,
  and with them whatever code the browser cached for them. Before `linear-bench/3` the files were
  served with no caching headers, so a restart fetched and compiled every one of them again. For a read workload, its first pass
  after the subject opened the store in a running page, its code already compiled.
- `warm`: the same pass again in the same open.

Startup is reported as the time from before the import through the open and the first list, with
its parts.

## Measurement

- Isolation: every subject at every scale runs in a browser process and profile of its own (a
  fresh origin storage); its restart is a second process on that profile.
- Order: each trial runs the subjects in an order drawn from a seed the report records.
- Clock: `performance.now()` in a cross-origin isolated page, 5 µs in Chromium and 20 µs in WebKit;
  an operation faster than that reads as 0 or one tick, and a lead between such values is a tie in
  substance even when the table marks it.
- Trials: 3 by default. A table cell is the median across the quiet trials with the trials' range.
  A per-operation row times each operation and reports its median in µs.
- Interference: a monitor samples the machine every second through each run. A run with a heavy
  process outside the race (a cargo, rustc, wasm-opt, vitest or Playwright) or other work above one
  core at the median sample is marked invalid; its cells fall back to every trial and show `!`.
- Leaders: a cell is marked `*` only when its range lies below every other contender's and it
  leads the runner-up by more than 5%. Otherwise no subject is marked.
- Main-thread cost: each read workload and the grouped writes run once more under a probe (a chain
  of `MessageChannel` tasks, `linear/thread.ts`), never timed: the thread's busy time and its share
  of the pass, the longest gap (the worst wait an input would have had), and the long tasks where
  the browser reports them (Chromium).
- Memory: after each workload, a worker's WASM memory (from the probe or the subject), the page's
  WASM memory (a main-thread engine's), and in Chromium the page's JavaScript memory above the
  harness's own baseline. Stored bytes (the subject's files, or the origin's usage) are reported
  beside the logical payload (the dataset as canonical JSON). Memory and size are reported, never
  gated.

## Allowed background work

A subject may do maintenance its own design calls for (compaction, checkpointing, idle steps) at
any time; work it defers past a timer is paid for in the load's durable close. The race never
waits between operations or pauses for maintenance.

## Provenance

Every browser report records the source revision and whether it held changes, the browser's
version and user agent, the versions of Turso, Playwright, vite-plus, vitest, Convex and Node, the
race's options, the machine (platform, CPU, cores, memory, power), the seed and subject orders, and
each run's quiet verdict.

## Acceptance

A report is publishable when every subject passed every check, every run finished, and the cells
it quotes carry no `!`. The runner rejects a subject that cannot certify a tier or a durable store
(the embedded browser store aborts unless it opens `ready` with `durable: true`, recorded as its
`storage` check).
