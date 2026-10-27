# Size

Every shipped artifact is as small as it can be, and speed is bought with size only by measurement
(brotli bytes beside the bench). One Rust source builds the browser WASM, the Node addon and the iOS
and Android libraries; the WASM, which users download, sets the bar.

## Profiles

`[profile.release-wasm]` is fat LTO at `opt-level = "z"`, except that package overrides build
`lsm`, `storage`, `value`, `binding` and `sha2`, which every read and write runs through, at
`opt-level = 3`. Fat LTO keeps each function's level in the merged module, so those crates run as a
whole-module `opt-level = 3` build does (Chromium, 100,000
rows, warm medians: load −22%, hydrate −22%, list −21%, write −21%, text −18%, filter −15%) for
about half its size cost (+19% brotli against +34%), while `std`, `sequence`, `remote` and the root
stay small. `[profile.release-native]` is `release` (every crate at `opt-level = 3`) with fat LTO,
for the Node addon and the mobile libraries.

## Browser

The browser module is the `node` crate for `wasm32-wasip1` without threads: one unshared
`WebAssembly.Memory` (`src/browser/artifact.ts`), the core on its instantiating worker's one thread,
so the page needs no cross-origin isolation.

## Std

`tools/build.ts wasm` rebuilds `std` size-optimized (`build-std`, `optimize_for_size`), compiles
every crate, `std` included, with `simd128` (LLVM lowers `memcpy` and `memset` to `v128` loads and
stores: 2% smaller in brotli at no cost in speed; Safari added WASM SIMD in 16.4, the release whose
OPFS sync access handles are synchronous, and Chrome and Firefox had it before their sync handles),
and runs `wasm-opt -Oz` with the features the module uses (bulk memory, SIMD, non-trapping
float-to-int), leaving one-caller inlining to LLVM.

## Rustc

A shipped artifact builds through `cargo rustc --lib --crate-type cdylib` (`staticlib` for iOS),
never `cargo build`: beside the `rlib` crate type, cargo silently drops the profile's LTO.

## Verified

`tools/build.ts` reads every rustc invocation back from cargo's `-v` log and fails unless the root
got the profile's opt-level, LTO, codegen-units, panic and strip and each package override its own
opt-level (for wasm, also `build-std` with `optimize_for_size` and `simd128` on the root and
`core`), and fails if `wasm-opt` left the module unchanged. These settings shape each function but
cannot merge copies or split a large one: the code's shape decides the rest.

## Bench

The LSM benchmark ABI is only `crates/bench`'s browser module (`src/wasm/lsm.rs`, beside the merge
race's replay), built by `tools/build.ts bench` as its own module, never linked into the shipped
module or exported by the engine library.

## Generics

A generic function compiles once per type argument and a closure is its own type, so a method
taking `F: FnOnce` is copied per call site. A generic function is a thin shell over one non-generic
body, which closures reach as `&mut dyn FnMut` or `&dyn Fn` (`driver.keys(&mut |keys| ..)`): `dyn`
off a hot path, generic on one only where the bench shows it pays.

## Async

An `async fn` is one state machine holding every local live across an `.await`, inlined into an
awaiting caller's, so it only awaits: its logic lives in synchronous helpers, and a nested future at
a lane boundary is boxed.

## Serialization

Shipped paths encode with the generated binary codec, not serde (a visitor per derived type,
`serde_json`'s generic parser); JSON exists only at the Convex sync edge, by a decoder sized to its
messages.

## Errors

One concrete error type per crate and no `anyhow` in shipped code. Error construction is `#[cold]`
and `#[inline(never)]`, keeping failure paths off the fast path; formatting (`format!`, `Debug`)
never runs on a success path.

## Blocks

Each LSM segment block is one LZ4 block (`crates/lsm/src/block.rs`): its keys share prefixes and
LZ4 takes the repeated names, ids and text left; the cache holds blocks unpacked, so only a miss
decodes. Measured 2026-10-25 (lane `narrowrows`), 30,000 rows a store filled through held pages and
drained, at rest: a narrow row 529 to 233 bytes, a wide one 2,507 to 1,925, a 250-byte lookup row
with two hosted ids 415 to 318, a 2.8 KB row of base64 ciphertext 2,883 to 2,631; counted work per
operation unchanged; a cold native point read 1.6 to 1.7 µs and 2.5 to 2.7 µs, and ingest with its
maintenance 0 to 15% longer. Zstd at level 1 kept 283, 2,108 and 172 bytes of the same rows, but a
cold point read took 2.6 times as long and ingest up to 1.7 times, for 55 to 75 KB more brotli in
the browser module: not chosen.

## Dependencies

A crate earns its bytes: no runtime, TLS stack or HTTP client ships where the host provides
sockets, HTTP, TLS, timers and randomness.

## Device

A device's JavaScript is held to the same bar: its store worker parses every byte it bundles
before the store opens. A device's build reads the package's `server` entry as `internal/device`
(`src/server/device`; the bundler's plugin and the Metro resolver map it): the replicated builders
and revision helpers, registered as the application defined them, never the deployment's run of a
record or a page, nor its `pull`, `push` and `page` endpoints, which no device calls (`Registrar`,
`src/server/replicated.ts`).

## Pack

The device pack (`src/bundler/device.ts`) bundles an application as Convex's CLI bundles it for its
runtime, beside the shim, and keeps every function's source text, which
`Function.prototype.toString` answers as V8 does. Its bytes and the engine's (QuickJS-ng, in every
artifact of the core, ICU4C, the Web Crypto crates) are reported, never gated. ICU's data is not in
the engine: it is the device's installed entries, each read at its first use (runtime/intl.md,
Untouched).

## Ungated

No gate or landing fails on bytes and no lane is sent back to shrink: optimization is deliberate
work, never a limit.
