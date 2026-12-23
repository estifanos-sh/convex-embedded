---
title: Contracts and generated code
description: What tools/generate.ts derives from the declarations, the contract identities that keep artifacts in agreement, and when they rotate.
---

Several pieces of the system are built separately and must agree byte for byte: the device and
the deployment, two devices sharing a session, the package's JavaScript and the native or
WebAssembly artifact it loads, the React Native module and the host library, two browser tabs, and
a pack and the engine that runs it. Each agreement is a **contract identity**, a digest derived from
what the two sides declare and compile, and every side compares it before it trusts the other. The
code both sides need is generated from the same declarations, so they cannot drift.

## The declarations

They are TypeScript modules in `packages/embedded/src/contract/`, evaluated by
`node tools/generate.ts`:

| Declaration                                | File             | Declares                                                                                   |
| ------------------------------------------ | ---------------- | ------------------------------------------------------------------------------------------ |
| `WIRE_DECLARATION`                         | `declaration.ts` | the deployment endpoints (`embedded:pull`, `embedded:push`) and their bounds               |
| `BINDING_DECLARATION`                      | `calls.ts`       | the call table a host speaks to the core, and the host performer                           |
| `PUSH_DECLARATION`                         | `push.ts`        | the push record's codec                                                                    |
| `SEAL_DECLARATION`                         | `seal.ts`        | the sealed layouts: keyring entries and their ops, wraps, sender records, envelope headers |
| `LIMITS_DECLARATION`, `CLOCKS_DECLARATION` | `limits.ts`      | Convex's limits and the protocol's clock constants                                         |
| `DIGEST_DECLARATION`                       | `digest.ts`      | every hash domain                                                                          |
| `EMBEDDED_ERROR_CODES`                     | `codes.ts`       | the typed error codes                                                                      |

The endpoints' validators are not declared: the generator digests what `embedded:pull` and
`embedded:push` export as their argument and return validators, so a change to the endpoints'
surface rotates the wire identity by itself.

## What generate.ts writes

| Output                                                                                                                                                                   | From                                                      |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------- |
| `crates/binding/src/call.rs`, `packages/embedded/src/storage/call.ts`, `Wire.kt`, `Wire.swift`                                                                           | `BINDING_DECLARATION`                                     |
| `crates/host/include/convex_embedded_host.h`                                                                                                                             | cbindgen, over `host`                                     |
| `crates/storage/src/types/push.rs`                                                                                                                                       | `PUSH_DECLARATION`                                        |
| `crates/seal/src/layout.rs`, `packages/embedded/src/lib/sealed.ts`                                                                                                       | `SEAL_DECLARATION`                                        |
| `crates/value/src/limits.rs`, `packages/embedded/src/lib/limits.ts`, `Limits.kt`, `Limits.swift`                                                                         | the limits and clocks                                     |
| `crates/storage/src/files.rs`, `packages/embedded/src/lib/files.ts`                                                                                                      | `FILES_DECLARATION`                                       |
| `crates/value/src/domain.rs`, `packages/embedded/src/lib/domain.ts`, `crates/value/src/digests.txt`                                                                      | `DIGEST_DECLARATION`                                      |
| `ErrorCode.swift`, `EmbeddedErrorCode.kt`                                                                                                                                | `EMBEDDED_ERROR_CODES`                                    |
| `packages/embedded/src/contract/generated.ts`, `crates/storage/src/contract.rs`                                                                                          | the wire declaration and the derived identities           |
| `crates/runtime/src/contract.rs`, `bundler/contract.ts`, `storage/contract.ts`, `native/contract.ts`, `browser/coordinator/contract.ts`, `Contract.kt`, `Contract.swift` | the derived identities                                    |
| the wire identity inside `packages/embedded/src/component/_generated/component.ts`                                                                                       | the derived wire identity                                 |
| the React Native module's `Slot.kt` and `Slot.swift`                                                                                                                     | the Kotlin and Swift libraries' secret slots              |
| `crates/storage/src/keyspace/records.txt`                                                                                                                                | sample bytes of every store record, from `derive records` |
| `packages/embedded/src/lib/icu.ts`                                                                                                                                       | the pinned ICU data file                                  |

The same run also runs Convex's code generation for the component and the demo application, builds
the package, and writes each application's generated modules (below). A file under `_generated/`
or named above is never edited by hand.

## The identities

| Identity    | Holds together                                                    | Derived from                                                                                                                                                              |
| ----------- | ----------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **wire**    | the device artifact and the deployment, and two devices on a link | the endpoints' surface and validators, limits, digests, the `sequence` and `remote` wire types, the component's schema, the sequence codec's frame bytes                  |
| **storage** | the package's JavaScript and the addon or WebAssembly module      | the binding, push and seal declarations, limits, digests, `binding`, `kernel`, `node`, `storage`, `value`, and `storage/{call,native,loop,artifact}.ts`                   |
| **host**    | React Native, Swift and Kotlin and the host library               | the binding, push and seal declarations, limits, digests, `host` with its ABIs, the TurboModule's spec and `native/`'s runtime and handle                                 |
| **browser** | tabs and workers coordinating one store                           | the coordinator's and the worker's protocols and runtime identity                                                                                                         |
| **runtime** | a pack's bytecode and the QuickJS engine                          | `runtime` and `pack`, the shim's engine and port modules, the bytecode QuickJS-ng writes for a fixed program, a fixed signed manifest's bytes, and the QuickJS-ng patches |

Each identity is `sha256:` of a canonical JSON object holding what was declared and what was
compiled: rustdoc's JSON of the listed crates' public items, and the TypeScript declarations the
boundary modules export. Every `sha256:` value inside that object is masked before hashing, which
is what lets the identities be written into the very files they digest. So an identity moves when
a declaration, a public Rust signature, a boundary TypeScript type, an endpoint's validator, the
frame bytes or the bytecode changes, and never for a comment or formatting
(`docs/spec/sync/contracts.yaml`, Derived, Identities).

## Where each is checked

- **Wire.** A device says its wire identity once a session, never once a call: its identity read
  (`embedded:pull` `identity`) offers it, and one standing `contract` read names it, which a
  deployment serving another refuses with `EMBEDDED_PROTOCOL_MISMATCH`; every push names it again
  (`docs/spec/sync/contracts.yaml`, Said). On a mismatch the core stops only the embedded lanes:
  every query that reads the deployment's copy answers from the store as offline, writes stay
  queued on the device, and the deployment's own functions run on the open session, whose identity
  read stays subscribed, so a deploy, a reconnect or a `start` that answers it with this build's
  contract attaches the device (`docs/spec/sync/replication.yaml`, Mismatch). The component stamps
  the wire identity its state was written under; a deployment whose stamp names another resets its
  state first, refusing every device call on it meanwhile (`docs/spec/sync/reset.md`, Stamp,
  Refused). Between two devices, the wire identity and the schema hash are the application protocol
  each end offers in a link's TLS handshake, so a peer of another build is refused before a byte
  of the session is sent (`docs/spec/sync/peers.yaml`, Gated).
- **Storage.** `Artifact.decode` compares the artifact's `bindingContractId` and `contractId` with
  the package's before using it, and refuses with `EMBEDDED_RUNTIME`.
- **Mobile.** `MobileRuntime.open` (React Native) compares the bridge, wire and storage
  identities; Swift's `Core.admit` and Kotlin's `Device.open` do the same
  (`docs/spec/sync/contracts.yaml`, Admit).
- **Browser.** Every coordination frame is stamped with the browser identity; a tab running a
  different build fails with `EMBEDDED_RUNTIME`.
- **Runtime.** A pack's manifest begins with the engine's digest; `pack::Manifest::decode` refuses
  any other with `EMBEDDED_DEFINITION`, and the bundler checks the same bytes after compiling, so a
  pack compiler built for another engine is refused at build time.

## Rotation

The system is unreleased, and nothing ships for compatibility: a change that moves an identity
deletes the old path, with no alias or translation (`docs/spec/sync/contracts.yaml`, Rebuilt; the
Principles). After a change, `node tools/generate.ts` rewrites every output that drifted and
the new identity takes effect in every artifact built from it. A deployment and a device on
different wire identities refuse each other until both are rebuilt.

Three agreements are not derived by the generator:

- **The store's layout.** `StoreContract` hashes the store's manifests, including the digest of
  `records.txt`. A store whose layout another build wrote is emptied and reopened at open, its
  outbox carrying every unsent write across (`docs/spec/storage/layout.md`, Emptied).
- **The outbox.** The file of unsent writes, which is also the store's log
  (`crates/storage/src/outbox.rs`), is frozen from the stable release (1.0): from then each version
  of its format is read by every later version, so a build that cannot read the store still
  replays the writes it never sent. Before 1.0 a store of another outbox format is emptied with
  its outbox ([storage](./crates/storage.md); `docs/spec/storage/outbox.md`, Frozen).
- **Sealed data.** Envelopes, wraps, sender records and keyring entries are written only by
  members' devices, under keys no later version can re-seal, so from 1.0 their layouts are frozen too:
  a new algorithm or layout is a new version beside the old, and every later version reads each one
  (`docs/spec/fields/sealed.yaml`, Frozen).

## The check

`node tools/generate.ts --check` regenerates in memory and fails on any drift in the outputs
above or in `records.txt`, and checks that Rust and TypeScript reproduce every digest fixture. It
does not check Convex's own `_generated` output or the application files.

## The application's generated files

For each application, the bundler writes these into `convex/_embedded/`, the one place an
application imports generated code from:

- **`_embedded/contract.ts`**: the schema, the device manifest, the module graph's hash and which
  modules are device-only. The manifest carries the builders' analysis, and `defineEmbedded`
  refuses `EMBEDDED_DEFINITION` when the schema it is handed analyzes otherwise, so a `schema.ts`
  deployed without regenerating fails at deploy.
- **`_embedded/local.ts`**: the `local` builders of the device-only functions.
- **`_embedded/transport/<module>.ts`**: one module per application module with replicated
  functions, exporting each function's transport, which a device's records replay through and a
  page's reads run through; a deploy of an application module it was not generated from fails as
  Convex analyzes it.
- **`_embedded/transport/_settle.ts`**: the functions a push's settle calls between the
  application and the component, which read the application's rows on the component's behalf, and
  the one that counts what a schedule of another component's function reads before a call handed a
  limit makes it.
- **`_embedded/<module>.ts`**: the builders the application module imports, `replicated` and
  `revisions` and the types `QueryCtx`, `MutationCtx` and `DataModel` over the replicated tables,
  over a manifest of the module's own functions and every function a reference in its import
  closure can name, each by its kind (`"query"`, `"mutation"`, `internal` before an internal one's,
  or `remote` and its kind). Convex deploys it as a module that registers no function, and a
  function added to one module changes only that module's bundle, its transport's and
  `embedded.ts`'s.
- **`_embedded/schema.ts`**: the schema's analysis (what it places where, and the device store's
  tables) as JSON text, which the builders and `_settle` read in place of `schema.ts`, so a nested
  context evaluates none of the schema's validators. Convex's CLI deploys no module named
  `schema.ts`.
- **`_embedded/keyrings.ts`**: the deployment's keyring functions for sealed fields (`append`,
  `entries`, `recipients`, `wrap`, `senders`, `find`).
- **`_embedded/keys.ts`**: references to the device's own key functions (its key state, its
  devices, unlocking), which only the device answers.
