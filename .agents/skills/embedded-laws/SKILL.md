---
name: embedded-laws
description: Which of Convex Embedded's spec files (docs/spec/**) and engineering rules (docs/engineering/*.yaml) govern which code, so the right rule is read before behaviour changes -- collaborative fields and the write law, conflicts and merge, ids and lifecycle, admission, the component's tables, search, disclosure, errors, settlement and durability, tabs, pages, files, retention and reclaim, contracts, shape, size and names -- mapped to packages/embedded/src (component/sequenced, server, runtime, browser, storage, sequence, schema, bundler, contract) and crates/ (sequence, storage, remote, lsm, value, binding, node, host). Use before changing, reviewing or explaining behaviour in packages/embedded/src or crates/, when a comment cites a rule (docs/spec/fields/merge.yaml, Head; docs/engineering/size.yaml, Blocks), when choosing an error code or refusal, or when deciding whether a change needs a rule updated.
---

# Embedded laws

The spec in `docs/spec` is what the device (Rust, `crates/`) and the deployment (TypeScript,
`packages/embedded/src`) both hold, by the Convex concept an app author knows (`queries/`,
`mutations/`, `fields/`, `search/`, `files/`, `sync/`, `storage/`, `runtime/`, `errors/`;
`docs/spec/index.md` maps them); `docs/engineering` holds the code's own rules (`shape.yaml`,
`size.yaml`, `lexicon.yaml`). Read the file the code you touch answers to, not all of them. Each file is
a title and its rules, each named by an id: in YAML (`sync/`, `fields/`, `principles.yaml`) a key holding its
`rule`, what it follows `from` (`principles.NoLoss`, `pages.Held`, `fields/base.Batched`; `[]` for
an axiom) and the product checks that exercise it (`checked`); in Markdown a `##` heading. A citation names a rule so a check holds it, and
stands in for any comment that would restate it (hover shows the rule): in TypeScript,
`import type { Held } from ".../docs/spec/sync/pages.yaml"` and `{@link Held}` in a `/** */` doc; in
Rust, `docs/spec/sync/pages.yaml, Held` on one comment line (both held by `vp run spec`); a rule
citing another, `(fields/base.yaml, Batched)`, and any other file's `docs/spec/<path>.yaml, Rule`, held
by `tools/citations.ts`. Renaming or deleting a rule fails every citation of it.

Rules:

- Read the governing rule before changing behaviour. If your change moves what a rule states,
  change the rule in the same change, verbatim where it still holds and tightened where it does
  not. A behaviour no rule states, on a path the spec covers, is a finding.
- The engine has two ports held to one output: a rule about fields, conflicts or ids binds
  `crates/sequence` and `packages/embedded/src/sequence` alike, and a change to one is a change to
  both (`node packages/embedded/bench/run.ts --race merge` holds them).
- When the code and a rule disagree, neither is presumed right: find which one the Principles in
  `AGENTS.md` and Convex's own behaviour support, and fix the other.

## By code area

### Deployment: `packages/embedded/src/component/sequenced/` (the sequencer)

| Files                                                                                                          | Law                                                                 |
| -------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------- |
| `compile.ts`, `base.ts`, `branch.ts`, `owns.ts`, `frame.ts`, `overlay.ts`, `composite.ts`, `kinds.ts`, `texts.ts`, `hosted.ts`, `writes.ts`, `reads.ts` | `docs/spec/fields/kinds.yaml`, `base.yaml`, `merge.yaml`, `hosted.yaml`, `cost.yaml` |
| `place.ts`, `batch.ts`, `driver.ts`, `log.ts`                                                                   | `docs/spec/fields/merge.yaml` (Merged, Unplaceable), `docs/spec/fields/sequencer.yaml` |
| `standing.ts`, `tracks.ts`                                                                                      | `docs/spec/fields/conflicts.yaml` (Branches, Expiry), `docs/spec/fields/drops.yaml` |
| `drops.ts`, `sweeps.ts`, `detached.ts`, `floors.ts`, `pins.ts`, `release.ts`, `snapshots.ts`, `held.ts`, `folds.ts`, `retention.ts`, `named.ts`, `ancestry.ts` | `docs/spec/fields/floor.yaml`, `drops.yaml`, `pins.yaml`, `detached.yaml`, `docs/spec/sync/reclaim.yaml` (`ancestry.ts`); `docs/spec/mutations/delete.yaml` for `detached.ts`; `docs/spec/fields/feeds.yaml` (Snapshot) for `snapshots.ts`, `held.ts` |
| `head.ts`, `fields.ts`, `tops.ts`, `segments.ts`, `ids.ts`, `descent.ts`, `reach.ts`, `rendered.ts`, `rope.ts`, `search.ts`, `lineage.ts`, `store.ts`, `bytes.ts` | `docs/spec/storage/component/`; `docs/spec/search/versions.yaml` for `search.ts`; `docs/spec/fields/lineage.yaml` for `lineage.ts` |
| `replicas.ts`, `claim.ts`, `answers.ts`, `owns.ts`                                                              | `docs/spec/mutations/admission.yaml`                                  |
| `capabilities.ts`, `secret.ts`                                                                                  | `docs/spec/fields/disclosure.yaml`, `docs/spec/fields/feeds.yaml` |

### Deployment: `packages/embedded/src/component/` and `packages/embedded/src/server/`

- `component/pages.ts`, `eras.ts`, `model.ts`: `docs/spec/sync/pages.yaml` (Stateless, Watch),
  `docs/spec/sync/reset.md` (eras), `docs/spec/fields/feeds.yaml` (manifests).
- `server/page.ts`, `pull.ts`, `query.ts`, `seek.ts`, `range.ts`, `position.ts`, `hosted.ts`:
  `docs/spec/queries/pagination.yaml`, `docs/spec/sync/pages.yaml`, `docs/spec/fields/disclosure.yaml`.
- `server/push.ts`, `batch.ts`, `mutation.ts`, `run.ts`, `bases.ts`, `capture.ts`, `inserts.ts`,
  `ledger.ts`, `component/protocol.ts` and `component/joins.ts` (joins): `docs/spec/mutations/replay.yaml`, `docs/spec/mutations/nested.yaml` (joins), `docs/spec/mutations/admission.yaml`,
  `docs/spec/fields/base.yaml`.
- `server/writes.ts`, `reads.ts`, `kinds.ts`, `heads.ts`: `docs/spec/fields/base.yaml`, `docs/spec/fields/hosted.yaml`, `docs/spec/fields/disclosure.yaml`.
- `server/revision.ts`, `revisions.ts`, `restored.ts`, `component/rev.ts`, `revision.ts`:
  `docs/spec/mutations/revisions.yaml`.
- `server/lineage.ts`, `identities.ts`, `allocation.ts`, `numbers.ts`, `component/replicas.ts`:
  `docs/spec/fields/lineage.yaml`, `docs/spec/storage/ids.md`, `docs/spec/fields/ids.yaml` (owners),
  `docs/spec/runtime/limits/documents.yaml` (table numbers).
- `server/search.ts`: `docs/spec/search/versions.yaml`, `docs/spec/search/handles.yaml`, `docs/spec/search/hosted.yaml`, `docs/spec/storage/component/searched.md`.
- `server/expression.ts`: `docs/engineering/shape.yaml` (Filter).
- `component/uploads.ts`: `docs/spec/files/upload.yaml`; `component/meter.ts`, `bounds.ts`:
  `docs/spec/runtime/limits/`, `docs/spec/errors/codes.yaml`.
- `server/device/`, `server/replicated.ts`: `docs/engineering/size.yaml` (Device), `docs/engineering/lexicon.yaml`.

### Client: `packages/embedded/src/client/`, `schema/`, `lib/`

- `scan.ts`, `schema/disclosure.ts`: `docs/spec/fields/disclosure.yaml`, `docs/spec/storage/fields/cost.md`, `docs/spec/search/consistency.yaml` (a search's
  chunks).
- `lib/limit.ts`, `lib/size.ts`, `lib/limits.ts`: `docs/spec/runtime/limits/`.
- `core-runner.ts`, `described.ts`, `answers.ts`: `docs/spec/runtime/handlers.yaml`, the host's shell over the
  core's runs.
- `client.ts`, `connection.ts`, `runner.ts`: `docs/spec/sync/auth/` (partitions, switch,
  admit), `docs/spec/storage/close.md`, `docs/spec/sync/status.yaml`.
- `watch.ts` (the host's delivery of the core's answers), `lib/answer.ts`, `lib/cursor.ts`:
  `docs/spec/queries/watches.yaml`, `docs/spec/queries/pagination.yaml`.
- `tick.ts`, `change.ts`: `docs/spec/mutations/settlement.yaml`, `docs/spec/fields/kinds.yaml`.
- `file.ts`, `upload.ts`, `upload-token.ts`: `docs/spec/files/storage.yaml`. `crates/kernel/src/schedule.rs`:
  `docs/spec/sync/auth/partitions.yaml` (Fenced).
- `lib/error.ts`, `lib/refusal.ts`: `docs/spec/errors/`. `lib/digest.ts`, `lib/domain.ts`: `docs/spec/sync/contracts.yaml`.
- `schema/define.ts`, `schema/field.ts`: `docs/spec/fields/kinds.yaml`, `docs/engineering/lexicon.yaml`.

### Hosts: `packages/embedded/src/browser/`, `worker/`, `node/`, `storage/`, `native/`, `bundler/`

- `browser/coordinator/`, `browser/runtime.ts`, `proxy.ts`, `worker/leader.ts`, `worker/port.ts`,
  `worker/identity.ts`: `docs/spec/runtime/tabs.yaml`; `docs/spec/sync/auth/claims.yaml` (tabs share one partition).
- `node/thread.ts`, `node/runner.ts`, `worker/runtime.ts`, `worker/remote.ts`:
  `docs/spec/runtime/thread.yaml`, `docs/spec/sync/replication.yaml`, `docs/spec/sync/status.yaml`.
- `browser/opfs.ts`, `instance.ts`, `storage/loop.ts`, `remote.ts`:
  `docs/spec/storage/maintenance.md`, `docs/spec/storage/end.md`, `docs/spec/storage/opfs.md`,
  `docs/spec/sync/frames.yaml`.
- `browser/shell.ts`, `bundler/shell.ts`: `docs/spec/runtime/shell.yaml`.
- `storage/blobs.ts`, `storage/file.ts`, `native/blobs.ts`, `native/urls.ts`: `docs/spec/files/reads.yaml`, `docs/spec/files/storage.yaml`.
- `storage/call.ts`, `native.ts`, `loop.ts`, `artifact.ts`, `binding.ts`: `docs/spec/sync/contracts.yaml` (storage contract).
- `bundler/generated.ts`: `docs/spec/sync/pages.yaml` (Transport) and `docs/spec/mutations/replay.yaml` (Transport, Manifest: the generated `_embedded/` and
  `_embedded/transport/`, `server/transport.ts`, `server/module.ts`); `server/versions.ts`: `docs/spec/search/versions.yaml`,
  `docs/spec/storage/component/searched.md` (the versions `convex/embedded.ts` exports); `bundler/plugin.ts`,
  `unplugin.ts`, `metro.ts`: `docs/engineering/size.yaml`, `docs/spec/runtime/shell.yaml`.

### Engine ports: `crates/sequence/` and `packages/embedded/src/sequence/`

- `diff.rs` / `diff.ts`, `fits.rs` / `fits.ts`, `logged.rs` / `logged.ts`: `docs/spec/fields/kinds.yaml`;
  `docs/spec/runtime/limits/fields.yaml`.
- `v2/` (`integrate`, `order`, `view`, `marks`, `run`, `frame`, `field`, `keyed`, `list`, `text`):
  `docs/spec/fields/conflicts.yaml`, `docs/spec/fields/merge.yaml`.
- `v2/collect`, `v2/aliases`: `docs/spec/fields/drops.yaml`, `docs/spec/sync/reclaim.yaml` (Aliases).
- `id.rs` / `id.ts`, `v2/mint`, `key.rs` / `key.ts`: `docs/spec/fields/ids.yaml`,
  `docs/spec/fields/kinds.yaml` (Diff: set member order).

### Device store and replication: `crates/storage/`, `crates/remote/`, `crates/lsm/`

- `crates/storage/src/fields/` (`paged.rs`, `steps.rs`, `composite.rs`, `writes.rs`, `held.rs`):
  `docs/spec/fields/base.yaml` (Device), `docs/spec/storage/fields/`, `docs/spec/storage/fields/checkpoints.md`, `docs/spec/fields/pins.yaml`, `docs/spec/sync/reclaim.yaml` (checkpoints,
  steps, pins, reclaim).
- `crates/storage/src/store/search.rs`, `views/gate.rs`: `docs/spec/search/` (ranking, consistency, cost, text). `documents.rs`:
  `docs/spec/mutations/commit/timestamps.yaml`. `replica.rs`: `docs/spec/sync/reclaim.yaml`, `docs/spec/fields/ids.yaml`
  (Root). `revision.rs`:
  `docs/spec/mutations/revisions.yaml`. `remote.rs`, `result.rs`: `docs/spec/sync/pages.yaml`, `docs/spec/queries/pagination.yaml`, `docs/spec/sync/push.yaml`. `dirty.rs`, `id.rs`:
  `docs/spec/storage/ids.md`, `docs/spec/fields/lineage.yaml`. `file.rs`, `upload.rs`, `content.rs`,
  `crates/storage/src/arena.rs`, `chunks.rs`: `docs/spec/files/storage.yaml`. `records.rs`, `keyspace/`:
  `docs/spec/storage/layout.md`. `crates/storage/src/outbox.rs`: `docs/spec/storage/outbox.md`. `core.rs` (`job`): `docs/spec/storage/end.md` (Panic).
- `crates/storage/src/query/`: `docs/engineering/shape.yaml` (Filter), `docs/spec/search/ranking.yaml`.
- `crates/remote/src/driver/dispatch.rs`, `settle.rs`, `backlog.rs` and `crates/remote/src/push.rs`: `docs/spec/sync/push.yaml`,
  `docs/spec/mutations/admission.yaml`, `docs/spec/sync/reclaim.yaml`. `rows.rs`, `scope.rs`, `subscription.rs` and `crates/remote/src/page.rs`:
  `docs/spec/sync/pages.yaml`. `feeds.rs`, `crates/remote/src/feed.rs`, `snapshot.rs`: `docs/spec/fields/feeds.yaml`,
  `docs/spec/fields/disclosure.yaml` (capabilities). `uploads.rs`, `downloads.rs`, `crates/remote/src/upload.rs`:
  `docs/spec/files/upload.yaml`, `docs/spec/files/hosted.yaml`. `session.rs`, `crates/remote/src/store.rs`: `docs/spec/sync/auth/` (sessions, the partition fence in `remote/src/store.rs`; `claims.rs`, the provider that holds the session),
  `docs/spec/sync/frames.yaml`.
- `crates/lsm/`: `docs/spec/storage/maintenance.md`, `segments.md`, `arenas.md`, `durability.md`.
- `crates/kernel/src/handlers.rs`, `dispatch.rs` and `handlers/`: `docs/spec/runtime/handlers.yaml`. In
  `handlers/`: `session.rs` (the port's operations), `query.rs`, `cursor.rs` and `tracker.rs`:
  `docs/spec/queries/watches.yaml`, `docs/spec/fields/disclosure.yaml`, `docs/spec/search/ranking.yaml`, `docs/spec/storage/reads.md`; `meter.rs`, `nest.rs`:
  `docs/spec/runtime/limits/`, `docs/spec/runtime/meta.yaml`; `ids.rs`: `docs/spec/storage/ids.md`. `crates/kernel/src/calls.rs`, `schedule.rs`,
  `watches.rs`: `docs/spec/sync/auth/partitions.yaml` (the partition fence), `docs/spec/mutations/online.yaml`, `docs/spec/mutations/scheduler.yaml`. `watches/` (`hosted.rs`,
  `scope.rs`, `retained.rs`: a watch's hosted subscription, the scope, the retained result read
  back): `docs/spec/queries/watches.yaml`. `fan.rs`, `edits.rs` and `outbox.rs` (the subscribers a watch is shared
  among, the edits its publications carry, their order before settlements): `docs/spec/queries/watches.yaml` (Fan,
  Publish). `hosted.rs` (the deployment's actions on the session): `docs/spec/sync/hosted.yaml`.

### Shared foundations and builds

- `crates/value/` (codec, `Value`, `digest.rs`, `limits.rs`, `domain.rs`), `crates/binding/`,
  `packages/embedded/src/contract/`, `tools/contract/`, `tools/generate.ts`: `docs/spec/sync/contracts.yaml`;
  `docs/spec/runtime/limits/` (for `limits`).
- `crates/node/`, `crates/host/`: `docs/spec/storage/end.md` (store jobs and panics), `docs/spec/files/reads.yaml` (Android
  heap), `docs/spec/sync/contracts.yaml` (`host`).
- `Cargo.toml` profiles, `tools/build.ts`: `docs/engineering/size.yaml`.
- `crates/runtime/`, `crates/icu/`, `crates/pack/`, `packages/embedded/src/runtime/`,
  `src/bundler/device.ts`, `src/bundler/packer.ts`, `packages/embedded/bench/compat/`, `tools/icu.ts`: `docs/spec/runtime/`.
- `packages/embedded/bench/`: `bench/SPEC.md` names the rule each product check holds; the
  checks' doc comments cite it.

## By question

| Question                                                          | Read                                     |
| ----------------------------------------------------------------- | ---------------------------------------- |
| What does a write to a collaborative field author?                | `docs/spec/fields/kinds.yaml`              |
| Why did a record merge, Head, or settle `none`?                   | `docs/spec/fields/merge.yaml`, `docs/spec/mutations/admission.yaml` |
| What does a concurrent edit render as?                            | `docs/spec/fields/conflicts.yaml`          |
| Which error code or refusal do I return?                          | `docs/spec/errors/`, `docs/spec/runtime/limits/` |
| Why is a watch `undefined`, or a field `EMBEDDED_FIELD_PENDING`?  | `docs/spec/queries/watches.yaml`, `docs/spec/fields/disclosure.yaml` |
| When does a row, field or file leave the device?                  | `docs/spec/sync/pages.yaml` (Held), `docs/spec/files/hosted.yaml`, `docs/spec/fields/floor.yaml` |
| What happens to a refused write?                                  | `docs/spec/mutations/revisions.yaml`       |
| What survives a crash, a closed tab, a power cut?                 | `docs/spec/storage/durability.md`, `docs/spec/storage/end.md`, `docs/spec/runtime/tabs.yaml` |
| What may the deployment collect, and when?                        | `docs/spec/fields/floor.yaml`, `docs/spec/fields/pins.yaml` |
| Does this change rotate a contract?                               | `docs/spec/sync/contracts.yaml`, `docs/spec/sync/reset.md` |
| What may a device bundle, and how are artifacts built?            | `docs/engineering/size.yaml`              |
| How should this be named?                                         | `docs/engineering/lexicon.yaml`           |
