# Manifest

A device's immutable bytes (application bytecode, the shim's, ICU data) are its pack, entries
`<section>/<item>` the build installs beside the engine before the device counts as ready.

## Root

A pack is rooted at its manifest, the one small file `CoreInput::Install`'s `root` names, which names
its engine, module graph and schema hashes, and each section's name, SHA-256 and length; a section is
the file `<digest>.sec` beside it.

## Engine

A manifest's engine is the `runtime` contract its bytecode was compiled under; since QuickJS reads
bytecode unchecked, the core refuses `EMBEDDED_DEFINITION`, before reading anything else, another
engine's manifest or an `icu` section other than the data the engine pins.

## Container

Every section is one ICU common data file (`udata.cpp`'s offset table).

## App

`app` holds each module's bytecode under its name, beside `entry` (the entry module's name), `schema`
(the store's, binding-encoded) and `functions` (each function's path, kind, visibility, placement and
validators' JSON, as a value's encoding).

## Functions

The packer evaluates the modules once, at a fixed clock and seed, to record `functions`, as a push
records them; a device reads the item and never asks its engine or builds validator JSON, and a registration reading the clock or `Math.random` is recorded as that evaluation made it.

## Shim

`shim` is the shim's bytecode, minified and stripped of source so its globals print `[native code]`,
item `<item>` being module `shim/<item>`; its bytes depend only on the package version.

## Icu

`icu` is `icudtl.dat` itself.

## Place

The host places the files (`Place`): the manifest is read whole, each section's length checked at
install, and a section opened at its first read, so an engine never touching `Intl` opens no ICU data.

## Verified

A file is verified once, when placed under its digest; reads never hash.

## Lease

`pack.read(name)` answers a `Lease` synchronously, whose drop releases the bytes, never waiting or
reaching the network.

## Missing

A read of a section that is absent is a packaging bug, `EMBEDDED_INVARIANT`, ending the run past every
catch, never rerun.

## Probe

An installed section's item its table lacks answers `Absent`, the dataset's answer to a probe, not a
failure.
