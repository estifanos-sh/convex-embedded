---
title: node
description: The core as the Node and Bun addon and as the browser's WASM module, called synchronously from JavaScript.
---

`crates/node` builds the core for the JavaScript hosts in two shapes: an N-API addon that Node
and Bun load in a worker thread (`addon.rs`), and a WASI reactor module the browser's worker
instantiates (`web.rs`, built for `wasm32-wasip1`). Both drive `kernel::Core` synchronously on the
calling thread: one encoded call in and one encoded reply out (`Core::call`), and one exchange a
turn carrying the core's inputs and effects (`Core::exchange`). There is no host loop here: the
JavaScript loop in `packages/embedded/src/storage/loop.ts` is the loop, and its performer answers
the effects.

## Where it sits

- **Depends on:** `kernel`, `binding`, `storage`, `pack`; `napi` for the addon; `heap` with the
  `heap` feature.
- **Used by:** no Rust crate. `packages/embedded/src/storage/artifact.ts` loads the addon;
  `packages/embedded/src/browser` loads the module.

## Entry points

| Addon (`addon.rs`)                       | Module (`web.rs`)                                     | Role                               |
| ---------------------------------------- | ----------------------------------------------------- | ---------------------------------- |
| `Store.open`                             | `core_open`                                           | open a store                       |
| `Store.call(mono, wall, request, tail?)` | `core_call`                                           | a call answered at once            |
| `Store.exchange(mono, wall, inputs)`     | `core_exchange`                                       | one turn                           |
| `Store.close`, `delete`                  | `core_close`                                          | close; delete a store              |
| `bindingContractId`, `contractId`        | `binding_contract_id`, `contract_id`                  | the identities the package checks  |
|                                          | `sync_url`, `pack_verifier_*`, `binding_alloc`/`free` | the dial URL; pack hashing; memory |

Time arrives as monotonic and wall milliseconds on every call; entropy as 32 bytes at open. The
module's reply is a table of runs over the buffers it was built in, so page text and rows are read
where they lie in the module's memory rather than copied out. In the browser the module's files are
the OPFS handles the worker opened (`crates/storage/src/opfs.rs`), and ICU is a second module.

## Invariants

- **A store job's panic ends the instance**: the addon answers `EMBEDDED_INVARIANT` from the job
  boundary; in the browser the module traps and the worker abandons the store (Settlement and
  durability).
- **A pack is verified once, in chunks**, as the worker places it (Engine, "Pack").
- **The package checks both identities** before using an artifact, and refuses a mismatch with
  `EMBEDDED_RUNTIME` (Contracts).

## Where the cost lives

- `core_exchange` reads its inputs in place from a block the worker keeps in the module's memory.
- An addon call with a `tail` joins request and tail into one buffer: one extra copy.
- Opening a store finds a free slot by a scan over open stores.
