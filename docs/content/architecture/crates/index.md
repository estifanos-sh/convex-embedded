---
title: The crates
description: The fourteen crates a Rust host builds on, and the harness that is never shipped.
---

Everything Embedded runs on a device is Rust in `crates/`. The npm package and the iOS and Android
libraries ship the built artifacts; nothing is published to crates.io. A Rust host builds the crates
from this repository.

## The product crates

| Crate                       | What it is                                                                                                                                                                          |
| --------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [`value`](./value.md)       | The binary codec and the Convex `Value` every boundary crosses                                                                                                                      |
| [`lsm`](./lsm.md)           | A log-structured key-value engine, the store's: immutable sorted segments and a two-slot manifest, each unit sealed under AES-256-GCM, over any file IO, its log the store's outbox |
| [`storage`](./storage.md)   | The device store: typed keyspaces over the log-structured engine, collaborative fields, search and queries                                                                          |
| [`sequence`](./sequence.md) | The collaborative fields' engine: the chunk core, the order-free fold, and model A's write law for every collaborative kind, the component's Wasm module among its builds           |
| [`seal`](./seal.md)         | End-to-end sealing on the device: device keys, keyrings and their signed logs, HPKE wraps, sender records and sealed values in frozen layouts                                       |
| [`remote`](./remote.md)     | The replication driver: a sans-IO state machine speaking Convex's sync protocol over the local store                                                                                |
| [`endpoint`](./endpoint.md) | The iroh-compatible endpoint every host runs, sans-IO: noq-proto under iroh's TLS, and the relay's protocol over a byte stream or a host's WebSocket                                |
| [`binding`](./binding.md)   | The call protocol every host speaks to the core: one generated binary encoding of the storage port's receiver table                                                                 |
| [`pack`](./pack.md)         | A device's pack: the immutable bytes its build installed beside the engine, and the manifest naming them                                                                            |
| [`icu`](./icu.md)           | ICU4C 77.1 over the ICU data Convex's runtime hands V8, read an item at a time from a device's pack                                                                                 |
| [`runtime`](./runtime.md)   | The runtime: QuickJS-ng, the one engine that runs an application's handlers, and its pack compiler                                                                                  |
| [`kernel`](./kernel.md)     | The core: the store, its replication client and the handlers that run an application's functions                                                                                    |
| [`host`](./host.md)         | The one host loop every native platform drives its core with, and the C and JNI ABIs iOS and Android call it through                                                                |
| [`node`](./node.md)         | The core as the Node and Bun addon and the browser module                                                                                                                           |

## What to build on

An application or a Rust host builds on `kernel`, the core, over `storage`, `remote`, `runtime`,
`seal`, `endpoint` and `value`. A native platform drives the core through `host`, whose C ABI and JNI are feature-gated
modules; the Node addon and the browser module are `node`.

## The relay

`crates/relay` is no device crate: it is the relay an operator runs for a deployment
([Running a relay](../../features/peers.md#running-a-relay)), a server on tokio, the Convex Rust client and
iroh-relay 1.7.0 with one patch (`crates/relay/iroh-relay.patch`). It is its own Cargo workspace, so
no device library links any of them, and it builds only through `node tools/build.ts relay`.

## What is never shipped

`bench/` (the bench binaries, their shared library and the counting allocator) and `tools/derive`
(the contract derivations) are the harness, described in [heap and bench](./heap-and-bench.md). They are never shipped, and the
product crates expose no feature for them but `counters`, which `tools/build.ts` refuses in a shipped build.
