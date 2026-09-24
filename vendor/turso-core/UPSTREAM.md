# turso-core provenance

`vendor/turso-core` is the crates.io release of `turso_core` 0.7.0
([`tursodatabase/turso`](https://github.com/tursodatabase/turso)), MIT licensed, plus the
divergence below. It is mounted through the workspace `[patch.crates-io]` entry
`turso_core = { path = "vendor/turso-core" }` and is excluded from the workspace so its own lints
and dev-dependencies stay out of our builds. The crates.io release ships no `LICENSE` file; its
copyright notice travels in the first line of `Cargo.toml.orig`, which is kept here verbatim.

Embedded runs a closed statement surface: every statement is built in `crates/storage/src/sql*`,
no public API accepts SQL, and the browser artifact ships this engine. That is why most of the
divergence exists: it takes out what the surface cannot reach, and it makes the durability and
checkpoint paths we do run correct under faults.

## Divergence from upstream 0.7.0

`diff -ruN` against the 0.7.0 crate (excluding `UPSTREAM.md`, `VERSION` and `target/`) touches
77 files, +2,778 / −54,626 lines. Almost all of the removed lines are the MVCC engine, its skiplist,
and their tests (group B). Each group below gives its reason, its files, and the test that holds
it. Re-apply every group when bumping the pin, then update `VERSION`.

### A. Subsystems the closed surface cannot reach, behind default-on features

Upstream behaviour is unchanged with default features: every cut is a cargo feature in the
default set, and `crates/storage` builds turso with default features off. Gated: `regexp`,
`alter`, `ddl-extras`, `explain`, `views`, `fkeys`, `triggers`, `cdc`, `savepoints`,
`integrity-check`, `hash-join`, `group-by`, `window-functions`, `analyze`, `cte`,
`sql-functions-full`, `composite-types`, `json-functions-full`, `generated-columns`,
`multi-index`, `index-methods`. `storage/encryption.rs` is gated at module level, since the
feature used to swap only method bodies and six ciphers still compiled.

- Files: `Cargo.toml`, `Cargo.lock`, `lib.rs`, `schema.rs`, `function.rs`, `ext/mod.rs`,
  `dialect/sqlite.rs`, `incremental/view.rs`, `stats.rs`, `storage/encryption.rs`,
  `storage/journal_mode.rs`, `translate/{aggregation,alter,analyze,fkeys,group_by,
  integrity_check,logical,mod,order_by,planner,pragma,result_row,rollback,select,trigger,
  trigger_exec,window}.rs`, `translate/emitter/{gencol,mod}.rs`,
  `translate/expr/{arrays,binding,mod,translator}.rs`, `translate/main_loop/{init,mod,open}.rs`,
  `translate/optimizer/{access_method,multi_index}.rs`, `vdbe/{execute,explain,insn,mod}.rs`.
- Tests: `cargo check --manifest-path vendor/turso-core/Cargo.toml` (every feature on is upstream
  parity), the same check with `--no-default-features --features fs,json,uuid`, and the artifact
  size gate `vp run size` in `packages/embedded`. A gated statement fails at prepare with a
  `ParseError`, loudly, rather than silently. Most of the cuts have no functional test because
  nothing we emit reaches them.

### B. The MVCC engine and its skiplist, deleted

Nothing can install an `MvStore`: `Connection::mv_store` is a compile-time `None` and
`journal_mode::open_mv_store` refuses without the `mvcc` feature, which is now a `compile_error!`.
`mvcc/mod.rs` keeps uninhabited stubs for the types the dead arms name, plus `clock`,
`yield_points` and `yield_hooks`, which the B-tree and WAL state machines still use. Tests for the
deleted engine are deleted with it: the skiplist allocator tests in `alloc/tests.rs`, the
MVCC-only tests in `vdbe/statement_lifecycle_tests.rs` (its seven WAL tests stay), the two
multiprocess MVCC-rejection tests, and the MVCC attach tests in `connection.rs`. Their sequence
`setval` test now runs on WAL.

- Files: `mvcc/**`, `skiplist/**` (deleted), `benches/mvcc_benchmark.rs`, `alloc/tests.rs`,
  `connection.rs`, `multiprocess_tests.rs`, `vdbe/statement_lifecycle_tests.rs`, `lib.rs`.
- Tests: `refused_mvcc_journal_mode_leaves_the_wal_store_reopenable`
  (`crates/storage/tests/wal_checkpoint.rs`), and the vendored lib suite compiling and passing.

### C. Locale collation is optional and refuses rather than degrades

`icu_collator` and `icu_locale` were about 1.09 MB of tables, 51% of the artifact's data section.
They become `optional`, behind the default-off `collate-locale` feature. `CollationSeq::Locale`
cannot be built without the feature. The three `unwrap_or_default()` fallbacks that turned an
unresolvable `COLLATE` name into `BINARY` now propagate the error, and the optimizer stops
claiming an index satisfies an ordering under a collation it cannot resolve. With the feature on,
an unknown collation name now errors where upstream degraded to `BINARY`, matching SQLite's
`no such collation sequence`.

- Files: `Cargo.toml`, `translate/collate.rs`, `translate/expr/binary.rs`,
  `translate/optimizer/order.rs`.
- Test: `translate::collate::tests::a_locale_collation_fails_at_prepare_without_the_feature`.

### D. Build hygiene

`[lints.rust] warnings = "allow"`, because cargo caps lints only for registry packages; upstream's
clippy denies still apply. The default-on `statement_metrics` feature keeps upstream's
per-statement metric aggregation; Embedded builds without it, so a statement step does not take
the connection write lock to aggregate.

- Files: `Cargo.toml`, `Cargo.toml.orig`, `statement.rs`.
- Test: `cargo tree -p storage --target wasm32-wasip1-threads -e features | grep -E
  'statement_metrics|icu_collator|icu_locale'` prints nothing.

### E. WAL durability and checkpoint IO ownership

Upstream loses or misreports durability under IO faults and early drops. The fixes:

- A WAL write batch owns the completions it already submitted when a later submission refuses,
  and a commit drains them before rolling back or reusing frames.
- FULL syncs prepared frames before publishing.
- Allocating page 1 syncs the new database file once, so recovery cannot mistake an empty file for
  a new database and drop fenced commits.
- `Pager::wal_sync` is the local durability fence.
- A checkpoint syncs the WAL before it backfills any page, so a partial backfill never splits a
  transaction the WAL has not made durable. The WAL restarts only after the database sync.
- Checkpoint IO is leased to its owner (database and pager) until it settles.
- A failed drain retains its IO and guards until the IO finishes, then reports the first error.
- Checkpoints are statement-owned: a sibling statement's failure or rollback cannot release
  another owner's checkpoint.
- Shutdown returns the checkpoint's write error.
- The unread `syncing` flag is deleted.
- A completion group drops its own `Completion` when its callback runs. Upstream kept it on the
  group's inner for good, an `Arc` cycle that leaked every group built (about 1.2 KiB a
  checkpoint), and browser linear memory never returns what leaks.

The VACUUM sync-count tests in `vdbe/vacuum.rs` pin the extra syncs: page 1, and the WAL sync
before backfill.

- Files: `io/{completions,mod}.rs`, `storage/{pager,wal}.rs`, `connection.rs`, `statement.rs`,
  `lib.rs`, `vdbe/{execute,mod,vacuum}.rs`.
- Tests: `crates/storage/tests/wal_checkpoint.rs` (the full-commit, fence, checkpoint-sync,
  lease, teardown, VACUUM and sibling-statement tests), `native_crash.rs` (kill at every file
  operation: fenced, FULL, VACUUM, cancelled checkpoints, VACUUM root moves, asynchronous kills),
  `shutdown_checkpoint.rs`, `io_completion.rs`, `wal_fence.rs`, `memory.rs` (a reopened store and
  a repeated checkpoint leave the live heap flat), and
  `vdbe::vacuum::tests::*_syncs_*` in the vendored lib suite.

### F. One checkpoint operation

Every checkpoint takes one `CheckpointOperation`:

- `Mode(CheckpointMode)` acquires its own locks.
- `Step { frames }` is one PASSIVE checkpoint of at most `frames` frames past the backfilled
  prefix.
- `VacuumHeldLock` is VACUUM's TRUNCATE under the checkpoint and VACUUM locks it consumes.

`Wal::checkpoint` and `Pager::checkpoint` are the only entries. The pager's checkpoint state
records the operation. `Wal::checkpoint_barrier` and `Pager::retain_failed_checkpoint_io` keep the
guards the operation owns, where they used to take a `vacuum` flag. One
`Pager::cleanup_after_checkpoint_failure` resets a failed checkpoint, explicit or automatic.

`PRAGMA wal_checkpoint(<n>)` with a number is a `Step`, so a bounded step is a statement like any
other checkpoint. Its row is `(busy, frames still to backfill, frames this step backfilled)`
rather than SQLite's `(busy, log, checkpointed)`.

- Files: `storage/{wal,pager}.rs`, `vdbe/{insn,execute,explain,vacuum,mod}.rs`,
  `translate/pragma.rs`, `lib.rs`.
- Tests: `crates/storage/tests/wal_bounded.rs`, the VACUUM tests in `wal_checkpoint.rs`, and the
  VACUUM sweeps in `native_crash.rs`.

## How to bump

```sh
rm -rf /tmp/turso-divergence /tmp/turso_core-<version>
mkdir /tmp/turso-divergence
tar -xzf ~/.cargo/registry/cache/*/turso_core-<old>.crate -C /tmp/turso-divergence
mv /tmp/turso-divergence/turso_core-<old> /tmp/turso-divergence/a
cp -R vendor/turso-core /tmp/turso-divergence/b
rm -f /tmp/turso-divergence/a/.cargo_vcs_info.json
rm -rf /tmp/turso-divergence/b/UPSTREAM.md /tmp/turso-divergence/b/VERSION /tmp/turso-divergence/b/target
(cd /tmp/turso-divergence && diff -ruN a b) > /tmp/divergence.patch

tar -xzf ~/.cargo/registry/cache/*/turso_core-<version>.crate -C /tmp
cp vendor/turso-core/UPSTREAM.md /tmp/UPSTREAM.md
rm -rf vendor/turso-core
cp -R /tmp/turso_core-<version> vendor/turso-core
rm -f vendor/turso-core/.cargo_vcs_info.json
(cd vendor/turso-core && patch -p1 < /tmp/divergence.patch)
cp /tmp/UPSTREAM.md vendor/turso-core/UPSTREAM.md
printf '%s\n' '<version>' > vendor/turso-core/VERSION
cargo update -p turso_core
```

Resolve rejected divergence hunks against the new source and update this document when their shape
or rationale changes. Verify that `Cargo.lock` names the new `turso_core` version and that both
`Cargo.toml` manifests retain the intended feature defaults. Capture `git status --short` before the
build gates and confirm it is unchanged afterward, then run:

```sh
cargo tree -p storage --target wasm32-wasip1-threads -e features \
  | grep -E 'statement_metrics|icu_collator|icu_locale'
# Expected: no output.
cargo check --manifest-path vendor/turso-core/Cargo.toml
cargo check --manifest-path vendor/turso-core/Cargo.toml \
  --no-default-features --features fs,json,uuid
cargo check -p storage --all-targets --all-features --locked
cargo nextest run --manifest-path vendor/turso-core/Cargo.toml --lib
cargo nextest run -p storage --features testkit
vp run @estifanos-sh/convex-embedded#wasm
vp run @estifanos-sh/convex-embedded#test:browser
wc -c packages/embedded/dist/wasm/index.wasm
git diff --check
git status --short
```

The WebAssembly data section must stay near 845 KB. Compare the raw artifact size and browser memory
results with the last accepted release evidence; investigate rather than widening a budget.
