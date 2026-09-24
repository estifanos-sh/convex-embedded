# turso-core provenance

`vendor/turso-core` is the unmodified crates.io release of `turso_core` 0.7.0
([`tursodatabase/turso`](https://github.com/tursodatabase/turso)), MIT licensed,
plus the divergence listed below. It is mounted through the workspace
`[patch.crates-io]` entry `turso_core = { path = "vendor/turso-core" }` and is
excluded from the workspace so its own lints and dev-dependencies stay out of
our builds. The crates.io release ships no `LICENSE` file; its copyright notice
travels in the first line of `Cargo.toml.orig`, which is kept here verbatim.

## Why it is vendored

`turso_core` depends on `icu_collator` and `icu_locale` unconditionally, with
their `compiled_data` feature on by default. Those crates contribute ~1.09 MB of
ICU collation tables to the shipped WebAssembly artifact — about 51% of its data
section. Cargo features are additive, so no manifest of ours can subtract them.
They are reached only from `COLLATE <locale>`; `BINARY`, `NOCASE` and `RTRIM` do
not touch ICU, and Embedded issues no `COLLATE` clause at all — every statement
is built in `crates/storage/src/sql.rs` and there is no raw-SQL surface.

## Divergence from upstream 0.7.0

The changes below must be re-applied when bumping the pin, then `VERSION` must be updated.

1. `Cargo.toml` — `icu_collator` and `icu_locale` become `optional = true`, and
   a new default-off feature `collate-locale = ["dep:icu_collator",
   "dep:icu_locale"]` turns them back on. Nothing in this repo enables it;
   enabling it restores stock upstream behaviour exactly.

2. `translate/collate.rs` — the ICU imports, the `LocaleCollation::collator`
   field, and `LocaleCollationRegistry::{compare, sort_key}` are behind
   `collate-locale`. `LocaleCollationRegistry::get_or_register` gains a
   feature-off body that always fails, so `CollationSeq::Locale` can never be
   constructed and a `COLLATE <locale>` statement is rejected rather than
   silently sorted as `BINARY`. Its two locale tests are gated on the feature.

3. `translate/collate.rs`, `translate/expr/binary.rs` — the three
   `unwrap_or_default()` calls that turned an unresolvable `COLLATE` name into
   `BINARY` now propagate the error with `?`. Without this the feature gate
   would be unsound: the statement would run and return wrongly ordered rows.

4. `translate/optimizer/order.rs` — the same fallback in `ColumnOrder`
   construction becomes `.ok()?`, so an unresolvable collation stops the
   optimizer from claiming an index satisfies the `ORDER BY` instead of
   claiming it under the wrong collation.

5. `Cargo.toml` — `[lints.rust]` gains `warnings = "allow"`. Cargo caps lints
   only for registry packages, so a path-mounted copy would replay upstream's
   own nine warnings on every build here. Upstream's `[lints.clippy]` denies are
   untouched and still apply.

6. `Cargo.toml`, `Cargo.toml.orig`, `statement.rs` — the default-on
   `statement_metrics` feature retains upstream connection metric aggregation.
   Embedded disables default features and does not expose these metrics, avoiding
   an unused statement-metrics clone and connection write lock after every statement.

7. `storage/wal.rs`, `storage/pager.rs`, `vdbe/{insn,execute,explain,vacuum,mod}.rs`,
   `translate/pragma.rs`, `lib.rs` — every checkpoint takes one `CheckpointOperation`:
   `Mode(CheckpointMode)` acquires its own locks, `Step { frames }` is one PASSIVE checkpoint of
   at most `frames` frames past the backfilled prefix, and `VacuumHeldLock` is VACUUM's TRUNCATE
   under the checkpoint and VACUUM locks it consumes. `Wal::checkpoint` and `Pager::checkpoint`
   are the only entries (the `vacuum_checkpoint_with_held_lock` pair is gone), the pager's
   checkpoint state records the operation instead of a mode and a lock source, and
   `Wal::checkpoint_barrier` and `Pager::retain_failed_checkpoint_io` keep the guards the
   operation owns instead of taking a `vacuum` flag. `PRAGMA wal_checkpoint(<n>)` with a number
   is a `Step`, so a bounded step is statement-owned like every other checkpoint.

Points 3 and 4 also change upstream behaviour when `collate-locale` *is*
enabled: an unknown collation name now errors where upstream degraded to
`BINARY`. That matches SQLite's `no such collation sequence`.

## How to bump

```sh
rm -rf /tmp/turso-divergence /tmp/turso_core-<version>
mkdir /tmp/turso-divergence
tar -xzf ~/.cargo/registry/cache/*/turso_core-<old>.crate -C /tmp/turso-divergence
mv /tmp/turso-divergence/turso_core-<old> /tmp/turso-divergence/a
cp -R vendor/turso-core /tmp/turso-divergence/b
rm -f /tmp/turso-divergence/a/.cargo_vcs_info.json
rm -f /tmp/turso-divergence/b/UPSTREAM.md /tmp/turso-divergence/b/VERSION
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
vp run @estifanos-sh/convex-embedded#wasm
vp run @estifanos-sh/convex-embedded#test:browser
wc -c packages/embedded/dist/wasm/index.wasm
git diff --check
git status --short
```

The WebAssembly data section must stay near 845 KB. Compare the raw artifact size and browser memory
results with the last accepted release evidence; investigate rather than widening a budget.
