# Contracts

A contract identity guards one boundary between things built or deployed apart.

## Derived

`tools/generate.ts` derives each identity from what a compiler, the encoder or the declarations say,
never source text: comments, formatting and body-only refactors never rotate one, a signature or
declaration edit always does, and no version is kept by hand.

## Identities

| Contract  | Guards                                                                  | Digest of                                                                                                                                                                                                                                                                                                        |
| --------- | ----------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `wire`    | a device's artifact against a deployment (`EMBEDDED_PROTOCOL_MISMATCH`) | the wire declaration's transport surface with each endpoint's validators, the limits and digest declarations, the bytes the Rust codec writes for fixed histories, rustdoc of `sequence`'s record, entry and answer items and `remote`'s push, pull, page and upload shapes, the TypeScript codec's declarations |
| `storage` | the package's JavaScript against its native or WASM artifact            | rustdoc of `binding`, `kernel`, `node`, `storage`, `value` (public item paths and signatures); the binding boundary's declarations; the binding, push, limits and digest declarations                                                                                                                            |
| `host`    | React Native, Swift and Kotlin against the host library                 | rustdoc of `host` with both ABIs, private items too; the React Native side's declarations; the four declarations `storage` digests                                                                                                                                                                               |
| `browser` | tabs and workers of different bundles coordinating one store            | the coordinator protocol's declarations: its frames and `Channel` layout                                                                                                                                                                                                                                         |
| `runtime` | a bytecode pack against its engine (`EMBEDDED_DEFINITION`)              | rustdoc of `runtime` and `pack`; the version and bytecode the vendored QuickJS-ng writes for a fixed program; the shim's natives, entry and port declarations; a fixed signed manifest's bytes, so a manifest layout change rotates it                                                                           |
| `outbox`  | a store's unsent writes against every later version                     | nothing: frozen (storage/outbox.md)                                                                                                                                                                                                                                                                              |

## Engine

A manifest names the `runtime` identity it was compiled under, and the engine refuses any other.

## Projection

Rustdoc is projected without docs, spans, source order or numeric ids, each type by its canonical
path; declarations are emitted without comments, and a side's boundary is only what its roots export
and those declarations name, transitively.

## Masked

An identity appearing in its own surface is masked, so the derivation is a fixed point.

## Limits

Every bound both languages enforce (Convex's document and transaction limits, the sequenced
protocol's) is declared once and generated as `LIMITS` and `value::Limits`; neither language keeps a
copy.

## Domains

Every hash is `H(domain, framed parts)` under a domain declared once and generated as `Domain` and
`Keyed`, whose constructor is private to the generated module in TypeScript and to the `value` crate
in Rust, so nothing names an unregistered domain.

## Hasher

Each language has one `Hasher`: SHA-256 with `u32` big-endian length framing, HMAC-SHA256 for a keyed
domain, one `Hex`; generation fails unless both reproduce each domain's digest over fixed parts.

## Calls

The generated call table holds both sides of every transport, the host's ABIs included, to the
binding declaration's operations.

## Header

The host's C header is generated from the Rust ABI; `tools/generate.ts` owns its tracked copy,
`--check` refuses drift, and no artifact build rewrites it.

## Performer

Effects and completions cross the header in the binding encoding, and React Native's reader and
writers for them are generated from the binding declaration's `performer`.

## Abi

Each ABI is a `host` feature: iOS builds `abi-c`, Android `abi-jni` (taking `abi-c`), and the
derivation `abi-jni`, so JNI signatures digest on the build host.

## Admit

Every platform hands the library the contracts it was generated with before opening a store
(`cem_admit`, JNI's `Native.admit`, the TurboModule's `admit`), and the library refuses a mismatch
`EMBEDDED_RUNTIME` alike on every host.

## Rebuilt

An incompatible artifact or store is rebuilt, never aliased, versioned by hand or translated; the
outbox alone is read across versions (storage/outbox.md, Frozen).
