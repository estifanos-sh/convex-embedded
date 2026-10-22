---
title: pack
description: The device pack, the immutable bytes a build installs beside the engine, named by digest and read in place.
---

`crates/pack` names and reads a device's pack: the immutable bytes its build installed beside the
engine. A pack is a `Manifest` and its sections, each one file in one container format (`Dat`),
named by its digest. The bundler writes it; a host places its files; the runtime and ICU read
items from it synchronously, at their first use.

## Where it sits

- **Depends on:** `sha2`; `libc` on Unix for memory mapping.
- **Used by:** `runtime`, `icu`, `kernel`, `storage` (in the browser, its OPFS files serve the
  pack), `host`, `node`, `mobile`, `bench`.

## Main types

| Type                | Role                                                                                                 |
| ------------------- | ---------------------------------------------------------------------------------------------------- |
| `Manifest`          | the engine's digest, the module graph's and schema's digests, then each section's name, digest, size |
| `Name`              | an entry name, `<section>/<item>`                                                                    |
| `Pack`, `Installed` | read access to an installed pack; a section opens at the first read of any of its entries            |
| `Place`             | the host's file access, which a platform implements                                                  |
| `Dat`               | the one container format (ICU's common-data offset table), written by `encode`                       |
| `Mapped`, `Memory`  | a section memory-mapped (Unix) or in memory                                                          |
| `Lease`             | bytes held in place for as long as a reader uses them                                                |
| `Install`, `Origin` | placing a pack (Unix): each file streamed, verified and renamed into place, the manifest last        |
| `Error`             | `Missing`, `Engine`, `Absent`, `Malformed`, `Unwritten`                                              |

## Sections

| Section | Holds                                                                                       | Read by             |
| ------- | ------------------------------------------------------------------------------------------- | ------------------- |
| `app`   | the application's module bytecode, its entry, its function registry, its schema             | `runtime`, `kernel` |
| `shim`  | the runtime's JavaScript (Convex's globals and `ctx`), as bytecode                          | `runtime`           |
| `icu`   | Convex's ICU data (`dist/icu/icu.dat`), placed like every section as one content-named file | `icu`               |

## Invariants

- **Never lazy over the network.** The host placed every section the manifest names, verifying
  each file's digest once as it was copied, before the device counted as ready. A read then
  answers the bytes, answers that the section holds no such item (`Absent`), or fails because no
  section is the name's, which is a packaging bug (Engine, "Pack").
- **A pack names its engine.** A manifest naming another engine's digest is refused before
  anything else is read. The engine's digest is the runtime contract, so a change to QuickJS or
  its bytecode format rotates it (Contracts).
- **Reads never hash.** Verification happens once, at placement.

## Where the cost lives

- An item read is a binary search of the container's table, O(log items).
- Natively a lease is a range of a memory map, so only the pages touched are read; resident
  memory is what the engine and ICU actually used.
- A section is hashed once, when placed.
- The `icu` section is the largest: Convex's whole ICU data, about 10.8 MB, of which a device reads
  only the items `Intl` touches.
