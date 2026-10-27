---
title: Node and Bun
description: Run the native core on a worker thread with the packaged addon.
---

# Node and Bun

Node and Bun run the core (the store, replication and the QuickJS runtime the device-capable
Convex functions run in) on a `worker_threads` Worker the client starts, from the packaged
native addon. Your program's
main thread only posts calls to it and receives their answers, as a browser page does with its
worker, so it never waits on the store.

The worker loads the application from `convex/embedded.generated.ts`, the contract the bundler
writes: its schema, its Convex modules, its device-only modules and its module graph hash. A
bundler adapter writes it as it builds (`@estifanos-sh/convex-embedded/unplugin` for esbuild,
Rollup, Rolldown, Rspack, webpack or `Bun.build`, or the Vite adapter); commit it, and never edit
it by hand.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";

const client = new ConvexEmbeddedClient(process.env.CONVEX_URL, {
  application: new URL("./convex/embedded.generated.js", import.meta.url),
  path: ".convex-embedded/app.store",
});

await client.open();
```

`application` is the generated module as your program runs it: a `file:` URL, or a path resolved
from the working directory. Both threads import it at run time, and with it the modules it names,
from where they sit beside it, so run the sources as they are laid out: Bun runs them directly,
and Node runs what a TypeScript build that keeps the layout emits. The first argument is
the Convex deployment's URL, `undefined` for a device-only client; `path` is the store's file,
resolved from the working directory (`embedded.store` by default), and `otel` your
`@opentelemetry/api` module.

Use `@estifanos-sh/convex-embedded/bun` for Bun; it takes the same options. `close()` closes the
store and ends its worker. A worker that fails fails the client with `EMBEDDED_RUNTIME`, and
every call it held settles at once.

## A single executable

`bun build --compile` puts the program in one binary, so the worker and the application module the
client names must be inside it too. Compile with `Bun.build` and the Bun plugin, which embeds them:

```ts
import { convexEmbeddedUnplugin } from "@estifanos-sh/convex-embedded/unplugin";
import schema from "./convex/schema";

await Bun.build({
  entrypoints: ["./app.ts"],
  compile: { outfile: "./app" },
  plugins: [convexEmbeddedUnplugin.bun({ schema, local: "local" })],
});
```

The plugin writes `convex/embedded.generated.ts` as every adapter does, and adds the store's
worker, that module and each device-only module it names as entrypoints of the binary. It then
points the program's `new URL("./convex/embedded.generated.js", import.meta.url)` and the client's
worker at their places inside the binary, so the client's options do not change; pass
`application` in that `new URL(…, import.meta.url)` form, since a path string resolves from the
working directory, outside the binary. The addon for the build's target is embedded with the
worker. A build without `compile` embeds nothing.

The package carries its native addons inside itself, under `dist/native/<target>`, and the worker
loads the one for the current operating system and architecture: macOS on Apple silicon (Intel
Macs are not supported) is the only shipped addon; Linux x64 carries the pack compiler alone.
There are no per-platform packages. Set `CONVEX_EMBEDDED_NATIVE` to an absolute `.node` path to use a source-built artifact.
`CONVEX_EMBEDDED_NATIVE_TRACE=1` prints resolution diagnostics.

The bundler compiles an application's handlers into a bytecode pack with the pack compiler the
package carries beside the addon (`dist/native/<target>/pack`) and the device shim it ships under
`dist/runtime`; nothing is installed apart from the package. Set `CONVEX_EMBEDDED_PACKER` to an
absolute path to use a source-built compiler.

Node and Bun do not use the browser's WASM artifact, Metro, or cross-origin isolation.
