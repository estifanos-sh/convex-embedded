---
title: Browser and Vite
description: Build the browser worker, the WASM core and the device pack, and run the store over OPFS.
---

# Browser and Vite

```ts
import { convexEmbedded } from "@estifanos-sh/convex-embedded/vite";
import { defineConfig } from "vite";

export default defineConfig({
  plugins: [convexEmbedded()],
});
```

The adapter finds the application as Convex's CLI does from Vite's root: the functions directory
is `convex.json`'s `functions` (default `convex/`), the schema is its `schema.ts`, which the
adapter evaluates again whenever it changes, and the device-only functions are those under
`local/` beside the functions directory when it exists. It discovers device-capable functions and writes, beside the schema:

- `convex/embedded.generated.ts`, the contract: the schema's layout, the function manifest, the
  module graph's hash, and the `local` builder device-only functions import;
- `convex/embeddedTransport/`, for each module of replicated functions the internal query each
  page runs through on the deployment and the internal mutation each device write runs through;
- `convex/_embedded/`, for each module of replicated functions its builders, which it imports
  `replicated` and `revisions` from.

Commit them, and never edit them by hand. The adapter reads `convex/_generated`, so the first
`convex dev --once` comes before the first build.

Its options override what it finds: `schema` (the default export of `convex/schema.ts`), `local`
(the device-only function directories), and `convexDir`, `schemaPath` and `generatedPath`.
`generatedPath` is relative to `convexDir`; the adapter refuses a path inside `_generated/`, which
Convex's code generator empties of every file it did not write. `convexEmbeddedUnplugin.vite` in `/unplugin` is the bare
unplugin output without the worker format, worker chunk, function allowance and SSR externals
this adapter adds, so a Vite application uses `/vite`.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL);
await client.open();
```

The core (the store, replication and the QuickJS runtime the handlers run in) is compiled to WASM
and runs in one dedicated worker, which owns the store; the tabs of an origin share it through
the tab that leads it. The worker shares no memory with the page, so it needs no cross-origin
isolation headers. Serve the worker and WASM from the same origin.

The build also writes the device pack's files, named by their content: the `.sec` sections (ICU's
data among them, about 11 MB) and the `.manifest`. A device downloads each once, on its first
open, into OPFS. Serve them with a compressed `Content-Encoding` (brotli shrinks ICU's data about
threefold) and `Cache-Control: public, max-age=31536000, immutable`; the browser decodes the body
before the device verifies it.

A build emits an app-shell service worker over the build's files, which the client registers, so
the app loads with no network once it has loaded once; a dev server emits none. Vite writes it once
the build has ended, after every other plugin's `buildApp` hook, over every file in each browser
environment's output directory, so a page a prerender writes there, such as TanStack Start's, is
served offline too, wherever `convexEmbedded` is listed. Vite's single-environment `build()`
writes it as the bundle closes.

OPFS provides durable storage, and the store needs it. A browser context that cannot provide it
(no OPFS, an insecure context, blocked site data, a private window) refuses the client with
`EMBEDDED_UNSUPPORTED`, whose message names OPFS and the check that failed; the `runtime.open`
span carries the check as `storage_check`.

The store is the OPFS file `embedded-<id>.store`, where `<id>` is the origin's storage id: the value
of the `convex-embedded.storageId` key in `localStorage`, or `origin` when it holds none.

`EmbeddedDevtools.open(client)` from `/devtools` mounts a panel of the client's spans, connection
and store.
