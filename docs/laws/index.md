# Laws

The normative specification of Convex Embedded's protocol, storage and runtime: what the code must
do, stated as laws the device (Rust, `crates/`) and the deployment (TypeScript,
`packages/embedded/src`) both hold. They are consequences of the Principles in the root
`AGENTS.md`. These pages are for the people and agents who change the code; the published
documentation is `docs/content`, and its `features/guarantees` page is the normative matrix users
read.

A law that cites another section by its quoted title, `("Lexicon")` or `("Size")`, names the page
of that title below. A change that moves a behaviour a law states
updates the law in the same change; a law the code no longer holds is a bug in one of the two.
The laws are moving to `docs/spec`, by the Convex concept an app author knows, as typed rules a
citation in code names (`tsconfig.spec.json`); the table links each moved file where it now is.

| Section                                                 | Holds                                                                                               |
| ------------------------------------------------------- | --------------------------------------------------------------------------------------------------- |
| [Lexicon](lexicon.md)                                   | the naming contract: entity and storage verbs, receivers, getters, decoders                         |
| [Kinds](../spec/fields/kinds.md)                        | collaborative kinds as plain values, the diff per kind, marks, commands (was `fields.md`)           |
| [Base](../spec/fields/base.md)                          | the base `B` a device write is diffed against, text, composites, manifests                          |
| [Merge](../spec/fields/merge.md)                        | model A: a record's resolution, Merged, Head, `none`, refusal                                       |
| [Hosted writes](../spec/fields/hosted.md)               | a hosted write to a field: identity, placement, counter, convergence                                |
| [Write cost](../spec/fields/cost.md)                    | what a field write costs: linear, immutable versions, fold cursors                                  |
| [Sequencer](../spec/fields/sequencer.md)                | the queue, the driver, batches, halving, refusal (was `retention.md`)                               |
| [Floor](../spec/fields/floor.md)                        | a field's version floor, passes and sweeps                                                          |
| [Drops](../spec/fields/drops.md)                        | drops, purges, reparenting, expiry                                                                  |
| [Detached](../spec/fields/detached.md)                  | a deleted row's fields: order, settlement, marks, lineage                                           |
| [Pins](../spec/fields/pins.md)                          | a replica's pins, their floors, release and what they hold                                          |
| [Conflicts](../spec/fields/conflicts.md)                | how the canonical order decides a merged value: keyed slots, positions, branches, placements, marks |
| [Ids](../spec/fields/ids.md)                            | ids and writers in a field, their widths (was "Identity and lifecycle laws", `identity.md`)         |
| [Lineage](../spec/fields/lineage.md)                    | `fieldRef` and a row's lineage id in collaborative values (was `identity.md`)                       |
| [Scope](../spec/fields/scope.md)                        | which field an entry or answer page writes (was `identity.md`, Field scope)                         |
| [Ids](../spec/storage/ids.md)                           | minted and hosted row ids, filing, settlement rewrites (was `identity.md`, References)              |
| [Delete](../spec/mutations/delete.md)                   | a deleted row's fields (was `identity.md`, Row deletion)                                            |
| [Auth](../spec/sync/auth)                               | partitions, a mid-session switch, admitting an identity, the session's claims (was `identity.md`)   |
| [Limits](../spec/runtime/limits)                        | field, document, transaction and local-function limits (was `identity.md`, Bounds)                  |
| [Admission](../spec/mutations/admission.md)             | a record's verdict: writer, counter, clock, claim, receipts (was "Admission laws")                  |
| [Handlers](../spec/runtime/handlers.md)                 | how the core runs device functions: the gate, the port, actions, budgets, watches                   |
| [Modules](../spec/runtime/modules.md)                   | when application modules evaluate: import phase, failed imports, top-level await                    |
| [Globals](../spec/runtime/globals.md)                   | no WebAssembly, eval or environment on a device; `Temporal`                                         |
| [Intl](../spec/runtime/intl.md)                         | ICU4C over Convex's data, loaded an item at a time                                                  |
| [Pack manifest](../spec/runtime/pack/manifest.md)       | a pack's manifest, sections and reads                                                               |
| [Pack signing](../spec/runtime/pack/signing.md)         | a pack's Ed25519 signature and the key the app carries                                              |
| [Pack placing](../spec/runtime/pack/placing.md)         | how the packer and each host place a pack's files                                                   |
| [Contracts](../spec/sync/contracts.md)                  | the derived contract identities, limits, domains, header, admit                                     |
| [Reset](../spec/sync/reset.md)                          | a `wire` rotation's reset of the component's state                                                  |
| [Hosted calls](../spec/sync/hosted.md)                  | the core's one session, hosted calls, `EMBEDDED_HOSTED_INDETERMINATE`                               |
| [Layout](../spec/storage/layout.md)                     | the store's layout identity, emptied on change                                                      |
| [Outbox](../spec/storage/outbox.md)                     | the frozen file of unsent writes: format, compaction, replay                                        |
| [Component tables](../spec/storage/component/tables.md) | what the component holds, and app tables do not                                                     |
| [Heads](../spec/storage/component/heads.md)             | a field's head row, tops and standing tracks                                                        |
| [Versions](../spec/storage/component/versions.md)       | immutable versions, pages, id index, logs, fold cursors                                             |
| [Trees](../spec/storage/component/trees.md)             | a non-text field's directory, inline containers, partial open                                       |
| [Records](../spec/storage/component/records.md)         | what a push writes and rereads; record release                                                      |
| [Rendered](../spec/storage/component/rendered.md)       | `rendered` copies, the rope, hosted reads of fields                                                 |
| [Searched](../spec/storage/component/searched.md)       | a searched text's copy in `embeddedSearch_<table>`                                                  |
| [Error codes](../spec/errors/codes.md)                  | typed codes, refusals, who is at fault                                                              |
| [Redaction](../spec/errors/redaction.md)                | what of an application error reaches a device; `ConvexError` data                                   |
| [Error names](../spec/errors/names.md)                  | `error.name`, `Failure` and `HostFailure` records                                                   |
| [Unsupported](../spec/errors/unsupported.md)            | the Convex surface a device refuses `EMBEDDED_UNSUPPORTED`                                          |
| [Settlement](../spec/mutations/settlement.md)           | a write's outcomes, events, dispositions, the outbox (was `settlement.md`)                          |
| [Replay](../spec/mutations/replay.md)                   | the deployment's replay of a pushed write: admit, run, truth, budget                                |
| [Online writes](../spec/mutations/online.md)            | a write while online: the deployment's run, barrier, offline                                        |
| [Optimistic](../spec/mutations/optimistic.md)           | `optimisticUpdate` on plain and device mutations                                                    |
| [Nested](../spec/mutations/nested.md)                   | nested calls: staged, joined, metered, rolled back                                                  |
| [Scheduler](../spec/mutations/scheduler.md)             | `ctx.scheduler` on the device: jobs, cancel, retention, deadline                                    |
| [Revisions](../spec/mutations/revisions.md)             | revisions, archives, savepoints, restore, history                                                   |
| [Push](../spec/sync/push.md)                            | pushes: author, batch, wait, stub, settle, lost                                                     |
| [Driver](../spec/sync/driver.md)                        | the replication driver's inputs, round trips, clocks, backoff                                       |
| [Replication](../spec/sync/replication.md)              | the replication session: start, pulls, restart, identity                                            |
| [Frames](../spec/sync/frames.md)                        | inbound frames: credit, window, timeout                                                             |
| [Status](../spec/sync/status.md)                        | the connection status cell and its states                                                           |
| [Reclaim](../spec/sync/reclaim.md)                      | a refused session's reclaim: rotate, move, aliases, pairs                                           |
| [Collection](../spec/sync/collection.md)                | what the deployment collects of pages, and on a reset                                               |
| [Close](../spec/storage/close.md)                       | `flush` and `close`: gate, target, steps                                                            |
| [End](../spec/storage/end.md)                           | a store's end by events: panic, unwind, trap                                                        |
| [Maintenance](../spec/storage/maintenance.md)           | the maintenance machine: debt, locks, backpressure, fence                                           |
| [Segments](../spec/storage/segments.md)                 | segment folds, tiers, the file pool, the memtable                                                   |
| [Arenas](../spec/storage/arenas.md)                     | sealing and cleaning the file arenas                                                                |
| [Durability](../spec/storage/durability.md)             | fences, barriers, atomicity, order, the leader                                                      |
| [Migration](../spec/storage/migration.md)               | installing a store of a new layout                                                                  |
| [OPFS](../spec/storage/opfs.md)                         | OPFS writes, termination and its waits                                                              |
| [Checkpoints](../spec/storage/fields/checkpoints.md)    | a field's checkpoints: lineage, steps, install, after-images                                        |
| [Thread](../spec/runtime/thread.md)                     | the Node and Bun client's worker thread                                                             |
| [Commit](../spec/mutations/commit)                      | `commitTs` and `getSnapshotTs` on the device (was `commit-timestamps.md`)                           |
| [Meta](../spec/runtime/meta.md)                         | `ctx.meta` on the device (was `function-metadata.md`)                                               |
| [Pagination](../spec/queries/pagination.md)             | paginated reads, pins, cursors, tiling, retained results                                            |
| [Watches](../spec/queries/watches.md)                   | what a watch or a call answers online and offline, own writes, refusals, publications               |
| [Pages](../spec/sync/pages.md)                          | how a device holds pages: transport, watch, `ack`, base, hold, release, order                       |
| [Feeds](../spec/fields/feeds.md)                        | a page's disclosure of fields, feeds and snapshots, held fields                                     |
| [Disclosure](../spec/fields/disclosure.md)              | fields built on first read, capabilities, manifests, `EMBEDDED_FIELD_PENDING`                       |
| [Search ranking](../spec/search/ranking.md)             | `withSearchIndex` on the device as Convex runs it: terms, matches, BM25, order                      |
| [Search consistency](../spec/search/consistency.md)     | one store state an answer; a mutation's search under the store's gate                               |
| [Search cost](../spec/search/cost.md)                   | what a search and a searched write read and write; the index's keys                                 |
| [Search text](../spec/search/text.md)                   | a searched collaborative text indexed on the device                                                 |
| [Search parity](../spec/search/parity.md)               | where a device search and the deployment's part                                                     |
| [Search versions](../spec/search/versions.md)           | a searched text's hosted versions, marks, settlement, adoption                                      |
| [Search handles](../spec/search/handles.md)             | the function handles that reach versions, and what a moved one refuses                              |
| [Hosted search](../spec/search/hosted.md)               | what a hosted search answers through versions, and where it parts                                   |
| [Field cost](../spec/storage/fields/cost.md)            | a field read costs what it returns; no field cached                                                 |
| [Field open](../spec/storage/fields/open.md)            | a field opens at its tops and reads where a walk steps                                              |
| [Field marks](../spec/storage/fields/marks.md)          | a rich text's mark view and starts                                                                  |
| [Field overlay](../spec/storage/fields/overlay.md)      | when an overlay and checkpoint are written again                                                    |
| [Store reads](../spec/storage/reads.md)                 | system table reads and read counts                                                                  |
| [Tabs](../spec/runtime/tabs.md)                         | one store per origin: leader, followers, channels, failover                                         |
| [Files](../spec/files/storage.md)                       | file storage on the device: store, ids, delete, upload URLs                                         |
| [File reads](../spec/files/reads.md)                    | `getUrl` and `get` from the bytes a device holds                                                    |
| [Uploads](../spec/files/upload.md)                      | a file's upload, its order before replays, its lane                                                 |
| [Transfers](../spec/files/transfer.md)                  | how a host moves a file's bytes in and out of the store                                             |
| [Hosted files](../spec/files/hosted.md)                 | files reaching a device through the rows that name them                                             |
| [Offline shell](../spec/runtime/shell.md)               | the service worker every web build emits                                                            |
| [Admission](../spec/mutations/admission.md)             | `runnerId`, `replicaId`, writer, `mutationId` (was `identities.md`; Internal, MutationId)           |
| [Shape](shape.md)                                       | the design system both languages hold (by example: the `code-patterns` and `rust-patterns` skills)  |
| [Size](size.md)                                         | how shipped artifacts are built and kept small (by example: the `rust-patterns` skill)              |
