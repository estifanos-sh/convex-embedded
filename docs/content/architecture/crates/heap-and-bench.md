---
title: heap and bench
description: The crates that are never shipped, the counting allocator and every Rust bench and gate.
---

The crates here (`bench/` at the repository root, and `tools/derive`) exist only to measure the
others. Nothing shipped depends on any of them but `node`, on `heap` behind its `heap` feature,
which a shipped build refuses (below).

## counters

Seven product crates (`kernel`, `storage`, `sequence`, `remote`, `lsm`, `runtime` and `value`) carry
one feature, `counters`: the hooks (a counter, a probe) only the bench reads. The bench crates
enable it; `tools/build.ts` fails a shipped build (the Node addon, the browser module, the iOS and
Android libraries) whose rustc invocations enable `counters` or `heap`.

## heap

`bench/heap` is the one counting allocator: `Heap`, a `GlobalAlloc` over another allocator (the
system's by default, `value::region::Regions` in the Node addon and the browser module, through
`Heap::over`) that keeps per-thread counters and process-wide totals of bytes allocated, blocks,
live bytes and peak. `measure(run)` answers what one scope did, and nests.

It is linked into every bench binary always (through `bench/trace`), and into the Node addon and the browser module only
when they are built with `--heap` (`node tools/build.ts native --heap`, `wasm --heap`), which
are never packed. The host library never links it; mobile memory is read from the platform.
Memory size is reported and never gated, while its growth is gated.

## bench

The bench is split by domain, so a change builds only the binary its change touches. Each binary
is `bench-<domain> <measure>`, built with `--profile trace` (release, sixteen codegen units,
incremental: counted rows do not depend on codegen units) by `packages/embedded/bench/run.ts`:

| Crate          | What it holds                                                                                                                                                                                                  | Driven by                                                                                    |
| -------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------- |
| `bench/trace`  | the library every binary shares: the gate lines, the counting allocator, the store key, the fixtures                                                                                                           |                                                                                              |
| `bench/store`  | `scale`: the device store, its cipher, outbox, `lsm`, search, index order, sealing's acts; `twin`: the growth sweep and tail gate on the device's held state                                                   | `node packages/embedded/bench/run.ts --race gates`, `--race oracle`                          |
| `bench/driver` | `scale`: the replication driver, its pages, pushes and held fields, over the deployment stand-in                                                                                                               | `node packages/embedded/bench/run.ts --race gates`                                           |
| `bench/core`   | `scale`: the core over an application's pack, and the native host loop; `scale oracle`: the notes demo's room world on two members' cores                                                                      | `node packages/embedded/bench/run.ts --race gates`, `--race oracle`                          |
| `bench/merge`  | `merge`: the chunk core's and the fold's laws, the chunk core's TypeScript parity; `scale engine`                                                                                                              | `node packages/embedded/bench/run.ts --race gates`                                           |
| `bench/peer`   | `endpoint`, `book`, `link`: the stock iroh peers and `iroh-relay` the `nearby` check runs the vendored endpoint against; `endpoint gate` and `probe`: the native loop's endpoint on them and on a relay by URL | `node packages/embedded/bench/run.ts --race gates --rows nearby`; `bench-peer endpoint gate` |
| `bench/gate`   | `gate`: the compatibility gate's engine runner over a stub core                                                                                                                                                | `packages/embedded/bench/compat/gate.ts`                                                     |
| `tools/derive` | frame bytes, `records.txt` samples, digest fixtures and bytecode for the contract derivations                                                                                                                  | `tools/contract/contract.ts`                                                                 |

`bench/store` and `bench/driver` are also libraries: the driver's gates stand on the
store's harness, and the core's on both. Stock iroh, `iroh-relay` and tokio appear only in
`bench/peer` and never reach shipped code, or any other bench crate: the `engines` check (a
`cargo tree` of the workspace without `bench-peer`) keeps it that way.
The bench's own specification is `packages/embedded/bench/SPEC.md`.
