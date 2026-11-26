---
title: heap and bench
description: The crates that are never shipped, the counting allocator and every Rust bench and gate.
---

The crates here exist only to measure the others. Nothing shipped depends on any of them; the `engines`
check (a `cargo tree` of the shipped crates) keeps it that way.

## heap

`crates/heap` is the one counting allocator: `Heap`, a `GlobalAlloc` over the system allocator
that keeps per-thread counters and process-wide totals of bytes allocated, blocks, live bytes and
peak. `measure(run)` answers what one scope did, and nests.

It is linked into every bench binary always (through `crates/bench-trace`), and into the Node addon and the browser module only
when they are built with `--heap` (`node tools/build.ts native --heap`, `wasm --heap`), which
are never packed. The host library never links it; mobile memory is read from the platform.
Memory is reported, never gated.

## bench

The bench is split by domain, so a lane builds only the binary its change touches. Each binary
is `bench-<domain> <measure>`, built with `--profile trace` (release, sixteen codegen units,
incremental: counted rows do not depend on codegen units) by `packages/embedded/bench/run.ts`:

| Crate                 | What it holds                                                                                                   | Driven by                                           |
| --------------------- | --------------------------------------------------------------------------------------------------------------- | --------------------------------------------------- |
| `crates/bench-trace`  | the library every binary shares: the gate lines, the counting allocator, the store key, the fixtures            |                                                     |
| `crates/bench-store`  | `scale`: the device store, its cipher, outbox, `lsm`, search, index order, block, sealing's acts                | `node packages/embedded/bench/run.ts --race scale`  |
| `crates/bench-driver` | `scale`: the replication driver, its pages, pushes and held fields, over the deployment stand-in                | `node packages/embedded/bench/run.ts --race scale`  |
| `crates/bench-core`   | `scale`: the core over an application's pack, and the native host loop                                          | `node packages/embedded/bench/run.ts --race scale`  |
| `crates/bench-merge`  | `merge`: the chunk core's and the fold's laws, their TypeScript ports' parity; `scale engine`                   | `node packages/embedded/bench/run.ts --race merge`  |
| `crates/bench-peer`   | `endpoint`, `book`: the stock iroh peers and `iroh-relay` the `nearby` check runs the vendored endpoint against | `node packages/embedded/bench/run.ts --race nearby` |
| `crates/bench-gate`   | `gate`: the compatibility gate's engine runner over a stub core                                                 | `packages/embedded/bench/compat/gate.ts`            |
| `crates/bench`        | the browser benches' module: the `lsm` entry points for WebAssembly                                             | `node tools/build.ts bench`                         |
| `crates/derive`       | frame bytes, `records.txt` samples, digest fixtures and bytecode for the contract derivations                   | `tools/contract/contract.ts`                        |

`crates/bench-store` and `crates/bench-driver` are also libraries: the driver's gates stand on the
store's harness, and the core's on both. Stock iroh, `iroh-relay` and tokio appear only in
`crates/bench-peer` and never reach shipped code, or any other bench crate (the `engines` task).
The bench's own specification is `packages/embedded/bench/SPEC.md`.
