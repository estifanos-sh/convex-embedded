# Size

Every shipped artifact should be as small as it can be, and speed is never bought with size without
a measurement (brotli bytes beside the bench). One Rust source builds four artifacts: the
browser WASM, the Node addon, and the iOS and Android libraries. The browser WASM is the one users
download, so it sets the bar.

How Rust turns source into bytes decides the size; this is advice for writing it:

- The build. `[profile.release-wasm]` links the whole program at once (`lto = "fat"`) and
  optimizes for size (`opt-level = "z"`), except the crates every read and write runs through,
  `lsm`, `storage`, `value`, `binding` and `sha2`, which its package overrides build for speed
  (`opt-level = 3`). That is speed bought with measured size: fat LTO keeps each function's own
  optimization level in the merged module, so those crates run as a whole-module `opt-level = 3`
  build does (Chromium at 100,000 rows, warm medians: load −22%, hydrate −22%, list −21%, write
  −21%, text −18%, filter −15%) for about half its size cost (+19% brotli, against +34%), while `std`,
  `sequence`, `remote` and the root stay small. `[profile.release-native]` is `release` (every crate at
  `opt-level = 3`) with fat LTO for the Node addon and the mobile libraries. The browser module is
  the `node` crate built for `wasm32-wasip1` without threads: it imports one unshared
  `WebAssembly.Memory` (`src/browser/artifact.ts`) and runs only on the worker that instantiates
  it, the device's core on that worker's one thread, so the page needs no cross-origin isolation. `tools/build.ts wasm` also rebuilds `std` size-optimized (`build-std`, `optimize_for_size`), compiles every crate, `std`
  included, with the `simd128` target feature (LLVM lowers `memcpy` and `memset` to `v128`
  loads and stores, which made the module 2% smaller in brotli at no cost in speed; Safari 16.4
  added WASM SIMD in the release that made OPFS sync access handles synchronous, and Chrome and
  Firefox had it before their sync handles), and runs `wasm-opt -Oz` with the features the module uses enabled (bulk memory, SIMD,
  non-trapping float-to-int), leaving one-caller inlining to LLVM.
  A shipped artifact builds through `cargo rustc --lib --crate-type cdylib` (`staticlib` for iOS),
  never `cargo build`: beside the `rlib` crate type, cargo silently
  drops the profile's LTO. `tools/build.ts` reads every rustc invocation back from cargo's `-v` log
  and fails unless the root got the profile's opt-level, LTO, codegen-units, panic and strip, each
  package override its own opt-level (and for wasm, `build-std` with `optimize_for_size`, and
  `simd128` on the root and `core`), and fails if `wasm-opt` left the module unchanged. Those
  settings shape each function but cannot merge copies or split a large one, so the code's shape
  decides what is left.
  The LSM benchmark ABI is only `crates/bench`'s browser module (`src/wasm/lsm.rs`, beside the
  merge race's replay), built by `tools/build.ts bench` as its own module. It is not linked into the shipped browser
  module or exported by the engine library.
- Monomorphization. A generic function is compiled once per distinct type argument, and a closure
  is its own type, so a method taking `F: FnOnce` is copied at every call site. A generic function
  is a thin shell that converts its arguments and calls one non-generic body. Closures reach that
  body as `&mut dyn FnMut` or `&dyn Fn`. `dyn` is the default off a hot path; a hot path stays
  generic only where the bench shows it pays. This keeps the receiver shapes above, such as
  `driver.keys(&mut |keys| ..)`, at one compiled body.
- Async. An `async fn` compiles to one state machine that holds every local live across an
  `.await`, and an awaited `async fn` is inlined into its caller's machine. An async function only
  awaits: its logic lives in synchronous helpers, and a nested future at a lane boundary is boxed.
- Serialization. `#[derive(Serialize, Deserialize)]` generates a visitor per type, and
  `serde_json` pulls in a generic parser. Shipped paths encode with the generated binary codec.
  JSON is written and read only at the Convex sync edge, by a decoder sized to its messages.
- Errors and panics. One concrete error type per crate; no `anyhow` in shipped code. Error
  construction is `#[cold]` and `#[inline(never)]`, so failure paths stay out of the fast path.
  Formatting (`format!`, `Debug`) never runs on a success path.
- Store blocks. The LSM's segment blocks are not compressed; their keys share prefixes, which
  saves a quarter of the key bytes. Measured 2026-10-22 (lane `lsmblock`) on stores seeded
  through the store's receivers (20,000 Linear issues with prose fields, a typed text, a list and
  a document field): LZ4 per 4 KiB block takes the data blocks from 60.5 MB to 42.8 MB (0.71; the
  Linear store 0.73, 4,333 to 3,176 bytes a block), deflate 0.57. Every block a miss reads would
  then decompress whole (about 16 times the checksum work a read does now) and every byte a merge
  writes compress (about 86 times), for 27% fewer bytes read and stored, so the work per operation
  grows. The net wall effect against read IO was not measured; the question reopens only with a
  production-shaped A/B through the bench.
- Dependencies. A crate earns its bytes. The host already provides sockets, HTTP, TLS, timers and
  randomness, so no runtime, TLS stack or HTTP client ships where the host provides one.

A device's JavaScript is held to the same bar: its store worker parses every byte it bundles
before the store opens. A device's build of the application reads the package's `server` entry
as `internal/device` (`src/server/device`; the bundler's plugin and the Metro resolver map it):
the replicated builders and revision helpers, registered as the application defined them, and
never the deployment's run of a record or a page, nor its `pull`, `push` and `page` endpoints,
which no device calls (`Registrar`, `src/server/replicated.ts`). The device pack
(`src/bundler/device.ts`) bundles an application exactly as Convex's CLI bundles it for its
runtime, beside the shim, and keeps every function's source text, which `Function.prototype.toString`
answers as V8 does; its bytes and the engine's (QuickJS-ng, which every artifact of the core now
carries, ICU4C, the Web Crypto crates) are reported, never gated. ICU's data is not in the engine: it is the device's installed entries, each read at
its first use (`engine.md`, "Intl").

Size is not gated: no gate or landing fails on bytes, and no lane is sent back to shrink.
Optimization is deliberate work, never a limit a change must pass.
