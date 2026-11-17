---
title: heap and bench
description: The two crates that are never shipped, the counting allocator and every Rust bench and gate.
---

Two crates exist only to measure the others. Nothing shipped depends on either; the `engines`
check (a `cargo tree` of the shipped crates) keeps it that way.

## heap

`crates/heap` is the one counting allocator: `Heap`, a `GlobalAlloc` over the system allocator
that keeps per-thread counters and process-wide totals of bytes allocated, blocks, live bytes and
peak. `measure(run)` answers what one scope did, and nests.

It is linked into the `bench` binary always, and into the Node addon and the browser module only
when they are built with `--heap` (`node tools/build.ts native --heap`, `wasm --heap`), which
are never packed. The host library never links it; mobile memory is read from the platform.
Memory is reported, never gated.

## bench

`crates/bench` is one binary, `bench <measure>`, plus a library (the merge trace replayer, and in
the browser bench build, the race and `lsm` entry points for WebAssembly). Its measures:

| Measure    | What it does                                                                                                                   | Driven by                                                           |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------- |
| `scale`    | the quadratics gates and cost laws at n and 10n: store, search, `lsm`, driver, engine, host, rows                              | `node packages/embedded/bench/run.ts --race scale`                  |
| `merge`    | model A over every kind, parity of the Rust and TypeScript engines, and the race against rivals                                | `node packages/embedded/bench/run.ts --race merge`                  |
| `memory`   | a device's resident and peak bytes per field kind, on the counting allocator                                                   | `packages/embedded/bench/run.ts`                                    |
| `derive`   | frame bytes, `records.txt` samples, digest fixtures and bytecode for the contract derivations                                  | `tools/contract/contract.ts`                                        |
| `gate`     | the compatibility gate's engine runner over a stub core                                                                        | `packages/embedded/bench/compat/gate.ts`                            |
| `endpoint` | the vendored iroh endpoint's cost a frame at n and 10n frames and 8 and 80 links, and interop with stock iroh and `iroh-relay` | `cargo run -p bench --features endpoint --release -- endpoint gate` |

Rival engines (the `rivals` feature) and stock iroh, `iroh-relay` and tokio (the `endpoint`
feature) appear only here and never reach shipped code (the `engines` task). The bench's
own specification is `packages/embedded/bench/SPEC.md`.
