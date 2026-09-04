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

Four files, 47 added and 10 removed lines. Re-apply these when bumping the pin,
then update `VERSION`.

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

Points 3 and 4 also change upstream behaviour when `collate-locale` *is*
enabled: an unknown collation name now errors where upstream degraded to
`BINARY`. That matches SQLite's `no such collation sequence`.

## How to bump

```sh
tar -xzf ~/.cargo/registry/cache/*/turso_core-<version>.crate -C /tmp
diff -ru /tmp/turso_core-<old>/ vendor/turso-core/ \
  -x UPSTREAM.md -x VERSION > /tmp/divergence.patch   # capture the current diff
rm -rf vendor/turso-core && cp -R /tmp/turso_core-<version> vendor/turso-core
rm -f vendor/turso-core/.cargo_vcs_info.json
patch -p1 -d vendor/turso-core < /tmp/divergence.patch  # re-apply, resolve rejects
```

Then restore `UPSTREAM.md` and `VERSION`, and confirm the saving still lands:
`cargo tree -p storage --target wasm32-wasip1-threads | grep icu_collator` must
be empty, and the WebAssembly data section must stay near 845 KB.
