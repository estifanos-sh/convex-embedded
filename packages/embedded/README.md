# Embedded

`@estifanos-sh/convex-embedded` runs selected Convex queries and mutations
against local SQLite storage, then reconciles authorized changes with Convex.
Browsers use one worker-owned WASM storage instance. Expo, Node, and Bun use
the Rust-native storage library.

## Install

```sh
pnpm add @estifanos-sh/convex-embedded convex
```

Convex 1.43 or newer is required. The package has no root import: choose the
runtime entrypoint (`/browser`, `/expo`, `/node`, or `/bun`) and the matching
build adapter (`/vite`, `/metro`, or `/unplugin`).

## Configure Convex

Install the component in `convex/convex.config.ts`:

```ts
import embedded from "@estifanos-sh/convex-embedded/convex.config";
import { defineApp } from "convex/server";

const app = defineApp();
app.use(embedded);
export default app;
```

Create `convex/embedded.ts`:

```ts
import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "./_generated/api";
import { embeddedManifest } from "./embedded.generated";
import schema from "./schema";

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  schema,
});

export const { page, pull, push, upload } = embedded;
export const { remote, replicated } = embedded;
```

Cell device-capable functions with `replicated.query` and
`replicated.mutation`. Use `remote` for hosted-only work. The configured Vite or
Metro adapter generates `convex/embedded.generated.ts`; commit that file and do
not edit it by hand.

## Define data

```ts
import {
  defineEmbeddedSchema,
  localTable,
  replicatedTable,
} from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";
import { defineTable } from "convex/server";
import { v } from "convex/values";

export default defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.doc(v.record(v.string(), v.any())),
    owner: v.string(),
    title: e.text(),
  }).index("by_owner", ["owner"]),
  preferences: localTable({ compact: v.boolean() }),
  auditLog: defineTable({ event: v.string() }),
});
```

`replicatedTable` data exists in Convex and on the device. Plain Convex tables
remain hosted. `localTable` data remains on the device. Use `e.remote` or
`e.local` for fields with different placement, and `e.doc`, `e.text`, `e.count`,
or `e.set` for collaborative fields, which a mutation edits with `ctx.db.field`.

## Configure Vite

```ts
import { convexEmbedded } from "@estifanos-sh/convex-embedded/vite";
import { defineConfig } from "vite";

import schema from "./convex/schema";

export default defineConfig({
  plugins: [convexEmbedded({ schema })],
});
```

The adapter generates the local module registry and emits the browser worker
and WASM asset. Production responses must set
`Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp`.

## Create a browser client

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });
await client.open();
```

Use generated Convex references with `query`, `mutation`, and `watchQuery`.
Call `await client.close()` during teardown.

The page creates a short-lived `runnerId` only to route local requests. Storage
owns its durable `replicaId`, and each collaborative field epoch owns its
`actorId`. Applications neither provide nor persist those identities.
Remote replay and reclamation use a monotonic progress watermark.

See the focused guides for [Expo](https://github.com/estifanos-sh/convex-embedded/blob/main/docs/content/platform/expo/+page.md),
[Node and Bun](https://github.com/estifanos-sh/convex-embedded/blob/main/docs/content/platform/node/+page.md),
and [collaborative fields](https://github.com/estifanos-sh/convex-embedded/blob/main/docs/content/features/collaborative-fields/+page.md).
