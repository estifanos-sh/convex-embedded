# Spec

The spec exists so that Embedded feels intuitive once you know its principles: a few patterns that
follow from them, applied the same way everywhere. The test of a rule is whether a developer who
knows Convex and the eight principles could predict it. A rule that would surprise them is changed,
or names the principle that forces it. The spec is edited here, in this directory, and nowhere else.

What Convex Embedded's device (Rust, `crates/`) and deployment (TypeScript, `packages/embedded/src`)
must do, by the Convex concept an app author knows: a consequence of the Principles
(`principles.yaml`, summarized in the root `AGENTS.md`), for the people and agents who change
the code. Each
file is a title and its rules, each named by an id. A YAML file (every file below but the Markdown
ones of `storage/` and `sync/reset.md`, and `docs/engineering`) opens with a comment that is its
title, and each top-level key is a rule holding its `rule` (one or two sentences), what it follows
`from` (rules of the same file by id, others as `<path>.Rule`, principles as `principles.<Name>`;
`[]` only in the principles), and optionally the gate rows that exercise it (`checked`) and the outside
techniques it is built on (`source`: each `{ name, what, url }`); a rule is kept only if
code cites it, a gate row exercises it, or it states a consequence a reader could miss. A Markdown file is a `#`
title and `##` rules whose headings are ids. Code cites a rule (`docs/spec/sync/pages.yaml, Held`,
or a TypeScript `import type` of it) and `vp run spec` fails a citation of a rule the file does not
hold; a rule cites another as `(fields/log.yaml, Hold)`, which `tools/citations.ts` checks. A
change that moves a behaviour a rule states changes the rule in the same change. Users read
`docs/content`, whose `features/guarantees` page is the normative matrix. How the code is written
and built (shape, size, names) is `docs/engineering`. The sections below map every spec file.

**[principles.yaml](principles.yaml)**

The eight Principles every design question is decided by; every rule below follows from them or from other rules.

**[patterns.yaml](patterns.yaml)**

The nine patterns that, with the principles, give most of the rules that follow: where a thing lives, why it is on a device, what ends it, who decides, what a read tells apart, how a write settles, what waits, what a fault ends and what can be read.

**[queries](queries)**

What a query, a watch and a paginated read answer online and offline.

| File                                               | What it states                                               |
| -------------------------------------------------- | ------------------------------------------------------------ |
| [queries/watches.yaml](queries/watches.yaml)       | what a watched query or a query call answers                 |
| [queries/pagination.yaml](queries/pagination.yaml) | how a paginated query's pages are watched, pinned and joined |

**[mutations](mutations)**

A write's run, admission, replay, settlement, revisions, nested calls, `ctx.scheduler`, `optimisticUpdate`, deletes and `commitTs`.

| File                                                                 | What it states                                                                  |
| -------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| [mutations/admission.yaml](mutations/admission.yaml)                 | what the deployment admits of a replica's records, and what each verdict writes |
| [mutations/replay.yaml](mutations/replay.yaml)                       | how the deployment runs a device's push, its record's mutation once             |
| [mutations/settlement.yaml](mutations/settlement.yaml)               | how a mutation's outcome is decided, kept, reported and ordered                 |
| [mutations/revisions.yaml](mutations/revisions.yaml)                 | a refused write is never lost; it is recovered through revisions                |
| [mutations/online.yaml](mutations/online.yaml)                       | a mutation whose device run throws while the device is online                   |
| [mutations/nested.yaml](mutations/nested.yaml)                       | `ctx.runMutation` inside a replicated mutation, as Convex's subtransaction      |
| [mutations/optimistic.yaml](mutations/optimistic.yaml)               | `optimisticUpdate` and `useMutation`'s `withOptimisticUpdate`                   |
| [mutations/scheduler.yaml](mutations/scheduler.yaml)                 | `ctx.scheduler` in a replicated mutation, and how long a finished job is kept   |
| [mutations/delete.yaml](mutations/delete.yaml)                       | what deleting a row does to its collaborative fields                            |
| [mutations/commit/timestamps.yaml](mutations/commit/timestamps.yaml) | `db.vars.commitTs` and `ctx.meta.getSnapshotTs()` on the device                 |

**[fields](fields)**

Collaborative fields: kinds, the base a write diffs against, merge, conflicts, ids, disclosure and collection.

| File                                             | What it states                                                                           |
| ------------------------------------------------ | ---------------------------------------------------------------------------------------- |
| [fields/kinds.yaml](fields/kinds.yaml)           | what a write authors per kind: the write law                                             |
| [fields/base.yaml](fields/base.yaml)             | `B`, the field as the mutation found it, which a write is diffed against                 |
| [fields/merge.yaml](fields/merge.yaml)           | how the deployment's run of a record decides what it writes                              |
| [fields/conflicts.yaml](fields/conflicts.yaml)   | a read returns the merged value alone, never concurrent writes                           |
| [fields/log.yaml](fields/log.yaml)               | a collaborative field's state in the component, its row, and what its device holds of it |
| [fields/ids.yaml](fields/ids.yaml)               | ids are opaque and scoped to one field                                                   |
| [fields/lineage.yaml](fields/lineage.yaml)       | a row's lineage id, minted offline or hosted                                             |
| [fields/floor.yaml](fields/floor.yaml)           | what a kept version holds                                                                |
| [fields/held.yaml](fields/held.yaml)             | how a device keeps a held field's view, its pending records and their rows               |
| [fields/hosted.yaml](fields/hosted.yaml)         | a mutation no device ran writing a collaborative field                                   |
| [fields/disclosure.yaml](fields/disclosure.yaml) | what a run's reads of fields disclose, and how a device holds it                         |
| [fields/cost.yaml](fields/cost.yaml)             | what a write of a collaborative field costs                                              |
| [fields/sealed.yaml](fields/sealed.yaml)         | a field only its audience's devices read, held elsewhere as an envelope                  |

**[search](search)**

`withSearchIndex` and `ctx.vectorSearch` on the device: ranking, consistency, cost, searched texts and their hosted search.

| File                                               | What it states                                                          |
| -------------------------------------------------- | ----------------------------------------------------------------------- |
| [search/rank.yaml](search/rank.yaml)               | every `searchIndex` answered with Convex's algorithm over the rows held |
| [search/text.yaml](search/text.yaml)               | how a device indexes a searched collaborative text                      |
| [search/vector.yaml](search/vector.yaml)           | every `vectorIndex` answered with Convex's surface and its exact top-k  |
| [search/consistency.yaml](search/consistency.yaml) | how a search answers one store state, in a query and a mutation         |
| [search/parity.yaml](search/parity.yaml)           | the same rows and queries answer alike on device and deployment         |
| [search/cost.yaml](search/cost.yaml)               | what a device search and a searched write read and write                |

**[files](files)**

`ctx.storage` on the device: storing, reading, uploads, transfers and hosted files.

| File                                     | What it states                                                          |
| ---------------------------------------- | ----------------------------------------------------------------------- |
| [files/storage.yaml](files/storage.yaml) | Convex's file storage on a device, offline included                     |
| [files/reads.yaml](files/reads.yaml)     | how `getUrl`, `get` and `getMetadata` answer from the bytes held        |
| [files/upload.yaml](files/upload.yaml)   | how a device's file reaches the deployment, and how replays wait for it |
| [files/hosted.yaml](files/hosted.yaml)   | how a file made elsewhere reaches a device, and when it leaves          |

**[sync](sync)**

Replication: pages held, pushes, the driver, frames, status, auth, contracts, reset, reclaim, sealing and collection.

| File                                                   | What it states                                                             |
| ------------------------------------------------------ | -------------------------------------------------------------------------- |
| [sync/replication.yaml](sync/replication.yaml)         | the core supervises replication; a host performs its effects               |
| [sync/driver.yaml](sync/driver.yaml)                   | replication as a state machine its host advances, and its waits and clocks |
| [sync/remote.yaml](sync/remote.yaml)                   | the driver's session, rows and ops over the core's one Convex session      |
| [sync/link.yaml](sync/link.yaml)                       | the remote crate's protocol, sync client and peer links                    |
| [sync/frames.yaml](sync/frames.yaml)                   | inbound frames, bounded by the driver taking them                          |
| [sync/pages.yaml](sync/pages.yaml)                     | how a device holds, updates and releases its queries' pages                |
| [sync/push.yaml](sync/push.yaml)                       | how a device authors its records and sends them                            |
| [sync/hosted.yaml](sync/hosted.yaml)                   | how calls of deployment functions travel, and when one is indeterminate    |
| [sync/status.yaml](sync/status.yaml)                   | the client's connection status                                             |
| [sync/peers.yaml](sync/peers.yaml)                     | how devices sharing a session place one another's writes                   |
| [sync/relay.yaml](sync/relay.yaml)                     | the relay server an operator runs, and who it admits                       |
| [sync/drift.yaml](sync/drift.yaml)                     | the deployment's state changed outside the replicated functions            |
| [sync/reclaim.yaml](sync/reclaim.yaml)                 | a replica restored from an older copy of its store                         |
| [sync/retention.yaml](sync/retention.yaml)             | what the component and the device keep, and the event that deletes each    |
| [sync/contracts.yaml](sync/contracts.yaml)             | a contract identity guards one boundary between things built apart         |
| [sync/reset.md](sync/reset.md)                         | a `wire` rotation resets the deployment's state; what survives it          |
| [sync/upgrade.yaml](sync/upgrade.yaml)                 | how two builds that differ meet, by lane, with nothing lost                |
| [sync/keys.yaml](sync/keys.yaml)                       | who holds the keys a sealed field opens with                               |
| [sync/seal.yaml](sync/seal.yaml)                       | the cryptography of end-to-end sealing                                     |
| [sync/sealer.yaml](sync/sealer.yaml)                   | the core's keyrings, keys and sealing of sealed fields                     |
| [sync/auth/claims.yaml](sync/auth/claims.yaml)         | which provider the one session authenticates for                           |
| [sync/auth/partitions.yaml](sync/auth/partitions.yaml) | one partition per identity, and the fence that keeps calls apart           |
| [sync/auth/switch.yaml](sync/auth/switch.yaml)         | a mid-session auth change, authenticated in place                          |

**[storage](storage)**

The device's store and the component's tables: layout, durability, maintenance, the outbox, closing and ending.

| File                                                           | What it states                                                              |
| -------------------------------------------------------------- | --------------------------------------------------------------------------- |
| [storage/lifecycle.yaml](storage/lifecycle.yaml)               | the phases a store and its handles pass through, from open to ended         |
| [storage/owner.yaml](storage/owner.yaml)                       | one open of a store's path at a time, across processes                      |
| [storage/layout.md](storage/layout.md)                         | a store's physical layout is no contract                                    |
| [storage/durability.md](storage/durability.md)                 | what a power cut keeps, and the fences that hold it                         |
| [storage/close.md](storage/close.md)                           | `flush` and `close`, the calls that fence durability and end it             |
| [storage/end.md](storage/end.md)                               | how a store instance ends under the core, and what follows                  |
| [storage/lsm.yaml](storage/lsm.yaml)                           | the log-structured engine, its formats, reads and fold and merge steps      |
| [storage/segments.md](storage/segments.md)                     | what the engine merges, the files it holds, and how reads see it            |
| [storage/maintenance.md](storage/maintenance.md)               | folding the log and merging segments, counted and never timed               |
| [storage/reads.md](storage/reads.md)                           | store reads outside a collaborative field                                   |
| [storage/ids.md](storage/ids.md)                               | a device has one id system, Convex's                                        |
| [storage/cipher.md](storage/cipher.md)                         | how the store's bytes are sealed at rest                                    |
| [storage/arenas.md](storage/arenas.md)                         | cleaning the file arenas, where a file's bytes lie outside the engine       |
| [storage/opfs.md](storage/opfs.md)                             | a browser store's durability and hold on its files                          |
| [storage/migration.md](storage/migration.md)                   | a schema change migrates the store in the core, alike on every host         |
| [storage/outbox.md](storage/outbox.md)                         | the writes a store has not sent, kept in a frozen format                    |
| [storage/stage.yaml](storage/stage.yaml)                       | mutations a browser page has no answer to, held in `localStorage`           |
| [storage/fields/cost.md](storage/fields/cost.md)               | a collaborative field is read whole, at the cost of the value returned      |
| [storage/component/tables.md](storage/component/tables.md)     | an app row holds its declared fields; protocol state lives in the component |
| [storage/component/trees.md](storage/component/trees.md)       | how the engine stores and opens a field of any kind but text                |
| [storage/component/rendered.md](storage/component/rendered.md) | a collaborative value as its rendered copy holds it                         |

**[runtime](runtime)**

How device functions run: handlers, modules, globals, `Intl`, `ctx.meta`, limits, packs, tabs, threads, the shell and cold code.

| File                                                                 | What it states                                                               |
| -------------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| [runtime/handlers.yaml](runtime/handlers.yaml)                       | how the core runs an application's functions in its own engine               |
| [runtime/modules.yaml](runtime/modules.yaml)                         | when an application's modules evaluate on a device                           |
| [runtime/shim.yaml](runtime/shim.yaml)                               | the JavaScript the engine runs around an application's handlers              |
| [runtime/globals.yaml](runtime/globals.yaml)                         | where a device's globals depart from Convex's, and `Temporal`                |
| [runtime/intl.yaml](runtime/intl.yaml)                               | `Intl` on the device                                                         |
| [runtime/icu.yaml](runtime/icu.yaml)                                 | how `Intl` calls ICU4C over Convex's data                                    |
| [runtime/meta.yaml](runtime/meta.yaml)                               | `ctx.meta` on the device                                                     |
| [runtime/local.yaml](runtime/local.yaml)                             | the device-only `local.*` functions                                          |
| [runtime/schema.yaml](runtime/schema.yaml)                           | how an application declares its tables once for device and deployment        |
| [runtime/value.yaml](runtime/value.yaml)                             | the one encoding of a Convex value every side writes and reads               |
| [runtime/engine.yaml](runtime/engine.yaml)                           | QuickJS-ng as the device's engine, its pack compiler and natives             |
| [runtime/kernel.yaml](runtime/kernel.yaml)                           | the device's core, owned by one thread and advanced by its host's turns      |
| [runtime/dispatch.yaml](runtime/dispatch.yaml)                       | how the core's handlers answer, meter and track a run's calls                |
| [runtime/calls.yaml](runtime/calls.yaml)                             | the call table every host speaks to the core                                 |
| [runtime/port.yaml](runtime/port.yaml)                               | the package's JavaScript side of the call table and its turn loop            |
| [runtime/code.yaml](runtime/code.yaml)                               | the browser engine's own code, held as its sessions run it                   |
| [runtime/client.yaml](runtime/client.yaml)                           | the package's client, its worker runtime and its devtools panel              |
| [runtime/entries.yaml](runtime/entries.yaml)                         | the package's root entry modules and the bundler's virtual module types      |
| [runtime/bundler.yaml](runtime/bundler.yaml)                         | how the build turns an application into modules and a device pack            |
| [runtime/browser.yaml](runtime/browser.yaml)                         | how a page and its worker run a store in a browser                           |
| [runtime/tabs.yaml](runtime/tabs.yaml)                               | the tabs of one origin share one store                                       |
| [runtime/shell.yaml](runtime/shell.yaml)                             | the service worker every web build emits                                     |
| [runtime/addon.yaml](runtime/addon.yaml)                             | the core as the Node and Bun addon and as the browser module                 |
| [runtime/node.yaml](runtime/node.yaml)                               | the Node and Bun client and its worker's host                                |
| [runtime/bun.yaml](runtime/bun.yaml)                                 | the Bun client, its worker thread and how it loads the addon                 |
| [runtime/thread.yaml](runtime/thread.yaml)                           | a Node or Bun client's worker thread                                         |
| [runtime/host.yaml](runtime/host.yaml)                               | the native host loop of every iOS and Android store, and its C and JNI ABIs  |
| [runtime/native.yaml](runtime/native.yaml)                           | the React Native module, a C++ TurboModule over the host library             |
| [runtime/hermes.yaml](runtime/hermes.yaml)                           | the React Native client's JavaScript host on Hermes                          |
| [runtime/swift.yaml](runtime/swift.yaml)                             | the iOS library over the core, in the convex-swift shape                     |
| [runtime/kotlin.yaml](runtime/kotlin.yaml)                           | the Android library over the core, in the convex-mobile shape                |
| [runtime/limits/documents.yaml](runtime/limits/documents.yaml)       | a row is one Convex document under Convex's limits                           |
| [runtime/limits/transactions.yaml](runtime/limits/transactions.yaml) | Convex's transaction and execution limits on a replicated run                |
| [runtime/limits/local.yaml](runtime/limits/local.yaml)               | the limits a local function's run is held to                                 |
| [runtime/limits/fields.yaml](runtime/limits/fields.yaml)             | the bounds of a collaborative value, a record, its log row and a feed answer |
| [runtime/pack/manifest.yaml](runtime/pack/manifest.yaml)             | a device's immutable bytes are its pack, rooted at its manifest              |
| [runtime/pack/dat.yaml](runtime/pack/dat.yaml)                       | the one container format of a pack's sections                                |
| [runtime/pack/place.yaml](runtime/pack/place.yaml)                   | how a build writes a pack and each host places it                            |
| [runtime/pack/signature.yaml](runtime/pack/signature.yaml)           | a manifest's optional Ed25519 signature by the developer                     |

**[errors](errors)**

Typed codes, refusals, redaction, error names and the Convex surface a device refuses.

| File                                               | What it states                                                    |
| -------------------------------------------------- | ----------------------------------------------------------------- |
| [errors/codes.yaml](errors/codes.yaml)             | every error a caller sees is typed, branched on by code           |
| [errors/names.yaml](errors/names.yaml)             | an error's `name`, and how a failure crosses the core's wire      |
| [errors/redaction.yaml](errors/redaction.yaml)     | what of an application's error the deployment lets reach a device |
| [errors/unsupported.yaml](errors/unsupported.yaml) | what of Convex's surface a device refuses `EMBEDDED_UNSUPPORTED`  |
