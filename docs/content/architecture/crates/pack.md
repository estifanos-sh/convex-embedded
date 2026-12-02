---
title: pack
description: The device pack, the immutable bytes a build installs beside the engine, named by digest and read in place.
---

`crates/pack` names and reads a device's pack: the immutable bytes its build installed beside the
engine. A pack is a `Manifest` and its sections, each one file in one container format (`Dat`),
named by its digest. The bundler writes it; a host places its files; the runtime and ICU read
items from it synchronously, at their first use.

## The idea

An engine that parses JavaScript at startup pays for the parser twice: in the bytes it ships and
in the milliseconds each launch spends turning source into bytecode. [QuickJS](https://bellard.org/quickjs/) can serialize the
bytecode it compiles and load it back without parsing, so the parse can move to build time, where
the bundler runs. The pack is the result: everything a device's engine reads, compiled ahead of
time, in files named by their digests, beside a manifest that names the engine they were compiled
for. The engine's bytecode format is not stable across builds and QuickJS reads bytecode without
checking it, so a pack that names another engine is refused before anything is read.

The container is borrowed rather than invented: [ICU's common-data format (`.dat`)](https://unicode-org.github.io/icu/userguide/icu_data/), a table of
named items with their offsets, which ICU already reads in place from a memory map. Every section
uses it, so one reader serves the application's bytecode, the shim and ICU's own data. How the
pack compiler is built and why bytecode is compiled ahead of time is told on
[design history](/architecture/decisions).

## Where it sits

- **Depends on:** `sha2`; `ed25519-dalek` for manifest signatures; `libc` on Unix for memory mapping.
- **Used by:** `runtime`, `icu`, `kernel`, `storage` (in the browser, its OPFS files serve the
  pack), `host`, `node`, `bench/core`, `bench/gate` and `tools/derive`.

## Main types

| Type                | Role                                                                                                                                                                  |
| ------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `Manifest`          | the engine's digest, the module graph's and schema's digests, each section's name, digest and size, and, when the build had a key, that key and its Ed25519 signature |
| `Name`              | an entry name, `<section>/<item>`                                                                                                                                     |
| `Pack`, `Installed` | read access to an installed pack; a section opens at the first read of any of its entries                                                                             |
| `Place`, `Folder`   | the host's file access: `Folder` maps a directory's files, or an Android package's stored entries                                                                     |
| `Dat`               | the one container format (ICU's common-data offset table), written by `encode`                                                                                        |
| `Mapped`, `Memory`  | a section memory-mapped (Unix) or in memory                                                                                                                           |
| `Lease`             | bytes held in place for as long as a reader uses them                                                                                                                 |
| `Install`, `Origin` | placing a pack (Unix): each file streamed, verified and renamed into place, the manifest last                                                                         |
| `Verifier`          | a placed file's SHA-256, taken as it is copied in chunks: the one hash it gets before its name is trusted                                                             |
| `Error`             | `Missing`, `Engine`, `Absent`, `Malformed`, `Unwritten`, `Unsigned`                                                                                                   |

## Sections

| Section | Holds                                                                                    | Read by             |
| ------- | ---------------------------------------------------------------------------------------- | ------------------- |
| `app`   | the application's module bytecode, its entry, its function registry, its schema          | `runtime`, `kernel` |
| `shim`  | the runtime's JavaScript (Convex's globals and `ctx`), as bytecode                       | `runtime`           |
| `icu`   | Convex's ICU data (`dist/icu/icu.dat`), named by the manifest and taken from the package | `icu`               |

## Invariants

- **Never lazy over the network.** The host placed every section the manifest names, verifying
  each file's digest once as it was copied, before the device counted as ready. A read then
  answers the bytes, answers that the section holds no such item (`Absent`), or fails because no
  section is the name's, which is a packaging bug (`docs/spec/runtime/pack/manifest.yaml`, Verified).
- **A pack names its engine.** A manifest naming another engine's digest is refused before
  anything else is read. The engine's digest is the runtime contract, so a change to QuickJS or
  its bytecode format rotates it (`docs/spec/sync/contracts.yaml`, Identities).
- **Reads never hash.** Verification happens once, at placement.

## Where the cost lives

- An item read is a binary search of the container's table, O(log items).
- Natively a lease is a range of a memory map, so only the pages touched are read; resident
  memory is what the engine and ICU actually used.
- A section is hashed once, when placed.
- The `icu` section is the largest: Convex's whole ICU data, of which a device reads only the
  items `Intl` touches.

## Further reading

- [QuickJS-ng](https://github.com/quickjs-ng/quickjs), QuickJS-ng project: the engine whose bytecode the pack holds; [QuickJS-ng documentation](https://quickjs-ng.github.io/quickjs/), QuickJS-ng project.
- [ICU Data](https://unicode-org.github.io/icu/userguide/icu_data/), ICU documentation: ICU's `.dat` packaging, the container format every section uses.
- [FIPS 180-4, Secure Hash Standard](https://csrc.nist.gov/pubs/fips/180-4/upd1/final), NIST: the digest that names each section.
- [Design history](/architecture/decisions).
