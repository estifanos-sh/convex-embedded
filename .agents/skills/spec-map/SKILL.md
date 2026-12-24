---
name: spec-map
description: "The map of Convex Embedded's spec, one derivation graph, to the code. The principles (docs/spec/principles.yaml, the only spec file that may carry `from: []`) are its root rules, every spec rule derives from them, and some rules carry a `machine` that Lean checks; docs/engineering is how code is written, outside the graph. Use before changing, reviewing or explaining behaviour in packages/embedded/src or crates/, when a comment cites a rule (docs/spec/fields/merge.yaml, Head), when choosing an error code or refusal, or when deciding whether a change needs a rule updated."
---

# Spec map

The spec is one derivation graph. Its roots are the principles (`docs/spec/principles.yaml`, the
only file that may carry `from: []`, and not every principle: Explicit and Usage derive from
others); every other spec rule derives from them through its `from` (a `from: []` outside that file
is a gap to re-root or delete), and a rule that carries a `machine` is a state machine
Lean checks. `docs/engineering` is how code is written and sits outside
the graph.

The spec in `docs/spec` is what the device (Rust, `crates/`) and the deployment (TypeScript,
`packages/embedded/src`) both hold, by the Convex concept an app author knows (`queries/`,
`mutations/`, `fields/`, `search/`, `files/`, `sync/`, `storage/`, `runtime/`, `errors/`;
`docs/spec/index.md` maps them); `docs/engineering` holds how code is written (`shape.yaml`,
`size.yaml`, `lexicon.yaml`). Read the file the code you touch answers to, not all of them. Each file is
a title and its rules, each named by an id: in YAML (every file outside `storage/`, but `sync/reset.md`, and two inside it) a key holding its
`rule`, what it follows `from` (`principles.NoLoss`, `pages.Held`, `fields/log.Deferred`; `[]` only
in the principles) and the product checks that exercise it (`checked`); in Markdown (the rest) a `##` heading. A citation names a rule so a check holds it, and
stands in for any comment that would restate it (hover shows the rule): in TypeScript,
`import type { Held } from ".../docs/spec/sync/pages.yaml"` and `{@link Held}` in a `/** */` doc; in
Rust, `docs/spec/sync/pages.yaml, Held` on one comment line (both held by `vp run spec`); a rule
citing another, `(fields/log.yaml, Hold)`, and any other file's `docs/spec/<path>.yaml, Rule`, held
by `tools/citations.ts`. Renaming or deleting a rule fails every citation of it.

Rules:

- Read the governing rule before changing behaviour. If your change moves what a rule states,
  change the rule in the same change, verbatim where it still holds and tightened where it does
  not. A behaviour no rule states, on a path the spec covers, is a finding.
- The spec and `docs/engineering` only shrink for the same behaviour: rules that are special cases of one
  cause become the one rule that says why, and a rule the code does not follow, that no principle
  requires, is deleted, never kept for history. A falsity found is corrected or deleted in the
  change that finds it.
- The engine has two ports held to one output: a rule about fields, conflicts or ids binds
  `crates/sequence` and `packages/embedded/src/sequence` alike, and a change to one is a change to
  both (`node packages/embedded/bench/run.ts --race gates --rows parity` holds them).
- When the code and a rule disagree, neither is presumed right: find which one the Principles in
  `AGENTS.md` and Convex's own behaviour support, and fix the other.

## By code area

### Deployment: `packages/embedded/src/component/sequenced/` (the field log)

| Files                                                                                     | Rules                                                                                                      |
| ----------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------- |
| `log.ts`, `field.ts`, `author.ts`, `view.ts`, `compile.ts`                               | `docs/spec/fields/log.yaml`, `docs/spec/fields/sequencer.yaml`, `docs/spec/fields/merge.yaml`             |
| `fragment.ts`, `placed.ts`, `tree.ts`, `keys.ts`, `ids.ts`, `route.ts`, `cut.ts`         | `docs/spec/fields/log.yaml` (Paged, Intervals, Forced), `docs/spec/fields/conflicts.yaml`                 |
| `keyed.ts`, `lists.ts`                                                                    | `docs/spec/fields/log.yaml` (Keyed, Containers, Exact), `docs/spec/fields/kinds.yaml`                     |
| `replicas.ts`, `claim.ts`, `answers.ts`                                                   | `docs/spec/mutations/admission.yaml`                                                                      |
| `capabilities.ts`, `secret.ts`                                                            | `docs/spec/fields/disclosure.yaml`, `docs/spec/fields/feeds.yaml`                                         |
| `lineage.ts`, `ancestry.ts`                                                               | `docs/spec/fields/lineage.yaml`, `docs/spec/sync/reclaim.yaml`                                            |

### Deployment: `packages/embedded/src/component/` and `packages/embedded/src/server/`

- `component/pages.ts`, `model.ts`: `docs/spec/sync/pages.yaml` (Stateless, Watch),
  `docs/spec/fields/feeds.yaml` (manifests).
- `server/page.ts`, `pull.ts`, `query.ts`, `queried.ts`, `seek.ts`, `range.ts`, `position.ts`, `hosted.ts`:
  `docs/spec/queries/pagination.yaml`, `docs/spec/sync/pages.yaml`, `docs/spec/fields/disclosure.yaml`.
- `server/settle.ts`, `component/fields.ts`: `docs/spec/fields/log.yaml`, `docs/spec/fields/sequencer.yaml`.
- `server/push.ts`, `batch.ts`, `mutation.ts`, `replays.ts`, `run.ts`, `bases.ts`, `capture.ts`, `inserts.ts`,
  `ledger.ts` and `component/protocol.ts`: `docs/spec/mutations/replay.yaml`, `docs/spec/mutations/nested.yaml` (Seated), `docs/spec/mutations/admission.yaml`,
  `docs/spec/fields/base.yaml`.
- `server/writes.ts`, `reads.ts`, `kinds.ts`: `docs/spec/fields/log.yaml`, `docs/spec/fields/hosted.yaml`, `docs/spec/fields/disclosure.yaml`.
- `server/revision.ts`, `revisions.ts`, `restored.ts`, `component/rev.ts`, `revision.ts`:
  `docs/spec/mutations/revisions.yaml`.
- `server/lineage.ts`, `allocation.ts`, `numbers.ts`, `component/replicas.ts`:
  `docs/spec/fields/lineage.yaml`, `docs/spec/storage/ids.md`, `docs/spec/fields/ids.yaml` (owners),
  `docs/spec/runtime/limits/documents.yaml` (table numbers).
- `server/expression.ts`: `docs/engineering/shape.yaml` (Filter).
- `component/keyring.ts`, `keyrings.ts` and `src/keyrings/`: `docs/spec/sync/keys.yaml` (Appended,
  Retained).
- `component/uploads.ts`: `docs/spec/files/upload.yaml`; `component/meter.ts`, `server/bounds.ts`:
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
- `change.ts`: `docs/spec/mutations/settlement.yaml`, `docs/spec/fields/kinds.yaml`.
- `file.ts`, `upload.ts`, `upload-token.ts`: `docs/spec/files/storage.yaml`. `crates/kernel/src/schedule.rs`:
  `docs/spec/sync/auth/partitions.yaml` (Fenced).
- `lib/error.ts`, `lib/refusal.ts`: `docs/spec/errors/`. `lib/digest.ts`, `lib/domain.ts`: `docs/spec/sync/contracts.yaml`.
- `schema/define.ts`, `schema/field.ts`: `docs/spec/fields/kinds.yaml`, `docs/engineering/lexicon.yaml`.

### Hosts: `packages/embedded/src/browser/`, `worker/`, `node/`, `storage/`, `native/`, `bundler/`

- `browser/coordinator/`, `browser/runtime.ts`, `proxy.ts`, `worker/leader.ts`, `worker/port.ts`,
  `worker/identity.ts`: `docs/spec/runtime/tabs.yaml`; `docs/spec/sync/auth/claims.yaml` (tabs share one partition).
- `node/thread.ts`, `node/runner.ts`, `worker/runtime.ts`, `worker/remote.ts`:
  `docs/spec/runtime/thread.yaml`, `docs/spec/sync/replication.yaml`, `docs/spec/sync/status.yaml`.
- `browser/opfs.ts`, `browser/instance.ts`, `storage/loop.ts`, `storage/remote.ts`:
  `docs/spec/storage/maintenance.md`, `docs/spec/storage/end.md`, `docs/spec/storage/opfs.md`,
  `docs/spec/sync/frames.yaml`.
- `browser/shell.ts`, `bundler/shell.ts`: `docs/spec/runtime/shell.yaml`.
- `storage/blobs.ts`, `storage/file.ts`, `native/blobs.ts`, `native/urls.ts`: `docs/spec/files/reads.yaml`, `docs/spec/files/storage.yaml`.
- `storage/call.ts`, `native.ts`, `loop.ts`, `artifact.ts`, `port.ts`: `docs/spec/sync/contracts.yaml` (storage contract).
- `bundler/generated.ts`: `docs/spec/sync/pages.yaml` (Transport) and `docs/spec/mutations/replay.yaml` (Transport, Manifest: the generated `_embedded/` and
  `_embedded/transport/`, `server/transport.ts`, `server/transports.ts`, `server/module.ts`); `bundler/plugin.ts`,
  `unplugin.ts`, `metro.ts`: `docs/engineering/size.yaml`, `docs/spec/runtime/shell.yaml`.

### Engine ports: `crates/sequence/` and `packages/embedded/src/sequence/`

- `diff.rs` / `diff.ts`, `fits.rs` / `fits.ts`: `docs/spec/fields/kinds.yaml`;
  `docs/spec/runtime/limits/fields.yaml`.
- `chunk/` (plain kinds) and `fold/` (rich text, lists and trees of objects): `docs/spec/fields/conflicts.yaml`,
  `docs/spec/fields/merge.yaml`.
- `id.rs` / `id.ts`, `mint.rs` / `mint.ts`, `key.rs` / `key.ts`: `docs/spec/fields/ids.yaml`,
  `docs/spec/fields/kinds.yaml` (Diff: set member order).

### Device store and replication: `crates/storage/`, `crates/remote/`, `crates/lsm/`

- `crates/storage/src/fields/` (`kinds.rs`, `meta.rs`, `names.rs`, `renames.rs`) and `crates/storage/src/store/fields.rs`:
  `docs/spec/fields/base.yaml` (Device), `docs/spec/fields/log.yaml`, `docs/spec/storage/fields/cost.md` (the log, a resident
  fold, a reopen), `docs/spec/sync/reclaim.yaml` (reclaim).
- `crates/storage/src/store/search.rs`, `store/views/gate.rs`: `docs/spec/search/` (ranking, consistency, cost, text). `store/documents.rs`:
  `docs/spec/mutations/commit/timestamps.yaml`. `store/replica.rs`: `docs/spec/sync/reclaim.yaml`, `docs/spec/fields/ids.yaml`
  (Root). `store/revision.rs`:
  `docs/spec/mutations/revisions.yaml`. `store/remote.rs`, `store/result.rs`: `docs/spec/sync/pages.yaml`, `docs/spec/queries/pagination.yaml`, `docs/spec/sync/push.yaml`. `store/dirty.rs`, `store/id.rs`:
  `docs/spec/storage/ids.md`, `docs/spec/fields/lineage.yaml`. `store/file.rs`, `store/upload.rs`, `store/content.rs`,
  `crates/storage/src/arena.rs`, `chunks.rs`: `docs/spec/files/storage.yaml`. `store/records.rs`, `keyspace/`:
  `docs/spec/storage/layout.md`. `crates/storage/src/outbox.rs`: `docs/spec/storage/outbox.md`. `store/core.rs` (`job`): `docs/spec/storage/end.md` (Panic).
- `crates/storage/src/query/`: `docs/engineering/shape.yaml` (Filter), `docs/spec/search/rank.yaml`.
- `crates/remote/src/driver/dispatch.rs`, `settle.rs`, `backlog.rs` and `crates/remote/src/push.rs`: `docs/spec/sync/push.yaml`,
  `docs/spec/mutations/admission.yaml`, `docs/spec/sync/reclaim.yaml`. `rows.rs`, `scope.rs`, `subscription.rs` and `crates/remote/src/page.rs`:
  `docs/spec/sync/pages.yaml`. `feeds.rs`: `docs/spec/fields/log.yaml`,
  `docs/spec/fields/disclosure.yaml` (capabilities). `uploads.rs`, `downloads.rs`, `crates/remote/src/upload.rs`:
  `docs/spec/files/upload.yaml`, `docs/spec/files/hosted.yaml`. `session.rs`, `crates/remote/src/store.rs`: `docs/spec/sync/auth/` (sessions, the partition fence in `remote/src/store.rs`; `claims.rs`, the provider that holds the session),
  `docs/spec/sync/frames.yaml`.
- `crates/lsm/`: `docs/spec/storage/maintenance.md`, `segments.md`, `arenas.md`, `durability.md`.
- `crates/kernel/src/handlers.rs`, `dispatch.rs` and `handlers/`: `docs/spec/runtime/handlers.yaml`. In
  `handlers/`: `session.rs` (the port's operations), `query.rs`, `cursor.rs` and `tracker.rs`:
  `docs/spec/queries/watches.yaml`, `docs/spec/fields/disclosure.yaml`, `docs/spec/search/rank.yaml`, `docs/spec/storage/reads.md`; `meter.rs`, `nest.rs`:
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
| Why is a watch `undefined`, or a field `EMBEDDED_UNHELD`?  | `docs/spec/queries/watches.yaml`, `docs/spec/fields/disclosure.yaml` |
| When does a row, field or file leave the device?                  | `docs/spec/sync/pages.yaml` (Held), `docs/spec/files/hosted.yaml` |
| What happens to a refused write?                                  | `docs/spec/mutations/revisions.yaml`       |
| What survives a crash, a closed tab, a power cut?                 | `docs/spec/storage/durability.md`, `docs/spec/storage/end.md`, `docs/spec/runtime/tabs.yaml` |
| What may the deployment collect, and when?                        | `docs/spec/fields/log.yaml` (Dead, Collected) |
| Does this change rotate a contract?                               | `docs/spec/sync/contracts.yaml`, `docs/spec/sync/reset.md` |
| What may a device bundle, and how are artifacts built?            | `docs/engineering/size.yaml`              |
| How should this be named?                                         | `docs/engineering/lexicon.yaml`           |
