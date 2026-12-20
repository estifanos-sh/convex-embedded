---
title: Browser and Vite
description: Build the browser worker, the WebAssembly core and the device pack, and run the store over OPFS.
---

```sh
npm install @estifanos-sh/convex-embedded convex
```

The browser's WebAssembly core ships in the main package. The build compiles the device pack with
the pack compiler of the build machine's platform package, an optional dependency the install
fetches by itself: `@estifanos-sh/convex-embedded-darwin-arm64` on macOS on Apple silicon,
`@estifanos-sh/convex-embedded-linux-x64-gnu` on Linux x86-64 with glibc (CI). Another machine
builds with `CONVEX_EMBEDDED_PACKER` naming a source-built compiler, or fails
`EMBEDDED_DEFINITION` naming the package it lacks ([Node and Bun](./node.md)).

```ts
import { convexEmbedded } from "@estifanos-sh/convex-embedded/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [convexEmbedded()],
});
```

The adapter finds the application as Convex's CLI does from Vite's root: the functions directory
is `convex.json`'s `functions` (default `convex/`, or `src/convex/` in a `react-scripts` app), the schema is its `schema.ts`, which the
adapter evaluates again whenever it changes, and the device-only functions are those under
`local/` beside the functions directory when it exists. It discovers device-capable functions and writes `convex/_embedded/`, the one place an application imports generated code from:

- `_embedded/contract.ts`, the contract: the schema's layout, the function manifest and the
  module graph's hash;
- `_embedded/local.ts`, the `local` builder device-only functions import;
- for each module of replicated functions its builders, which it imports
  `replicated` and `revisions` from, and under `_embedded/transport/` the internal functions
  each page and each device write runs through on the deployment, with `_settle.ts`, which
  settles them, and the schema's analysis they read, `_embedded/schema.ts`. A replicated module's
  file also exports `QueryCtx`, `MutationCtx` and `DataModel` over the replicated tables, as
  Convex's `_generated/server` does for the whole schema;
- `_embedded/keyrings.ts`, the deployment's functions that hold the keyrings of
  [sealed fields](../features/sealed-fields.md), and `_embedded/keys.ts`, the references to the
  device's own key functions ([Your device's keys](../features/sealed-fields.md#your-devices-keys)).

Commit them, and never edit them by hand. The adapter reads `convex/_generated`, so the first
`convex dev --once` comes before the first build.

Its options override what it finds: `root` (the directory it finds the application from, by
default Vite's `root`, else the working directory), `schema` (the default export of
`convex/schema.ts`), `local` (the device-only function directories), `convexDir` and `schemaPath`, and
`pack.signingKey`, the key the build signs the pack with ([Shipping updates](../guide/updates.md#signing-the-pack)).
A schema with a sealed field needs that key: without it the build fails `EMBEDDED_DEFINITION`,
since a device's `local` functions read the plaintext.
`convexEmbeddedUnplugin.vite` in `/unplugin` is the bare
unplugin output without the worker format and chunk, function allowance, SSR externals,
dependency pre-bundling settings and end-of-build service worker this adapter adds, so a Vite
application uses `/vite`.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL);
await client.open();
```

The core (the store, replication and the [QuickJS](../architecture/crates/runtime.md) runtime the handlers run in) is compiled to [WebAssembly](../architecture/crates/node.md)
and runs in one dedicated worker, which owns the store; the tabs of an origin share it through
the tab that leads it. The worker shares no memory with the page, so it needs no cross-origin
isolation headers. Serve the worker and WebAssembly from the same origin.

The build also writes the [device pack](../architecture/crates/pack.md)'s files, the `.sec` sections and
the `.manifest`, named by their content, and the worker's assets, among them the package's ICU data
(`icu.dat`, about 11 MB) and its WebAssembly module. A device downloads each once, on its first
open, into [OPFS](https://developer.mozilla.org/en-US/docs/Web/API/File_System_API/Origin_private_file_system).
Serve them with a compressed `Content-Encoding` ([brotli](https://www.rfc-editor.org/rfc/rfc7932)
shrinks the ICU data about threefold) and `Cache-Control: public, max-age=31536000, immutable`; the browser decodes the body
before the device verifies it.

A build (Vite, webpack, Rspack, esbuild, Rollup or Rolldown) emits an app-shell service worker over the build's files, which the client registers, so
the app loads with no network once it has loaded once; a dev server emits none. Vite writes it once
the build has ended, after every other plugin's `buildApp` hook, over every file in each browser
environment's output directory, so a page a prerender writes there, such as TanStack Start's, is
served offline too, wherever `convexEmbedded` is listed. Vite's single-environment `build()`
writes it as the bundle closes.

OPFS provides durable storage, and the store needs it. A browser context that cannot provide it
(no OPFS, an insecure context, blocked site data, a private window) refuses the client with
`EMBEDDED_UNSUPPORTED`, whose message names the capability it lacks; the `runtime.open` span
carries the failed check (`opfs-missing`, `opfs-refused` or `sync-access-missing`) as
`storage_check`.

The store is the OPFS file `embedded-<id>.store`, where `<id>` is the origin's storage id: the value
of the `convex-embedded.storageId` key in `localStorage` when it is made of letters, digits, `_`,
`.` and `-`; otherwise `origin`, which the client then stores under that key.

`EmbeddedDevtools.open(client)` from `/devtools` mounts a panel of the client's spans, connection
and store. Its data tab edits and erases the rows of device tables; a replicated table's rows are
read only there, since they change through the application's mutations, and the deployment's copy
through the Convex dashboard.

`Session.open(client)` from `/peer` opens a [session](../features/peers.md) of the store, which shares each write with
the signed-in user's other devices as it lands, before the deployment answers; `state()` and
`subscribeToState(cb)` read where it stands (`{ kind: "open", links, refused }` or
`{ kind: "closed" }`), and `close()` ends it. A page has no UDP
and no local discovery, so the worker links every member through a relay named by the deployment's
`CONVEX_EMBEDDED_RELAYS` environment variable (`npx convex env set CONVEX_EMBEDDED_RELAYS
https://relay.example`, several comma-separated), which the deployment's directory hands every
device; with it unset, a browser's session links to nobody.

## Further reading

- [Quickstart](../start/quickstart.md), a Vite app step by step.
- [Shipping updates](../guide/updates.md), signing the pack and deploying a new version.
- [Vite](https://vite.dev/guide/api-plugin) plugins, and [unplugin](https://unplugin.unjs.io/), which
  the `/unplugin` adapters are built on.
- [The node crate](../architecture/crates/node.md), the WebAssembly module and its OPFS files.
