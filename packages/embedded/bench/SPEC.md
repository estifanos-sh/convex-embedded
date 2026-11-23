# Linear store benchmark specification

Version: `linear-bench/3` (2026-10-15). A change to anything below that changes what a number means
bumps the version, and a report states the version it was measured under.

The benchmark compares browser stores on the same Linear-shaped data, doing the same work under the
same guarantees. It favours no subject: where a subject cannot meet a requirement, the runner says so
in the report instead of measuring it under a weaker one. `node packages/embedded/bench/run.ts`
runs it (`AGENTS.md`, "Commands"); the code is `race.ts`, `linear/*`, `run.ts` and `runner/*`.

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
fails the subject: it is listed in the correctness table and `run.ts` exits non-zero.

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
- Clock: `performance.now()` in a cross-origin isolated page (the product does not need isolation, so these pages do not exercise the non-isolated configuration real apps run), 5 µs in Chromium and 20 µs in WebKit;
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

## Beyond the Linear race

Every race below is `node packages/embedded/bench/run.ts` with the options named (lists
comma-separated).

`--host node` races `embedded` (or `embedded-heap`, the addon `node tools/build.ts native --heap`
builds with the counting allocator) on the addon in Node processes, the load and then each workload
a process of its own over the store the load left, so each row's `maxRss` is that workload's alone
(`bench/node.ts`, built as an application's server build through the embedded plugin by
`bench/node.config.ts`; each store runs on a worker thread of its own as the Node client runs it,
`bench/linear/device-worker.ts`, whose probe port answers what a check reads of the store; the workload loop and its checks are shared with the browsers in
`bench/linear/measure.ts`), gathered into `linear.node.json`, whose memory is the process's
(`process`: rss, external, arrayBuffers, maxRss) and the addon's counted heap. Beside the Linear
reads and writes, the embedded subjects run the field and file workloads: `text` (keystrokes typed
into a rich text), `items` (items appended to a document's list), `page` (a page of 50 cards, every
other holding an optional collaborative text, read whole and checked, so the store says which rows
hold the field in one read) and `files` (`file-store` of one large file, then `file-get` and
`file-url` reads of it), sized by `EMBEDDED_LINEAR_KEYSTROKES`, `_ITEMS`, `_PAGES`, `_FILE_BYTES`
and `_FILE_READS` (10,000, 8,192 (the bound on an inline field's array), 200, 50 MiB, 20);
`--workloads` names the ones to run. Turso is a devDependency of the bench alone:
`no-bench-subject-import` refuses it in shipped code and the demos. `--scales 1000 --operations 20
--trials 1` is a quick race. `run.ts --race fields` drives the deployment's field log through
`embedded:push` and `embedded:pull` on a private backend with no device, `bench/walker/fieldlog.ts`
authoring records on the engine: a push past a slice (docs/spec/fields/log.yaml, Slice), one writer
mixing deferred and row-writing records with the settle held by a far owner, all orders (Rendered,
Exit), a slice cut at a record of two runs and a delete (Forced), a fold at each limit (Bounded), 256
commands at both ends and a range delete in the tail (Intervals), documents per record (Highest), two
writers behind each other (Reads), a Head and a refused row (Written), every kind, a push at a tail
of 500 (Idle), the failures a nested mutation's caller can catch (Wedged), another identity and a
forged or stale capability (`bench/walker/fieldauth.ts`; docs/spec/fields/disclosure.yaml, Capability),
and from `bench/walker/fieldfinish.ts` a frontier joined with its writer's last row, an answer's
carried rows, empty and omitted declared keys, a deleted row's documents (Collected), concurrent
growth past a document (Settled), a feed read through a takeover, kicked settles and a narrowing
settle (Unshown), replaces past 2 MiB of history and a silent writer holding the floor (Dead), and
each cost at n and 10n, from `bench/walker/fieldheads.ts` a fold on a snapshot under a record that left its row as it found it (Shown), three Heads in one push whose first reads its writer's rows a quiet fold passed, at the `seq` the next two log at, beside another writer's shown row: each answers `head` and the row and its log agree (Tail), a Head re-reading the row its push deferred and a nested call after it, the row, a fresh feed and the writer agreeing with no two rows under one dot (Tail), the documents and queries a Head's push and a rendering record's push read over their writer's rows a quiet fold passed, each answering as it was written (Tail), a Head behind a list's seed at two sizes, with a text and a range beside it (Unplaced, Listed), an adopt and then a write naming nothing, of a text and a list (Tail), Convex's real timeout text through a settle's narrowing (Settled), a first write's digest (Shown), an open naming a replica's insert by either spelling (Seeded), and what the row and a feed show while a settle has not passed a shown row (Wedged), from `bench/walker/fieldseed.ts` a device silent past 10 and 100 rewrites of a list and one racing 100 and 1,000 hosted appends, each behind the list's seed, what a live write and a racing push read at both sizes, and the row and every device agreed once they return (Listed), and a deferred row whose push spans hosted rows and the seed moving past them, which retries above the seed and merges (Stamped), and from `bench/walker/fieldload.ts` loads 17 to 20, typed into a plain text (`notes.plain`, an `e.text` the chunked store holds) and again into a rich text (`notes.body`, an `e.rich` the sequenced path folds: `load 17 rich` to `load 20 rich`), beside plain Convex on
the same backend: settles per write and an application's job delay, a hot row's retried settles by
table and writer, push exhaustions at 1, 2, 3 and 10 writers, and the job documents a keystroke
leaves. From `bench/walker/fieldborn.ts` a write after an insert and a nested one, hosted and
replayed, an insert alone adding no patch, a removed field's parity with plain Convex, and a born
fold beside a deferred row, a forged row and the hold (docs/spec/fields/log.yaml, Born, Inserted);
from `bench/walker/fieldgates.ts` lane dcomp3's gates: a record built on its own Head, one settle
folding two pushes, a deferred row past a slice, a fabricated row, a writer's 32 and 256 records in
one push, tail rows per record, an adoption, a forged frontier, records at head in one push, lists
and carries past stored rows, a cell's ceiling, and replica-minted ids reordered and appended
(docs/spec/fields/log.yaml, Unplaced,
Tail, Adopted; docs/spec/fields/lineage.yaml, Unhosted); and from `bench/walker/fieldcut.ts` gate `cut`: three writers
of one note pushing 600 keystrokes, every fifth a backspace that inserts a removal, at 1, 8 and 64
records a call, with no push lost to a settle, no call failing its retries and attempts per
successful call at the largest cut within 1.5 times one record's; a held settle under a push of
removals, whose row keeps its collaborative value while the removals commit, and the first settle
after an unheld push folding it; and a plain write of another row read by the next record of its
call, a deferred delete of another collaborative row, and an insert whose id a value holds, placed
by the record after it and by the same record (docs/spec/fields/log.yaml,
Deferred; docs/spec/fields/sequencer.yaml, Lag). At rest every field's cursor is at its last row (a rolled-back fold of it finds nothing) and
its row holds the fold of the whole log, as a fresh reader folds it (Cursor, Rendered); in the
`fieldlog` sections that rest is every comparison of a row with its state. A retried attempt that
handed a successor was a working fold, whatever the empty fold read: one retried on a push's log
row, or by a push on the rendered document or the root, fails (Control, Idle, Shown), and one
retried on the application's row, a rendering fold against row-writing pushes, is counted and printed. A plain
write between a push and its fold adopts (`outside`; Adopted). A push's documents and a settle's
documents per keystroke at 3,000 keystrokes fail past the log factor over those at 300 (load 19),
and a push whose views read a log row logged before the last two folds it could see began fails,
for a slice that starts at a shown row stops before the first unshown one (Slice), which holds
while the burst fits one slice, 2 MiB or 2,048 commands (Bounded): a burst larger than a slice
needs one slice more per 2 MiB or 2,048 commands, and a push may then legitimately read rows
that many folds behind (the gate's two is the one slice of the 200 and 2,000 single-command
records it sends): the rows and
folds are counted, the function log only orders the commits (load 18, at 200 and 2,000 records;
load 19 reports them with the peak settle backlog); each section prints what its
functions read from the function log, and a row that differs from its state fails the race.
`run.ts --race merge` is the merge trace race: Joseph Gentle's
sequential editing traces (`automerge-paper`, MIT, from automerge-perf; `seph-blog1`, `rustcode` and
`sveltecomponent`, CC BY 4.0), fetched once at a pinned commit of `josephg/editing-traces`, verified
by sha256 and kept decompressed in `target/bench/traces` (`--traces` names some), are replayed
one transaction per patch through ours, the device's held text (`ours`: `storage::held::Chars`
driven by `crates/bench`, each patch a local record keyed and folded into the head as a device
folds one it is its own folder for, its update the row its push would carry) and through Diamond
Types, Loro, Yjs and Automerge, natively (`crates/bench/src/merge/race.rs`, yrs for Yjs, memory
counted by the allocator) and then theirs in each of `--browsers` (Chromium by default, as their
npm builds, each engine in a worker of its own, memory as Chromium's
`measureUserAgentSpecificMemory`), unless `--host node`. Each host writes `merge.<host>.json`, shown
as a table of µs per op, µs per op with each update encoded, wire bytes per op, resident MiB, and
save and load. Eg-walker's concurrent traces (`C1`, `C2`, `A1`, `A2` from
`josephg/egwalker-paper`) are not raced, since their transactions stand on branches no record the
deployment sequences stands on. `walker parts` types a
text and a rich text by one and three writers, and a text one writer types backward and deletes,
2,000 rows each with some refused, folds every four, and at each cut reads the text's seed in parts of
one page from the component's pages at the root's state, writing and folding rows between parts,
some pasting 40,000 glyphs so pages split mid-seed: the joined parts must equal the engine's encode
of the log folded to the root's cursor byte for byte, every bury between parts must answer `again`
and no other part may, no part may read more than its allowance's pages and its three checks, no
seed may take more parts than one past the page keys it meets, and pages must split between parts in every scene
(docs/spec/fields/log.yaml, Sown, Paged and Root, `bench/walker/parts.ts`). The engines it races are its dependencies alone: npm devDependencies of the bench and the `rivals` feature
of `crates/bench`, which oxlint `no-restricted-imports` and the `engines` task refuse anywhere else.
`run.ts --race nearby` is the `nearby` product check: two Node devices on the addon, each with a
store of its own (laid out by `bench book lay`) and an endpoint that advertises itself by DNS-SD and
browses the local network, each told the other's key as its core's wanted set, whose `browse`
effect starts the endpoint's browse over, find each other's key in their stores' books; one dials the other by key
alone, at the addresses its book holds and then through a local `iroh-relay` with none, and each
link opens on both ends with the other's key proven by TLS (docs/spec/sync/peers.yaml, Book,
Advertised and Dialed, `bench/runner/nearby.ts`, `bench/nearby.ts`). `bench book gate` counts the
allocations and bytes a DNS-SD report costs the core's turn and the store's write, with 8 and 80
peers in the book (`crates/bench/src/book.rs`). `bench mdns probe` drives the Linux endpoint's
Multicast DNS responder with packets anyone on the link can send: pointer chains, names past 255
octets, empty and foreign PTRs, floods of new names and addresses, a cache flush, a host's
addresses on two interfaces, 10,000 made-up keys against the one it wants, a key found once it is
wanted, 1 and 100 forged instance names claiming one wanted key before its real announcement, a
device wanting no key, two responders and a peer answering with
the prober's own key, and 4000 mutated packets; it counts what each walks,
sends, holds and allocates, and fails on a panic or a bound broken (`crates/bench/src/mdns.rs`).
`--host node --venue backend` (or `--host bun`) races the replication workloads (`remote-edits`, `catch-up`, `push`)
against a private local backend, and writes beside its report what the backend ran over each timed
part: every function's executions, time and documents read and written, from `convex logs --jsonl`
(`PREFIX.backend.functions.json`, shown as a table), and the revisions each workload wrote by table,
from the backend's SQLite log. Beside them, in the same file, is the health Convex's insights report
for a cloud deployment and no local one: each pair of functions whose write and read conflicted (the
log's `occInfo`: the writer, the table, the attempt a retry reached, and the mutations that failed
after their retries), and each transaction limit a function came near (the backend's warning past a
share of one, naming the nested call it was in) or crossed, each shown as a table. In `kinds`,
`drain-kinds`, `blocks` and `reset`, which drive a push and its fold to their cut and run sequencer
batches and reset slices, any of the component's functions warned of is red
(docs/spec/runtime/limits/transactions.yaml, Line). Each check
that resets the deployment (`blocks`, `spread`, `epochs`, `reset`, `restore`) begins on the empty
state, `convex import --replace-all` of an empty snapshot, whatever earlier checks left on the
backend or preview, so its resets keep and restore only what it writes, in any order. Beside them it
runs the product checks (`bench/checks.ts`), the workloads the rebuild is held to, each device a
Node or Bun process of its own, its store on a worker thread over the addon, typing replicated mutations of the bench's application
(`bench/linear/convex`) into notes holding `--scales` characters: `converge` (three devices at
random places in one note), `converge-1` (one device typing beside one that only watches, so a
keystroke's visible time has a reader), `found` and `found-1` (`converge` and `converge-1` with
each keystroke's handler finding its note by an index, `withIndex("by_run").first()`, and patching
only its collaborative text: its transaction holds the row by the range, so each record renders in
its push and no settle writes the row inside the next push's range; each beside plain Convex's
clients on the plain deployment finding a plain row by its index and patching its string at the
same rate, `controls:revise`, docs/spec/fields/log.yaml, Deferred and Fence, `bench/found.ts`),
`head` (every fourth of one device's keystrokes through a handler the
deployment runs another way, a flag only the deployment holds deciding it), `refuse` (every fifth
through one that throws there), `split` (keystrokes that read 4,000 rows on the deployment, so a few
spend a push's read budget), `install` (a device reopening its store every 25 keystrokes), `fields`
(one device across two notes), `drain` (one device offline for `--operations` writes while another
types, timed from its return; in every check a settled device counts no mutation in flight), `drain-text` (`drain` on a plain text, the returning device's pins
released, so the field's floor passes its base while it is away, `sequencer:stats` witnessing it;
its records stand on the oldest version kept, where every one is an intended Head), `late` (a
device whose store first opens with no deployment URL inserts its note and types into it, then
starts replicating), `hosted` (two devices type while the deployment
types through the same mutation, run by no device), `search` (devices type titles a hosted writer moves between
search filters, annotates and deletes; at rest every live title holds one version equal to its text
and filter and one mark, no deleted title holds either and no settlement is owed, and the deployment's search over
the versions answers every device's search in its order, a 24-row tie group asked 10 and a term 30
rows hold included, but for equal scores from different terms, counted apart; a mutation's search
runs while the devices type and answers as the query does at rest, `bench/search.ts`), `ties` (three devices take one run's rows of a plain searched text in three orders: replicating while the deployment writes them shuffled, offline for a third of them; writing every fourth row itself; and opened after every write; three rows rewritten unchanged and three deleted: each holds the deployment's creation times and answers, from its store alone, a 40-row tie group spelled, by prefix, by two terms, filtered, taken 7 and paginated 7, and texts of close and equal scores, with the deployment's rows in its order, docs/spec/search/ranking.yaml, Order, `bench/ties.ts`), `search-hosted` (one title typed `--scales` keystrokes by
hosted writes keeps one version and at most one mark at rest, each keystroke followed by the same
one into an unsearched text, its documents per keystroke counted from the function log, and a
search's documents read at `--scales` edits of a row and at `--scales` rows, then 50 rounds of
four writes of the title sent at once (two filter moves, two edits) forcing G1's interleaving, and
the backend's log read for every search mark it committed, none with another in its gap
(`search marks`), `bench/searchhosted.ts`), `batched` (one device's offline edits of a `kinds` row, each reading the row in a
nested call, go in a push call of one record, of four and of sixteen; the push's documents read
and written per record, from the function log over each call's window, must not grow from the
one-record call to the larger (known red: each later record of a push reads more documents than a
lone one, a view asked again in the transaction, its own lane), and a record makes no `protocol/*` or `replays/*` call in either (a nested call reads
the rows its caller seated and carries its caller's counters and replay), with no push's log cut
at Convex's 256 lines, each printed as a `gate` line, docs/spec/mutations/nested.yaml, Seated,
`bench/batched.ts`), `paged` (a held paginated list of `--scales`
rows in pages of 500, plain and with its items wrapping their rows: each page's rows cross the wire
once; then the five queries a note's screen subscribes together, the page reads until each
answers counted; and a 2,000-row list read 64 a page, each page watched the moment the one
before answers, near and 150 ms each way, its page requests and milliseconds counted a page,
as plain rows and as rows each holding a collaborative text whose snapshot the page waits for,
docs/spec/sync/pages.yaml, Order, `bench/paged.ts`), `persisted` (`--scales` held queries whose pages all answer on a reconnect,
acknowledged in a round trip, while a mutation, a held and an unheld query and a new pagination
session each answer within the settle bound), `resumed` (the `paged` lists of `--scales` rows held,
then the store closed and opened again as an application starts and loads them, twice and once
more after the backend restarts with its query cache empty: unchanged, it receives no row body,
asks no feed or open and watches each held page once, as do a second device's two reopens, the second cold, of `paged`'s 2,000-block note, the backend's runs over each reopen counted
as a part of their own (`200 resumed warm`), with 1% of the rows changed it receives only those, holding the note too and signed in as a new user
it reads that partition whole, and closed signed in, opened, signed out and signed in again it
receives no row body in either partition, and the first text of the 2,000-row list, typed into by the
deployment after an unchanged reopen, while the device is closed and after the changed reopen, shows each
edit; docs/spec/sync/pages.yaml, CatchUp, docs/spec/sync/auth/partitions.yaml,
Partition, docs/spec/queries/pagination.yaml, Complete, `bench/paged.ts`), `priority` (`--scales` rows held as 24 paginated lists paging at once
while the deployment rewrites held rows; a replicated query's first page, a replicated and a plain
mutation and a plain query issued meanwhile each answer with no page request of the hold sent
ahead of a first page's read, counted on the wire and timed; docs/spec/sync/pages.yaml, Order,
`bench/paged.ts`), `open` (a device opens each of 5 notes it holds nothing of, whose body is a
collaborative text, as it drops the note before, over a hop 50 ms each way: the drop sends nothing,
the read carries the body's snapshot, so no snapshot `open` or page read goes and the body shows
after one round trip, and the note's rows, read by a query asked once the body's read is on the
wire, show after one round trip, their read waiting for nothing of the body's read, counted off the
wire order and timed; docs/spec/sync/pages.yaml, Order and Stateless, `bench/open.ts`),
`listed` (a fresh device opens a paginated list of 64 collaborative titles as one page, and one of
640, and the deployment edits each list's first title, then its second: the open's answer counted
in bytes per row shown beside plain Convex's answer of the same query, with the runs of `embedded:pull`
and the documents they read over the open, and the queries, bytes, runs and documents read of a
reconnect right after it reported, and the bytes the device
receives for each edit until it shows it and reads idle, counted by the answer that carried them,
with the runs of `embedded:pull` each edit costs reported, and the open's bytes by what carries
them; the gate holds each edit's bytes under plain Convex's answer of the query at both sizes, and
the open's bytes per row shown within 4x of plain Convex's at both, and the documents the open's
`embedded:push` calls write a row shown, counted from the function log, at 640 rows within 1.5x
of those at 64;
docs/spec/sync/pages.yaml, Watch, Cost, Lean and Stateless,
`bench/listed.ts`), `lazy` (1 and then 10 devices hold a list of 64 notes that reads each note's
plain text and never its rich body, and the deployment types 8 keystrokes into one body after the
one that starts it, each followed by a write of every device it waits to see answered: the runs of
`embedded:pull` a keystroke, counted from the backend's log, are at most one a device, the row being
what the page read, reported with the documents they read and a round of the devices' writes alone;
the page answers a device receives are 0, docs/spec/fields/disclosure.yaml, Lazy,
`bench/lazy.ts`), `edited` (two devices hold the first page of 64 plain rows and one rewrites a
row's plain field 8 times, each once the other shows the last: each edit takes one push, which
makes one component call, counted off the function log through a bench-only log of the bench
application's calls into its component (`bench/linear/convex/calls.ts`), and the other device takes
one page answer before it shows a change and receives two a change, its watch's and the first of
the watch it holds again, its first change as any, and its
identity read answers at most once, in the first change, as the first write stamps the epoch
(docs/spec/sync/pages.yaml, Watch and Cost); then 96 such edits made offline
and sent at once make one component call a record, no read-ahead and no fold among them, docs/spec/mutations/replay.yaml,
Admitted and docs/spec/sync/pages.yaml, Watch, `bench/edited.ts`), `touched` (a device holds 100 and then
1,000 pages of 64 plain rows, once as a paginated list loaded a page at a time from the cursor the
page before answered and once as as many queries of a page each asked at once, and the deployment
rewrites a row of the middle page; plain Convex's client holds the same pages beside it: the bytes
the device receives and the page subscriptions it adds for the change, counted until the watch
it holds again answered, and the runs of `embedded:pull` and documents they read over the change,
counted from the backend's log beside plain Convex's runs of the same queries, at 1,000 pages stay
those at 100, docs/spec/sync/pages.yaml, Watch, `bench/touched.ts`), `cold` (the counted parts of a device's cold start at 64 and 640 held rows: the store calls, turns and bytes to open, which no row count moves; what showing the rows costs; Node's modules the store's thread loaded, no undici among them; the shipped thread one module importing only Node's own, docs/spec/runtime/thread.yaml, Start, `bench/cold.ts`), `gap` (a device beside plain Convex's
own client, each on the same local backend and each holding a list of 64 notes' plain text; 20
interleaved rounds, medians, one table of measure, ours, plain Convex and ratio, with no wall-clock
assertion: it fails when a one-row change to the held list of 64 or of 640 costs the deployment more
than 5 runs (its mutation, the watch's run, the run of the watch held again, and the field's
fold and the successor it hands, docs/spec/fields/log.yaml, Control, each change's window held
until both settles have logged) or the holder of 64 receives
no fewer bytes for it than plain Convex's client does, or when a store reopened over either list,
a row of it changed while it was closed, costs more than 3 runs (its open, the watch's run and the
run of the watch held again) or receives
no fewer bytes before its rows show than plain Convex's client does (docs/spec/sync/pages.yaml,
CatchUp, Cost). A round edits one row's plain field from the writer and
times its show on the writer and on a second device, the mutation call's return, the bytes
received before the writer shows it, and the backend's runs and documents read (the notes app has
no optimistic update, so plain Convex's own edit is its mutation's round trip); reopens a store
holding the list of 64 and one holding a list of 640, or builds a new client, the row changed
since it last closed (none in the first round of 640) included, and times the rows shown and that
row's value shown, and counts the bytes received before the rows show and the runs and documents
read until idle; has a hosted writer change one row of a held list of 64 and of 640
and counts the bytes the holder receives and the runs and documents read; changes again, in the same
way, a row of each held list whose field the run started before its first round (seq 0 to 1), so
every round moves a started field on (s to s+1), and times its show on the holder beside the bytes,
runs and documents, the device's runs counting the component's scheduled jobs the window logged
(plain Convex's client has none to count); and types into a note's rich
text beside 64 held ids (ours, which reads no collaborative field) and, in the same transaction, into a
plain string field of a row in plain Convex's held list of 64 (a list that reads no `body`), and
then into a string field on both sides, counting `embedded:pull` runs and documents they read
against plain Convex's reruns of its list query; the deployment's flush of a commit is taken from the
log: the window ends once the plain list's rerun of that commit is logged, the string typist's
`rows` fetch of its changed row lands and the typist devices read idle. Last, the writer reads the list offline 20 times, where plain Convex has no answer;
below the table, each function's runs, documents read and execution ms per round in the edit, the
reopen, the one-row and the steady changes, from the same log,
docs/spec/queries/watches.yaml, OwnWrites, docs/spec/sync/pages.yaml, Cost,
docs/spec/fields/disclosure.yaml, Lazy, `bench/gap.ts`), `relaunch` (a device
holds 64 and then 640 queries of a page each, as plain rows 64 a page and as collaborative titles
8 a page each moved once while held, closes, and opens its store again while the application
subscribes one of the queries and edits its first row at once: the queries the launch adds,
counted on the wire by kind, at 640 stay those at 64; the opened page's first rows, the edit's
settle and the backend's runs over each launch are reported, docs/spec/sync/pages.yaml, CatchUp,
`bench/relaunch.ts`), `written`
(a device loads a paginated list of `--scales` rows 40 a page over a hop 50 ms each way, and while
its third page is on the wire inserts a row past the list's end, or removes one of its first page:
every page still loads, 40 rows each, to the deployment's end, and the write lands,
docs/spec/queries/pagination.yaml, Unpinned, `bench/written.ts`), `kinds`
(`crates/bench/src/merge/apps.rs`'s edit mix on a row of every kind), `drain-kinds` (`kinds` with
`drain`'s returning device, whose pushes pass one read-ahead segment and fold the records of every
kind at its boundary), `files` (one device
stores files offline and names each in a row, comes back, then stores a large file and names it at
once, posting it over an uplink paced to 10 MiB/s while another device types into a note it watches,
which it must keep showing while the POST is in flight, its longest gap reported; every device and
the deployment agree on every row and every file's bytes, `bench/files.ts`), `forged` (a
client forging a device's push: a second identity pushing a signed-in replica's next counter, a
signed-out push of it, a fresh replica naming its root and a bound writer naming another root are
each answered `unbound`, writing no row and spending no counter, docs/spec/mutations/admission.yaml,
Bound; a signed-out push naming a signed-in partition is answered `unbound` and binds no root,
Partitioned; a record whose row bytes do not decode is refused `EMBEDDED_INVALID_ARGUMENT` before its run and takes its call's whole room, so the records after it go in the next call (docs/spec/runtime/limits/transactions.yaml, Room), a forged capability being `walker/fieldauth.ts`'s; and a signed-in device whose token
expires and whose fresh tokens the deployment refuses until it runs signed out sends no push of its
user's replica while refused, `onChange` reports signed out and the identity read signed out moves
its store, the writes made before the move land under the user once signed in again and those made
after it land under the signed-out partition's replica while signed out, with no record answered
`unbound`, rejected or out of order, docs/spec/sync/auth/switch.yaml, Refused, and
docs/spec/sync/auth/partitions.yaml, Unpushed,
`bench/forged.ts`), `behind` (a device holding a row goes offline and appends 8, then 80, items to its list, never having written it, while a second device logs 30, then 300, records there, which a settle folds into the list's seed: every record merges, the deployment holding every item of both, and the documents each further record of a push reads at 300 rows stay within 1.5x of those at 30, the plain Convex control of `kinds:edit`'s shape reported beside them, docs/spec/fields/log.yaml, Tail and Listed, `bench/behind.ts`), `behind-limit` (such a device behind a field whose rows pass what one call reads: each record is refused `limitExceeded`, docs/spec/runtime/limits/transactions.yaml, Convex, `bench/behind.ts`), `seeds` (a list one device row started takes 200, then 2,000, hosted appends, and the documents the last 16 read stay within 1.5x; a device rewrites a list at about 860 KB a row 4, then 40, times, the most one settle reads stays within 1.5x, and every write is applied, the row shows the last, no `_settle:run` ends uncaught and none wedges; a device racing the last 16 hosted appends reads within 1.5x a call at 10N; a device goes silent while another rewrites the list 10, then 100, times, every rewrite is applied, none wedges, the most one settle reads stays within 1.5x, and the silent device's return merges or is refused `limitExceeded`, both devices ending agreed, docs/spec/fields/log.yaml, Listed, Stamped, Hosted, Settled and docs/spec/fields/merge.yaml, Seed, `bench/seeds.ts`), `removed` (a device offline removes an optional text, doc and count by `patch` and by `replace`: its read answers the field absent, reopened too, and back online the row lacks the key on the deployment and on a second device; removed beside that device's edit, what the edit left stands on all three; a later write brings it back and a required field is refused, docs/spec/fields/log.yaml, Removed; a device whose run emptied a text the deployment's run removes, one whose run removed a text the deployment's empties, and one whose run empties a text it wrote and the deployment then removed, its pushed rows stripped of the presence `Cell` as a modified client sends them, end as the deployment's run decided on all three, and one whose run empties a text no write stated on a row that stands merges, no settlement Head'ed and no revision retained, the row holding `""` on all three, docs/spec/fields/log.yaml, Faithful, `bench/removed.ts`), `inserts` (a device holding a paper and its outline inserts `--scales` blocks one after another, each after the last, never waiting for the deployment, then ten times that: every insert settles applied and the deployment holds every block, and pushes, records, store jobs and the deployment's documents read and written per insert at 10N stay within 1.5x of N's, and so do the documents each `embedded:pull` reads, a push's second record's component call bytes, documents read and transport call bytes, at about N and then 10N ids in the list, and a later record's transport call bytes and the tail bytes each record of its push before it added, a later record's component calls carrying beside their tails what the second's do (docs/spec/fields/log.yaml, Written and Tail), the outline watch's reruns among them, the counts by function, a hosted insert's and plain Convex inserting as many blocks (`linear/convex/plain.ts`) beside them reported, and at each size the settle's jobs stay below one per insert and no call adopts, for no field a push started pays a settle, docs/spec/fields/log.yaml, Born; at each size a record whose run drops another block than its device's did writes the list at head, its run's list standing, in the two component calls a merge makes, `fields/view` and `fields/push`, docs/spec/mutations/replay.yaml, Calls; then a device holding the outline reopens against a deployment that refuses its dial and one that never answers it: every insert resolves offline, and a mutation naming a row it does not hold answers once the first dial failed, docs/spec/storage/ids.md, Behind and docs/spec/mutations/online.yaml, Offline, `bench/inserts.ts`), `basezero` (two devices hold a
card, inserted by the one that goes offline, a hosted client or the other, whose optional note no
write set; the online one sets the note, its first version the write's own, or sets it empty and
writes on until the floor passes seq 0; the offline device then sets the note, starting the field
it holds absent under the reference it derives from the card's lineage, and comes back: its write
at base 0 under no capability is admitted and merges, so once the other device shows it placed the
deployment's note holds both texts, no revision is archived, both devices show the deployment's
note, and from its write on the writer shows its own write until it shows the deployment's note,
never loading or a note without it; last, its write of a note its run reads a plain tag into,
which a hosted client set meanwhile, is Head'ed with no follow, and it archives exactly one revision, the deployment's note reading the Head's text (the deployment's writer) before the other device's (docs/spec/fields/ids.yaml, Writer and docs/spec/fields/conflicts.yaml, Siblings), docs/spec/fields/disclosure.yaml, Absent,
docs/spec/queries/watches.yaml, OwnWrites and docs/spec/fields/sequencer.yaml, Lag,
`bench/basezero.ts`), `taken` (one offline Node device shows a note's rich text and writes it
whole as a typist does: it writes `a`, its main thread blocks until the store thread posted that
write's answer, then writes `ab`, and writes the next answer it is handed with `c`; every answer
handed after `ab` holds `b` and the note ends `abc`, the interleaving `typists-10` lost a keystroke
to, docs/spec/queries/watches.yaml, Taken and docs/spec/fields/base.yaml, Device,
`bench/taken.ts`), `copied` (two devices watch one paper's page of blocks while the deployment
and one device insert and type blocks, the other types into all of them, the deployment then
inserts empty blocks it and the second device type into at once, and both devices reconnect three
times while the two type on: no answer either watch hands back holds a block without its content,
the deployment's copy loading while the device holds no state of a field of a row it returns, and
no keystroke naming a block the device has not landed is refused on the device, the deployment
deciding each though it closes the second device's socket once with its reason while they wait
behind their barrier, as it closes one whose mutation failed its retries, docs/spec/fields/disclosure.yaml,
Manifest, and docs/spec/mutations/online.yaml, Unheld and Offline, `bench/copied.ts`), `gone` (a device's offline write to a note a hosted mutation deletes and the
deployment collects, on a field it never followed, followed and pushed before, and Head'ed by its
original while a restored copy of the store held it unanswered: each device reaches `online` and
`idle`, the write ends archived `rejected` as it showed it, the note leaves the device and every
field of it is collected, docs/spec/mutations/delete.yaml, Gone, `bench/gone.ts`), `reconnect` (two
devices open a note online and never write it, go offline, type at either end while a hosted client
types, and return together, one still typing through the landing: on a note with no text, one a
hosted write gave text, one a third device started, and across a store's reopen, every character
stands exactly once on the deployment and both devices with no write archived; `floored` rewrites the
note while they are away, `plain` and `cleared` move a note no device started, and `first` runs on a
deployment no device pushed to: each holds its text once, its archived writes reported,
docs/spec/fields/log.yaml, Unlanded,
`bench/reconnect.ts`), `midrun` (one device types `16` and `160` keystrokes, offline and online, one
of them thrown by the deployment alone: what ends on the row is what plain Convex's same calls leave
there, on a device and on the deployment, every other keystroke's text once,
docs/spec/fields/log.yaml, Unplaced, `bench/midrun.ts`), `raw` (writes that bypass the replicated functions, run with the
Convex CLI as an operator runs them: an internal mutation patching a note's collaborative column
applies as plain Convex does and the fold adopts it, so a device's next edit stands beside what it
wrote; `convex import --append` of a note holding one is imported; and a device's offline write to a
note an internal mutation deletes, on a field it never followed or followed: the device reaches
`idle`, its write ends archived `rejected` as it showed it, the note leaves the device, and every
field of it is collected, docs/spec/sync/drift.yaml, Raw and Elsewhere, `bench/raw.ts`), `nested` (online, a device watch of 4 rows answers them whole: held, the store holds all 4 and a replicated mutation run on the next event reads all 4 by its index and the first by `get`; dropped, the rows leave and a run that refuses a row its `get` misses is decided by the deployment, which writes it, docs/spec/queries/watches.yaml, Online and docs/spec/mutations/online.yaml, Deployment, `bench/shown.ts`; a mutation whose nested calls each write a row whose field's log stands, at 4 and 40 calls, over rows a held watch shows, and one that makes a
revision checkpoint of each row after its calls, the checkpoints the device's record hands its join counted: what the deployment's run spends, as Convex counts it, and the bytes its nested
calls carry and answer, as the function log counts them, each grow at most 20x; two sibling calls and a call chained off an
un-awaited one land every write or refuse the record `EMBEDDED_UNSUPPORTED`; a run whose texts pass 16 MiB of reads is refused
in Convex's text at the handler's own read that crosses its handed limit, and the same run over texts plain Convex holds under it
lands, docs/spec/mutations/nested.yaml, Seated and Serial, `bench/nested.ts`), `ceiling` (the
largest replicated write a device runs, by dry runs, of growing rows and of more rows: the write a
page under it is applied by the deployment, the write a page over it is refused `limitExceeded` on
the device, docs/spec/runtime/limits/transactions.yaml, Predicted, `bench/ceiling.ts`), `hosted-list` (a
client's direct call appends 10 items to a list of 1,000, 2,000, 4,000 and 8,182 items, the last
ending on Convex's 8,192 array items: each append applied within the deployment's limits, its wall
time reported, docs/spec/fields/hosted.yaml, Write; then one hosted write of a list of 8,192 items and
one of a tree of 8,192 nodes applied within the component's memory, and one placing an item past
them refused `limitExceeded`, docs/spec/runtime/limits/fields.yaml, Items; then a paper's 8,192 block ids,
which no device wrote, moved and reversed, each applied, as Convex applies them, for the 256-command
bound counts a device's record, docs/spec/fields/log.yaml, Hosted; then a paper inserted listing
8,192 hosted block ids and an empty paper written with them, each applied or refused
`limitExceeded` before it reads past Convex's index ranges, which it reports, docs/spec/fields/lineage.yaml,
Lookup; and no component function passes Convex's warning line, the floor pass of 512 seeded blocks
among them, `bench/hostedlist.ts`), `unions` (a table declared by a union
of objects: a device's writes of each member, online and offline, replayed by the deployment, a row
no member holds refused online by the deployment in Convex's words and offline on the device
`EMBEDDED_INVALID_ARGUMENT`, and the indexes on a member's id and field answering alike,
`bench/unions.ts`), `refs` (an id a device minted offline, held in a `v.string()` argument and
stored as a string, reaches the deployment as its row's hosted id, its row settled before the write
or queued with it, the device holding a watch of the rows as an app naming a row does,
docs/spec/storage/ids.md, Bound and Held; offline its unsent insert counts in flight and,
settled, nothing does, docs/spec/sync/status.yaml, Inflight, `bench/refs.ts`), `reads` (offline, a held watch, a query call and a reopened store answer the device's own commit: a view the handler builds around a row's `_id` joined with a row the device rewrote, a read with no index with a row it inserted, a watch the deployment refused with the row that lifts the refusal, each still answering it once the writes settle, with no refusal handed after the value; a call and a newly opened watch right after the device moves a row out of what a refused query reads answer the move, never the refusal from before it; and a device run of a replicated query reading past a page's read limit is refused `limitExceeded` as the deployment's page is, docs/spec/queries/watches.yaml, OwnWrites and docs/spec/runtime/limits/transactions.yaml, Query, `bench/reads.ts`), `opening` (one device types into a row every 16 ms for 12 s and opens a watch of another run's rows at 2 s and at 6 s: each open's first answer arrives, its milliseconds reported with whether the device was still typing, docs/spec/queries/watches.yaml, Settled and Writer, `bench/opening.ts`), `reread` (a device holding a query of a row its pending write inserted calls it, whose open reads the deployment before the push reaches it, and the network is cut once the write settles: every later call answers the row, offline, in the store reopened offline and online again, and a watch held from before such a write never drops the row once it showed it; and a watch released lets its page go in the release's own turn, the store holding none of its rows once a device-only call asked after it answers, with no `embedded:page` call, replication reading `online` and `idle` after it; and a device whose socket is cut as its read's answer arrives reopens its store holding one watch: it shows the row offline and online, and sends no second read and receives no second copy of the row, docs/spec/sync/pages.yaml, Watch and Held and docs/spec/queries/watches.yaml, Settled and docs/spec/sync/status.yaml, Scope, `bench/reread.ts`), `refile` (a device watches a sheet's outline, its body's block ids, and a page of its blocks, as the notes demo's editor does, and adds 8 blocks online, each settling before the next, then 8 offline before it comes back: every update either watch is handed reads both, and none shows the outline and the page listing different blocks, a block's minted id in one beside its hosted id in the other among them, docs/spec/queries/watches.yaml, Transition, `bench/refile.ts`), `swapped` (a device offline watches a run's rows and the URLs of their files, two queries over the same rows, and stores 16 files at once, so a commit's turn lands while the last turn's URLs are still minting: no update shows the two numbering different rows, and every `watches` message the store's thread posts carries both queries' answers, one per turn, docs/spec/queries/watches.yaml, Transition, `bench/swapped.ts`), `stale` (a device watches a paper's outline until it answers and releases the watch, never watches it, releases it and calls before its 40 inserts settle, or releases it while a watch of the paper holds the paper and inserts and calls offline: every query call after its 40 inserts, online and offline, and every answer of a watch opened after them lists all 40 blocks, never the result the released watch kept from before them, docs/spec/queries/watches.yaml, Call, `bench/stale.ts`), `settled` (a device whose page and the deployment's frames trail its writes by 150 ms reloads right after each settled approval: online, offline and healed, a held view and a held list built around the row read it approved, 8 of 8 each, as the deployment does; a child written offline about a parent minted offline, and about one approved online whose notes a watch held, lists once before and after an offline reload and once on the deployment; a single-row view the device publishes, takes down and publishes again offline, with the network dropped before the take-down settled, reads what the device last wrote after each reload and on the deployment, docs/spec/mutations/revisions.yaml, Archive and docs/spec/queries/watches.yaml, Settled, `bench/settled.ts`), `handshake` (a fresh device, on Node or a browser, whose only route to the deployment is a hop that fails its first dials: refused at accept, once and four times in a row, reset after the upgrade request, or holding the upgrade unanswered, with the network hint up throughout, bouncing down and up after the failure, or down from the open: once the hop is raised every device reaches `online` and `idle` with no reload, on the reconnect backoff or at once on `online`, the dials the hop saw and the milliseconds from the raise reported; and a browser page that loads with its network down and its hint down, the hop refusing or holding each dial unanswered, after replicating or from a fresh profile, and loads again before the network returns: it dials nothing while down, and once the network returns `connectionState()` reads the socket connected, `hasEverConnected` and a `connectionCount` of at least one, the last state `subscribeToConnectionState` handed it, every state handed reported; and a tab that opens while another tab leads a connected session reads online, idle and the socket connected with no dial of its own, docs/spec/sync/driver.yaml, Lost, `bench/handshake.ts`), `unlanded` (a device whose deployment's frames trail by 150 ms holds no watch; for each of 24 rows it reloads online, reads the row by a query call or a watch it keeps, returning the row or a value built around it, and runs a replicated mutation that reaches it by `ctx.db.get`, a blind `ctx.db.patch` or its index, at once or once the device is idle after the read, the row never on the device and again once the device rewrote it: every mutation runs as Convex runs it, none refused, the deployment holding every last rewrite, a mutation whose device run threw online answered by the deployment and read `[CONVEX M(path)]`; then 8 inserts alone, 8 each right after a call that throws online and 8 offline after such a call was sent, each resolving on the device before the throw's answer, which comes from the deployment, every insert reaching it, docs/spec/mutations/online.yaml, Deployment, `bench/unlanded.ts`), `logs` (each client prints the console output of the deployment's runs it owes, as Convex's client prints them: on Node, a device holding a watch of `logs:watched` prints that page's lines once at its open and once for each of four changes the deployment makes and for its own write, never for its `rows` fetch (docs/spec/sync/hosted.yaml, Printed), and runs `logs:write`, which writes through `log`, `info`, `warn`, `error`, `debug`, `trace`, `time`, `timeLog` and `timeEnd` (a timer ended twice and one started twice among them), printing each of the record's lines once in Convex's text, no tag among them; in a browser, two tabs of one device, a leader and a follower, each watch `logs:watched` under arguments of their own and the deployment's change runs both pages again: each tab prints only its own page's lines; each writes a record online and prints only its own; offline each writes another, the leader closes and the follower takes the store, and online again the follower prints its offline record's lines once, the closed leader's are printed by no tab, and a tab opened after the handoff prints only what it writes, docs/spec/sync/hosted.yaml, Logs, `bench/logs.ts`), `stored` (a replicated mutation stores files online, offline and in a nested call, and one that throws after storing stores none: the deployment holds one copy of each, the device's upload, every read by minted or hosted id answers the stored bytes, counting one file read, the device's run of `ctx.auth.signJwt` is refused `EMBEDDED_UNSUPPORTED`, and so are a device-only action's `createFunctionHandle` and `log.audit` (docs/spec/errors/unsupported.yaml, Handles), and a run's newest-first walk of `_storage` and `_scheduled_functions` lists the file and the job it wrote, on the device online and offline as on the deployment, and offline-stored files named only at nested positions (a record of a union with `v.string()`, an array of objects, an optional object, from arguments typed as the table or `v.any()`) reach the deployment as hosted ids of their bytes, once each, beside a plain and a minted-looking string kept as written, a second device holds their bytes, and the storing device keeps every file its held rows name, with the schema walk's property reads per row reported; and a third device whose every download fails holds the rows: online its watch of the files' URLs answers no `null`, offline the query is refused `EMBEDDED_PENDING`, a device-only query catching the refusal of each file's `_storage` document answers no stand-in online, and once its downloads read the watch answers every URL; a device whose uploads are garbled in flight has its binding rejected after one POST, its record settling `rejected` `EMBEDDED_REJECTED` and no side keeping the row; a device whose downloads answer 404, and one whose downloads answer other bytes, each answer no watch online and are refused `EMBEDDED_PENDING` offline, and answer every URL once the network returns and its downloads read; and a device whose watch answered a run's one URL meets a second file of the run whose download answers 404: each of 40 local commits after it resolves, the watch answering no `null`; and a device holding a paper's page and outline makes a split the deployment's replay refuses, one it leaves unwritten, and 20 more, each once the last one's block refiled or left: each resolves and both watches answer the deployment's 21 blocks, docs/spec/queries/watches.yaml, Holds; and a device whose every transfer is refused at connect, as an Android emulator's loopback refuses a backend's URL, holds a row naming the deployment's file and places its own by a device-only action, as the notes demo places an image: while its upload is refused and tried again its watch of the URLs answers no error and no `null` and replication reads `online`, reopened while they are still refused it answers the same before its socket opens, and once the transfers read both URLs answer and the deployment holds both rows; docs/spec/files/reads.yaml, Pending, docs/spec/files/storage.yaml, Stored, docs/spec/files/upload.yaml, Order, One and Bind, docs/spec/files/hosted.yaml, Rows, Missing and Refused, docs/spec/sync/status.yaml, States, `bench/stored.ts`), `ended` (every turn of a device's store thread throws, through a bench-only fault in its addon (`bench/linear/fault.ts`): every open watch, a query and a watch asked after it answer a typed error, the mutation that met it answers `EMBEDDED_COMMIT_INDETERMINATE`, the local connection reads `failed`, the client closes, and none hangs, docs/spec/storage/end.md, Events and Unknown, `bench/ended.ts`), `untyped` (one device types 20 keystrokes offline, and a bench-only tamper of the frames it sends (`bench/linear/tamper.ts`, `poison`) fails untyped every push call of more than one record, a failure that is no record's run, and every call of the 13th keystroke's record, one that is that record's: at least one and at most the rule's bound pushes fail (2k + 2f + log2 k more calls than the batch's for k records, f of them failing), the first call after the batch carries at most half its records, one carries a record alone, every other keystroke lands once, the device's idle being the event waited on, the poisoned one is refused `EMBEDDED_REJECTED` through its stub and its after-image archived, and the device goes idle showing the deployment's text, docs/spec/sync/push.yaml, Untyped, `bench/untyped.ts`), `posted` (a device stores a file online whose upload URL a bench-only tamper (`bench/linear/tamper.ts`, `uploads`) points at a server of the check's: answering in Convex's error body, 400 or 500, the file's record settles `rejected` `EMBEDDED_REJECTED` after two POSTs and no side holds its row; answering as no deployment does, a captive portal's 200 page or a proxy's 403, the upload is tried four times with nothing settled, and once the server forwards the POST the record lands applied, docs/spec/files/upload.yaml, Twice, `bench/posted.ts`), `thrown` (the same device, keystrokes and tamper, but the failed calls are refused by the component with a `ConvexError` (`throws`) instead of untyped: the same outcome, docs/spec/sync/push.yaml, Untyped, `bench/untyped.ts`), `refused` (a bench-only tamper of the frames the device receives (`bench/linear/tamper.ts`, `rows`) breaks each page answer (its first changed row carried twice), which the store refuses as a protocol-integrity failure, since no value a deployment holds makes it refuse a page: armed, a change of the page reaches the watch as the refusal once, with its code, after one whole re-read, the watch answers no stand-in, the device's own settled writes outside the page read it no time, another change reads it once, refused again and not reported again, and disarmed, a change reads it once more and it answers with the change made meanwhile; then each `rows` answer's first fingerprint inverted (`prints`), naming a row the device does not hold, a change reads the page whole once and it answers the change with no refusal reported, docs/spec/queries/watches.yaml, StoreRefused, `bench/refused.ts`), `pulled` (a query whose read fails for the deployment's reason, Convex's user and system timeouts, opened beside a live query with a write pending: only it reports, typed, once, the other stays live, the write lands and replication stays `online`; the device's own writes send no read, a reconnect reports nothing new, and the run's next result answers it, a held page's failure the same; and `embedded:pull` against `controls:rows` at 640, 4,096 and 6,400 rows on 10k and 100k tables, each past Convex's cache, ms and documents; docs/spec/sync/replication.yaml, Answers, docs/spec/sync/pages.yaml, Alone and Standing, docs/spec/queries/pagination.yaml, Pass, `bench/pulled.ts`), `principal` (one device signs in with Convex Auth 2.0 (`linear/convex/accounts.ts`), whose token names a session, and holds the `scale` rows its user owns: `owned:whoami`, whose handler calls `getAuthUserId`, run on the device offline answers the user and session the deployment answers; signed out on both sides and signed in with a new session, every identity read names one partition key and the held list answers every row with no row body received; and a write made offline in a session that then signs out and ends lands once the next session of the same user signs in, its replay's `getAuthUserId` that user, with the row bodies, identity reads and push calls of each phase reported, docs/spec/sync/auth/partitions.yaml, Principal, Partition and Unpushed, `bench/principal.ts`), `shared` (two devices of one Convex Auth user, each with a session open (`Session.open`), link through DNS-SD and the endpoint each core opens; with one device's socket to the deployment cut, each keystroke the other types into a note's collaborative text shows on it through the frames its session placed, and each it types shows on the other; once its socket returns the deployment holds every keystroke of both once and each device the deployment's text, 0 lost, with the endpoint's messages and bytes per keystroke each way reported; in the browsers, two browsers of one signed-in name, whose pages have no UDP, link only through a local stock relay (`bench endpoint relay`) behind a counting hop, the deployment's `CONVEX_EMBEDDED_RELAYS` naming it and its directory handing it on: with one browser's replication told the network went down, its relay socket untouched, each keystroke of a sheet's plain name the other types shows on it through the frames placed, and back; once its network returns, 0 lost, with the relay's frames and bytes per keystroke each way reported, docs/spec/sync/peers.yaml, Members, Placed, Dialed and Return, `bench/shared.ts` and `bench/sharing.ts`), `shared-plain` (`shared`'s control: the same two devices, keystrokes, cut and return with no session open, each keystroke awaited on its own device: the push calls and write conflicts of the plain path, which `shared` stays within, docs/spec/sync/peers.yaml, Return, `bench/shared.ts`), `carry` (two devices of one Convex Auth user, each with a session open, each keystroke of device A inserting a block naming it: with A's socket to the deployment cut and its link kept, A types `--operations` keystrokes and B pushes each for A as a carried batch until the deployment's watch holds every one; A types as many again and its socket comes back half-way: once both are idle the deployment holds each keystroke once, A asking the answers of the keystrokes B's pushes admitted by counter and seed, never pushing them again, 0 lost and 0 duplicated, with each phase's push calls, push bytes, records pushed and asked, records pushed whole past one each, carried batches and endpoint bytes per keystroke on each device reported, docs/spec/sync/peers.yaml, Carried and Return and docs/spec/mutations/admission.yaml, Carried and Asked, `bench/carry.ts`), `carry-plain` (`carry`'s control: the same devices, keystrokes, cut and return with no session open, A pushing every keystroke itself on its reconnect, docs/spec/sync/peers.yaml, Return, `bench/carry.ts`), `keyrings` (at `--scales` and 10x that many Convex Auth users, each with its account keyring, one member creates an audience keyring naming the rest, a removed-to-be member appends a sender record, one more member is added, one removed and the audience re-keyed 10 times: the deployment holds one wrap a member after the rotations, an entry whose `prev` is not the head, a removed member's wrap and another user's account log read with no audience are refused `EMBEDDED_INVALID_ARGUMENT`, the joined member reads every entry, its wrap of the newest key, the root by its row and the sender record, and each op's documents per member at 10N stay within 1.5x of N's, with the component calls, documents and bytes each op read and wrote and the rows and layout bytes held reported; a member's `Remove` of another member signed by no device of its own leaves that member reading every entry and its wrap, and a `Reset` in an audience is refused `EMBEDDED_INVALID_ARGUMENT`; a `Reset`, a `Remove` and an `Add` of one device in one call of an account's log leave it signing, and the devices the `Reset` dismissed signing nothing; and an audience of 2,030 members (the `Add`s' keys fabricated) is created in one call, rotated, has a member removed and another added, every member but one removed and added again in one call, and every member but one removed, each within Convex's 4,096 index ranges, an `Add` past it is refused `limitExceeded`, the log unchanged, and a device the account removed names as many members as the bound with `Add`s no one attributes, the next refused and the owner's re-key that removes them within the ranges, docs/spec/sync/keys.yaml, Appended, Attributed, Retained and Bounded, `bench/keyrings.ts`), `sealed` (three Convex Auth users, each on a device of its own: A creates a vault, its audience keyring rooted at the membership's commit, adds B with one wrap and writes `--scales` rows whose pay is `e.sealed(v.object({ owner, salary }), "vault")`, and as many of the same pay plain: B's device answers every row's plaintext, C's, no member, is refused `EMBEDDED_PENDING`, the deployment's copy read by a plain Convex client holds bytes naming neither owner nor salary, and B's store reopened offline answers every plaintext from the keys it kept wrapped, with the calls, documents and bytes each sealed and plain write and each keyring step read and wrote reported; then A posts a 1 MiB file to a local upload URL and names it in `e.sealed(v.id("_storage"), "vault")`: the deployment's object holds none of its plaintext and spans 16 B more per 64 KiB chunk, a 22-byte header and `last`, stored as `application/octet-stream`, B's device serves its URL opened under the file's own content type while its `_storage` row names the envelope's size, and C is refused `EMBEDDED_PENDING`; and no span, attribute or event any of its clients' traces publish, as a shown devtools panel hears them, and no call into an OpenTelemetry tracer they mirror into, holds a code typed into `_embedded/keys:unlock` or a sealed plaintext, while both hold a plain argument, docs/spec/fields/sealed.yaml, Call, Delivered, File, Served and Recorded and docs/spec/sync/keys.yaml, Held, `bench/sealed.ts`), `withheld` (15 queries of one 1 MB row each and a last of two open at once: the read drops the last with no group and it answers both rows from the next read, two reads in all; a query whose run alone reads past 16 MiB, opened first beside two small ones, is refused `limitExceeded` once with no rows while the two answer every row from the next read; the device's own settled writes then send no read or connection and the refused query answers nothing, and once the deployment shrinks its rows a reconnect reads it once and it answers every row, docs/spec/sync/pages.yaml, Withheld, Alone and Cut, `bench/withheld.ts`), `mismatch` (the same tamper builds one side against another wire contract (`Speaks`), the device's sent contract ids (and the ids it receives swapped back, so it reads the refusal as a device of that contract does) or the deployment's identity answer, so each direction meets the refusal a deployment one release apart answers, on a store that first held a run's rows: replication reads `error` `EMBEDDED_PROTOCOL_MISMATCH` with the deployment's `expected` and `received` contracts, while a held query and a query call answer every row the store holds and never the error, and a watch and a mutation of the deployment's own answer on the session, a replicated write commits and stays unsent and counted in flight, `client.protocol()` reads `mismatched` throughout and `current` after the deploy (docs/spec/sync/status.yaml, Protocol), the device connects and reads its identity once, the network dropping and returning connects and reads once more, a deploy of the device's contract answering its identity read anew attaches it with no connection and lands the kept write, and the store opened on a build of the deployment's contract answers every row, docs/spec/sync/replication.yaml, Mismatch and Waiting and docs/spec/queries/watches.yaml, Mismatch, `bench/mismatch.ts`), `reset` (the component's stamp, written by `convex import` as an operator would, names another wire contract, as a release that rotates the contract leaves it: a deployment no mutation stamped answers a hosted read and page; a hosted read, page and watch answer the rows and a hosted insert lands, beginning nothing, a fresh device's identity read answers `resetting` and the device begins the reset once and reads its identity once, the reset runs to the stamp in slices counted from the function log with each slice's documents and bytes read and written reported, and no delete step reads more than each row it takes and Convex's delete of it, and one row past, while it runs a hosted read reads the documents and bytes a plain Convex query of its rows reads, and hosted writes of a text, a set, a plain column and an id, and one through a nested call, land on the rows, where a device reads them after the reset and writes on them, a hosted watch answers only the rows, the device answers the state before the reset, every collaborative field's value and the rows and their plain columns stand, the search finds the title, a later write lands and a fresh device converges on it; then a stamp saying a reset runs with no slice scheduled reads `stalled`, answers a hosted query and lands a hosted mutation, reviving nothing, until a device answered `stalled` sends `reset`, which schedules the slice again; each refusal of the device's own round trips reaching it after the identity answer that the reset ended costs one more identity read and leaves none held; and a device whose identity read answered `current` before the operator's stamp said a reset runs again reads its identity once more on the refusal of its next write, revives the reset and lands that write; and a device that read the deployment mismatched, until a deploy of its contract answers its identity read `resetting`, begins the reset once, reading and writing nothing else; and on a deployment no device reaches, its stamp naming another contract, a hosted read and page answer at a plain query's documents and bytes and begin nothing, and a hosted write lands and begins the reset, which runs to the stamp with no device, a device arriving after it reading that write and writing on it, docs/spec/sync/reset.md, Begin, Hosted and Unreached, `bench/reset.ts`), `restore` (a paper of `--scales` blocks, every third bold, beside as many searched titles, and then one of ten times that, each reset after the stamp names another wire contract: no slice fails or runs past Convex's warning line on its execution limit, and slices, documents and execution per block and per slice, and bytes read per byte kept, at 10N stay within 1.5x of N's; then the app deletes the larger paper's rows and a reset runs while their fields' collection is pending, restoring only the values of the rows that stand, docs/spec/sync/reset.md, Kept, `bench/restore.ts`), `minted` (two devices: one holding two papers' outlines inserts 40 blocks into each, each writing the new block's id into the paper's `e.list(v.id(...))`, never waiting, online into one and offline into the other; a fresh device holding no block reads each outline by a call and a watch, and every answer, the deployment's and the writer's name each block by the hosted id the deployment files it under, none minted; while the fresh device watches, the writer inserts 10 blocks one at a time, 360 more and 10 more one at a time: no later answer names a minted id, and the bytes of pairs its feed answers carry per change at 400 ids stay within twice those at 40, docs/spec/storage/ids.md, Named, `bench/minted.ts`), `blocks` (the notes demo's block editor on the bench's `papers`: one device types a keystroke at a time, splits and inserts, each into the block the last call answered, never waiting, while a second holds the paper's outline and first page as a watch: once the first reads `online` and `idle` the deployment holds every block it shows with its text and the watch answers the same; the component's stamp then names another wire contract while both stand open and the first types on into new blocks, which land and converge again once its reset ran under the store, though the first answer Heading a replayed record is lost with its socket (`bench/linear/tamper.ts`, `answer`) and the resend is answered from the receipt: the first never reads `idle` before the Head is placed; and it inserts into a paper it holds nothing of and types into the block the deployment answered before any page delivered it, every keystroke landing, docs/spec/sync/reset.md, Epoch, docs/spec/sync/push.yaml, Settles and docs/spec/mutations/online.yaml, Unheld, `bench/blocks.ts`), `epochs` (a device holding a device-only row, a replicated row and two held watches, one paginated, meets an identity answer naming another wire contract and an epoch it never read (`bench/linear/tamper.ts`, `rotated`): replication reads `error` `EMBEDDED_PROTOCOL_MISMATCH`, each watch answers the store, never the error, and the store keeps both rows; the deployment's state is reset while the device is offline and it comes online while a device-only action sleeps, so its reopen waits: every replicated mutation, query call and mutation of the deployment's made meanwhile answers, none `EMBEDDED_STORE_ENDED`, and every write lands once; and a fresh device's first push dies with its socket (`pushes`), a reset runs meanwhile, and the push its session sends again before it reads the moved epoch is refused, the write landing once from the reopened store's outbox, docs/spec/sync/reset.md, Epoch, `bench/epochs.ts`), `diverged` (a device holds a row's collaborative text and a device-only row; the deployment is
exported, the device writes the text three times and holds a row the deployment then loses, and the
export is imported with `--replace-all` and the text written five other times, so the writer's
admission stands below what the device's answers name: reopened, its identity read answers
`diverged`, the store empties, its device-only row kept and the lost row gone, and the watch shows
the deployment's text and no text of neither history, connecting at most twice; a second device's
write made offline past the export lands on the restored deployment from its outbox,
docs/spec/sync/drift.yaml, Diverged, `bench/diverged.ts`), `foreign` (a device's store synced with one private backend of the bench's application, holding a row it wrote there and the feed of its collaborative fields, makes 3 writes offline and opens against a second backend whose state is its own: the store meets another epoch, empties and replays its outbox, each offline write landing on the second once and the first's row never, the device reads `online` and `idle`, connecting at most twice (its first connection and the reopen's), and no more while a write after and a hosted edit of the second's reach it; and first, a store that read the second backend while fresh, before its first stamp, and stamped it with its own write empties when opened against the first, the device-only row it wrote gone; and last, a store whose every identity answer on the first named no epoch, as a deployment before its first stamp answers (`bench/linear/tamper.ts`, `unstamped`), holding a row it wrote there and 3 offline writes, empties when opened against the second, each offline write landing there once, docs/spec/sync/reset.md, Epoch, Adopted and Foreign, `bench/foreign.ts`), `terminal` (a bench-only tamper of the frames the device receives (`bench/linear/tamper.ts`, `answers`) doubles each `embedded:push` answer's first record answer, which the driver refuses as a protocol error, an answer no reconnect changes: after a seed write on one connection, a second write's push is applied by the deployment and its answer refused, replication reads `error` `EMBEDDED_REPLICATION` once, the watch of its query answers that error once, the device connects no more, and a third write commits on the device, counted in flight with the second; disarmed, the network dropping and returning connects once, each kept write lands once and the watch answers the row, docs/spec/sync/replication.yaml, Terminal, `bench/terminal.ts`), `plain` (a device that wrote only a sheet's collaborative title adopts a rename
of its plain name, by another device or the deployment, after its write lands, after it wrote
offline, and crossing it; and its insert of a block whose id it writes into the sheet's body
merges and archives no revision; offline, a block it inserts reads back at once in the mutation that
inserted it and in a later query, docs/spec/storage/ids.md, Staged and docs/spec/fields/lineage.yaml, Rendered, `bench/plain.ts`), `structured` (seeded cases of 2 to 4 devices adding,
moving, typing into and deleting blocks ordered by an `e.list(v.id("blocks"))` and retitling,
going offline and back, that must all show what the deployment shows once idle; a write an offline
device makes on a field its page disclosed but whose state had not landed is refused
`EMBEDDED_PENDING`, counted, never red, and the same refusal online is red,
docs/spec/fields/disclosure.yaml, Landing, `bench/structured.ts`), `landed` (two devices watch one
row: 16 rounds of rows that cancel in one settle, 16 of keyed writes each put back to what the row
holds, a write past the field's limit from each device, together and one after the other, one
keeping a `rejected` revision, each ending `idle` and equal to the deployment; a row each field of
which fits and the two together do not, the text's log started by a first write so its settle is
held until the other's rendered, so its push is answered and its settle alone flips it, counted by
the log on the text's device; and a forwarded mutation that
copies the text just written to a plain field reads that write, with the row's page watched and
again on a reopened store that watches nothing; a row that leaves its only watched page, a dormant
page keeping it or the deployment deleting it, while its fold is held, the device's held list
dropping the moved row once the deployment moves it, the device going `idle` at once and landing
the write when a page lists the row again; and, offline over copies the store cannot answer whole,
a row this device deleted reads as the run returned its place in an object, inside a list inside
an object, and leaves a page that stays not done, and a page whose run returns a row this device
moved into it answers that run, the row shown,
docs/spec/fields/log.yaml, Reread, docs/spec/fields/sequencer.yaml, Lag,
docs/spec/mutations/online.yaml, Barrier, docs/spec/queries/watches.yaml, Overlay and Rewritten,
docs/spec/queries/pagination.yaml, Short, `bench/landed.ts`) and `typists-N` / `typists-N-fields-F` (N typists at human rates, typist i in
note i mod F). Every typed scalar is a marker naming its device and keystroke, so each report gives
`visible` (keystroke → shown on another device) and what became of every keystroke in the
deployment's final text (merged, Head, gone), and a check passes when every device's value, read
from its store offline, equals the deployment's, every rejected revision it archived is an
after-image it showed, the Heads and rejections are exactly the intended ones, nothing else was lost
and every device went idle; the field's root is not one the product exposes. Every wait on the
product is bounded by `EMBEDDED_CHECKS_SETTLE_MS` (60 s) and the run by `EMBEDDED_BENCH_GUARD_MS`,
so a red check is a counted result: the rest still run, a table shows each verdict with the calls
that ran and documents per keystroke from the backend's completions (beside them the query results
Convex's cache answered, which run nothing), its write conflicts and the nearest it came to a limit, and `run.ts` fails naming the red ones.
`--host browser --venue backend` runs the same checks, verdicts and table on browser devices, in
each of `--browsers` (Chromium and WebKit by default): each device is a Playwright browser on a
profile of its own (so its origin's store is the device's alone) whose tabs load the bench's
application as a production build makes it (`bench/tabs.config.ts`, `bench/tabs/page.ts`), driven
by the check's device process (`bench/tabs/replica.ts`). They run `converge`; `offline`, `drain`
with the returning device's network going down and up (`context.setOffline`) while its store stays
open, which it must report as `offline`; `failover`, a device of two tabs whose leader tab ends
every 25 keystrokes (closing, in Chromium crashing, and suspending, in turn: Chromium's lifecycle
freeze with its event fired at the document, which CDP's freeze does not fire, WebKit's page hidden
into its back-forward cache, its worker departing, the page resuming as the tab that types once its
follower took the store) while the tab that types follows
it, which must take the store with every write in flight (`docs/spec/runtime/tabs.yaml`, Failover, Handoff, Leave), each
promotion reported with whether its store opened and why not, a write of an ending tab's own counted apart (Stranded) and refused only if its page warned of it, every other write's loss failing the check; `carried`, a device of two tabs whose follower's worker meets the store's files held as it takes the store, forced by keeping its grant of the lock from its client until a worker of its own took them: 20 and 200 unanswered writes each answered, none lost or applied twice, and a third tab's page closing in the task it posts 20 and 200 writes, as leader and as follower, reporting what committed, none twice and none of a follower's first writes of a name lost (a leader's own worker ends with its page, Stranded) (`docs/spec/runtime/tabs.yaml`, Suspended, Stranded, `bench/carried.ts`); `reload`, a device holding 2,997 rows
whose last write stored a file ending its page six ways (a reload offline, a reload online, a
navigation, a hidden and shown page, a navigation after which the page signs out and another
user signs in, and a reload offline of a visible, focused page that stays offline), its next client
opening as the page renders those rows: it
must open, or be refused `StoreHeldError` typed when WebKit had not yet
closed every store file the ended worker held and open again on the page's `online` (or, signing
in or staying offline, on the application's next call, which answers the row), admit the identity signed in, throw nothing
on the page, read the row with no watch refusing, and land the write once, with the bytes the
deployment sent through its hop while it took up its rows and after each reopen reported (docs/spec/storage/opfs.md, docs/spec/sync/auth/partitions.yaml, Unpushed, `bench/reload.ts`); and `restart`, devices typing while
`run.ts` restarts the backend on its ports and storage, each of which must lose the deployment and
reconnect on its backoff; and `session`, one continuous day of the notes demo (`demos/notes/web`)
on one profile: its production build (service worker, offline shell, precache) made against a
hop's port and served as `bench/tabs` serves the bench's page, its own functions deployed to a
private backend of their own, its client driven through the one its page publishes
(`bench/tabs/app.ts`) and its search and list through its UI. It loads online and creates 60
documents, reloads offline from the shell, edits offline (two edits of one row, an edit then a
delete, a new row), returns with the hop holding the first upgrade and then carrying it while a
plain Convex client edits the same rows, edits online beside that client, searches and loads
every page of the list, and hands the store to a second tab and reloads; after each step every
write stands once, the device equals the deployment once idle and once a watch of each shows
every write, another writer's rendering after its call answers (docs/spec/fields/sequencer.yaml,
Lag), `connectionState()` reads
connected exactly when the hop carries a connection, every watch and the page's list answer and
nothing is thrown or logged on the page, with each step's milliseconds, dials and events
reported (docs/spec/runtime/shell.yaml, Cold, docs/spec/storage/opfs.md, docs/spec/runtime/tabs.yaml, Handoff, `bench/session.ts`). Beside it, `drafts` opens one document of the same build, the deployment listing eight more, and with the network down retitles it and types into a block through the page, likes, tags, saves a revision and deletes a document never opened: each write commits, each query the page holds answers it, what a never opened document leaves pending is named, and once the network returns the deployment shows every write and the device reads as it does, the rows each side holds reported (docs/spec/queries/watches.yaml, Upgraded, `bench/drafts.ts`), and `editor` types into the
same build's block editor as a person types, each case on a fresh profile and user and each run a new document made by one click on
create and one on "Start writing", the deployment keeping every document so the list grows past its first page: first three walks
through the documents (reopening a document with text and an empty one twice each, two new documents once the deployment holds
more than a page of the list, and a new one after one deleted through the page once it settled), then splits,
indents, outdents and caret moves (arrows, Home, End) pressed with no pause (`fast`), each once
the page settled (`slow`), and in the first round twice more with no pause, holding from the first
intent key the page's block answers until the device settled, so a new block first reaches the
editor under its hosted id (`held`), or the editor's watch of where a block it made is filed until
the pages hold only hosted ids and rendered them, so the block leaves the pages before that watch
answers (`late`), or that watch held as `late` holds it while the hop keeps the deployment's frames from the first intent key
until a keystroke write ran, and the keystroke writes resolve only once the pages hold only hosted ids, so a block's refile
reaches the pages while its keystroke is still written (`refiled`), or, in a case that clicks a block, the answers of the split and merge writes until the click is done, so the click lands while the intent awaits and the keys typed before it still reach their block (`awaiting`), or, in such a case, the answers of the keystroke writes from its first key until its last, so the split runs only once the keys typed after the click are written and cuts the text they joined where the person pressed Enter, a character typed there that shares a surrogate with the one after it among them (`unwritten`), a key pressed while an intent is in flight held and played where the
intent leaves the caret; at rest, settled on the page's own events (its sync badge `Synced`, every
block under its hosted id, the device idle), both paces show each case's texts, a drawn case's
fast run what its slow run shows, and a case that reloads the same texts after the reload, five
rounds of each, nothing thrown on the page, each run's milliseconds reported (`bench/editor.ts`). A browser's store lives in its leader's worker, which answers a page no
field reads, so a browser device owes a write while its replication is not online and idle; every
verdict still reads its values from the store offline. The bench lives in
`packages/embedded/bench` with its own `bench/vite.config.ts`; vitest and Playwright remain in the
workspace for it alone.

### The deployment's shell gates

`--race scale` runs the deployment-side rows of the shell audit's quadratics (`walker <row>`), each
counting work at n and 10n and red past its bound: `walker bound`, the map and set elements one
record of a push call touches in its lineage lookups (`clear`, `find`, `bind`) after 200, then
2,000, earlier records each named a minted id, one the deployment does not hold yet and one a
lookup finds, within 2x (docs/spec/storage/ids.md, Behind; docs/spec/fields/lineage.yaml, Shared,
`bench/walker/bound.ts`); `walker seats`, the elements one nested call's write of a row and its
seat touch of the run's ledger after 200, then 2,000, rows each written and seated before a
nested call, within 2x (docs/spec/mutations/nested.yaml, Seated, `bench/walker/seats.ts`);
`walker sliced`, the tombstones a reset's slice walks before its first delete, the most of any
slice, clearing 40,000, then 400,000, rows over a model of Convex's index that keeps a deleted
row's tombstone where it was and meters each delete as a read and a write, within 2x, every
cleared table empty at its end (docs/spec/sync/reset.md, Slices, `bench/walker/sliced.ts`);
`walker written`, the elements one shared run (`Runs.run`) touches a record, 64, then 640,
records of one replicated mutation each patching the same row over a model of the run's
transaction, every record answered and the row holding the last, within 2x
(docs/spec/mutations/replay.yaml, Runs, `bench/walker/written.ts`). Elements are counted by `bench/walker/touches.ts`, which patches the `Map`
and `Set` prototypes around the operation measured.

The core's unrelated-write gates (`--race scale`), each counted at 20 and 200 watches or in-flight mutations:
`scale watched` Q2, a job scheduled beside 20, then 200, watches of other jobs reruns none; R3, a file
stored beside watches of other files' URLs reruns none; R4, a write to a table beside watches of a
minted id whose row has not landed reruns none (docs/spec/storage/ids.md, Unlanded); R5, an idle turn
looks up in flight no more than it did with none (`crates/bench/src/scale/watched.rs`); and `scale masked`
R7, the watches a release tick of kept rows examines beside 10, then 100, idle watches
(docs/spec/queries/watches.yaml, OwnWrites).

The core's wrong-answer gates (`--race scale`), each held to none at n and 10n rows, run a local
table through the kernel's own plans: `scale found` C1, every range of `by_creation_time` on
`_creationTime` (`gt`, `gte`, `lt`, `lte`, `eq`, each way and paged) read against the creation times
sorted, 100, then 1,000, rows (docs/spec/principles.yaml, Convex, `crates/bench/src/scale/found.rs`);
`scale found` C2, a mutation patching every second stored row in descending id order and searching reads each row as it left it,
16, then 160, rows (docs/spec/search/consistency.yaml,
Staged); `scale search` C3, a mutation inserting rows into a table with no committed row ranks
each of them in a search of their term, 16, then 160, rows (docs/spec/search/consistency.yaml,
Staged, `crates/bench/src/scale/search.rs`); and `scale refs` "reach by hosted id", the rows of an
index on an id field a read by the hosted id of a row adopted from its minted id misses, 16, then
160, referencing rows (docs/spec/storage/ids.md, Settled, `crates/bench/src/scale/refs.rs`).

The engine's cost laws (`--race scale`) count one operation of the engine the product runs at n and
10n, in the allocator's blocks and bytes and the engine's own work, each a `gate` line red past its
bound (flat is at most 2x). `chunk laws` (`bench merge chunk laws`, `crates/bench/src/merge/chunk/laws.rs`)
holds the chunk core, which plain kinds run on the device (`storage::held`) and the deployment: the
write law's diff of a one-field write against a map of n fields (Q7), one more member against a set
of n (Q8) and one more value at a list's end (Q17), flat; a node placed in a tree of n past its diff
(Q15), flat; a record moving k items of a list another writer dropped since, folded after that
writer's, linear in k (Q9); a value appended to a list of 100 and 8,192 and a node moved with a
1- and a 1,000-node subtree, the documents its fold flushes flat and their bytes at most that many
of the largest (G19, G20); texts typed to 10k and 100k and deleted back to 1k, the chunks, router
entries, pieces and a keystroke's steps within 2x of a text typed to 1k afresh, and the chunk bytes
of a surviving piece within c times log2 of the peak, c set from that text (G21); a keystroke into a text of 100k and 1M installed from the deployment's chunks and held as
its seed, flat (20); remote inserts scattered over a 100k and a 3M text landing as one jump, per
insert, flat (S1, S3); and a value of n and 10n bytes written by a set add, a map assign, a list
insert and a tree node, its bytes and peak within a fixed number of copies of the encoding's growth
in equal allocations: 2 for a set add (the record's member and the slot's name, which spells the
member), a map assign (the pending record, the write kept until it lands, and the held slot) and a
list insert, 3 for a tree node (Q10). `fold laws` (`bench merge fold laws`, `crates/bench/src/merge/fold/laws.rs`)
holds the old fold (`sequence::fold`), which rich text and lists and trees of objects run: a
keystroke beside n mark keys (12) and the write law's compile of a keystroke into a rich text of n
(13), flat; one item's change in a list of n maps, placed and settled, flat (19); a keystroke after
a chain of n deleted runs, flat (G9); n overlapping stretches under n keys assigned one record
each, and that text decoded and typed into inside every stretch, within n log n (M1, M2); a mark of
n and 10n bytes (Q10); a map appended to a list of 99 and 8,191 maps, flat (G19); a purge
after n records each deleting a scalar and marking two under a key of their own, in a text and a
list, flat (Q6); a seeded text of n marked by records whose frontier names its writer one counter
short, flat (Q11); n marks under one key, each over a scalar of its own with a value of its own and
each record purged, within n log n (Q12); and a purge that covers none of n held marks, flat (Q13)
(docs/spec/principles.yaml, Cost). The held field's gates (`bench merge chunk held`, `crates/bench/src/merge/chunk/held.rs`) count `storage::held` at n and 10n: a held text of 10k and 100k chars (bare `held`), each kind's refold bytes a write (`held kinds`), its runs (`held runs`), and a session's landings: refolds a late status, a release, two names colliding and a hot name's readers (`held late`, `release`, `collide`, `hot`). `merge reach <n>` (`crates/bench/src/merge/reach.rs`)
adds the `replace` phase: a pending record of n items reseated with one more op, a delete in another
writer's text, its bytes and blocks an op within 3x from n to 10n.

Known red, each a bug its own lane fixes, never a bound to loosen: in `chunk laws` a tree move of a
1,000-node subtree, 310 allocations and 5,205 bytes written in 3 documents against 63 and 108 for a
1-node one, each document under the page bound (G20); and a churned text's chunk bytes a surviving
piece, 7.58 at 1k afresh against 12.47 and 21.24 after churn from a peak of 10k and 100k, where c
times log2 of the peak allows 10.11 and 12.64 (G21: the keys grow faster than the logarithm of the
peak; cause not measured). In `held kinds`: a text's and a rich text's refold bytes a write, 6,107 at n against 37,090 at 10n (the re-key refolds the whole text; cause counted, fix not landed). In `fold laws`: an append to a list of maps, its bytes allocated 16x for
82x the list (G19), the list's handle-to-row index (`Positions::rows`, 4 bytes a handle) doubling as
it grows past 8,192, which is amortized growth and not waste.

### Shapes

`--workloads shapes` (`--host node --venue backend --subjects embedded-heap`, named only, never in a
default run; `bench/shapes.ts`) asks how the whole product scales: each shape is driven through the
public API, beside Convex's own client on `controls:*` where that client can do it, at n, 10n and
100n, and reported per operation by counted work: the client thread's JS allocation, the store
thread's and the addon's (bytes, blocks), store calls and engine reads, messages crossed, frames and
bytes on the wire, function runs, documents and their bytes from the deployment's log, disk and
resident memory, then milliseconds. Rows land in `<out>.backend.1.shapes.json` as they finish and a
table prints at the end; a shape that throws is a failure of that shape, and the rest go on. The
shapes are `table` (rows in a table: first and later page, a change held and not held, an own write,
reopen), `answer` (one answer's rows), `depth` (pages held: load page k, a change, an own write, the
delivered list, reconnect, reopen), `queries` (queries held: one change, reconnect, leave), `pending`
(writes offline, by decile, reopen, drain and what a watcher sees), `resident` (what holds a
device's resident Rust bytes, by part, opened with nothing held, holding n pages of rows and after
every page left: each part of the core freed in turn, the store engine's memtables, cache and
segment tables beside the logs the memtables hold, then the rest its close frees; a `heap` build's
`heapParts`, which closes the core), `session` (one store's operations
by decile with what stays resident), `store` (device-only: open, read, write and folds at live rows,
overwrites of one row and tombstones), `fields` (row bytes and fields per row up to Convex's limits),
`watchers`, `clients` (many on one deployment, each with one change) and, with `--host browser`,
`tabs`. `EMBEDDED_SHAPES` names which run, `EMBEDDED_SHAPES_SIZES` the factors (`1,10,100`) and
`EMBEDDED_SHAPES_SESSION` the session's operations (100,000). Nothing here is a verdict: the
workload is read by its ratios per 10x, and a shape that fails to finish is the only thing it fails
on. Wall time means a lock, `lockf /tmp/heavy.lock`; the counters need none.

### The core floor

What each operation of the notes demo costs the core alone, with no platform around it, is
`bench core` (`crates/bench/src/scale/floor.rs`): the demo's device pack, a deployment played in
process holding `--n` documents and then ten times as many, and each operation (a cold open of a
held and of a fresh store, split into store open, pack load and install, the first run to the
list, and the host's decode of the page; opening a note; a title keystroke; a body keystroke
through `blocks:edit`; a search; a list page; a remote change applied) run `--rounds` times, first
on the kernel driven in the bench's thread as a host drives it, then through `crates/host`'s C
ABI as Swift reaches it. Each row reports wall time to the event the app waits for (median and
p95) and to idle, allocations and bytes, store lookups and scans (the kernel's), the bytes the
store's files grew by, the bytes crossing to and from the host, and from `SIGPROF` samples the
share by leaf (QuickJS, a Rust crate, file IO, the allocator, thread handoffs) and by what the core
was doing; the overhead table is the C ABI's median less the kernel's. Gate lines on each path fail
the run when an operation allocates more than twice at `10n` what it does at `n`: opening a note
(`F1`), the first run of a cold open of a held store (`F2`) and a search (`F3`, whose page holds
`n / 8` rows where that is under 32). Every open of the kernel takes its own entropy, as a host's does,
so a reopened store's session mints no page id an earlier session of it holds. One command, from the
root, after `vp run build:ts` in `packages/embedded`, built as the shipped native libraries
are (`release-native`, fat LTO) with symbols kept for the samples:

```sh
node packages/embedded/dist/internal/platform.mjs pack . target/corefloor notes &&
  CARGO_PROFILE_RELEASE_NATIVE_STRIP=none cargo build -p bench --profile release-native --features device &&
  lockf /tmp/heavy.lock target/release-native/bench core target/corefloor/notes.pack target/corefloor/run --n 1000 --rounds 30
```

`--held <k>` counts what the kernel keeps for each note held open (its five watches) at `k` and
`10k` held, over a store of `--n` documents, on the counting allocator (QuickJS's blocks counted
only in a `--features device,runtime/heap` build): the live bytes their opening added, and what
dropping each part of the core in turn frees (`Core::shed`: the fan's last answers and the rest
of it, each watch's retained result, edits, reads, the readers index, the subscriptions described
and the scope holding them, the watches, the handlers, the replication driver's parts), the
store engine's memtables and cache, and the rest, each less the same at none held, a note. One
`held` line a count, and an `H7` gate line: the bytes a note at `10k` at most twice those at `k`.

`--trace` runs the session at `--n` alone, unsampled, and prints each keystroke's hops as a
timeline (`crates/bench/src/scale/floor/trace.rs`): on the kernel each `Core::run`; through the
C ABI `cem_give`, the core thread's pass starting (its first allocation after the performer
returned), the performer's entry and exit, the caller waking and `cem_frame`; and per turn its
wall and thread CPU time, instructions retired and cycles.

### The mobile landing gates

The Swift and Kotlin libraries land a watch's edits over the tree they hold
(docs/spec/queries/watches.yaml, Shared), counted with no platform around them, each row at `R` and
`10R` rows. `G1`: the references a landing writes into the containers it makes for `R / 100` `set`
edits on distinct rows' titles, at most twice `R` and what the edits put. `G2`: the same for `R / 100`
splices that each insert a row, addressed as the core addresses them. Both also compare the landed
tree with the one the edits mean. `G3`: the landings and reads of one publish to `S` subscribers
that hold the same tree, one at 10, 100 and 1,000. `G4`: the UTF-16 units a landing of 100
one-character `text` edits to one string of `L` = 10,000 and 100,000 units converts and builds, at most
twice `L` and what the edits put (the string copied once in, made once out; the tail the edits shift
is moved, not counted). `G5` (Swift): the decodes of two types over one held tree of 1,000 rows,
alternating across 10, 100 and 1,000 subscribers, at most one per type. Swift, on a macOS host, from the root:

    swiftc -O -swift-version 5 -I crates/host/include -parse-as-library -o /tmp/landing \
      packages/swift/Bench/landing.swift packages/swift/Sources/ConvexMobile/{Tree,Publication,Core,Slot}.swift \
      packages/swift/Sources/ConvexMobile/Wire/*.swift -Xlinker -undefined -Xlinker dynamic_lookup && /tmp/landing

Kotlin, with `JAVA_HOME` and `ANDROID_HOME` set as for `node tools/build.ts hosts`:
`gradle -p packages/kotlin testDebugUnitTest --tests '*LandingBench*' -i`
(`packages/kotlin/src/test/kotlin/dev/convex/android/LandingBench.kt`). Each prints its counts and
fails a row past its bound.

### The publish gates

`walker publish` (`bench/walker/publish.ts`, a row of `--race scale`) lands a watch's answers through
the host's `Watch` and `Patch` (docs/spec/queries/watches.yaml, Shared), each gate at `n` and `10n`:
the decodes, edit bytes, name characters and file reads of a two-row change (`H1`, `H8`, `H7`), and
the URLs two racing subscribers are handed and keep (`W4`). From `bench/walker/patched.ts`, `S1`:
the elements the array methods and iterators move landing `rows / 100` scattered splices, addressed
as the core addresses them, at most twice the rows and what they put; and random splice, set and
text edits in any order, landed against a from-scratch apply of each edit in turn, none differing in
a value, in which containers keep their identity or the values handed to `removed`. `S2`: the URL
holds and releases of the two-row change, which names no new file, at most twice at `10n` what they
are at `n`; and random histories of subscribers of one watch, each reading only the edits as the
worker's leader does or keeping the value, opening, closing, joining with the answer whole and
handed up to three answers at once whose edits name, drop and move files, after no step of which
the URLs held differ from those the open subscribers' answers name (docs/spec/queries/watches.yaml,
Urls), an answer differs from the core's or an answer handed whole has changed since. `S4`: the
elements the worker's `Watch` moves landing a one-field change for a subscriber that reads only the
edits, at most twice at `10n` what they are at `n`; and random chains of patches landed in place
over one set of owned containers, as the worker lands them, none differing from a from-scratch
apply or changing the answer first handed in or anything a patch carries.

### The gap table

`gap` prints one table, medians over 20 interleaved rounds, ratio ours over plain Convex (below 1x is
the device ahead). A measure plain Convex cannot answer prints `not available`. An ms row also
prints the 1-minute load average its samples ran under, ours / plain, and `not quiet` when either
is above half the machine's cpus; the table is headed by the machine's cpus and load.

| measure                                                                                                                                                                                                                                                                                                          | unit                       |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------- |
| edit of a collaborative text field (`notes.plain`, `e.text()`): own edit shown, bytes, mutation call, shown on a second device, deployment runs, documents read                                                                                                                                                  | ms, bytes, runs, documents |
| edit of a string field (`watch.body`, `v.string()`): the same six                                                                                                                                                                                                                                                | ms, bytes, runs, documents |
| reopen of 64 and of 640 rows: store open, cold start to the rows shown, to the changed row shown, bytes before the rows show, deployment runs, documents read                                                                                                                                                    | ms, bytes, runs, documents |
| 640 string-field rows, 64 a page, list already answered and list never answered: store open (ours only), first page shown, each later page asked to shown, cold start to the last page shown, store settled and closed (ours only), deployment runs, documents read, bytes received, answers from Convex's cache | ms, runs, documents        |
| read while offline: 64 rows                                                                                                                                                                                                                                                                                      | ms                         |
| first change to 64 and to 640 held rows, once a side: shown, bytes, deployment runs, documents read                                                                                                                                                                                                              | ms, bytes, runs, documents |
| one-row change to 64 and to 640 held rows: bytes, deployment runs, documents read                                                                                                                                                                                                                                | bytes, runs, documents     |
| steady change to 64 and to 640 held rows: shown, bytes, deployment runs, documents read                                                                                                                                                                                                                          | ms, bytes, runs, documents |
| rich-text and string-field keystroke beside 64 held rows: list reruns, documents read                                                                                                                                                                                                                            | runs, documents            |
