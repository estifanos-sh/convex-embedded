---
title: Node and Bun
description: Run the native core on a worker thread with the packaged addon.
---

Node and Bun run the core (the store, replication and the QuickJS runtime the device-capable
Convex functions run in) on a `worker_threads` Worker the client starts, from the packaged
native addon. Your program's
main thread only posts calls to it and receives their answers, as a browser page does with its
worker, so it never waits on the store.

The worker loads the application from `convex/_embedded/contract.ts`, the contract the bundler
writes: its schema, its Convex modules, its device-only modules and its module graph hash. A
bundler adapter writes it as it builds (`@estifanos-sh/convex-embedded/unplugin` for esbuild,
Rollup, Rolldown, Rspack, webpack or `Bun.build`, or the Vite adapter); commit it, and never edit
it by hand.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";

const client = new ConvexEmbeddedClient(process.env.CONVEX_URL, {
  application: new URL("./convex/_embedded/contract.js", import.meta.url),
  path: ".convex-embedded/app.store",
});

await client.open();
```

`application` is the generated module as your program runs it: a `file:` URL, or a path resolved
from the working directory. Both threads import it at run time, and with it the modules it names,
from where they sit beside it, so run the sources as they are laid out: Bun runs them directly,
and Node runs what a TypeScript build that keeps the layout emits. Beside the generated module the
bundler writes the device pack, `_embedded/contract.pack/`, which the worker reads from beside the
module it runs: a build that emits elsewhere copies it there, or the client fails
`EMBEDDED_DEFINITION`. The first argument is
the Convex deployment's URL, `undefined` for a device-only client; `path` is the store's file,
resolved from the working directory (`embedded.store` by default), and `otel` your
`@opentelemetry/api` module.

Use `@estifanos-sh/convex-embedded/bun` for Bun; it takes the same options. `close()` closes the
store and ends its worker. A worker that fails fails the client with `EMBEDDED_RUNTIME`, and
every call it held settles at once.

## A single executable

`bun build --compile` puts the program in one binary, so the worker, the application module the
client names and the application's device pack must be inside it too. Compile with `Bun.build` and
the Bun plugin, which embeds them:

```ts
import { convexEmbeddedUnplugin } from "@estifanos-sh/convex-embedded/unplugin";

await Bun.build({
  entrypoints: ["./app.ts"],
  compile: { outfile: "./app" },
  plugins: [convexEmbeddedUnplugin.bun()],
});
```

The plugin writes `convex/_embedded/contract.ts` as every adapter does, and adds the store's
worker, that module and each device-only module it names as entrypoints of the binary. It then
points the program's `new URL("./convex/_embedded/contract.js", import.meta.url)` and the client's
worker at their places inside the binary, so the client's options do not change; pass
`application` in that `new URL(…, import.meta.url)` form, since a path string resolves from the
working directory, outside the binary. The addon for the build's target is embedded with the
worker, and so are the pack's files and the ICU data. The core maps a pack from a file on disk,
which the binary's own files are not, so the first run places them under the system's temporary
directory (`convex-embedded/<pack digest>/`), each file whole or not at all, and a later run of the
same build finds them there. A build without `compile` embeds nothing.

The package carries its native addons inside itself, under `dist/native/<target>`, and the worker
loads the one for the current operating system and architecture. macOS on Apple silicon is the only
shipped addon, so the Node and Bun clients run there alone; Linux x64 carries the pack compiler, so
a Linux machine (CI) can build an application but not run its client. There are no per-platform
packages. Set `CONVEX_EMBEDDED_NATIVE` to an absolute `.node` path to use a source-built addon;
`CONVEX_EMBEDDED_NATIVE_TRACE=1` prints how the addon was resolved.

The bundler compiles an application's handlers into a bytecode pack with the pack compiler the
package carries beside the addon (`dist/native/<target>/pack`) and the device shim it ships under
`dist/runtime`; nothing is installed apart from the package. Set `CONVEX_EMBEDDED_PACKER` to an
absolute path to use a source-built compiler.

Node and Bun do not use the browser's WebAssembly module, Metro, or cross-origin isolation.

## Further reading

- [Client](/guide/client), the client's members and options.
- [Shipping updates](/guide/updates), building, signing and deploying a new version.
- [The node crate](/architecture/crates/node), the addon the worker loads.
