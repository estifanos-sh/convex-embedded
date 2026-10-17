---
name: rust-patterns
description: Convex Embedded's Rust conventions by canonical example from crates/ -- store views reached only through the `Txn` lock guard, a thin generic shell over one non-generic body, `&mut dyn FnMut` closures off hot paths, async functions that only await, one error type per crate built `#[cold]` and `#[inline(never)]`, no unwrap, borrowing over cloning, the generated binary codec instead of serde, the memory and stack lints, the storage clock, panics caught at the store job boundary -- and where these override the generic rust-best-practices skill. Use whenever you write, edit, refactor or review Rust in crates/ (storage, lsm, sequence, remote, value, binding, node, mobile), touch Cargo.toml profiles or lints, or weigh a size or speed trade-off in shipped Rust.
---

# Rust patterns

One Rust source builds four shipped artifacts (the browser WASM, the Node addon, the iOS and
Android libraries), and the browser module is the one users download. How the code is shaped
decides what LLVM can make small, so these rules are about shape as much as style. The normative
text is `docs/laws/shape.md` and `docs/laws/size.md`; this page shows them in our code.

**Enforced** means `cargo clippy --workspace --all-targets --locked -- -D warnings` (the workspace
lints in the root `Cargo.toml`, `clippy.toml`) or `cargo fmt --check` fails on it; the per-edit hook
runs rustfmt and the `.ast-grep/rules` Rust rules on the file you save.

## Where this overrides `rust-best-practices`

Load the generic skill for idiom; where it disagrees with this page, this page wins:

| `rust-best-practices` says                                                     | Here                                                                                                                                                         |
| ------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Prefer generics (static dispatch); `dyn` only for heterogeneous collections    | `dyn` is the default off a hot path; a generic function is a thin shell over one non-generic body; a hot path stays generic only where the bench shows it pays |
| Type-state pattern (`PhantomData` states) for compile-time safety              | A long-lived process is an explicit `enum` and its `impl` (`InboxState`); type states multiply monomorphized copies                                          |
| `#[expect(lint)]` with a justification comment                                 | `#[expect(lint, reason = "...")]`: `allow_attributes` and `allow_attributes_without_reason` deny everything else (**enforced**)                              |
| `thiserror` for libraries, `anyhow` for binaries                               | One concrete error type per crate, `thiserror` or hand-written; no `anyhow` in shipped code                                                                  |
| Tests: descriptive names, one assertion each, `insta` snapshots, doc tests     | There are no test suites (owner's decision, 2026-10-09). Correctness is the bench's product checks and parity races, and cross-model review                |
| `#![deny(missing_docs)]`; every `TODO` links an issue                          | Doc comments where the file around them has them, saying what the code cannot; no `TODO` left behind                                                        |
| Benchmark with `--release`, criterion, flamegraph                              | Shipped artifacts build only through `node scripts/build.ts`; measure with the bench or an in-process A/B (the `spike-method` skill)                       |
| Serialize with serde                                                           | The generated binary codec; JSON only at the Convex sync edge                                                                                                |

## 1. Views reach the store only through `Txn`

The store's surface is borrowing views composed as `noun().noun().verb()`
(`store.remote().pending().read()`), declared once by the `receivers!` macro in
`crates/storage/src/store/views/mod.rs`. A view reaches the store only through its lock: `Txn`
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
impl dyn RemoteStore + Send {
    #[inline(never)]
    fn run_erased(&self, write: bool, work: Work) -> Result<Option<Result<Erased, StorageError>>, StorageError> {
        let (job, slot) = job(write, work);
        self.run(job)?;
        Ok(take(&slot))
    }

    pub fn read<T, F>(&self, work: F) -> RemoteResult<T>
    where T: Send + 'static, F: FnOnce(&EmbeddedStore) -> RemoteResult<T> + Send + 'static,
    {
        result(self.run_erased(false, erase(work))?)
    }
}
```

Closures reach the body as `&mut dyn FnMut` or `&dyn Fn` (`Source::keys`, `EmbeddedStore::job`).

## 3. Async functions only await

An `async fn` is one state machine holding every local live across an `.await`, and an awaited
`async fn` is inlined into its caller's machine. Keep the logic in synchronous helpers and let the
async function sequence them; box a nested future at a lane boundary.

**Canonical: `reconcile`, `crates/remote/src/driver/rows.rs`:** synchronous `restore`, `repin`,
`supersede`, `plan`, `settle` around awaited lane steps, and
`let taken: Step<'_, RemoteTick> = Box::pin(self.take(session, pushes, pulls));` where a lane's
future would otherwise grow the caller's. `large_futures` is denied (**enforced**).

Not yet held everywhere: `mutation_once` in `crates/remote/src/driver/session.rs` keeps its loop
inline. Do not copy it.

## 4. Errors: one type per crate, built cold

Each crate has one concrete error (`StorageError`, `RemoteError`, `sequence::Error`, `lsm::Error`).
Construction is `#[cold]` and `#[inline(never)]`, so failure paths stay out of the fast path and a
call site passes a pointer and a length; formatting (`format!`, `Debug`) never runs on a success
path.

```rust
// crates/remote/src/error.rs
impl RemoteError {
    /// Every refusal the driver authors is built here, out of line, so a call site passes a
    /// pointer and a length rather than inlining the allocation and copy.
    #[cold]
    #[inline(never)]
    pub(crate) fn protocol(message: &str) -> Self { Self::Protocol(message.to_owned()) }
}

// crates/storage/src/store/views/remote.rs: a refusal that names a fixed case
#[cold]
#[inline(never)]
fn missing_envelope() -> StorageError {
    StorageError::IncompatibleStore("a queued push names no envelope".to_owned())
}
```

Every visible failure carries a lexicon code (`RemoteError::code`, `docs/laws/errors.md`); a new
code is the owner's decision.

## 5. No unwrap; borrow, don't clone

Return errors rather than `unwrap`/`expect` (one remains outside examples). Borrow rather than
`.clone()`; `redundant_clone` is denied (**enforced**). A store job that panics ends its instance
and answers `EMBEDDED_INVARIANT` (`EmbeddedStore::job`, `crates/storage/src/store/core.rs`), so a
panic is never a way to report an expected failure.

## 6. One encoding

`#[derive(Serialize, Deserialize)]` generates a visitor per type and `serde_json` a generic parser.
Shipped paths encode with the generated binary codec (`crates/value`: `Value::encode`,
`Value::decode`; the call table in `crates/binding/src/call.rs`, generated by
`node scripts/generate.ts`). JSON is read and written only at the Convex sync edge
(`crates/storage/src/json.rs`, `crates/remote/src/json.rs`), straight from text, never through a
JSON tree. A value keeps one representation inside the system (Principle 7).

## 7. Memory and stack

WASM linear memory is never returned to the browser, and mobile kills on footprint, so memory is a
first-class cost.

- Denied in the workspace (**enforced**): `large_types_passed_by_value`, `large_stack_arrays`,
  `large_futures`, `large_stack_frames`, `redundant_clone`, `needless_collect`, `iter_with_drain`,
  `collection_is_never_read`, `rc_buffer`, `mem_forget`, `large_include_file`, and `perf`
  (`large_enum_variant`, `box_collection`, `redundant_allocation`).
- Stream, do not collect: an intermediate `Vec` of a whole table or field is a bug when an iterator
  or a bounded chunk serves.
- One counting allocator, `crates/heap`, linked only into measured artifacts (`--heap`); memory is
  reported by the bench, never gated.
- Cost is what is touched: no path multiplies two sizes that can both grow (Principle 7).

## 8. Time, profiles, dependencies

- Absolute time only through the storage clock (`crates/storage/src/clock.rs`):
  `std::time::SystemTime::now` is a disallowed method (**enforced**, `clippy.toml`).
- Never change `[profile.release]`; the shipped profiles inherit it, and `scripts/build.ts`
  verifies every rustc invocation against them (`docs/laws/size.md`). Build shipped artifacts only
  through it: `cargo build` beside the `rlib` crate type silently drops LTO.
- A crate earns its bytes: the host already provides sockets, HTTP, TLS, timers and randomness.
  Merge engines the race compares are dev-dependencies of `crates/race` alone (**enforced**:
  `no-bench-engine-crate`). `cargo machete` finds unused crates.
- Speed is never bought with size without a measurement (brotli bytes beside the bench).

## Review checklist

1. Does a new view reach the store only through `Txn`, composed as `noun().noun().verb()`?
2. Is each new generic function a thin shell over one non-generic body, its closures `dyn`?
3. Does each new `async fn` only await, with logic in sync helpers and lane futures boxed?
4. Are errors the crate's one type, built `#[cold] #[inline(never)]`, with a lexicon code?
5. Any `unwrap`, `expect`, needless `.clone()`, serde on a shipped path, or `anyhow`?
6. Any intermediate collection, large stack value or future, or a path that multiplies two sizes?
7. Any `#[allow]`, or an `#[expect]` without a `reason`?
8. Does the change move behaviour `docs/laws` states, and does the TypeScript port
   (`packages/embedded/src/sequence`) change with `crates/sequence`?
