# Globals

Where a device's globals depart from Convex's, by the owner's decision, and `Temporal`.

## Wasm

`WebAssembly` is absent; the bundler refuses `EMBEDDED_DEFINITION`, before writing anything, a device
graph importing a `.wasm` file or reading the global, which belongs in an action or the deployment.

## Eval

`eval`, indirect `eval` and the `Function`, `AsyncFunction` and `GeneratorFunction` constructors throw
`EvalError: Code generation from strings disallowed for this context`, as Convex's isolate does, while
`typeof eval` stays `"function"`; a pack carries bytecode compiled ahead of time.

## Environment

A device holds none of the deployment's environment variables: `process.env` refuses an invalid name
with Convex's text and reads every valid one `undefined`, while the deployment's run reads its own.

## Temporal

`Temporal` is always on: `temporal_rs` 0.2.6, Convex's V8 release, under V8's object model and argument
reading, its errors reading `Temporal error: <message>`.

## Zones

Time zones are ICU's `zoneinfo64.res` (the pack entry `icu/zoneinfo64.res`, never `temporal_rs`'s
bundled data), read at the first call needing one and held for the engine's life.

## Now

`Temporal.Now` is `Date.now()` in `UTC`.

## Clone

`structuredClone` refuses a Temporal or `Intl` object.
