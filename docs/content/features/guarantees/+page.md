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
| `Committed` | record `committed`, no envelope                               | Committed locally and no longer queued: applied by the deployment, or never replicated.                           |
| `Rejected`  | record `rejected` with its closed code                        | Committed locally, then settled without being applied. A same-id retry fails with that code.                      |

The edges are: accept (memory only), commit (one transaction holds the rows, the record, the field
groups, and the envelope), replay rotation, applied settlement, rejecting settlement, failure, and
reclamation. A rejecting settlement records its closed code (`EMBEDDED_CONFLICT`,
`EMBEDDED_REJECTED`, `EMBEDDED_DIVERGENCE`, or `EMBEDDED_INADMISSIBLE`; never application text) in the
same transaction that re-roots the lost rows and marks the field groups `Rejected`. A same-id retry
then fails with `ConvexEmbeddedMutationRejectedError` carrying that code. If an envelope disagrees with its record, the read fails as an incompatible store
(`EMBEDDED_STORAGE`) instead of guessing.

## Per-call contract

| Call                              | Commit                                                                                                    | Sync                                      | Remote                                                | Recovery after a kill                                                                                              |
| --------------------------------- | --------------------------------------------------------------------------------------------------------- | ----------------------------------------- | ----------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------ |
| mutation resolves                 | rows, record, field groups, and envelope in one transaction                                               | queued; there is no sync fence on resolve | not yet settled                                       | `Queued` with byte-identical envelope, or `Committed`                                                              |
| mutation rejects locally          | nothing                                                                                                   | nothing                                   | nothing                                               | `Failed`, or `Absent` if the kill came before the failure was recorded                                             |
| `field.author` resolves           | one group, same transaction as its envelope                                                               | queued                                    | not yet settled                                       | as for the mutation that carries it                                                                                |
| `transaction.commit`              | every staged group plus the row writes, all or none                                                       | queued                                    | settles as one                                        | nothing staged survives a reopen before commit; a committed transaction survives                                   |
| `flush`                           | fences local durability only                                                                              | none                                      | none                                                  | every write acknowledged before `flush` resolved survives a kill                                                   |
| `close`                           | idempotent and terminal; fences every deferred commit and runs the shutdown checkpoint before it resolves | fenced                                    | none                                                  | every acknowledged write survives; a failed sync or checkpoint rejects `close` with its error (`EMBEDDED_STORAGE`) |
| `settled` applied                 | durable append; envelope deleted with the settlement's effects                                            | done                                      | authoritative                                         | `Committed`                                                                                                        |
| `settled` `EMBEDDED_INADMISSIBLE` | refusal with its typed `refusal`; envelope deleted                                                        | done                                      | the field refused the append                          | `Rejected`; the group is `Rejected` and its writer moves to a fresh actor                                          |
| `settled` `EMBEDDED_REJECTED`     | application domain decision; lost rows re-rooted to an archived revision                                  | done                                      | refused by the application                            | `Rejected`, plus the archived revision                                                                             |
| `EMBEDDED_COMMIT_INDETERMINATE`   | unknown until reopen                                                                                      | fenced                                    | page attempt marker decides `Applied` or `NotApplied` | the runtime reopens; the attempt resolves before any pull or replay continues                                      |

## Matrix by field kind and event

Legend: **T** = tested (the test is named). **N** = newly tested in this change. **U** =
unsupported or untested. The claim is not made.

| Event                                         | cell | count | set | map | sequence | text | tree | Proof                                                                                                                                                                                            |
| --------------------------------------------- | ---- | ----- | --- | --- | -------- | ---- | ---- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| clean close and reopen keeps accepted bytes   | T    | T     | T   | T   | T        | T    | T    | `tests/storage/native.ts` "native doc fields retain every dynamic container through one publication and reopen"                                                                                  |
| OPFS reopen keeps field bytes                 | U    | U     | U   | T   | U        | T    | U    | `tests/browser/paged-field.ts` "1 MiB and bounded-group 4 MiB text survive a fresh OPFS reopen"; `tests/browser/field-author.ts`                                                                 |
| process kill at a lifecycle edge (rows)       | —    | —     | —   | —   | —        | —    | —    | **N** `crates/storage/tests/disposition.rs::every_lifecycle_edge_survives_a_kill_with_its_acknowledged_disposition`; `native_crash.rs` (file-operation kills)                                    |
| process kill with a pending or accepted group | N    | N     | N   | N   | N        | N    | N    | **N** `crates/storage/tests/disposition.rs::a_field_group_of_every_kind_survives_a_kill_in_flight_with_its_bytes_and_writer` (every container kind published in one group; text carries content) |
| offline authoring, later join                 | U    | U     | U   | T   | U        | T    | U    | `tests/browser/demo.ts` "queues offline edits and lands them on reconnect" (doc body only)                                                                                                       |
| checkpoint replay is atomic                   | U    | T     | T   | T   | U        | T    | U    | `crates/storage/src/field/state.rs::conflicting_group_id_checkpoint_is_rejected_without_admitting_its_prefix`; `crates/merge/tests/checkpoint_candidate.rs`                                      |
| hosted fold keeps the group set               | T    | T     | T   | T   | T        | T    | T    | `tests/unit/fields.ts` "merge fold" (kind-agnostic bytes); `protocol/merge/maintenance/checkpoint-causal-context.json`                                                                           |
| device-side compaction of field history       | U    | U     | U   | U   | U        | U    | U    | the device never folds, by design                                                                                                                                                                |
| restore to an admitted savepoint              | U    | U     | U   | T   | U        | T    | U    | `tests/unit/merge/restore-authority.ts`; `tests/runtime/embedded.ts` "revision restore replaces the opaque merge head atomically"                                                                |
| epoch change withholds foreign groups         | T    | T     | T   | T   | T        | T    | T    | `protocol/merge/cases/group/foreign-epoch-withheld.json` via `crates/merge/tests/engine.rs::a_foreign_epoch_group_contributes_nothing`                                                           |
| conflicts converge                            | T    | T     | T   | T   | T        | T    | T    | `protocol/merge/cases/{cell,count,set,map,sequence,text,tree}` via `crates/merge/tests/engine_differential.rs` and `tests/unit/merge/merge.ts`                                                   |
| inadmissible group lands nothing              | U    | U     | U   | T   | U        | T    | U    | `tests/storage/transact.ts` "one store commit whose second field is inadmissible lands neither field nor the row"                                                                                |
| rejected group state after a restart          | N    | N     | N   | N   | N        | N    | N    | **N** same test, edge `Rejected`: the group stays `Rejected`, renders nothing, and the field stays authorable                                                                                    |
| inert operations visible and non-blocking     | T    | T     | T   | T   | T        | T    | T    | `protocol/merge/inert/*` via `crates/storage/src/field/project.rs::rust_renders_every_inert_case_like_the_component`                                                                             |
| tree cycle keeps a real placement             | —    | —     | —   | —   | —        | —    | T    | `crates/merge/tests/materialized_read.rs::every_registered_tree_cycle_keeps_a_real_selected_placement`                                                                                           |
| historical and superseded anchors resolve     | —    | —     | —   | —   | T        | T    | —    | `crates/merge/tests/text_fork.rs`; `tests/storage/native.ts` "a move anchors on a placement its element has since left, on both engines"                                                         |
| inert, anchor, or cycle state across reopen   | U    | U     | U   | U   | U        | U    | U    | only `tests/unit/merge/inert.ts` "…survives a checkpoint"                                                                                                                                        |
| actor id and group counter across restart     | N    | N     | N   | N   | N        | N    | N    | **N** same test: the next group keeps the actor and spends a fresh counter; after a rejection it starts a fresh actor. A failed plan spends no counter (`tests/storage/native.ts`)               |

## References and container lifecycle

| Law                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | Proof                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A container created but never published is refused at authoring. On ingest it is refused as `ownerNotUnique`.                                                                                                                                                                                                                                                                                                                                                         | **N** `crates/storage/tests/reference.rs::a_container_created_but_never_published_is_refused_at_authoring`; `protocol/merge/invalid/semantic/admission.json` "created container is never published"                                                                                                                                                                                                                                                                                                                                                                                                                              |
| A container published twice, or republished in a later group, is refused.                                                                                                                                                                                                                                                                                                                                                                                             | **N** `reference.rs::a_container_published_twice_in_its_group_is_refused_at_authoring`; `cross-reference-and-authoring.json` "owned container is published twice"; `tests/storage/native.ts` "a native field refuses a self-republishing insert and keeps reading"                                                                                                                                                                                                                                                                                                                                                               |
| A container published or targeted under the wrong kind is refused.                                                                                                                                                                                                                                                                                                                                                                                                    | **N** `reference.rs::a_container_published_under_the_wrong_kind_is_refused_at_authoring`; `cross-reference-and-authoring.json` "operation targets wrong container kind"                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| An edit into a retired (replaced or retracted) container is refused when its author saw the retirement, and held inert as `targetNotLive` when it was concurrent.                                                                                                                                                                                                                                                                                                     | `crates/storage/src/field/state.rs::an_edit_into_a_container_its_author_saw_replaced_is_refused_to_author_and_held_inert_on_receipt`; `protocol/merge/inert/dormant-target.json`; `tests/storage/native.ts` "an author reads that its edit became inert when a concurrent group retired the target"                                                                                                                                                                                                                                                                                                                              |
| A dangling target is inert with its reason, and a retracted element still anchors its neighbours on every delivery order.                                                                                                                                                                                                                                                                                                                                             | `protocol/merge/inert/tree-retracted-move.json`, `unknown-reference.json`; `protocol/merge/cases/{sequence,tree}/retract-container-anchor.json`; `tests/storage/native.ts` "a move anchors on a placement its element has since left, on both engines"                                                                                                                                                                                                                                                                                                                                                                           |
| `move` keeps identity. Concurrent moves converge, and cycles break by `treeCycle`.                                                                                                                                                                                                                                                                                                                                                                                    | `protocol/merge/cases/{sequence,tree}/concurrent-move-winner.json`, `protocol/merge/cases/tree/cycle.json`; `crates/merge/tests/engine_differential.rs`                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Restore re-keys content to a new epoch. A group or token from another epoch rejects.                                                                                                                                                                                                                                                                                                                                                                                  | `crates/merge/tests/checkpoint_rekey.rs`; `crates/merge/tests/engine.rs::a_foreign_epoch_group_contributes_nothing`; `crates/storage/src/field/author.rs::requirement_evidence_names_exactly_this_field_epoch_and_kind`                                                                                                                                                                                                                                                                                                                                                                                                          |
| A token from another field rejects at authoring.                                                                                                                                                                                                                                                                                                                                                                                                                      | `crates/merge/tests/token.rs::position_tokens_refuse_malformed_structure_and_foreign_scope`; `tests/storage/native.ts` "a native plan refuses evidence from another field and a selector of the wrong kind"                                                                                                                                                                                                                                                                                                                                                                                                                      |
| A group authored for one field is refused by any other field as `foreignField` on every ingest path: a device commit of its own writer's group, a forward of another device's group, and a pull import (each binds the actor to the first field it lands in, durably across reopen), and the hosted component (the actor is already bound to another field). A group delivered to the wrong field before its own is bound there: frames do not yet carry their field. | **N** `crates/storage/tests/reference.rs::a_group_authored_for_one_field_is_refused_by_another`, `a_committed_group_stays_bound_to_its_field_across_reopen`, `a_forwarded_group_is_refused_by_another_field_after_it_landed_in_its_own`, `a_pull_refuses_a_group_this_store_bound_to_another_field`; `tests/server/reference.ts` "a group authored for one field is refused by another as foreignField"                                                                                                                                                                                                                          |
| A group reaching a deleted row's field is refused `targetNotLive` everywhere and lands nowhere; authoring into a row the device deleted is refused before a counter is reserved; the deleted row's field is detached with its history retained, never pulled, folded, or resurrected; a device reclaims it in bounded, resumable slices once no unsettled group holds it.                                                                                             | **N** `tests/server/rows.ts`; `tests/storage/rows.ts`; `crates/storage/tests/reference.rs::authoring_into_a_locally_deleted_row_is_refused_before_a_counter_is_spent`, `a_deleted_rows_field_is_reclaimed_in_bounded_resumable_slices`                                                                                                                                                                                                                                                                                                                                                                                           |
| A field's canonical lineage is the provisional key of its row's insertion when a replica inserted the row, even when the field is first written after the insert push, and otherwise its final key. Every pull discloses it, including for a field with no history, and a pulling replica adopts it, durably across reopen. A field neither created nor pulled refuses authoring as `EMBEDDED_LINEAGE_PENDING`.                                                       | **N** `tests/server/reference.ts` "a field's canonical lineage is the provisional key its creating push recorded, else its final key", "an offline creator's provisional key stays canonical when its insert push did not write the field"; "a pull discloses a replica-inserted row's canonical key for a field with no history"; `crates/storage/tests/membership.rs::a_pulled_field_adopts_the_disclosed_canonical_lineage_across_reopen`, `::a_non_creator_writes_a_history_less_field_first_under_its_disclosed_canonical_lineage`, `::a_field_neither_created_nor_pulled_refuses_to_author_until_its_lineage_is_disclosed` |
| A token answers the corpus: `crossScope` gives `scopeMismatch`, `wrongKind` gives `wrongIdentityKind`, `forged` gives `unknownIdentity`/`unknownGroup`, `staleAfterRestore` gives `staleEpoch`, and a fresh read after restore is accepted.                                                                                                                                                                                                                           | **N** `crates/storage/src/field/author.rs::identity_and_group_tokens_answer_the_corpus_expectations` reads every `protocol/merge/binding/behavior.json` token expectation                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| **Unsupported:** an old container token is refused after a real restore; shared references across two staged fields.                                                                                                                                                                                                                                                                                                                                                  | No test.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |

## Rows, outbox, identity, and journal

| Guarantee                                                                                                                                                                                       | Proof                                                                                                                                                                                                                       |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A kill after accept and before commit leaves `Absent`. The same id then commits once.                                                                                                           | **N** `disposition.rs` edge `Accept`                                                                                                                                                                                        |
| A kill after commit leaves `Queued`, with the row present and the envelope byte-identical.                                                                                                      | **N** `disposition.rs` edge `Commit`                                                                                                                                                                                        |
| A kill after replay rotation leaves `Queued` under the rotated `replay_id`.                                                                                                                     | **N** `disposition.rs` edge `Rotate`                                                                                                                                                                                        |
| A kill after an applied settlement leaves `Committed` with nothing to replay.                                                                                                                   | **N** `disposition.rs` edge `Apply`                                                                                                                                                                                         |
| A kill after a rejecting settlement leaves `Rejected`. A same-id retry answers the rejection and never commits.                                                                                 | **N** `disposition.rs` edge `Reject`; `tests/runtime/embedded.ts` "a same-id retry of a rejected mutation answers the rejection, never the local result"                                                                    |
| A kill after failure leaves `Failed`, and the id never commits.                                                                                                                                 | **N** `disposition.rs` edge `Fail`                                                                                                                                                                                          |
| Reclamation never passes the newest commit or a dirty row. After reclamation the id is `Absent` and the row stays.                                                                              | **N** `disposition.rs` edge `Reclaim`; `crates/storage/tests/ledger.rs`                                                                                                                                                     |
| The replica identity persists before any write is acknowledged.                                                                                                                                 | **N** `disposition.rs` (every edge)                                                                                                                                                                                         |
| A commit sequence is never reissued across reopen.                                                                                                                                              | `crates/storage/tests/ledger.rs::a_reopened_store_never_reissues_a_commit_sequence`                                                                                                                                         |
| A page receipt commits atomically with its effects. A reopened driver resolves an attempt before it pulls.                                                                                      | `crates/storage/tests/membership.rs`; `crates/remote/src/driver/tests.rs::a_reopened_driver_resolves_an_absent_page_and_fences_replay_until_repull`                                                                         |
| An indeterminate page commit reopens the same store and keeps local work.                                                                                                                       | `tests/runtime/client.ts` "reopens the same native store after an indeterminate page commit and resumes"                                                                                                                    |
| A hosted replay after its token's TTL is recognized by `replayId` and answered with its settlement, never re-applied.                                                                           | **N** `tests/unit/replay.ts` "a replay after its request's TTL is answered from the settled row, never re-applied"                                                                                                          |
| A restarted replica's retry on a new request token is recognized by its `replayId`.                                                                                                             | **N** `tests/unit/replay.ts` "a restarted replica's retry on a new request is recognized by its replay id"                                                                                                                  |
| A replay of a mutation that replica progress reclaimed is refused (`EMBEDDED_REPLAY_RECLAIMED`), never re-applied.                                                                              | **N** `tests/unit/replay.ts` "a replay of a mutation its replica's progress reclaimed is refused, never re-applied"                                                                                                         |
| A forged fingerprint on a live token, or other bytes under the same `replayId` after TTL, is refused.                                                                                           | **N** `tests/unit/replay.ts` "a forged fingerprint on a live token is refused", "the same replay id with other bytes after its token expired is refused"                                                                    |
| A restored replica refused as `EMBEDDED_REPLAY_RECLAIMED` settles what the deployment consumed, takes a fresh `replicaId`, and pushes the rest of its queue. It never retries into the refusal. | **N** `crates/remote/src/driver/tests.rs::a_reclaimed_replay_rotates_the_replica_and_settles_what_the_deployment_consumed`; `tests/runtime/embedded.ts` "a same-id retry of a mutation settled EMBEDDED_REPLAY_RECLAIMED …" |
| Store close fences deferred commits and reports a failed sync or shutdown checkpoint.                                                                                                           | **N** `crates/storage/tests/shutdown_sync.rs`; `tests/unit/coordinator.ts` "a store close that fails its shutdown sync answers the close request with the error"                                                            |
| Fenced writes survive OPFS worker termination.                                                                                                                                                  | `tests/browser/runtime.ts` "keeps every fenced write when its OPFS worker is terminated mid-write"                                                                                                                          |

## Spreadsheet workload

`tests/storage/spreadsheet.ts` runs native devices and a job against the component under
convex-test, which is the only acknowledger. One `sheet` doc field holds the row and column
orders as sequences of labelled elements. Cells live in maps keyed `row|column` by those labels.
A move changes a row's place, never its identity, so its cells follow it.

| Operation         | Sequential law                              | Concurrent pairs                                                                                      | Invariant and retained facts                                                            | Identity and requirements                                                 | Authorization, undo, scope                                      | Measured cost, 100 vs 8k rows (host)                          |
| ----------------- | ------------------------------------------- | ----------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------- | --------------------------------------------------------------- | ------------------------------------------------------------- |
| cell edit         | the cell holds the value                    | two edits of one cell: one current, the other retained; an edit of a row deleted concurrently is kept | no cell is lost: a cell whose row or column is gone is retained and listed as an orphan | keyed by row and column labels; a guarded edit requires its row as placed | undo is another assignment; one group, all or nothing           | 9 documents; 11.8 KB at both                                  |
| row insert        | the row appears after its anchor            | commutes with edits; concurrent inserts at one gap both land in a converged order                     | orders converge on every device and the component                                       | the element's identity is its insert                                      | undo is a retraction                                            | 10 documents; 12.4 KB at both                                 |
| row move / delete | the row changes place, or leaves the order  | a move during an edit keeps the edit on the row; a delete during an edit leaves an orphaned cell      | the moved row keeps its element identity                                                | a move keeps the element and makes a new placement                        | a delete's undo is a re-insert; the orphan is listed until then | move: 11 documents; 16.4 KB at both                           |
| formula           | the cell holds the sum of the range it read | an edit of a read cell, an insert into the range, or a move of a member: the formula is refused       | a formula lands only on the values it was computed from                                 | requires the row range (members) and every cell it read                   | refusal is resolved by re-reading and recomputing               | 13 to 32 documents; 18 KB to 862 KB (the requirement finding) |
| range read        | 64 rows by rank and their cells             | —                                                                                                     | —                                                                                       | positions by rank                                                         | —                                                               | device: 196 port calls, 88 KB at both sizes                   |

A refused formula or guarded edit lands nothing: the hosted group count and the device's value are
unchanged. Without the range requirement, a formula lands over an inserted row. Without the row
requirement, a guarded edit lands on a deleted row.

**Authorization and transactions.** A `Summary` rule refuses a viewer's cell edit: the edit lands
nothing, and an editor's lands. A formula and the summary cell it feeds, in a second `summary`
field, commit as one transaction. When a cell the formula read changes, neither field lands; after a
re-read, both land. Pushing the two fields separately fails that assertion.

**Findings.**

- A doc field projects into its row as a Convex value, and a Convex array holds at most 8192 items.
  A single ordered sheet therefore stops at 8192 rows. A 10k-row sheet in one sequence fails at
  commit.
- An operation's host reads include the groups it names (its anchor's and its container's) and
  its actor's previous group. So its bytes follow those groups' sizes, which the group bound caps,
  not the sheet's size. With the seed chunked alike at both sizes, edit, insert, and move read the
  same bytes at 100 and 8k rows. With 100- and 200-operation seed groups, they appeared to grow.
- A formula's cost follows the sheet: a requirement is judged on the folded field. This is the
  same root cause as the inventory finding.

## Vector-editor workload

`tests/storage/vector.ts` runs native devices and a job against the component under convex-test,
which is the only acknowledger. Every shape is built from general containers only:

- its geometry is a map in the `canvas` field;
- its z-order is an element of a layer's sequence;
- its place in the hierarchy is a node under a frame in a tree;
- its style is a map in the `style` field.

A selection edit spans both fields as one transaction. Undo hides the undone group with a
visibility assignment.

| Operation                   | Sequential law                                 | Concurrent pairs                                                                    | Invariant and retained facts                                                                         | Identity and requirements                | Undo and scope                                    | Host cost, 100 vs 5k shapes                               |
| --------------------------- | ---------------------------------------------- | ----------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------- | ---------------------------------------- | ------------------------------------------------- | --------------------------------------------------------- |
| nudge (geometry)            | the key holds the new value                    | two nudges of one key: one current, one retained                                    | an edit of a shape deleted concurrently is inert (`targetNotLive`) and listed, never resurrecting it | the shape's geometry map is its identity | hiding the group restores the prior value exactly | 9 documents, 32.6 KB at both                              |
| bring to front (z-order)    | the element leads its layer                    | reorders converge                                                                   | the element keeps its identity; a new placement                                                      | a move keeps the element                 | hiding the move restores the prior place          | 10 documents, 30.3 KB at both                             |
| regroup, nest frames (tree) | the node moves under the frame                 | frames nested into each other concurrently: the cycle law keeps every node rendered | every frame still renders once                                                                       | a move keeps the node                    | hiding the move                                   | 11 documents, 45.5 KB at both                             |
| delete                      | geometry, element, and node leave in one group | concurrent edits of the shape go inert                                              | no orphan: a shape has geometry, an element, and a node, or none                                     | none                                     | hiding the delete restores all three              | —                                                         |
| selection (two fields)      | every selected shape moves and takes the style | as nudge, per shape                                                                 | both fields land or neither does                                                                     | none                                     | hiding each field's group restores both exactly   | 14 documents, 29.7 KB at both; 10 documents written       |
| align (guarded)             | the moved shape takes the anchor's x           | a concurrent move of either shape: refused `requirementNotHeld`, lands nothing      | lands only on the xs it read                                                                         | requires both x entries as observed      | re-read and align again                           | 15 to 29 documents; 47 KB to 1.8 MB (requirement finding) |

Red checks:

- Without the align requirements, the guarded edit lands.
- Without the tree retraction, the deleted shape is listed as an orphan.
- Without hiding the style group, the selection's fill survives the undo.

**Authorization and transactions.** A `Summary` rule refuses a viewer's edit: it lands nothing,
and an editor's lands. A guarded align with a restyle across both fields lands in both fields or
neither. A concurrent move refuses the whole transaction. Pushing the fields separately fails that
assertion.

**Finding.** A doc field's whole value projects into one row document, and a Convex document holds
at most 1 MiB. A canvas of this shape at 10k shapes fails at commit
(`document exceeds the maximum size of 1048576 bytes`), so cost is measured at 5k. Sharding
inside one field cannot lift it. A larger canvas needs several fields or rows, or a field whose
value stays off the row.

## Structured-editor workload

`tests/storage/structured.ts` runs native devices and a job against the component under
convex-test, which is the only acknowledger. The outline is a tree of blocks. A list or table is a
block whose children are its items or cells. Each block's data is a map with its kind, its heading
title, and its own text container.

| Operation          | Sequential law                                       | Concurrent pairs                                                                                         | Invariant and retained facts                                                          | Identity and requirements                                   | Undo and scope                              | Host cost, 100 vs 5k blocks                                |
| ------------------ | ---------------------------------------------------- | -------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------- | ----------------------------------------------------------- | ------------------------------------------- | ---------------------------------------------------------- |
| type               | the block's text gains the insert                    | two inserts at one block's end both land, in a converged order                                           | converges on every device and the component                                           | scalars keep their identity                                 | hiding the group                            | 9 documents, 26.8 KB at both                               |
| move / nest        | the block moves under its new parent                 | concurrent nesting moves converge                                                                        | the block keeps its node, data, and text                                              | a move keeps the node                                       | hiding the move                             | 10 documents, 20.6 KB at both                              |
| split              | the tail moves into a new block after it             | an insert into the tail during a split: every character survives in one of the two blocks                | no text lost                                                                          | the new block is a new node, map, and text                  | hiding the split restores the block exactly | 10 documents, 20.6 KB at both                              |
| merge              | the source's text is appended and the source retires | an edit of the source unseen by the merge: refused `requirementNotHeld`, lands nothing; re-read lands it | no text lost                                                                          | requires the source's whole text range as read              | re-read and merge again                     | 15 to 27 documents; 34 KB to 1.28 MB (requirement finding) |
| retitle (conflict) | the heading's title holds the value                  | two concurrent retitles: both are maximal contributions, on every device                                 | the conflict exposes both until resolved                                              | a resolve names the basis it read; a stale basis is refused | the resolve replaces both                   | 9 documents, 15.4 KB at both                               |
| mark               | the scalars carry the mark                           | —                                                                                                        | a mark is scoped to one text container: one naming another block's scalars is refused | one mark per block for a cross-block selection              | hiding the group removes every block's mark | —                                                          |

Red checks:

- Without the merge's range requirement, the stale merge lands and drops the edit.
- A split that does not carry the tail loses characters.

The seed uses equal-size groups at both sizes: an operation's host reads include its actor's
previous group and the groups it names.

**Authorization and transactions.** A `Summary` rule refuses a viewer's edit: it lands nothing,
and an editor's lands. Moving a block into a table held in a second `tables` field commits as one
transaction: the block retires from the outline, standing on its text as read, and its text
becomes a table cell. An unseen edit to the block refuses the whole transaction, so neither field
lands. After a re-read, the move carries the edit. Pushing the fields separately fails that
assertion.

## Acknowledged writes are durable

A local write the runtime acknowledges survives a crashed tab, a killed process, or a power
cut. Reopening the store finds every acknowledged transaction whole, and never part of one.

## A failed durable sync ends the store instance

When storage reports that a durable sync failed, the runtime does not retry the sync. The
operating system may already have dropped the pages it could not write, so a retry could report
success for data that is gone. Instead the store instance ends and the runtime reopens the same
storage. Nothing is deleted.

Two error codes describe the failure:

| Code                            | Raised by                                                                     | Meaning                                                            |
| ------------------------------- | ----------------------------------------------------------------------------- | ------------------------------------------------------------------ |
| `EMBEDDED_COMMIT_INDETERMINATE` | The commit whose sync failed                                                  | The commit may or may not have landed. The reopened store decides. |
| `EMBEDDED_STORE_ENDED`          | Every later call on the ended instance: reads, mutations, fences, checkpoints | The call did nothing. Issue it again once the store has reopened.  |

A mutation that failed with either code can be retried under the same mutation id. The reopened
store's mutation ledger runs it at most once.

```ts
import { EmbeddedError } from "@estifanos-sh/convex-embedded/browser";

try {
  await client.mutation(api.documents.write, args);
} catch (error) {
  if (error instanceof EmbeddedError && error.code === "EMBEDDED_STORE_ENDED") {
    // The store is reopening; this call did not run.
  }
}
```

## Explicit non-guarantees

- **Outcome of a reclaimed replay.** A replica restored from an older copy of its store cannot
  learn whether its reclaimed mutations were applied. It settles them as rejected
  `EMBEDDED_REPLAY_RECLAIMED`, keeps their local after-images as revisions, and takes the
  authoritative rows from the next pull. Locally, a reclaimed mutation id reads `Absent`, and a new
  call with the same id runs as a new mutation.
- **Acceptance.** An accepted call that has not committed is not durable. The caller was never
  acknowledged, and a kill forgets it.
- **Kill with merge state.** The kill test publishes one container of each kind. Only the text
  container carries content, so per-kind operations (count increments, set members, tree moves)
  are not killed in flight. A kill between file operations is covered for rows only
  (`native_crash.rs`). The merge kills land between store calls.
- **Bindings a device cannot see.** A device binds only the writers it minted. It admits a group
  from an actor it has never bound, as the fixture corpora do. A writer whose group was authored
  but never committed is bound only in memory, so a restart forgets it. The hosted component
  refuses such a group once the actor's own field has landed it.
- **First binding wins in the hosted component.** A group's bytes carry no field lineage, so the
  deployment binds an actor to the first field its effects land in. A group pushed first into the
  wrong field would bind there, and the right field then refuses it. Only a client that sends one
  field's bytes to another can do this, and no product path does.
- **Offline join, restore, and rejected-state recovery** are proved only for the kinds marked T
  above.
- **Fresh-store receipt comparison.** A fresh store has no receipt. It re-pulls from zero, and
  nothing compares against a prior store's receipts.
