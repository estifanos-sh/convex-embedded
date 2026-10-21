---
title: icu
description: ICU4C over Convex's own ICU data, so every locale-sensitive answer on the device is the one a deployment computes.
---

`crates/icu` gives the device's `Intl` the answers a Convex deployment gives. It compiles ICU4C
77.1 (fetched by `node scripts/build.ts sources`, with its patch tracked in the crate) and runs it
over the ICU data Convex's runtime hands V8, which the build pins by digest. It knows nothing of
JavaScript: each service takes resolved options and answers plain values, and the runtime's
natives (`crates/runtime/src/native/intl`) adapt them.

## Where it sits

- **Depends on:** `pack` (the data is the pack's `icu` section); `timezone_provider` and
  `zoneinfo64` for the time zone rules `Temporal` computes with. The build pins Convex's data
  through `deno_core_icudata`.
- **Used by:** `runtime` only, through its natives.

In the browser ICU4C is a WebAssembly module of its own, sharing the engine's memory, which the
worker instantiates at the first call into it; natively it links into this crate.

## Main types

`Icu::open(pack)` opens the services: `locale`, `collator`, `date`, `list`, `names`, `number`,
`plural`, `relative`, `segment`, and `zone`, the time zone rules (`zoneinfo64.res`, read from
the pack at the first call that needs them) that `Temporal` computes with, as V8 hands
`temporal_capi` the same data. Each service calls ICU4C's C API where V8's
`src/objects/js-*.cc` calls its C++ API, call for call; the one step ICU does only in C++,
replacing a locale's aliases, is ported (`locale.rs`).

## Invariants

The Engine law's "Intl" section (`docs/laws/engine.md`) governs this crate:

- ICU's data is read an item at a time from the pack, synchronously, at the item's first open: an
  application that never touches `Intl` holds none of it.
- "Not in Convex's dataset" and "not installed" stay apart: a missing item is ICU's own missing
  resource, which it falls back from as V8's ICU does; a pack read that fails fails the call.
- No I/O but the pack's reads, no clock, no environment: every call names its own time zone and
  locale.
- What ICU read stays resident until the last `Icu` closes, since ICU's process-wide caches keep
  pointers into it.

## Where the cost lives

- Memory is the items touched, each read once.
- A formatter is built once per locale and options and kept by its service; a cache hit
  allocates nothing. The caches grow with the distinct locale and option pairs an application
  uses.
