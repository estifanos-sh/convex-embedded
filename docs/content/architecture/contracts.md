---
title: Contracts and generated code
description: What tools/generate.ts derives from the declarations, the contract identities that keep artifacts in agreement, and when they rotate.
---

Several pieces of the system are built separately and must agree byte for byte: the device and
the deployment, the package's JavaScript and the native or WebAssembly artifact it loads, the React
Native module and the host library, two browser tabs, and a pack and the engine that runs it.
Each agreement is a **contract identity**, a digest derived from what the two sides declare and
compile, and every side compares it before it trusts the other. The code both sides need is
generated from the same declarations, so they cannot drift.

## The declarations

They are TypeScript modules in `packages/embedded/src/contract/`, evaluated by
`node tools/generate.ts`:

| Declaration                                | File             | Declares                                                            |
| ------------------------------------------ | ---------------- | ------------------------------------------------------------------- |
| `WIRE_DECLARATION`                         | `declaration.ts` | the deployment endpoints (`embedded:pull`, `push`) and their bounds |
| `BINDING_DECLARATION`                      | `binding.ts`     | the call table a host speaks to the core, and the host performer    |
| `PUSH_DECLARATION`                         | `push.ts`        | the push record's codec                                             |
| `LIMITS_DECLARATION`, `CLOCKS_DECLARATION` | `limits.ts`      | Convex's limits and the protocol's clock constants                  |
| `DIGEST_DECLARATION`                       | `digest.ts`      | every hash domain                                                   |

## What generate.ts writes

| Output                                                                                                                                                                   | From                                                            |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------- |
| `crates/binding/src/call.rs`, `packages/embedded/src/storage/call.ts`, `Wire.kt`, `Wire.swift`                                                                           | `BINDING_DECLARATION`                                           |
| `packages/embedded/cpp/ConvexEmbeddedPerformed.hpp`                                                                                                                      | its `performer` section                                         |
| `crates/host/include/convex_embedded_host.h`                                                                                                                             | cbindgen, over `host`                                           |
| `crates/storage/src/types/push.rs`                                                                                                                                       | `PUSH_DECLARATION`                                              |
| `crates/value/src/limits.rs`, `packages/embedded/src/lib/limits.ts`, `Limits.kt`, `Limits.swift`                                                                         | the limits and clocks                                           |
| `crates/value/src/domain.rs`, `packages/embedded/src/lib/domain.ts`, `crates/value/src/digests.txt`                                                                      | `DIGEST_DECLARATION`                                            |
| `packages/embedded/src/contract/generated.ts`, `crates/storage/src/contract.rs`                                                                                          | the wire declaration and the derived identities                 |
| `crates/runtime/src/contract.rs`, `bundler/contract.ts`, `storage/contract.ts`, `native/contract.ts`, `browser/coordinator/contract.ts`, `Contract.kt`, `Contract.swift` | the derived identities                                          |
| `crates/storage/src/keyspace/records.txt`                                                                                                                                | sample bytes of every store record, from `bench derive records` |
| `packages/embedded/src/lib/icu.ts`                                                                                                                                       | the pinned ICU data file                                        |

The same run also runs Convex's code generation for the component and the demo application, builds
the package, and writes each application's generated modules (below). A file under `_generated/`
or named above is never edited by hand.

## The identities

| Identity    | Holds together                                               | Derived from                                                                                                                                                              |
| ----------- | ------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **wire**    | the device artifact and the deployment                       | the endpoints' surface and validators, limits, digests, the `sequence` and `remote` wire types, frame bytes                                                               |
| **storage** | the package's JavaScript and the addon or WebAssembly module | the binding and push declarations, limits, digests, `binding`, `kernel`, `node`, `storage`, `value`, and `storage/{call,native,loop,artifact}.ts`                         |
| **host**    | the React Native module and the host library                 | the binding and push declarations, limits, digests, `host` with its ABIs, the TurboModule's spec and `native/`'s runtime and handle                                       |
| **browser** | tabs and workers coordinating one store                      | the coordinator's and the worker's protocols and runtime identity                                                                                                         |
| **runtime** | a pack's bytecode and the QuickJS engine                     | `runtime` and `pack`, the shim's engine and port modules, the bytecode QuickJS-ng writes for a fixed program, a fixed signed manifest's bytes, and the QuickJS-ng patches |

Each identity is `sha256:` of a canonical JSON object holding what was declared and what was
compiled: rustdoc's JSON of the listed crates' public items, and the TypeScript declarations the
boundary modules export. Every `sha256:` value inside that object is masked before hashing, which
is what lets the identities be written into the very files they digest. So an identity moves when
a declaration, a public Rust signature, a boundary TypeScript type, an endpoint's validator, the
frame bytes or the bytecode changes, and never for a comment or formatting.

## Where each is checked

- **Wire.** The device's first request on a session is `embedded:pull` with `kind: "identity"`,
  carrying its wire identity; a deployment serving another refuses with
  `EMBEDDED_PROTOCOL_MISMATCH`, met by that read or any later round trip. The core stops only the
  embedded lanes: every query that reads the deployment's copy answers from the store as offline,
  writes stay queued on the device, and the deployment's own functions run on the open session,
  whose identity read stays subscribed, so a deploy, a reconnect or a `start` that answers it with
  this build's contract attaches the device. Every push, page and pull request carries the
  identity again.
- **Storage.** `Artifact.decode` compares the artifact's `bindingContractId` and `contractId` with
  the package's before using it, and refuses with `EMBEDDED_RUNTIME`.
- **Mobile.** `MobileRuntime.open` (React Native) compares the bridge, wire and storage
  identities; Swift's `Core.admit` and Kotlin's `Device.open` do the same.
- **Browser.** Every coordination frame is stamped with the browser identity; a tab running a
  different build fails with `EMBEDDED_RUNTIME`.
- **Runtime.** A pack's manifest begins with the engine's digest; `pack::Manifest::decode` refuses
  any other, and the bundler checks the same bytes after compiling.

## Rotation

The system is unreleased, and nothing ships for compatibility: a change that moves an identity
deletes the old path, with no alias or translation (`docs/spec/sync/contracts.yaml`, Rebuilt; the
Principles). After a change, `node tools/generate.ts` rewrites every output that drifted and
the new identity takes effect in every artifact built from it. A deployment and a device on
different wire identities refuse each other until both are rebuilt.

Two identities are not derived by the generator:

- **The store's layout.** `StoreContract` hashes the store's manifests, including the digest of
  `records.txt`. A store whose layout another build wrote is emptied and reopened at open.
- **The outbox.** The file of unsent writes (`crates/storage/src/outbox.rs`) never changes format
  ([storage](/architecture/crates/storage#the-idea); `docs/spec/storage/outbox.md`, Frozen).

## The check

`node tools/generate.ts --check` regenerates in memory and fails on any drift in the outputs
above or in `records.txt`, and checks that Rust and TypeScript reproduce every digest fixture. It
does not check Convex's own `_generated` output or the application files.

## The application's generated files

For each application, the bundler writes these into `convex/_embedded/`, the one place an application imports generated code from:

- **`_embedded/contract.ts`**: the schema, the device manifest, the module graph's hash and which
  modules are device-only. The manifest carries the builders' analysis,
  and `defineEmbedded` refuses `EMBEDDED_DEFINITION` when the schema it is handed analyzes
  otherwise, so a `schema.ts` deployed without regenerating fails at deploy.
- **`_embedded/local.ts`**: the `local` builders of the device-only functions.
- **`_embedded/transport/<module>.ts`**: one module per application module with replicated
  functions, exporting each function's transport, which a device's records replay through; a
  deploy of an application module it was not generated from fails as Convex analyzes it.
- **`_embedded/<module>.ts`**: the builders the application module imports, `replicated` and
  `revisions` and the types `QueryCtx`, `MutationCtx` and `DataModel` over the replicated tables, over a manifest of the module's own functions and every function a reference in its
  import closure can name, each by its kind (`"query"`, `"mutation"`, or `"remote "` and its kind).
  Convex deploys it as a module that registers no function, and a function added to one module
  changes only that module's bundle, its transport's and `embedded.ts`'s.
- **`_embedded/schema.ts`**: the schema's analysis (what it places where, and the device store's
  tables) as JSON text, which the builders and `_settle` read in place of `schema.ts`, so a nested
  context evaluates none of the schema's validators. Convex's CLI deploys no module named
  `schema.ts`.
