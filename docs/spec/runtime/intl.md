# Intl

`Intl` is ICU4C 77.1 with `convex-embedded.patch`, over `deno_core_icudata` 0.77.0's `icudtl.dat`
(Chromium's filter, tz 2025b), the data Convex hands V8.

## Calls

ICU is called through its C API as V8 14.9 calls its C++ API, a locale's alias replacement ported over
the same `metadata` bundle; the shim reads options as V8 does.

## Untouched

ICU's loader is patched below resource lookup, so no data is resident until a run touches an item,
and the first touch reads that entry alone.

## Absent

An item the dataset lacks is ICU's missing resource, fallen back from as V8 does; one the dataset has
but the pack cannot answer fails the call.

## Resident

What ICU read stays until the last engine's ICU closes and `u_cleanup` runs, its caches pointing into
it.

## Formatters

A formatter is built once per locale and options for the engine's life.

## Browser

ICU4C links into a native engine; in the browser it is a WebAssembly module sharing the engine's memory, instantiated at its first
call, its data and stack in pages past the engine's held from creation; an engine that read no ICU item
closes without calling it.
