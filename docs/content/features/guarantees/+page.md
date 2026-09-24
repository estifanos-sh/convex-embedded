---
title: Guarantees
description: What an acknowledged write means for commit, sync, remote settlement, and recovery, per fault class and field kind.
---

# Guarantees

This page is normative. A guarantee is listed only when a named test proves it. Each
unsupported outcome is named explicitly. A CAS publication, a converged replica, or a green local
suite is not evidence of zero loss.

## Lifecycle of an acknowledged write

A mutation, and the field groups its push envelope carries, move through one lifecycle.
`storage::Disposition` (`crates/storage/src/types/mutation.rs`) decodes that lifecycle from the
durable rows. `store.mutation().disposition(id)` reads it after any restart.

| State       | Durable facts                                                 | Meaning after restart                                                                                             |
| ----------- | ------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `Absent`    | no mutation record, no push envelope                          | Either never acknowledged (acceptance is memory-only) or reclaimed after the deployment reported progress past it |
| `Failed`    | record `failed` with its error                                | The handler failed. Nothing it wrote committed. The id can never commit.                                          |
| `Queued`    | record `committed` and push envelope at the same `commit_seq` | Committed locally, not yet settled. The driver replays the same envelope bytes under `replay_id`.                 |
| `Committed` | record `committed`, no envelope                               | Committed locally and no longer queued: either settled by the deployment or never replicated.                     |

The edges are: accept (memory only), commit (one transaction holds the rows, the record, the field
groups, and the envelope), replay rotation, settlement (applied or rejected), failure, and
reclamation. If an envelope disagrees with its record, the read fails as an incompatible store
(`EMBEDDED_STORAGE`) instead of guessing.

## Per-call contract

| Call                              | Commit                                                                   | Sync                                      | Remote                                                | Recovery after a kill                                                            |
| --------------------------------- | ------------------------------------------------------------------------ | ----------------------------------------- | ----------------------------------------------------- | -------------------------------------------------------------------------------- |
| mutation resolves                 | rows, record, field groups, and envelope in one transaction              | queued; there is no sync fence on resolve | not yet settled                                       | `Queued` with byte-identical envelope, or `Committed`                            |
| mutation rejects locally          | nothing                                                                  | nothing                                   | nothing                                               | `Failed`, or `Absent` if the kill came before the failure was recorded           |
| `field.author` resolves           | one group, same transaction as its envelope                              | queued                                    | not yet settled                                       | as for the mutation that carries it                                              |
| `transaction.commit`              | every staged group plus the row writes, all or none                      | queued                                    | settles as one                                        | nothing staged survives a reopen before commit; a committed transaction survives |
| `flush`                           | fences local durability only                                             | none                                      | none                                                  | every write acknowledged before `flush` resolved survives a kill                 |
| `close`                           | idempotent and terminal for the handle                                   | none                                      | none                                                  | same as `flush`                                                                  |
| `settled` applied                 | durable append; envelope deleted with the settlement's effects           | done                                      | authoritative                                         | `Committed`                                                                      |
| `settled` `EMBEDDED_INADMISSIBLE` | refusal with its typed `refusal`; envelope deleted                       | done                                      | the field refused the append                          | `Committed` at mutation level, and the group is `Rejected`                       |
| `settled` `EMBEDDED_REJECTED`     | application domain decision; lost rows re-rooted to an archived revision | done                                      | refused by the application                            | `Committed` at mutation level, plus the archived revision                        |
| `EMBEDDED_COMMIT_INDETERMINATE`   | unknown until reopen                                                     | fenced                                    | page attempt marker decides `Applied` or `NotApplied` | the runtime reopens; the attempt resolves before any pull or replay continues    |

## Matrix by field kind and event

Legend: **T** = tested (the test is named). **N** = newly tested in this change. **U** =
unsupported or untested. The claim is not made.

| Event                                       | cell | count | set | map | sequence | text | tree | Proof                                                                                                                                                         |
| ------------------------------------------- | ---- | ----- | --- | --- | -------- | ---- | ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| clean close and reopen keeps accepted bytes | T    | T     | T   | T   | T        | T    | T    | `tests/storage/native.ts` "native doc fields retain every dynamic container through one publication and reopen"                                               |
| OPFS reopen keeps field bytes               | U    | U     | U   | T   | U        | T    | U    | `tests/browser/paged-field.ts` "1 MiB and bounded-group 4 MiB text survive a fresh OPFS reopen"; `tests/browser/field-author.ts`                              |
| process kill at a lifecycle edge (rows)     | —    | —     | —   | —   | —        | —    | —    | **N** `crates/storage/tests/disposition.rs::every_lifecycle_edge_survives_a_kill_with_its_acknowledged_disposition`; `native_crash.rs` (file-operation kills) |
| process kill with a pending field group     | U    | U     | U   | U   | U        | U    | U    | no kill test authors a merge group                                                                                                                            |
| offline authoring, later join               | U    | U     | U   | T   | U        | T    | U    | `tests/browser/demo.ts` "queues offline edits and lands them on reconnect" (doc body only)                                                                    |
| checkpoint replay is atomic                 | U    | T     | T   | T   | U        | T    | U    | `crates/storage/src/field/state.rs::conflicting_group_id_checkpoint_is_rejected_without_admitting_its_prefix`; `crates/merge/tests/checkpoint_candidate.rs`   |
| hosted fold keeps the group set             | T    | T     | T   | T   | T        | T    | T    | `tests/unit/fields.ts` "merge fold" (kind-agnostic bytes); `protocol/merge/maintenance/checkpoint-causal-context.json`                                        |
| device-side compaction of field history     | U    | U     | U   | U   | U        | U    | U    | the device never folds, by design                                                                                                                             |
| restore to an admitted savepoint            | U    | U     | U   | T   | U        | T    | U    | `tests/unit/merge/restore-authority.ts`; `tests/runtime/embedded.ts` "revision restore replaces the opaque merge head atomically"                             |
| epoch change withholds foreign groups       | T    | T     | T   | T   | T        | T    | T    | `protocol/merge/cases/group/foreign-epoch-withheld.json` via `crates/merge/tests/engine.rs::a_foreign_epoch_group_contributes_nothing`                        |
| conflicts converge                          | T    | T     | T   | T   | T        | T    | T    | `protocol/merge/cases/{cell,count,set,map,sequence,text,tree}` via `crates/merge/tests/engine_differential.rs` and `tests/unit/merge/merge.ts`                |
| inadmissible group lands nothing            | U    | U     | U   | T   | U        | T    | U    | `tests/storage/transact.ts` "one store commit whose second field is inadmissible lands neither field nor the row"                                             |
| rejected group state after a restart        | U    | U     | U   | U   | U        | U    | U    | no test                                                                                                                                                       |
| inert operations visible and non-blocking   | T    | T     | T   | T   | T        | T    | T    | `protocol/merge/inert/*` via `crates/storage/src/field/project.rs::rust_renders_every_inert_case_like_the_component`                                          |
| tree cycle keeps a real placement           | —    | —     | —   | —   | —        | —    | T    | `crates/merge/tests/materialized_read.rs::every_registered_tree_cycle_keeps_a_real_selected_placement`                                                        |
| historical and superseded anchors resolve   | —    | —     | —   | —   | T        | T    | —    | `crates/merge/tests/text_fork.rs`; `tests/storage/native.ts` "a move anchors on a placement its element has since left, on both engines"                      |
| inert, anchor, or cycle state across reopen | U    | U     | U   | U   | U        | U    | U    | only `tests/unit/merge/inert.ts` "…survives a checkpoint"                                                                                                     |
| actor id and group counter across restart   | U    | U     | U   | U   | U        | U    | U    | no test; a failed plan spends no counter (`tests/storage/native.ts`)                                                                                          |

## Rows, outbox, identity, and journal

| Guarantee                                                                                                          | Proof                                                                                                                                               |
| ------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| A kill after accept and before commit leaves `Absent`. The same id then commits once.                              | **N** `disposition.rs` edge `Accept`                                                                                                                |
| A kill after commit leaves `Queued`, with the row present and the envelope byte-identical.                         | **N** `disposition.rs` edge `Commit`                                                                                                                |
| A kill after replay rotation leaves `Queued` under the rotated `replay_id`.                                        | **N** `disposition.rs` edge `Rotate`                                                                                                                |
| A kill after an applied or rejected settlement leaves `Committed` with nothing to replay.                          | **N** `disposition.rs` edges `Apply` and `Reject`                                                                                                   |
| A kill after failure leaves `Failed`, and the id never commits.                                                    | **N** `disposition.rs` edge `Fail`                                                                                                                  |
| Reclamation never passes the newest commit or a dirty row. After reclamation the id is `Absent` and the row stays. | **N** `disposition.rs` edge `Reclaim`; `crates/storage/tests/ledger.rs`                                                                             |
| The replica identity persists before any write is acknowledged.                                                    | **N** `disposition.rs` (every edge)                                                                                                                 |
| A commit sequence is never reissued across reopen.                                                                 | `crates/storage/tests/ledger.rs::a_reopened_store_never_reissues_a_commit_sequence`                                                                 |
| A page receipt commits atomically with its effects. A reopened driver resolves an attempt before it pulls.         | `crates/storage/tests/membership.rs`; `crates/remote/src/driver/tests.rs::a_reopened_driver_resolves_an_absent_page_and_fences_replay_until_repull` |
| An indeterminate page commit reopens the same store and keeps local work.                                          | `tests/runtime/client.ts` "reopens the same native store after an indeterminate page commit and resumes"                                            |
| Fenced writes survive OPFS worker termination.                                                                     | `tests/browser/runtime.ts` "keeps every fenced write when its OPFS worker is terminated mid-write"                                                  |

## Explicit non-guarantees

- **Settlement outcome per mutation.** `Committed` does not record whether the deployment applied
  or rejected the write. A retry of a rejected mutation id before reclamation returns the cached
  local result (`runtime/mutation.ts`). The rejection is durable only per effect: an archived
  revision for a lost row, or a `Rejected` group.
- **Idempotency after reclamation.** Once the deployment reports progress past a mutation, its
  record is reclaimed. A later call with the same id runs again.
- **Acceptance.** An accepted call that has not committed is not durable. The caller was never
  acknowledged, and a kill forgets it.
- **Kill with merge state.** No test kills the process with a pending field group, an accepted but
  unpulled group, or writer state in flight. Clean close and reopen is tested for all kinds.
- **Offline join, restore, and rejected-state recovery** are proved only for the kinds marked T
  above.
- **Fresh-store receipt comparison.** A fresh store has no receipt. It re-pulls from zero, and
  nothing compares against a prior store's receipts.
