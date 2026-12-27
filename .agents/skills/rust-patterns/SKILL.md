---
name: rust-patterns
description: Convex Embedded's Rust conventions by canonical example from crates/ -- store views reached only through the `Txn` lock guard, a thin generic shell over one non-generic body, `&mut dyn FnMut` closures off hot paths, waits as states their inputs end (no async in the core), one error type per crate built `#[cold]` and `#[inline(never)]`, no unwrap, borrowing over cloning, the generated binary codec instead of serde, the memory and stack lints, the storage clock, panics caught at the store job boundary. Use whenever you write, edit, refactor or review Rust in crates/ (storage, lsm, sequence, remote, value, binding, node, host), touch Cargo.toml profiles or lints, or weigh a size or speed trade-off in shipped Rust.
---

# Rust patterns

One Rust source builds four shipped artifacts (the browser WASM, the Node addon, the iOS and
Android libraries), and the browser module is the one users download. How the code is shaped
decides what LLVM can make small, so these rules are about shape as much as style. The normative
text is `docs/engineering/shape.yaml` and `docs/engineering/size.yaml`; this page shows them in our
code.

**Enforced** means `cargo clippy --workspace --all-targets --locked` (the workspace lints in the root
`Cargo.toml`, `clippy.toml`; a warning fails through `build.warnings` in `.cargo/config.toml`),
`vp run shape` (the `.ast-grep/rules` Rust rules) or `cargo fmt --check` fails on it. The per-edit hook runs rustfmt and the ast-grep rules on the file
you save, so those are reported as you write; clippy needs the crate graph and runs only in the
checks. A harness (`bench/*`, `tools/derive`) waives a lint it needs at its crate or module root with
`#![expect(lint, reason = "...")]`; shipped code waives one only at the item, with its reason.

## Defaults

- `dyn` is the default off a hot path; a generic function is a thin shell over one non-generic body;
  a hot path stays generic only where the bench shows it pays.
- A long-lived process is an explicit `enum` and its `impl` (`State` in
  `crates/kernel/src/client.rs`); type states multiply monomorphized copies.
- A waiver is `#[expect(lint, reason = "...")]`: `allow_attributes` and
  `allow_attributes_without_reason` deny everything else (**enforced**).
- One concrete error type per crate, `thiserror` or hand-written; no `anyhow` (**enforced**:
  `clippy.toml` disallows its `Error`, `anyhow!`, `bail!`, `ensure!`).
- No example suites (owner, 2026-11-29). Correctness is the seeded oracle (`--race oracle`), the
  bench's product checks and two-engine parity races, and cross-model review.
- Doc comments where the file around them has them, saying what the code cannot; no `TODO` left
  behind.
- Shipped artifacts build only through `node tools/build.ts`; measure with the bench or an
  in-process A/B (the `spike-method` skill).
- Serialize with the generated binary codec; JSON only at the Convex sync edge.

## 1. Views reach the store only through `Txn`

The store's surface is borrowing views composed as `noun().noun().verb()`
(`store.remote().pending().read()`), declared once by the `receivers!` macro in
`crates/storage/src/store/receivers.rs`. A view reaches the store only through its lock: `Txn`
(`crates/storage/src/store/txn.rs`) is the held operation lock, and everything that reads or writes
the driver is a method on it, so code without the lock cannot call it. There are no `_unlocked`
suffixes.

```rust
/// The store's operation lock, held. Everything that reads or writes the driver is a method on
/// this guard, so a caller without the lock cannot reach it.
pub(crate) struct Txn<'a> { store: &'a EmbeddedStore, pub(super) driver: Source<'a>, ... }

impl Source<'_> {
    pub(crate) fn keys<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> { ... }
}
```

The transaction is a receiver: its keyspace is handed to a closure (`driver.keys(&mut |keys| ..)`).
Construction is `Type::new`, I/O construction `Type::open`, a decoder `Type::decode` returning
`Option` or a typed refusal. One `impl` block per receiver per file.

## 2. A generic shell over one non-generic body

A generic function is compiled once per type argument, and every closure is its own type, so a
method taking `F: FnOnce` is copied at each call site. Make the generic part a thin shell that
erases its arguments and calls one `#[inline(never)]` body.

**Canonical: `crates/remote/src/store.rs`:**

```rust
impl Store {
    #[inline(never)]
    fn run(&self, unfenced: bool, work: &mut dyn FnMut(&EmbeddedStore))
        -> Result<(), StorageError> { ... }

    pub(crate) fn read<T>(&self, work: impl FnOnce(&EmbeddedStore) -> RemoteResult<T>)
        -> RemoteResult<T>
    {
        self.exec(false, work)
    }
}
```

Closures reach the body as `&mut dyn FnMut` or `&dyn Fn` (`Source::keys`, `EmbeddedStore::job`).
No lint can tell a thin shell from a thick one, so review holds this rule.

## 3. No async in the core: a wait is a state its input ends

The replication driver and the crates it stands on (`remote`, `storage`, `lsm`) hold no `async`,
no future, no executor, no channel and no lock, and own no thread. A wait is a named
state of an explicit `enum` holding the id it waits for, and the input carrying that id ends it:
the host hands the driver inputs and performs the effects it answers with.

**Canonical: `crates/remote/src/driver/link.rs`:** `Link` (`Down`, `Token { op }`,
`Dialed { socket }`, `Open { socket }`, `Ended`), advanced by `token`, `connected`, `closed`,
`retry` and `network`; and `crates/remote/src/driver/ops.rs`, the one table of outstanding
operations every completion is looked up in, a stale one dropped and counted. A lane's round trip
names its continuation (`rows.rs`'s `Then`) and its answer resumes it.

The enum is the only place a phase lives (`docs/spec/principles.yaml`, Explicit). Here that is:

- **Only the owner changes it.** The state field is private to its module and changes in one
  exhaustive `match` over the state and the input, with no `_` arm, so a new variant fails to
  compile until every input answers it. Module privacy is the write guard and costs nothing.
- **A wait holds its id.** `Token { op }`, never `Token` plus an op field elsewhere: an input
  whose id does not match the waiting variant is stale, dropped and counted.
- **Close is a lifecycle.** A handle goes `Open`, `Fenced` (the close fenced commits at its
  target), `Closed`; a failure goes to `Ended { error }` and keeps what close must still free. A
  close step that fails stays `Fenced` or ends, never reaches `Closed`, and the refusal a call
  gets (`EMBEDDED_CLOSED` or `EMBEDDED_STORE_ENDED`) is read off the state
  (`docs/spec/storage/close.md`, Terminal, Settled).

**Enforced**: `no-core-async` (ast-grep: `async`, `.await`), `crates/remote/clippy.toml` (locks,
channels, `park`, `sleep`, thread spawning and `join`) and `deny.toml` (`cargo deny check bans`:
executor and channel crates). `Store::run` (`crates/remote/src/store.rs`) reaches the store directly on the core's owning
thread; no adapter posts it to another thread or waits for it.

## 4. Errors: one type per crate, built cold

Each crate has one concrete error (`StorageError`, `RemoteError`, `sequence::Error`, `lsm::Error`).
Construction is `#[cold]` and `#[inline(never)]`, so failure paths stay out of the fast path and a
call site passes a pointer and a length (**enforced**: the ast-grep rule `cold-error-constructor`
requires both on every shipped function that returns an error type, or `Self` in an error's own
impl; an async function and a trait's method are exempt). Every `#[cold]` function is also
`#[optimize(size)]`, so the opt-level 3 native and mobile libraries compile failure paths for size
(**enforced**: `cold-optimize-size`). Formatting (`format!`, `Debug`) never runs
on a success path: `use_debug` and `format_push_string` are denied (**enforced**), and a refusal that
repeats Convex's own Debug-formatted words waives `use_debug` at its function, with that reason
(`show` in `crates/storage/src/query/expression.rs`).

```rust
// crates/remote/src/error.rs
impl RemoteError {
    /// Every refusal the driver authors is built here, out of line, so a call site passes a
    /// pointer and a length rather than inlining the allocation and copy.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn protocol(message: &str) -> Self { Self::Protocol(message.to_owned()) }
}

// crates/storage/src/store/remote/view.rs: a refusal that names a fixed case
#[cold]
#[optimize(size)]
#[inline(never)]
fn missing_envelope() -> StorageError {
    StorageError::IncompatibleStore("a queued push names no envelope".to_owned())
}
```

Every visible failure carries a lexicon code (`RemoteError::code`, `docs/spec/errors/codes.yaml`); a new
code is the owner's decision.

## 5. No unwrap; borrow, don't clone

Return errors rather than `unwrap`/`expect` (**enforced**: `unwrap_used`, `expect_used`, `panic`,
`todo`, `unimplemented`, `unreachable`, `unwrap_in_result`, `panic_in_result_fn` and `exit` are
denied). A state an earlier branch answered is shaped out of the match (one `match` over every
state, or a narrower enum for a narrower wait, as `Down` in `crates/remote/src/driver/link.rs`),
never answered with `unreachable!`; a constant checked at compile time is a `const` assertion. Borrow rather than `.clone()`: `redundant_clone` is
denied, and `clone_on_ref_ptr` makes a shared pointer's clone read `Arc::clone(&x)`, so it never
looks like a deep copy (**enforced**). A store job that panics ends its instance and answers
`EMBEDDED_INVARIANT` (`EmbeddedStore::job`, `crates/storage/src/store/core.rs`), so a panic is never
a way to report an expected failure. A library prints nothing: `dbg_macro`, `print_stdout` and
`print_stderr` are denied (**enforced**).

## 6. One encoding

`#[derive(Serialize, Deserialize)]` generates a visitor per type and `serde_json` a generic parser.
Shipped paths encode with the generated binary codec (`crates/value`: `Value::encode`,
`Value::decode`; the call table in `crates/binding/src/call.rs`, generated by
`node tools/generate.ts`). JSON is read and written only at the Convex sync edge
(`crates/storage/src/json.rs`, `crates/remote/src/json.rs`), straight from text, never through a
JSON tree. A value keeps one representation inside the system (Principle 7).

## 7. Memory and stack

WASM linear memory is never returned to the browser, and mobile kills on footprint, so memory is a
first-class cost.

- Denied in the workspace (**enforced**): `large_types_passed_by_value`, `large_stack_arrays`,
  `large_futures`, `large_unopt_stack_frames`, `redundant_clone`, `needless_collect`, `iter_with_drain`,
  `collection_is_never_read`, `rc_buffer`, `mem_forget`, `large_include_file`, and `perf`
  (`large_enum_variant`, `box_collection`, `redundant_allocation`).
- Waste the nursery catches, denied (**enforced**): `or_fun_call` (a default built though the branch
  drops it), `significant_drop_in_scrutinee` (a lock guard a scrutinee keeps alive through every
  arm: bind the value first, then match), `set_contains_or_insert`,
  `unnecessary_struct_initialization`, `iter_on_single_items`, `string_lit_as_bytes`,
  `read_zero_byte_vec`, `clear_with_drain`, `mutex_integer`, `trait_duplication_in_bounds`,
  `type_repetition_in_bounds`, `debug_assert_with_mut_call`, `unused_peekable`,
  `path_buf_push_overwrite`.
- Stream, do not collect: an intermediate `Vec` of a whole table or field is a bug when an iterator
  or a bounded chunk serves.
- One counting allocator, `bench/heap`, linked only into measured artifacts (`--heap`); memory size
  is reported and never gated, while its growth is gated.
- Cost is what is required: no path multiplies two sizes that can both grow (Principle 7).

## 8. Time, profiles, dependencies

- Absolute time only in a host adapter, supplied as `value::Time` to each core call. The storage
  clock (`crates/storage/src/clock.rs`) reads that input:
  `std::time::SystemTime::now` is a disallowed method (**enforced**, `clippy.toml`).
- Never change `[profile.release]`; the shipped profiles inherit it, and `tools/build.ts`
  verifies every rustc invocation against them (`docs/engineering/size.yaml`, Profiles). Build shipped artifacts only
  through it: `cargo build` beside the `rlib` crate type silently drops LTO.
- A crate earns its bytes: the host already provides sockets, HTTP, TLS, timers and randomness.
  Stock iroh, `iroh-relay` and tokio are dependencies of `bench/peer` alone (**enforced**:
  the `engines` task). An unused dependency fails the `deps` task (`cargo machete`, **enforced**).
- Speed is never bought with size without a measurement (brotli bytes beside the bench).
- Every `unsafe` block carries a `// SAFETY:` comment saying why it is sound, and no such comment
  stands over safe code (**enforced**: `undocumented_unsafe_blocks`, `unnecessary_safety_comment`,
  `unnecessary_safety_doc`).

## 9. Rebuild a section from its types

A rebuilt section is written fresh from three types, its state, its input and its effect
(`docs/engineering/shape.yaml`, Machines and Boundary), before any function body. What an old
branch or loop was for decides what replaces it:

| Old code                                         | Write                                                          |
| ------------------------------------------------ | -------------------------------------------------------------- |
| An `if` on a flag or an `Option` beside a state  | A variant that holds the data, so the other case has no value  |
| The same check in two layers                     | One decoder at the entry, returning a type only it can build   |
| A guard before a call that is valid in one state | A method on the value only that state holds                    |
| An `if` ladder over kinds                        | One `match` at the entry, or data in a table the kinds index   |
| `if let` and an early return around an absence   | `let .. else` once, or `?` on an `Option` or `Result`          |
| A loop copying one layer's items into another's  | One owner of the items; the other layer borrows them           |
| A loop finding an item by its key                | The map, or the sorted slice's `binary_search_by`, that has it |
| A loop inside a loop over two collections        | One pass over both in the same order, or one index             |
| A loop that folds, sums or searches              | `try_fold`, `sum`, `any`, `position`, `extend`, `chunk_by`     |

The last row reads better but does the same work, so it is not a branch or loop removed. Prefer the
rows above it. Where an article below encodes states as type parameters, use an `enum` (Defaults).

Read these before writing the types, and name in the report the ones the design used:

- [Rust API Guidelines, checklist](https://rust-lang.github.io/api-guidelines/checklist.html): what
  is public, and how it is named and typed.
- [Pretty State Machine Patterns in Rust](https://hoverbear.org/2016/10/12/rust-state-machine-pattern/)
  and [Compile-Time Invariants in Rust](https://corrode.dev/blog/compile-time-invariants/).
- [Make Illegal States Unrepresentable](https://corrode.dev/blog/illegal-state/) and
  [Parse, don't validate](https://lexi-lambda.github.io/blog/2019/11/05/parse-don-t-validate/).
- The [idiomatic Rust list](https://github.com/mre/idiomatic-rust), for anything else.
- The Book, the Reference and the standard library, offline: `rustup component add rust-docs`, then
  `rustup doc --path`. Look for a standard method before writing a helper.

## Review checklist

1. Does a new view reach the store only through `Txn`, composed as `noun().noun().verb()`?
2. Is each new generic function a thin shell over one non-generic body, its closures `dyn`?
3. Does a new wait in the core name the input that ends it, as a state of an explicit `enum`
   holding its id (`docs/spec/principles.yaml`, Explicit)? Read for what no rule sees: maps or sets
   keyed alike that must agree (one map of a record), a value stored beside its source (derive
   it), a method valid only after another (a variant that enables it), a sentinel in a local or
   a constant (`u32::MAX` meaning "none"), and state behind an `Arc` that two threads change.
4. Are errors the crate's one type, built `#[cold] #[inline(never)]`, with a lexicon code?
5. Any needless `.clone()` or serde on a shipped path? (clippy refuses `unwrap`, `expect`, panics
   and `anyhow`; it cannot see a deep clone a borrow would serve.)
6. Any intermediate collection, large stack value or future, or a path that multiplies two sizes?
7. Any `#[allow]`, or an `#[expect]` without a `reason`?
8. Does the change move behaviour `docs/spec` states, and does the TypeScript port
   (`packages/embedded/src/sequence`) change with `crates/sequence`?
9. In a rebuilt section, are state, input and effect three types, is each fact checked once, and are
   loops and decision points both fewer than in the code it replaces?
