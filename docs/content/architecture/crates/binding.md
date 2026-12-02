---
title: binding
description: The generated call table every host speaks to the core, and its adapters to the store and the replication driver.
---

`crates/binding` is the protocol between a host and the core. It holds the binary codec for every
type of the call table, generated from one TypeScript declaration, plus the routing of a call by
its operation number and the conversions between the wire types and the store's and driver's
own. Every transport carries its bytes unchanged: the Node and Bun addon, the browser module's
exports, the host's C ABI and JNI.

## The idea

Five languages call the core (Rust, TypeScript, Swift, Kotlin and the React Native module's
C++), and a call table written by hand in each would drift. The binding is an interface
definition compiled to every side: one declaration names each type and operation, and the
generator writes the Rust, TypeScript, Swift and Kotlin codecs from it. The bytes are the
`value` crate's binary codec, so a call costs one strict decode, and the contract identities
digest the declaration and the compiled surfaces, so two sides built from different declarations
refuse each other rather than misread each other.

## Where it sits

- **Depends on:** `value`, `storage`, `remote`.
- **Used by:** `kernel` (which answers calls and exchanges), `host`, `node` and `bench/core`.
  Its TypeScript twin is `packages/embedded/src/storage/call.ts`; the Swift and Kotlin twins are
  `Wire.swift` and `Wire.kt`. All four are generated from `BINDING_DECLARATION` in
  `packages/embedded/src/contract/binding.ts`.

## The declaration

`BINDING_DECLARATION` has four parts:

- **`types`**: records and unions over the scalars `bool`, `u32`, `i64`, `f64`, `str`, `bytes`,
  `json`, `value` and the rest, with list, map and optional modifiers.
- **`core`**: the exchange: `CoreInput` (what a host gives the core, among them calls, watches, frames, socket
  and transfer completions, auth tokens, the network's state, the pack to install, the workers
  of a storage scope: attach, ack, gone, heard, and a peer link's and a secret slot's
  completions: found, browsed, dialed, linked, received, unlinked, slotted, filled, emptied),
  `CoreEffect` (what the core releases, among them connect, send, close, auth, upload, download,
  fetch, publish, settle; attend and deposed for the scope's workers; browse, advertise, dial,
  transmit, unlink, slot, fill and empty for peers and slots)
  and `CoreAnswer` (how a call settles, among them committed, returned, threw, failed).
- **`performer`**: the effects a native platform performs itself and the completions it posts
  back, generated into `packages/platforms/react-native/cpp/ConvexEmbeddedPerformed.hpp`; the host splits each
  turn's reply by it.
- **`operations`**: the calls answered at once rather than through a turn: identity, reads, id
  lookups, the address book's entry for a peer, and file transfer chunks and appends. Operation
  numbers follow declaration order.

## Main types

| Item                                    | Role                                                                                    |
| --------------------------------------- | --------------------------------------------------------------------------------------- |
| `CoreInput`, `CoreEffect`, `CoreAnswer` | the exchange's types (generated, in `call.rs`)                                          |
| `CoreCall`                              | the core-mode calls: `BookRead`, `TransferChunk`, `TransferAppend`                      |
| `mode(op)`, `route(request)`            | whether an operation is a store call, a read, or a core call                            |
| `Handler`, `answer`                     | the store operations' trait and dispatcher; `EmbeddedStore` implements it (`store.rs`)  |
| `Readings`, `answer_reads`              | the `read` operation; the core implements `Readings` (`crates/kernel/src/reads.rs`)     |
| `run(store, request)`                   | answers one store call inside one store job                                             |
| `Reply`                                 | the reply framing: a status byte, then the answer or a `Failure`                        |
| `Failure`                               | a typed failure: lexicon code, refusal, message, name, data                             |
| `room`, `FRAME`                         | room a WebAssembly host reserves ahead of a reply for its queue header                  |
| `rows`, `values`                        | a page's rows and an encoded value walked into a host's sink without building a `Value` |

## Invariants

- **Both sides are generated from one declaration**, so a host and the core cannot drift. The
  storage and host contract identities digest the declaration and the compiled surfaces, so a
  change rotates them (`docs/spec/sync/contracts.yaml`).
- **A panic crosses as nothing.** A store call runs as a store job: a panic ends the instance and
  answers `EMBEDDED_INVARIANT` (`docs/spec/storage/end.md`, Panic).
- **Every failure is typed.** A `Failure` carries the lexicon code and refusal of the `StorageError`
  or `RemoteError` it came from (`docs/spec/errors/names.yaml`, Failure).

## Where the cost lives

- A decode is one strict `Reader` pass; each operation's answer function stays out of line.
- Replies are sized before they are written (`Writer::measure`), and page text and rows are handed
  over as pieces instead of joined, so a WebAssembly host reads them where they were built.
- The read operation reuses one answers vector across calls.
- Conversions to the store's and driver's types allocate owned strings and vectors per field;
  `Tick::from` builds a set of table names per tick.

## Further reading

- [Contracts and generated code](/architecture/contracts).
- [The value crate](/architecture/crates/value), whose codec every call is written in.
