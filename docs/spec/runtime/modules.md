# Modules

When an application's modules evaluate on a device.

## Shim

Opening the engine evaluates the shim alone.

## Lazy

A module evaluates, with its static imports, at the first call (nested included) naming one of its
functions, so open time and heap cost only the modules calls reach.

## Registered

The pack's entry registers each function module by its Convex module id; the engine evaluates it by
name, the same module a static import reads.

## Import

A top level runs in Convex's import phase, never in the calling run: at the engine's open clock and
seed (the generator fresh per module graph) and on a budget of its own, Convex's per-request limit,
after which the run's clock, draws and spent work resume unchanged.

## Kind

A top level runs as its calling run's kind: only an action's may draw cryptographic randomness, and an
action's `fetch`, `formData()` and timers are refused "… unsupported at import time".

## Kept

What a top level leaves is the module's state for every later call.

## Failed

A failed import fails its call and every later call of the module's functions alike: a throw throws
its error, a promise left rejected unhandled its reason, a spent budget `EMBEDDED_INADMISSIBLE`
`limitExceeded` with Convex's timeout text, an uncatchable developer error its text.

## Unlinked

A graph that does not link (an imported module missing from the pack) fails `EMBEDDED_RUNTIME`, as
does every later module evaluation, since QuickJS keeps the half-linked graph.

## Await

A top-level await fails the build `EMBEDDED_DEFINITION` "Top-level awaits in source files are
unsupported", the pack compiler evaluating every module, and fails any call that meets one.
