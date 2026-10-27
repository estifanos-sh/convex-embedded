# Laws

The normative specification of Convex Embedded's protocol, storage and runtime: what the code must
do, stated as laws the device (Rust, `crates/`) and the deployment (TypeScript,
`packages/embedded/src`) both hold. They are consequences of the Principles in the root
`AGENTS.md`. These pages are for the people and agents who change the code; the published
documentation is `docs/content`, and its `features/guarantees` page is the normative matrix users
read.

A law that cites another section by its quoted title, `("Fields")` or `("Retention and
recovery")`, names the page of that title below. A change that moves a behaviour a law states
updates the law in the same change; a law the code no longer holds is a bug in one of the two.
The laws are moving to `docs/spec`, by the Convex concept an app author knows, as typed rules a
citation in code names (`tsconfig.spec.json`); the table links each moved file where it now is.

| Section                                      | Holds                                                                                                     |
| -------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| [Lexicon](lexicon.md)                        | the naming contract: entity and storage verbs, receivers, getters, decoders                               |
| [Fields](fields.md)                          | collaborative fields as plain values, the write law per kind, the base `B`, model A (Merge, Head, Hosted) |
| [Conflicts](conflicts.md)                    | how the canonical order decides a merged value: keyed slots, positions, branches, placements, marks       |
| [Identity and lifecycle laws](identity.md)   | ids, writers, lineage, partitions and auth switches, row deletion, references, bounds, widths             |
| [Admission laws](admission.md)               | a record's verdict: writer, counter, clock, claim, receipts                                               |
| [App tables and the component](component.md) | what the component stores: heads, versions, pages, `rendered`, search copies, hosted reads                |
| [Search](search.md)                          | `withSearchIndex` on the device as Convex runs it, a searched text's hosted versions, and where they part |
| [Disclosure](disclosure.md)                  | fields built on first read, capabilities, manifests, `EMBEDDED_FIELD_PENDING`                             |
| [Read cost laws](read-cost.md)               | a read costs what it returns; no field cached                                                             |
| [Errors](errors.md)                          | typed codes, refusals, redaction, `ConvexError` data                                                      |
| [Settlement and durability](settlement.md)   | pushes, settlement, revisions and restore, `flush` and `close`, maintenance, power-cut laws               |
| [Commit timestamps](commit-timestamps.md)    | `commitTs` and `getSnapshotTs` on the device                                                              |
| [Function metadata](function-metadata.md)    | `ctx.meta` on the device                                                                                  |
| [Engine](engine.md)                          | the device's JavaScript engine against Convex's runtime: the gate, no WebAssembly                         |
| [Tabs](tabs.md)                              | one store per origin: leader, followers, channels, failover                                               |
| [Pagination](../spec/queries/pagination.md)  | paginated reads, pins, cursors, tiling, retained results                                                  |
| [Watches](../spec/queries/watches.md)        | what a watch or a call answers online and offline, own writes, refusals, publications                     |
| [Pages](../spec/sync/pages.md)               | how a device holds pages: transport, watch, `ack`, base, hold, release, order                             |
| [Feeds](../spec/fields/feeds.md)             | a page's disclosure of fields, feeds and snapshots, held fields                                           |
| [Files](files.md)                            | file storage on the device: store, upload, delete, hosted files                                           |
| [Offline shell](offline-shell.md)            | the service worker every web build emits                                                                  |
| [Retention and recovery](retention.md)       | the sequencer driver, versions, floors, pins, collection, reclaim                                         |
| [Identities](identities.md)                  | `runnerId`, `replicaId`, writer, `mutationId`                                                             |
| [Contracts](contracts.md)                    | the derived contract identities, the store's layout identity, and the frozen outbox                       |
| [Shape](shape.md)                            | the design system both languages hold (by example: the `code-patterns` and `rust-patterns` skills)        |
| [Size](size.md)                              | how shipped artifacts are built and kept small (by example: the `rust-patterns` skill)                    |
