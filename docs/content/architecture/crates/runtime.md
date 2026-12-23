---
title: runtime
description: QuickJS-ng, the one JavaScript engine that runs an application's handlers inside the core on every host.
---

`crates/runtime` is the engine that runs an application's functions on the device. It embeds
[QuickJS-ng](https://github.com/quickjs-ng/quickjs) (fetched and patched by `node tools/build.ts sources`, never in the tree), loads the
pack's bytecode once into a warm `Engine`, and is the engine's half of the handler port. The same
engine runs inside the core on every host: the browser's WebAssembly module, the Node and Bun addon, and
the host library. No host runs a handler in its own JavaScript realm.

## The idea

A Convex function is JavaScript that a deployment runs in [V8 isolates](https://v8.dev/docs/embed), with Convex's own
globals, a seeded `Math.random`, a clock the runtime controls, and no way to reach the network
from a query or mutation. To run the same function on a device and get the same
answer, the device needs an engine it can embed in the core on every host, including inside a
WebAssembly module in the browser, and make deterministic in the same places Convex does.

The engine is QuickJS-ng, the maintained fork of Fabrice Bellard's [QuickJS](https://bellard.org/quickjs/): a small interpreter
written in C, with no JIT, that compiles JavaScript to bytecode and can run that bytecode without
its parser. The runtime keeps one engine warm per store and gives each run a fresh `ctx`, rather
than an isolate per run; Convex's runtime remains the specification, and the compatibility gate
compares the two row by row (`docs/spec/runtime/handlers.yaml`, Engine). Why QuickJS-ng and not [V8](https://v8.dev/), [Hermes](https://github.com/facebook/hermes) or
[JavaScriptCore](https://docs.webkit.org/Deep%20Dive/JSC/JavaScriptCore.html), and what we changed in it, is told on [design history](../decisions.md).

## Where it sits

- **Depends on:** `pack`, `icu`, `value`, [`temporal_rs`](https://github.com/boa-dev/temporal), RustCrypto crates, `encoding_rs`, `url`
  and `multer` (for `Request`/`Response` bodies).
- **Used by:** `kernel`, `bench/core`, `bench/gate` and `tools/derive` (with `compile`). The
  `pack` binary (`src/bin/pack.rs`, the `compile` feature) ships in the platform packages and is
  run by the bundler to compile a device pack.

## Main types

| Item                    | Role                                                                                           |
| ----------------------- | ---------------------------------------------------------------------------------------------- |
| `Engine`                | one QuickJS runtime and context: `open(pack, now, seed)`, `run`, `complete`                    |
| `Port`                  | the core's side of a run: `read`, `write`, `effect`, `finish`                                  |
| `Run`, `RunId`, `Kind`  | what to run (a query, mutation or action), its arguments, time, seed and whether it is bounded |
| `Outcome`               | `Returned`, `Threw`, `Exceeded`                                                                |
| `Effect`, `Answer`      | a parked effect, and the result of a `read` or `write` (bytes or `Rejected`)                   |
| `functions`             | a pack's recorded functions (`runtime::functions(pack)`; `Engine::functions` is crate-private) |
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
  that reaches them. Every module is written against one atom table, which the engine installs
  before any atom of its own by reserving each atom's index, interning an atom only the first time
  a lookup, a read of bytecode or a body's operands names it, so a module's
  bytecode, line tables, call sites and source are used where the pack holds them, and each
  function's body is read at its first call
  (`docs/spec/runtime/modules.yaml`, Bodies).
- `native/`: the functions the shim takes from `__native` and then deletes: text encoding, URLs
  and multipart bodies, randomness, the clock, async context, `crypto` (over RustCrypto), and
  `Intl` (over `crates/icu`) and `Temporal` (over `temporal_rs`).
- `built.rs`: an answer's value bytes to JavaScript values without building a `value::Value`;
  every value the shim hands the engine arrives as Convex JSON text
  (`docs/spec/runtime/shim.yaml`, Spelled).
- `budget.rs`: the execution budget. `sys.rs`: the hand-declared QuickJS C API.
- `region.rs`: QuickJS's allocator hooks over the engine's own region (`value::region`), so the
  engine's memory is returned to the system when it closes (`docs/spec/storage/arenas.md`,
  Regions).
- `quickjs/`: the patches applied to QuickJS-ng 0.17.0 (`tools/sources.ts` fetches it).

The JavaScript half (Convex's globals and `ctx` inside the engine) is
`packages/embedded/src/runtime`, compiled into the pack's `shim` section.

## Invariants

- **The handler port, the budget, lazy modules, the pack check, `Intl` and `Temporal`**:
  `docs/spec/runtime/handlers.yaml`, `docs/spec/runtime/modules.yaml`,
  `docs/spec/runtime/pack/manifest.yaml`, `docs/spec/runtime/intl.yaml` and
  `docs/spec/runtime/globals.yaml`. A pack compiled for
  another engine is refused before anything runs.
- **No WebAssembly** on the device (`docs/spec/runtime/globals.yaml`, Wasm).
- **The 1 s execution limit holds only replicated runs** (`docs/spec/runtime/limits/transactions.yaml`, Execution; `docs/spec/runtime/limits/local.yaml`, Unbound). The
  budget is counted in interrupt polls, not wall time, so a run's limit does not depend on how
  loaded the device is.

## Where the cost lives

- Function names are interned once and modules cached by name; a module costs its evaluation
  once, at its first call.
- Each port crossing encodes its argument into a reused encoder and builds its answer directly as
  JavaScript values: O(argument + answer).

## Further reading

- [QuickJS](https://bellard.org/quickjs/), Bellard, Fabrice Bellard's engine, and [QuickJS-ng](https://github.com/quickjs-ng/quickjs), QuickJS-ng project with its [documentation](https://quickjs-ng.github.io/quickjs/).
- [Getting started with embedding V8](https://v8.dev/docs/embed), V8: isolates and contexts, the model Convex's runtime is built on.
- [How Convex Works](https://stack.convex.dev/how-convex-works), Convex: how a deployment runs a function.
- [temporal_rs](https://github.com/boa-dev/temporal), Boa project: the `Temporal` implementation the runtime binds, as V8 binds it through `temporal_capi`.
- [phase.rs](https://github.com/convex/convex-backend/blob/main/crates/isolate/src/environment/udf/phase.rs), convex-backend; [async_syscall.rs](https://github.com/convex/convex-backend/blob/main/crates/isolate/src/environment/udf/async_syscall.rs), convex-backend; [execution_size.rs](https://github.com/convex/convex-backend/blob/main/crates/database/src/execution_size.rs), convex-backend: the isolate's phases, nested calls and limits the engine follows.
- [Design history](../decisions.md) and [influences](../influences.md).
