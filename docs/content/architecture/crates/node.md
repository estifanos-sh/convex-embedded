---
title: node
description: The core as the Node and Bun addon, on the native host's loop, and as the browser's WebAssembly module, called synchronously from JavaScript.
---

`crates/node` builds the core for the JavaScript hosts in two shapes: an N-API addon that Node
and Bun load in a worker thread, and a WASI reactor module the browser's worker instantiates
(`web.rs`, built for `wasm32-wasip1`). The addon opens each store on the native host's loop, as
iOS and Android do (`hosted.rs`, `docs/spec/runtime/addon.yaml`, Hosted): the `host` crate's thread
runs the core, its clock, its sync thread and its peer endpoint, and hands each turn's reply to
the worker, whose performer answers the platform's effects. The module drives `kernel::Core`
synchronously on the calling thread: one encoded call in and one encoded reply out
(`Core::call`), and one exchange a turn carrying the core's inputs and effects (`Core::exchange`),
the JavaScript loop in `packages/embedded/src/storage/loop.ts` its loop; it syncs fences inline.

## The idea

The JavaScript hosts reach the same core as the native ones, compiled two ways. In Node and Bun it
is an N-API addon; in the browser it is a WebAssembly module built for WASI (`wasm32-wasip1`) as a
reactor, a module that exports functions to call rather than a program with a `main`. The
browser's durable files are the Origin Private File System's synchronous access handles, which a
dedicated worker may open and read and write at an offset without awaiting, so the store's file
interface stays synchronous and the core runs unchanged. The worker opens every handle before the
module starts, and the module's file calls are imports over those handles
(`crates/storage/src/opfs.rs`).

## Where it sits

- **Depends on:** `kernel`, `binding`, `storage`, `pack`, `value` (its `region` allocator); `napi`
  and `host` (its loop, endpoint and sync thread) for the addon; `endpoint` (relayed over the worker's WebSocket) and
  `bytes` for the module; `heap` with the `heap` feature.
- **Used by:** no Rust crate. `packages/embedded/src/storage/artifact.ts` loads the addon;
  `packages/embedded/src/browser` loads the module.

## Entry points

| Addon (`addon.rs`, `hosted.rs`)   | Module (`web.rs`)                                      | Role                                      |
| --------------------------------- | ------------------------------------------------------ | ----------------------------------------- |
| `Host.open`                       | `core_open`                                            | open a store under its key                |
| `Host.call(request, tail?)`       | `core_call`                                            | a call (a promise on the addon)           |
| `Host.give(inputs)`               | `core_exchange`                                        | inputs; one turn on the module            |
| `Host.close`, `Host.delete`       | `core_close`                                           | close (both); delete a store (addon only) |
| `bindingContractId`, `contractId` | `binding_contract_id`, `contract_id`                   | the identities the package checks         |
| `dial`                            | `dial`                                                 | the deployment's sync URL and header      |
|                                   | `pack_verifier_*`, `binding_alloc`/`free`/`release`    | pack hashing; memory                      |
|                                   | `endpoint_open`, `endpoint_exchange`, `endpoint_close` | the peer endpoint (the host's on Node)    |

On the module, time arrives as monotonic and wall milliseconds on every call and entropy as 32
bytes at open; the addon's host reads its own clock. Each store opens under its key, read from the
host's secret slot. Both shapes install
`value::region::Regions` as their allocator, so a core turn's blocks come from a region its end
returns (a build with `heap` counts over the same regions). The module's reply is a table of runs over the buffers it was built in, so page text and rows are read
where they lie in the module's memory rather than copied out. In the browser the module's files are
the OPFS handles the worker opened (`crates/storage/src/opfs.rs`), and ICU is a second module.

The module's endpoint (`web/endpoint.rs`) is `crates/endpoint` relayed only, its relay riding a
WebSocket the worker opens (`packages/embedded/src/browser/endpoint.ts`). The module decides and
the worker performs: each `endpoint_exchange` takes the worker's orders (a dial, a link's bytes,
the socket's open, message and close, the network and visibility) and answers whether to open or
let go of the socket, the events, the relay messages owed and the one instant to wake it at, QUIC's
deadline or the end of Convex's reconnect wait. A browser WebSocket sends no `Authorization`
header, so a relay that requires a token is not reachable from the browser.

## Invariants

- **A panic fails the store**: on the addon the host's pass catches it and answers
  `EMBEDDED_INVARIANT`; in the browser the module traps and the worker abandons the store
  (`docs/spec/storage/end.md`, Unwind, Trap).
- **A pack is verified once, in chunks**, as the worker places it (`docs/spec/runtime/pack/manifest.yaml`, Verified).
- **The package checks both identities** before using an artifact, and refuses a mismatch with
  `EMBEDDED_RUNTIME` (`docs/spec/sync/contracts.yaml`, Identities).

## Where the cost lives

- `core_exchange` reads its inputs in place from a block the worker keeps in the module's memory.
- An addon call with a `tail` joins request and tail into one buffer: one extra copy.
- An addon call crosses to the host's thread and back: two thread wakes.
- Opening a store in the module reuses the first closed core's slot, found by a scan over the
  open cores, so opening and closing never grows the table.

## Further reading

- [WASI](https://wasi.dev/), WebAssembly and [wasi-sdk](https://github.com/WebAssembly/wasi-sdk), WebAssembly: the target and toolchain the browser module and its C sources are built with.
- [Origin private file system](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system), MDN; [FileSystemSyncAccessHandle](https://developer.mozilla.org/en-US/docs/Web/API/FileSystemSyncAccessHandle), MDN: the sync access handles the browser's store files are.
- The [browser](../../platform/browser.md) and [Node and Bun](../../platform/node.md) platform pages.
