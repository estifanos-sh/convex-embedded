---
name: embedded-laws
description: Which of Convex Embedded's normative laws (docs/laws/*.md) govern which code, so the right law is read before behaviour changes -- collaborative fields and the write law, conflicts and merge, ids and lifecycle, admission, the component's tables, search, disclosure, errors, settlement and durability, tabs, pages, files, retention and reclaim, contracts, shape and size -- mapped to packages/embedded/src (component/sequenced, server, runtime, browser, storage, sequence, schema, bundler, contract) and crates/ (sequence, storage, remote, lsm, value, binding, node, host). Use before changing, reviewing or explaining behaviour in packages/embedded/src or crates/, when a comment cites a law ("Fields", "Retention and recovery") or a spec rule, when choosing an error code or refusal, or when deciding whether a change needs a law updated.
---

# Embedded laws

The laws in `docs/laws/` are the specification the device (Rust, `crates/`) and the deployment
(TypeScript, `packages/embedded/src`) both hold; `docs/laws/index.md` indexes them. They are long:
read the file the code you touch answers to, not all of them. A law that cites another section by
its quoted title (`("Fields")`) names the file of that title in the index; a comment in the code
that cites `docs/laws/<file>.md` (or a bullet in it, such as `settlement.md, Archive`) names the law
that code implements.

The laws are moving to `docs/spec` (`queries/`, `mutations/`, `fields/`, `sync/`, `storage/`,
`runtime/`, ...), each file a title and `##` rules whose headings are ids. A citation names a rule
so `vp run spec` holds it, and stands in for any comment that would restate it (hover shows the
rule): in TypeScript, `import type { Held } from ".../docs/spec/sync/pages.md"` and `{@link Held}`
in a `/** */` doc; in Rust, `docs/spec/sync/pages.md, Held` on one comment line. Renaming or
deleting a rule fails every citation of it.

Rules:

- Read the governing law before changing behaviour. If your change moves what a law states, change
  the law in the same change, verbatim where it still holds and tightened where it does not. A
  behaviour no law states, on a path a law covers, is a finding.
- The engine has two ports held to one output: a law about fields, conflicts or ids binds
  `crates/sequence` and `packages/embedded/src/sequence` alike, and a change to one is a change to
  both (`node packages/embedded/bench/run.ts --race merge` holds them).
- When the code and a law disagree, neither is presumed right: find which one the Principles in
  `AGENTS.md` and Convex's own behaviour support, and fix the other.

## By code area

### Deployment: `packages/embedded/src/component/sequenced/` (the sequencer)

| Files                                                                                                          | Law                                                                 |
| -------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| `compile.ts`, `base.ts`, `branch.ts`, `owns.ts`, `frame.ts`, `overlay.ts`, `composite.ts`, `kinds.ts`, `texts.ts`, `hosted.ts`, `writes.ts`, `reads.ts` | `fields.md` (write law, the base `B`, Merge, Head, Hosted)          |
| `place.ts`, `batch.ts`, `driver.ts`, `log.ts`                                                                   | `fields.md` (Merge, Refusal), `retention.md` (the driver, batches)   |
| `standing.ts`, `tracks.ts`                                                                                      | `docs/spec/fields/conflicts.md` (Branches, Expiry), `retention.md` (expiry) |
| `drops.ts`, `sweeps.ts`, `detached.ts`, `floors.ts`, `pins.ts`, `release.ts`, `snapshots.ts`, `held.ts`, `folds.ts`, `retention.ts`, `named.ts`, `ancestry.ts` | `retention.md`; `docs/spec/mutations/delete.md` for `detached.ts`; `docs/spec/fields/feeds.md` (Snapshot) for `snapshots.ts`, `held.ts` |
| `head.ts`, `fields.ts`, `tops.ts`, `segments.ts`, `ids.ts`, `descent.ts`, `reach.ts`, `rendered.ts`, `rope.ts`, `search.ts`, `lineage.ts`, `store.ts`, `bytes.ts` | `docs/spec/storage/component/`; `docs/spec/search/versions.md` for `search.ts`; `docs/spec/fields/lineage.md` for `lineage.ts` |
| `replicas.ts`, `claim.ts`, `answers.ts`, `owns.ts`                                                              | `docs/spec/mutations/admission.md`                                  |
| `capabilities.ts`, `secret.ts`                                                                                  | `docs/spec/fields/disclosure.md`, `docs/spec/fields/feeds.md` |

### Deployment: `packages/embedded/src/component/` and `packages/embedded/src/server/`

- `component/pages.ts`, `grants.ts`, `collection.ts`,
  `model.ts`: `docs/spec/sync/pages.md` (held pages, members), `docs/spec/fields/feeds.md` (manifests).
- `server/page.ts`, `pull.ts`, `query.ts`, `seek.ts`, `range.ts`, `position.ts`, `hosted.ts`:
  `docs/spec/queries/pagination.md`, `docs/spec/sync/pages.md`, `docs/spec/fields/disclosure.md`.
- `server/push.ts`, `batch.ts`, `mutation.ts`, `run.ts`, `bases.ts`, `capture.ts`, `inserts.ts`,
  `ledger.ts`, `component/protocol.ts` and `component/joins.ts` (joins): `settlement.md` (pushes, settlement, inserts, nested calls), `docs/spec/mutations/admission.md`,
  `fields.md`.
- `server/writes.ts`, `reads.ts`, `kinds.ts`, `heads.ts`: `fields.md`, `docs/spec/fields/disclosure.md`.
- `server/revision.ts`, `revisions.ts`, `restored.ts`, `component/rev.ts`, `revision.ts`:
  `settlement.md` (the revision laws: Archive, One id, Restore, Retention).
- `server/lineage.ts`, `identities.ts`, `allocation.ts`, `numbers.ts`, `component/replicas.ts`:
  `docs/spec/fields/lineage.md`, `docs/spec/storage/ids.md`, `docs/spec/fields/ids.md` (owners),
  `docs/spec/runtime/limits/documents.md` (table numbers).
- `server/search.ts`: `docs/spec/search/versions.md`, `docs/spec/search/handles.md`, `docs/spec/search/hosted.md`, `docs/spec/storage/component/searched.md`.
- `server/expression.ts`: `shape.md` (`.filter`, two hosts and no third).
- `component/uploads.ts`: `docs/spec/files/upload.md`; `component/meter.ts`, `bounds.ts`:
  `docs/spec/runtime/limits/`, `docs/spec/errors/codes.md`.
- `server/device/`, `server/replicated.ts`: `size.md` (what a device bundles), `lexicon.md`.

### Client: `packages/embedded/src/client/`, `schema/`, `lib/`

- `scan.ts`, `schema/disclosure.ts`: `docs/spec/fields/disclosure.md`, `docs/spec/storage/fields/cost.md`, `docs/spec/search/consistency.md` (a search's
  chunks).
- `lib/limit.ts`, `lib/size.ts`, `lib/limits.ts`: `docs/spec/runtime/limits/`.
- `core-runner.ts`, `described.ts`, `answers.ts`: `docs/spec/runtime/handlers.md`, the host's shell over the
  core's runs.
- `client.ts`, `connection.ts`, `runner.ts`: `docs/spec/sync/auth/` (partitions, switch,
  admit), `settlement.md` (`flush`, `close`, connection status).
- `watch.ts` (the host's delivery of the core's answers), `lib/answer.ts`, `lib/cursor.ts`:
  `docs/spec/queries/watches.md`, `docs/spec/queries/pagination.md`.
- `tick.ts`, `change.ts`: `settlement.md`, `fields.md`.
- `file.ts`, `upload.ts`, `upload-token.ts`: `docs/spec/files/storage.md`. `crates/kernel/src/schedule.rs`:
  `docs/spec/sync/auth/partitions.md` (Jobs).
- `lib/error.ts`, `lib/refusal.ts`: `docs/spec/errors/`. `lib/digest.ts`, `lib/domain.ts`: `docs/spec/sync/contracts.md`.
- `schema/define.ts`, `schema/field.ts`: `fields.md` (kinds), `lexicon.md`.

### Hosts: `packages/embedded/src/browser/`, `worker/`, `node/`, `storage/`, `native/`, `bundler/`

- `browser/coordinator/`, `browser/runtime.ts`, `proxy.ts`, `worker/leader.ts`, `worker/port.ts`,
  `worker/identity.ts`: `docs/spec/runtime/tabs.md`; `docs/spec/sync/auth/claims.md` (tabs share one partition).
- `node/thread.ts`, `node/runner.ts`, `worker/runtime.ts`, `worker/remote.ts`: `settlement.md`
  (the Node and Bun worker thread, the worker's replication session).
- `browser/opfs.ts`, `instance.ts`, `storage/loop.ts`, `remote.ts`: `settlement.md` (maintenance
  pacing, store ends by events, OPFS durability, inbound frames).
- `browser/shell.ts`, `bundler/shell.ts`: `docs/spec/runtime/shell.md`.
- `storage/blobs.ts`, `storage/file.ts`, `native/blobs.ts`, `native/urls.ts`: `docs/spec/files/reads.md`, `docs/spec/files/transfer.md`.
- `storage/call.ts`, `native.ts`, `loop.ts`, `artifact.ts`, `binding.ts`: `docs/spec/sync/contracts.md` (storage contract),
  `shape.md` (the binding port).
- `bundler/generated.ts`: `docs/spec/sync/pages.md` (Transport) and `settlement.md` (the generated `embeddedTransport/` and
  `_embedded/`, `server/transport.ts`, `server/module.ts`); `server/versions.ts`: `docs/spec/search/versions.md`,
  `docs/spec/storage/component/searched.md` (the versions `convex/embedded.ts` exports); `bundler/plugin.ts`,
  `unplugin.ts`, `metro.ts`: `size.md`, `docs/spec/runtime/shell.md`.

### Engine ports: `crates/sequence/` and `packages/embedded/src/sequence/`

- `diff.rs` / `diff.ts`, `fits.rs` / `fits.ts`, `logged.rs` / `logged.ts`: `fields.md`;
  `docs/spec/runtime/limits/fields.md`.
- `v2/` (`integrate`, `order`, `view`, `marks`, `run`, `frame`, `field`, `keyed`, `list`, `text`):
  `docs/spec/fields/conflicts.md`, `fields.md`.
- `v2/collect`, `v2/aliases`: `retention.md` (drops, purges, reclaim aliases).
- `id.rs` / `id.ts`, `v2/mint`, `key.rs` / `key.ts`: `docs/spec/fields/ids.md`,
  `fields.md` (set member order).

### Device store and replication: `crates/storage/`, `crates/remote/`, `crates/lsm/`

- `crates/storage/src/fields/` (`paged.rs`, `steps.rs`, `composite.rs`, `writes.rs`, `held.rs`):
  `fields.md` (the device's base and overlay), `docs/spec/storage/fields/`, `retention.md` (checkpoints,
  steps, pins, reclaim).
- `crates/storage/src/store/search.rs`, `views/gate.rs`: `docs/spec/search/` (ranking, consistency, cost, text). `documents.rs`:
  `docs/spec/mutations/commit/timestamps.md`. `replica.rs`: `retention.md` (reclaim), `docs/spec/fields/ids.md`
  (Root). `revision.rs`:
  `settlement.md`. `remote.rs`, `result.rs`: `docs/spec/sync/pages.md`, `docs/spec/queries/pagination.md`, `settlement.md`. `dirty.rs`, `id.rs`:
  `docs/spec/storage/ids.md`, `docs/spec/fields/lineage.md`. `file.rs`, `upload.rs`, `content.rs`,
  `crates/storage/src/arena.rs`, `chunks.rs`: `docs/spec/files/storage.md`. `records.rs`, `keyspace/`:
  `docs/spec/storage/layout.md`. `crates/storage/src/outbox.rs`: `docs/spec/storage/outbox.md`. `core.rs` (`job`): `settlement.md` (panics end a store).
- `crates/storage/src/query/`: `shape.md` (`.filter`), `docs/spec/search/ranking.md`.
- `crates/remote/src/driver/dispatch.rs`, `settle.rs`, `backlog.rs` and `crates/remote/src/push.rs`: `settlement.md`,
  `docs/spec/mutations/admission.md`, `retention.md` (reclaim). `rows.rs`, `scope.rs`, `subscription.rs` and `crates/remote/src/page.rs`:
  `docs/spec/sync/pages.md`. `feeds.rs`, `crates/remote/src/feed.rs`, `snapshot.rs`: `docs/spec/fields/feeds.md`,
  `docs/spec/fields/disclosure.md` (capabilities). `uploads.rs`, `downloads.rs`, `crates/remote/src/upload.rs`:
  `docs/spec/files/upload.md`, `docs/spec/files/hosted.md`. `session.rs`, `crates/remote/src/store.rs`: `docs/spec/sync/auth/` (sessions, the partition fence in `remote/src/store.rs`; `claims.rs`, the provider that holds the session),
  `settlement.md` (inbound frames).
- `crates/lsm/`: `settlement.md` (maintenance, Fence, Atomicity, Order, the file pool).
- `crates/kernel/src/handlers.rs`, `dispatch.rs` and `handlers/`: `docs/spec/runtime/handlers.md`. In
  `handlers/`: `session.rs` (the port's operations), `query.rs`, `cursor.rs` and `tracker.rs`:
  `docs/spec/queries/watches.md`, `docs/spec/fields/disclosure.md`, `docs/spec/search/ranking.md`, `docs/spec/storage/reads.md`; `meter.rs`, `nest.rs`:
  `docs/spec/runtime/limits/`, `docs/spec/runtime/meta.md`; `ids.rs`: `docs/spec/storage/ids.md`. `crates/kernel/src/calls.rs`, `schedule.rs`,
  `watches.rs`: `docs/spec/sync/auth/partitions.md` (the partition fence), `settlement.md`. `watches/` (`hosted.rs`,
  `scope.rs`, `retained.rs`: a watch's hosted subscription, the scope, the retained result read
  back): `docs/spec/queries/watches.md`. `fan.rs`, `edits.rs` and `outbox.rs` (the subscribers a watch is shared
  among, the edits its publications carry, their order before settlements): `docs/spec/queries/watches.md` (Fan,
  Edits, Publish). `hosted.rs` (the deployment's actions on the session): `docs/spec/sync/hosted.md`.

### Shared foundations and builds

- `crates/value/` (codec, `Value`, `digest.rs`, `limits.rs`, `domain.rs`), `crates/binding/`,
  `packages/embedded/src/contract/`, `tools/contract/`, `tools/generate.ts`: `docs/spec/sync/contracts.md`;
  `docs/spec/runtime/limits/` (for `limits`).
- `crates/node/`, `crates/host/`: `settlement.md` (store jobs and panics), `docs/spec/files/reads.md` (Android
  heap), `docs/spec/sync/contracts.md` (`host`).
- `Cargo.toml` profiles, `tools/build.ts`: `size.md`.
- `crates/runtime/`, `crates/icu/`, `crates/pack/`, `packages/embedded/src/runtime/`,
  `src/bundler/device.ts`, `src/bundler/packer.ts`, `packages/embedded/bench/compat/`, `tools/icu.ts`: `docs/spec/runtime/`.
- `packages/embedded/bench/`: `bench/SPEC.md` names the law each product check holds; the
  checks' doc comments cite it.

## By question

| Question                                                          | Read                                     |
| ----------------------------------------------------------------- | ---------------------------------------- |
| What does a write to a collaborative field author?                | `fields.md`                              |
| Why did a record merge, Head, or settle `none`?                   | `fields.md`, `docs/spec/mutations/admission.md` |
| What does a concurrent edit render as?                            | `docs/spec/fields/conflicts.md`          |
| Which error code or refusal do I return?                          | `docs/spec/errors/`, `docs/spec/runtime/limits/` |
| Why is a watch `undefined`, or a field `EMBEDDED_FIELD_PENDING`?  | `docs/spec/queries/watches.md`, `docs/spec/fields/disclosure.md` |
| When does a row, field or file leave the device?                  | `docs/spec/sync/pages.md` (Held), `docs/spec/files/hosted.md`, `retention.md` |
| What happens to a refused write?                                  | `settlement.md` (the revision laws)      |
| What survives a crash, a closed tab, a power cut?                 | `settlement.md`, `docs/spec/runtime/tabs.md` |
| What may the deployment collect, and when?                        | `retention.md`                           |
| Does this change rotate a contract?                               | `docs/spec/sync/contracts.md`, `docs/spec/sync/reset.md` |
| What may a device bundle, and how are artifacts built?            | `size.md`                                |
| How should this be named?                                         | `lexicon.md`, `docs/spec/mutations/admission.md` (Internal) |
