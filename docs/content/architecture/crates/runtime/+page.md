---
title: runtime
description: QuickJS-ng, the one JavaScript engine that runs an application's handlers inside the core on every host.
---

`crates/runtime` is the engine that runs an application's functions on the device. It embeds
QuickJS-ng (fetched and patched by `node scripts/build.ts sources`, never in the tree), loads the
pack's bytecode once into a warm `Engine`, and is the engine's half of the handler port. The same
engine runs inside the core on every host: the browser's WASM module, the Node and Bun addon, and
the mobile library. No host runs a handler in its own JavaScript realm.

## Where it sits

- **Depends on:** `pack`, `icu`, `value`, `temporal_rs`, RustCrypto crates, `encoding_rs`, `url`
  and `multer` (for `Request`/`Response` bodies).
- **Used by:** `kernel`, `bench`. The `pack` binary (`src/bin/pack.rs`, the `compile` feature) is
  run by the bundler to compile a device pack.

## Main types

| Item                    | Role                                                                                           |
| ----------------------- | ---------------------------------------------------------------------------------------------- |
| `Engine`                | one QuickJS runtime and context: `open(pack, now, seed)`, `run`, `complete`, `functions`       |
| `Port`                  | the core's side of a run: `read`, `write`, `effect`, `finish`                                  |
| `Run`, `RunId`, `Kind`  | what to run (a query, mutation or action), its arguments, time, seed and whether it is bounded |
| `Outcome`               | `Returned`, `Threw`, `Exceeded`                                                                |
| `Effect`, `Answer`      | a parked effect and its completion                                                             |
| `APP`, `SHIM`, `ENGINE` | the pack's section names, and the engine's digest a pack must name                             |
| `Compiler`              | the bytecode compiler (`compile` feature only; the shipped engine has no parser)               |

## The two-phase port

A run calls `Engine::run(port, run)`. The handler's `ctx.db` reads and writes reach `Port::read`
and `Port::write` synchronously; their answers settle the handler's promises in a batch once
earlier microtasks drain, so a handler's awaits resolve in the order Convex's would. That is the
first phase, and a query or mutation completes within it. An action's effects (`fetch`, a sleep)
call `Port::effect` and park a promise; the core performs the effect through its host and later
calls `Engine::complete`. A settled run reports through `Port::finish`.

The engine reads no clock or entropy of its own for queries and mutations: `Run` carries the time
and a seed, which drive `Date`, `performance.now`, `Math.random` and `crypto.getRandomValues`.
Only an action may draw the operating system's entropy (for key generation).

## Inside

- `engine.rs`: the engine, the run loop, the port's crossing.
- `modules.rs`: the pack's sections; application modules are evaluated lazily, at the first call
  that reaches them.
- `native/`: the functions the shim takes from `__native` and then deletes: text encoding, URLs
  and multipart bodies, randomness, the clock, async context, `crypto` (over RustCrypto), and
  `Intl` (over `crates/icu`) and `Temporal` (over `temporal_rs`).
- `walk.rs`: value bytes to and from JavaScript values without building a `value::Value`.
- `budget.rs`: the execution budget. `sys.rs`: the hand-declared QuickJS C API.

The JavaScript half (Convex's globals and `ctx` inside the engine) is
`packages/embedded/src/runtime`, compiled into the pack's `shim` section.

## Invariants

- **The handler port, the budget, lazy modules, the pack check, `Intl` and `Temporal`**: Engine
  (`docs/laws/engine.md`: "Handlers", "Modules", "Pack", "Intl", "Temporal"). A pack compiled for
  another engine is refused before anything runs.
- **No WebAssembly** on the device (Engine).
- **The 1 s execution limit holds only replicated runs** (Identity and lifecycle, "Bounds"). The
  budget is counted in interrupt polls, not wall time, so a run's limit does not depend on how
  loaded the device is.

## Where the cost lives

- Function names are interned once and modules cached by name; a module costs its evaluation
  once, at its first call.
- Each port crossing encodes its argument into a reused encoder and builds its answer directly as
  JavaScript values: O(argument + answer).
- `Engine::memory` walks the whole heap and is for measurement only.
