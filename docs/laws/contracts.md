# Contracts

A contract identity guards one boundary between things built or deployed apart. `scripts/generate.ts`
derives every identity from what a compiler, the encoder, or the declaration (`packages/embedded/src/contract/declaration.ts`, evaluated by Node) says, never from source text:
comments, formatting and body-only refactors never rotate one, and an edit to a signature or a
declaration cannot fail to. There is no hand-kept version number to forget.

| Contract  | Guards                                                                                  | Digest of                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| --------- | --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `wire`    | a device's artifact against a deployment (`EMBEDDED_PROTOCOL_MISMATCH`)                 | `WIRE_DECLARATION`'s transport surface (with the digest of each endpoint's exported validators, `scripts/contract/validators.ts`), `LIMITS_DECLARATION` and `DIGEST_DECLARATION`; the sha256 of the records and entries the Rust codec writes for its fixed histories (`crates/bench/src/derive/frames.rs`, run at derivation time); rustdoc JSON of the `sequence` crate's record, entry and answer items and the `remote` crate's push, pull, page and upload shapes; the declarations `tsc` emits for the TypeScript codec (`src/sequence/op.ts`)                                                                                       |
| `storage` | the package's JavaScript against its native or WASM artifact                            | rustdoc JSON of `binding`, `device`, `node`, `storage` and `value` (public item paths and signatures), the declarations `tsc` emits for the binding's boundary (`src/storage/call.ts`, `native.ts`, `loop.ts`, `artifact.ts`), and `BINDING_DECLARATION`, `PUSH_DECLARATION`, `LIMITS_DECLARATION` and `DIGEST_DECLARATION`                                                                                                                                                                                                                                                                                                                |
| `mobile`  | the React Native JavaScript against the mobile library                                  | rustdoc JSON of `mobile` and `host` (private items too: the crates are the bridge), the React Native side's emitted declarations (`specs/NativeConvexEmbedded.ts`, `src/native/runtime.ts`, `handle.ts`, `store.ts`, `loop.ts`), and `BINDING_DECLARATION`, `PUSH_DECLARATION`, `LIMITS_DECLARATION` and `DIGEST_DECLARATION`, as `storage` does                                                                                                                                                                                                                                                                                           |
| `browser` | tabs and workers of different bundles coordinating one store                            | the emitted declarations of the coordinator protocol's boundary (`src/browser/coordinator/protocol.ts`, `src/worker/protocol.ts`, `src/worker/identity.ts`): its frames and its `Channel` layout                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| `script`  | an application's bytecode pack against the engine that loads it (`EMBEDDED_DEFINITION`) | rustdoc JSON of `script` (the handler port's engine half) and `pack` (the manifest's reader); the sha256 of the version and bytecode the vendored QuickJS-ng writes for a fixed program (`crates/bench/src/derive/bytecode.rs`, run at derivation time), since QuickJS reads bytecode unchecked; the declarations `tsc` emits for the shim's side (`src/device/engine.ts`, the natives and entry the engine and the shim agree on, and `src/device/context/port.ts`, the port's operations). A pack's manifest names the identity it was compiled under as its engine, the manifest format's version, and `Engine::open` refuses any other |

The rustdoc projection drops docs, spans, source order and rustdoc's numeric ids and names every
type by its canonical path. Declarations are emitted with comments removed, and a side's boundary is only what its roots export and those declarations name, transitively (`scripts/contract/reach.ts`): tsc emits every module a root imports, a body's imports too, and a module the boundary never names moves no identity. A generated identity that appears
in its own surface (a public constant, a literal type) is masked, so the derivation is a fixed
point. Every bound both languages enforce (Convex's document and transaction limits, the sequenced
protocol's) is declared once, in `LIMITS_DECLARATION` (`src/contract/limits.ts`), which the `wire`,
`storage` and `mobile` identities digest, and generated as `LIMITS` (`src/lib/limits.ts`) and
`value::Limits` (`crates/value/src/limits.rs`); neither language declares a copy. Every hash
is `H(domain, framed parts)` under a domain declared once, in `DIGEST_DECLARATION`
(`src/contract/digest.ts`), which the `wire`, `storage` and `mobile` identities digest, and
generated as `Domain` and `Keyed` in both languages (`src/lib/domain.ts`,
`crates/value/src/domain.rs`); a domain's constructor is private to its generated module in
TypeScript and to the `value` crate in Rust (`crates/value/src/digest.rs`), so no derivation
beyond them can name an unregistered one. Each language has one `Hasher` (`src/lib/digest.ts`,
`crates/value/src/digest.rs`): SHA-256 with `u32` big-endian length framing, HMAC-SHA256 for a
keyed domain, and one `Hex`.
`scripts/generate.ts` derives each domain's digest over fixed parts (`crates/value/src/digests.txt`)
and fails unless both languages' `Hasher` reproduce it. The generated call table (`crates/binding/src/call.rs`, `src/storage/call.ts`) holds both sides of
every transport, the mobile bridge's included, to `BINDING_DECLARATION`'s operations. A store's physical layout is not a contract: the store derives its layout identity at
runtime from the manifests of its keyspaces (each table's name and tag, the key and record
encodings) and the bytes its record codecs write (`StoreContract`): a
record of every kind, and of every enum variant, optional branch and bootstrap state a codec
writes differently, is written from fixed values by the product's own writers
(`storage::Samples`, `crates/storage/src/store/records.rs`; each enum's samples a chain through a
match over its variants, each bootstrap state key's values an enum, so a new one does not compile
unsampled). `scripts/generate.ts` writes their bytes to `crates/storage/src/keyspace/records.txt`, which
`PINNED` digests at compile time, so a codec change moves the identity at the next generate and
`node scripts/generate.ts --check` refuses a stale file. It refuses a store written under
another as `incompatible`: `EMBEDDED_STORE_INCOMPATIBLE`, with the store preserved until the application resets
it. Writes the old store never sent cannot be offered across a layout change.

The mobile C header (`crates/mobile/include/convex_embedded_mobile.h`) is generated by cbindgen
from the Rust ABI, whose performer table and completion functions
(`crates/mobile/src/performer.rs`) are generated from the binding declaration's `performer`, one
function per effect a native platform performs and one per input that completes one. Cargo writes
the header only to its build output; `scripts/generate.ts` owns the
tracked copy, and `--check` refuses drift. Building a shipped artifact never rewrites that copy.
ABI reflection enables the mobile crate's `abi` feature so JNI signatures are compiled and
digested on the build host too. Shipped mobile builds disable default features and do not enable
that reflection feature.

Do not add compatibility aliases, numeric identity forms, hand-maintained protocol versions, or
translation paths for retired layouts; an incompatible artifact or store is rebuilt.
