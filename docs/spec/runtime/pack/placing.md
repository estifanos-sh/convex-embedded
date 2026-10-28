# Placing

How a build writes a pack and each host places it.

## Packer

The packer places each absent section under its digest, then the manifest through one rename, so a
reader sees one whole pack, then deletes the sections the new manifest does not name.

## Kept

A pack directory keeps three: the bundled pack (never deleted, run by a device that never connects),
the current one and the previous, so a deployment naming it again needs no download.

## Names

The bundled manifest is `manifest`, every other `<digest>.manifest` (the SHA-256 of its bytes,
signature included); every other file, an unsealed part among them, is deleted.

## Bundled

Placing a bundled pack makes it bundled and current, and the one it replaced previous.

## Icu

ICU's section is the package's own `icudtl.dat`, never copied into an application's pack directory:
Node and Bun map it in place, a browser downloads it, and a native build carries it in its pack.

## Range

ICU's table is read once and an item's range at first use, never the whole file.

## Stale

A packer of another engine than the package's would write a manifest the app refuses, so the bundler
refuses it, naming the rebuild.

## Embedding

An embedding command (`react-native bundle`, `expo export:embed`) naming no `--bundle-output`,
`--platform` or, for iOS, `--assets-dest` is refused at the build; a plain `expo export` is not, and
whether an over-the-air update carries a pack is open.

## Mapped

Natively the core maps each section read-only, a lease a range paged in on touch, nothing copied;
Node and Bun install `embedded.generated.pack/` in place.

## Package

A Swift or Kotlin application installs its pack where the build put it, nothing copied or written
(`host::map`: C `cem_map`, Kotlin `Native.map`): iOS from `<name>.pack/` in its bundle, Android from
`assets/<name>.pack/` in its package, a root `<package>!/assets/<name>.pack/manifest`, each file of
which the Gradle plugin stores uncompressed; a file stored compressed is refused `Malformed`.

## Install

A native build whose files nothing maps places them through the core (`host::place`, C
`cem_place`): a React Native build's from its Android assets (compressed or not) or from beside its
bundle, each streamed once into a directory of the device's own.

## Part

A placed file streams into a `.part`, verified against its digest name as written and never read back,
then renamed; the manifest goes last, every other file is deleted after it, and an existing digest
file is kept.

## Metro

A React Native app served by Metro installs the files Metro serves, ICU's among them: the core
downloads each it lacks the same way, through the performer's `download` effect, one at a time and
the manifest last, before installing the pack.

## Browser

A browser's worker, whose `root` is the manifest's OPFS name, streams each file it lacks from its
own URL, never inside the worker's code, into OPFS, never whole in memory, sections while the store
opens and the manifest after them, each verified chunk by chunk and renamed to its digest, or
removed `Malformed` on another digest.

## Access

The worker reads a placed file by a read-only synchronous access handle, a lease one allocation filled
by range.

## Uncached

A download bypasses the HTTP cache (`cache: "no-store"`).

## Opfs

A browser without OPFS is refused as any store's open is.

## Listed

Each store lists its pack's files in `<path>.pack`, written before placing; an install ends, under the
one Web Lock serializing installs, removing each placed file or `.part` no store lists, so a section
stays while any application names it.

## Open

A file a worker holds open stays until the next install prunes it.
