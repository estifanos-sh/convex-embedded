---
title: Quickstart
description: A Vite app on Convex Embedded, from an empty directory to a page that works offline.
---

This walks through a Vite app step by step. Every sample comes from the notes demo
(`demos/notes` in the repository) and is checked against it: its Convex functions are in
`convex/`, its device-only functions in `local/`, the browser app in `web/` and the React Native
app (an Expo app) in `native/`.

```sh
npm install @estifanos-sh/convex-embedded convex
npm install react react-dom
npm install --save-dev vite typescript @vitejs/plugin-react @types/react @types/react-dom
```

**1. Create a deployment.** In an empty project, let Convex create its `convex/` directory and a
deployment (choose a local deployment, or log in for a cloud one):

```sh
npm pkg set type=module
npx convex dev --once
```

This writes `.env.local` with `VITE_CONVEX_URL` and generates `convex/_generated`, which the
Embedded bundler reads in step 9.

**2. Install the component** in `convex/convex.config.ts` (the demo also installs Convex's static
hosting, which serves its web build):

<!-- sample: demos/notes/convex/convex.config.ts -->

```ts
import { defineApp } from "convex/server";
import embedded from "@estifanos-sh/convex-embedded/convex.config";
import staticHosting from "@convex-dev/static-hosting/convex.config";

const app = defineApp();
app.use(embedded);
app.use(staticHosting, { name: "staticHosting" });

export default app;
```

**3. Define the schema** in `convex/schema.ts`, with `defineEmbeddedSchema` from
`@estifanos-sh/convex-embedded/schema`. Each table says where its rows live. The demo's documents
replicate, each with its likes and tags beside it:

<!-- sample: demos/notes/convex/schema.ts -->

```ts
  documents: replicatedTable({
    // A document's body is its blocks, each a row with its own rich text; the document and each
    // block hold the order of the blocks beneath them as a list of their ids, so two writers who
    // add, drop or move blocks at once merge rather than overwrite.
    body: e.list(v.id("blocks")),
    // A plain field: the deployment's run of each write decides it, and a write the app's own
    // rule refuses there (a published document is final) is kept as a revision of the document.
    status: v.optional(v.union(v.literal("draft"), v.literal("review"), v.literal("published"))),
    reviewer: v.optional(v.string()),
    slug: v.string(),
    title: e.text(),
    updatedAt: v.number(),
  })
    .index("by_slug", ["slug"])
    .index("by_updatedAt", ["updatedAt"])
    .searchIndex("search_title", { searchField: "title" }),
  // A document's likes and tags, beside it so the document list never materializes them.
  meta: replicatedTable({
    documentId: v.id("documents"),
    likes: e.count(),
    tags: e.set(v.string()),
  }).index("by_documentId", ["documentId"]),
```

and the documents a device pins stay on it:

<!-- sample: demos/notes/convex/schema.ts -->

```ts
  pins: localTable({
    documentId: v.id("documents"),
  }).index("by_documentId", ["documentId"]),
```

`replicatedTable` rows live on the deployment and on every device that reads them, `localTable`
rows never leave the device, and `defineTable` rows stay on the deployment
([Functions](/guide/functions)). `e.text()`, `e.count()` and `e.set()` declare
[collaborative fields](/features/collaborative-fields).

**4. Wire Embedded into the deployment** in `convex/embedded.ts`:

<!-- sample: demos/notes/convex/embedded.ts -->

```ts
import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "./_generated/api";
import { embeddedManifest } from "./_embedded/contract";
import schema from "./schema";

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  schema,
});

export const { push, pull } = embedded;
```

Devices replicate through `embedded:push` and `embedded:pull`, so the module is
`convex/embedded.ts` and exports `push` and `pull` under these names. Its manifest
names every function a device may run, which a device's write or page names.
`convex/_embedded/contract.ts` does not exist yet: the bundler writes it in step 9. Commit it, and
never edit it by hand.

**5. Write functions.** `replicated.query` and `replicated.mutation` take a Convex definition and
run on the device, against its store, and on the deployment, which runs a device's mutation again
when the write reaches it. A module imports `replicated` (and `revisions`) from its own generated
builders, `convex/_embedded/<module>.ts`, which the bundler writes in step 9
over that module's functions and the ones its handlers can call, so a change to one module leaves
every other module's deployed bundle as it was; a module that imports `convex/embedded.ts`
instead fails the build. In `convex/documents.ts`, which imports `./_embedded/documents`:

<!-- sample: demos/notes/convex/documents.ts -->

```ts
/** Every document, most recently updated first, a page at a time. */
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(documentValidator),
  handler: async (ctx, args) =>
    await ctx.db
      .query("documents")
      .withIndex("by_updatedAt")
      .order("desc")
      .paginate(pageOptions(args.paginationOpts)),
});
```

A collaborative field is written as a plain value. In `convex/meta.ts`:

<!-- sample: demos/notes/convex/meta.ts -->

```ts
/**
 * Adds `delta` to a document's likes. The count is written as a plain value; the engine authors
 * the difference, so likes from every device add up rather than overwrite.
 */
export const updateLikes = replicated.mutation({
  args: { id: v.id("documents"), delta: v.union(v.literal(1), v.literal(-1)) },
  returns: v.null(),
  handler: async (ctx, args) => {
    const meta = await ctx.db
      .query("meta")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.id))
      .first();
    if (meta === null) throw new Error("Document not found.");
    await ctx.db.patch(meta._id, { likes: meta.likes + args.delta });
    return null;
  },
});
```

A plain Convex function (`query`, `mutation` or `action` from `./_generated/server`) stays
hosted: the client runs it on the deployment, as Convex's client does. In `convex/remote.ts`:

<!-- sample: demos/notes/convex/remote.ts -->

```ts
export const hostedUrl = query({
  args: { token: v.string() },
  returns: v.union(v.string(), v.null()),
  handler: async (ctx, args) => await attachmentUrl(ctx.db, ctx.storage, args.token),
});
```

**6. Write device-only functions** in a directory outside `convex/`, here `local/pins.ts`. They
read and write `localTable` rows, read replicated ones, and never reach the deployment:

<!-- sample: demos/notes/local/pins.ts -->

```ts
import { local } from "../convex/_embedded/local.js";
import { v } from "convex/values";

export const toggle = local.mutation({
  args: { documentId: v.id("documents") },
  returns: v.boolean(),
  handler: async (ctx, args) => {
    const pin = await ctx.db
      .query("pins")
      .withIndex("by_documentId", (q) => q.eq("documentId", args.documentId))
      .unique();
    if (pin) {
      await ctx.db.delete(pin._id);
      return false;
    }
    await ctx.db.insert("pins", { documentId: args.documentId });
    return true;
  },
});
```

**7. Configure [Vite](https://vite.dev/)** in `vite.config.ts` with `plugins: [convexEmbedded()]`. The adapter finds
your functions and schema as Convex's CLI does (`convex.json`'s `functions`, default `convex/`) and
`local/` beside them, writes the generated files and bundles the worker, the WebAssembly core and the
device pack. The demo's web app lives beside its functions rather than above them, so it names
their directories:

<!-- sample: demos/notes/web/vite.config.ts -->

```ts
      convexEmbedded({ convexDir, local: localDir }),
```

Add `react()` from `@vitejs/plugin-react` to the same `plugins` array. [Browser and Vite](/platform/browser)
lists the options and what the build writes.

An application of your own also needs the page that mounts it: an `index.html` with
`<div id="app"></div>` and `<script type="module" src="/src/main.tsx"></script>`, and a `src/main.tsx`
that renders the app under `ConvexProvider` (below).

**8. Open a client.** The demo opens one for the page in `web/src/lib/client.ts` (its `Session`
signs the demo's users in):

<!-- sample: demos/notes/web/src/lib/client.ts -->

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { Held } from "./held";
import { Session } from "./session";

export const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL);

export const session = new Session(client);
session.open();

export const held = new Held(client);
```

The demo hands the client to `ConvexProvider` (`web/src/main.tsx`), and Convex's own hooks read
and write through it. A query answers and every change to it re-renders, and a mutation commits on
the device at once. The demo's document details read a document's likes and tags and write them
(`api` comes from `convex/_generated/api`):

<!-- sample: demos/notes/web/src/document-meta.tsx -->

```ts
/**
 * A document's likes, tags and review status. Likes and tags are collaborative values written as
 * plain ones, so every device's likes add up and tags merge; the status is a plain field changed
 * only by a signed-in reviewer.
 */
export const DocumentMeta = memo(function DocumentMeta(props: {
  documentId: Id<"documents">;
  signedIn: boolean;
  reportError: (error: unknown) => void;
}): ReactElement {
  const { documentId, reportError } = props;
  const held = useQuery(api.meta.get, { id: documentId }) ?? null;
  const current = useQuery(api.review.get, { id: documentId }) ?? null;
  const updateLikes = useMutation(api.meta.updateLikes);
  const updateTags = useMutation(api.meta.updateTags);
  const updateReview = useMutation(api.review.update);
  const [tagDraft, setTagDraft] = useState("");
  const likes = held?.likes ?? null;
  const tags = [...(held?.tags ?? [])].sort();

  const run = (write: Promise<unknown>): void => void write.catch(reportError);
  const addTag = (): void => {
    const tag = tagDraft.trim();
    if (tag === "") return;
    setTagDraft("");
    run(updateTags({ id: documentId, tag, present: true }));
  };
```

The page follows the connection with `useConvexConnectionState()`; a write the device committed
counts in `inflightMutations` until the deployment settles it:

<!-- sample: demos/notes/web/src/app.tsx -->

```tsx
function RemoteStatus(props: { body: Signal<EditorStatus | null> }): ReactElement {
  const body = useSignal(props.body);
  const connection = useConvexConnectionState();
  const link: Link = connection.isWebSocketConnected
    ? "online"
    : connection.hasEverConnected || connection.connectionRetries > 0
      ? "offline"
      : "starting";
  // A write the deployment has not settled is still syncing, whether or not the body has seen its
  // rows come back.
  const syncing = body?.saving === true || connection.inflightMutations > 0;
```

A device-only function is a Convex function reference too, imported from its module instead of
`api`: the demo lists its pinned documents with `useQuery(pinned)` and pins one with
`client.mutation(toggle, { documentId })`, both imported from `local/pins`.

**9. Generate, deploy and run**, in this order:

```sh
npx vite build   # writes convex/_embedded/
npx convex dev   # pushes the schema and functions; keep it running
npx vite         # in a second terminal; open the URL it prints
```

The bundler reads `convex/_generated` (step 1), and `convex dev` bundles what the bundler writes,
so the first `vite build` comes before the first full `convex dev`. From then on the running
`vite` keeps the generated files current and `convex dev` pushes each change. Stop the deployment
and the page keeps working: replicated mutations commit on the device and reach the deployment
when it returns.

## Next

- [Functions](/guide/functions) and [Client](/guide/client), the two halves this page wired.
- [Browser and Vite](/platform/browser), what the build writes and how to serve it.
- [Shipping updates](/guide/updates), before the first release.
- [Sealed fields](/features/sealed-fields), end-to-end encrypted fields, and [peers](/features/peers),
  sharing writes between a user's devices before the deployment answers.
