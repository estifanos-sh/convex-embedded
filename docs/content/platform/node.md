---
title: Node and Bun
description: Run the native core on a worker thread with the packaged addon.
---

```sh
npm install @estifanos-sh/convex-embedded convex
```

The package needs Node 24 or later. Node and Bun run the core (the store, replication and the QuickJS runtime the device-capable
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

The plugin writes `convex/_embedded/contract.ts` as every adapter does, finding the application
from its `root` option, by default the working directory, and adds the store's
worker, that module and each device-only module it names as entrypoints of the binary. It then
points the program's `new URL("./convex/_embedded/contract.js", import.meta.url)` and the client's
worker at their places inside the binary, so the client's options do not change; pass
`application` in that `new URL(…, import.meta.url)` form, since a path string resolves from the
working directory, outside the binary. The addon for the build's target is embedded with the
worker, and so are the pack's files and the ICU data. The core maps a pack from a file on disk,
which the binary's own files are not, so the first run places them under the system's temporary
directory (`convex-embedded/<pack digest>/`), each file whole or not at all, and a later run of the
same build finds them there. A build without `compile` embeds nothing.

Each platform's native addon and pack compiler ship in a package of their own,
`@estifanos-sh/convex-embedded-<target>`, which the main package names as an optional dependency at
its exact version, so an install fetches only the one for its operating system and architecture
(`os`, `cpu` and `libc`) and the install command stays the one at the top of this page. The worker loads the addon
from that package; an install that omits optional dependencies (`--omit=optional`,
`--no-optional`) has none and the client refuses with `EMBEDDED_RUNTIME`, naming the package to
add. `@estifanos-sh/convex-embedded-darwin-arm64` carries both, so the Node and Bun clients run on
macOS on Apple silicon alone; `@estifanos-sh/convex-embedded-linux-x64-gnu` carries the pack
compiler, so a Linux machine (CI) can build an application. Set `CONVEX_EMBEDDED_NATIVE` to an
absolute `.node` path to use a source-built addon; `CONVEX_EMBEDDED_NATIVE_TRACE=1` prints how the
addon was resolved.

The bundler compiles an application's handlers into a bytecode pack with the pack compiler beside
the addon (`@estifanos-sh/convex-embedded-<target>/pack`) and the device shim the main package ships
under `dist/runtime`. Set `CONVEX_EMBEDDED_PACKER` to an
absolute path to use a source-built compiler. A schema with a sealed field is built with the
adapter's `pack: { signingKey }` ([Shipping updates](../guide/updates.md#signing-the-pack)), or the
build fails `EMBEDDED_DEFINITION`; the worker verifies the pack under the key the generated module
carries.

Node and Bun do not use the browser's WebAssembly module, Metro, or cross-origin isolation.

## Sessions

`Session.open(client)` from `@estifanos-sh/convex-embedded/peer` opens a [session](../features/peers.md) of the store, as
on every client: each write is shared with the signed-in user's other devices as it lands, before
the deployment answers. The worker's endpoint finds them on the local network through DNS-SD
(macOS's mDNSResponder, or on Linux, with a source-built addon, the addon's own Multicast DNS),
and reaches the rest through the relays the deployment's
`CONVEX_EMBEDDED_RELAYS` environment variable names (`npx convex env set CONVEX_EMBEDDED_RELAYS
https://relay.example`, several comma-separated). `state()` and `subscribeToState(cb)` read where
it stands, and `close()` ends it.

## Further reading

- [Client](../guide/client.md), the client's members and options.
- [Shipping updates](../guide/updates.md), building, signing and deploying a new version.
- [The node crate](../architecture/crates/node.md), the addon the worker loads.
