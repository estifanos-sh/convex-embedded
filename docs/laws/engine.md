# Engine

A device runs an application's device functions in its own JavaScript engine, QuickJS-ng
(`crates/script`), over the shim (`packages/embedded/src/device`) that defines the globals
Convex's runtime defines. Convex's runtime is the specification: each global a device defines
answers as Convex's V8 answers it, and the compatibility gate (`node scripts/build.ts script
--gate`, `scripts/compat/gate.ts`) runs every function of the gate application in both and
compares their answers row by row.

## No WebAssembly

A device runs no WebAssembly. This is the one deliberate divergence from Convex's runtime, by
the owner's decision: `WebAssembly` is absent from a device's globals, as in a plain QuickJS, and
the device pack (`src/bundler/device.ts`) refuses at build time, `EMBEDDED_DEFINITION`, an
application whose device graph imports a `.wasm` file or reads the `WebAssembly` global, before
it writes anything. A function that needs WebAssembly belongs in an action or on the deployment.
