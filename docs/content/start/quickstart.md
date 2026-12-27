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

**2. Install the component** in `convex/convex.config.ts`. The demo also installs Convex's static
hosting, which serves its web build, and Convex Auth's username and passkey sign-in, whose
passkey domain and apps the deployment's environment names, and a sharded counter that counts each
page's visits on the deployment:

<!-- sample: demos/notes/convex/convex.config.ts -->

```ts
import { defineApp } from "convex/server";
import { v } from "convex/values";
import auth from "@convex-dev/auth/convex.config.js";
import authPasskey from "@convex-dev/auth/components/passkey/convex.config.js";
import authUsername from "@convex-dev/auth/components/username/convex.config.js";
import embedded from "@estifanos-sh/convex-embedded/convex.config";
import staticHosting from "@convex-dev/static-hosting/convex.config";
import shardedCounter from "@convex-dev/sharded-counter/convex.config";

const app = defineApp({
  env: {
    // The passkeys' relying party (`auth.ts`): its domain, and the origins a ceremony may come
    // from, comma-separated. Unset, the Vite dev server's.
    RP_ID: v.optional(v.string()),
    RP_ORIGINS: v.optional(v.string()),
    // The apps the passkeys' domain vouches for (`http.ts`, `/.well-known`).
    APPLE_TEAM_ID: v.optional(v.string()),
    // `<package>=<SHA-256 fingerprint>` pairs, comma-separated: a package signed by several
    // certificates is named once for each.
    ANDROID_APPS: v.optional(v.string()),
  },
});
app.use(embedded);
app.use(staticHosting, { name: "staticHosting" });
app.use(auth);
app.use(authPasskey);
app.use(authUsername);
// Each page's visits (`pages.ts`, `visit`): a hosted component, which only the deployment runs.
app.use(shardedCounter);

export default app;
```

**3. Define the schema** in `convex/schema.ts`, with `defineEmbeddedSchema` from
`@estifanos-sh/convex-embedded/schema`. Each table says where its rows live. The demo's pages
replicate, each naming its parent in the space's tree and its place among its siblings, with its
tags and lock beside it:

<!-- sample: demos/notes/convex/schema.ts -->

```ts
  // A page of a space's tree: under `parent` (absent at the top level), placed among its siblings
  // by `order` (`lib/order.ts`), so a create or a move writes this row alone. A trashed page's
  // subpages are trashed with it, a batch a transaction (`pages.ts`, `cascade`).
  pages: replicatedTable({
    space: e.audience(v.id("spaces")),
    parent: v.optional(v.id("pages")),
    order: v.string(),
    title: sealedTitle,
    // The copy of `title` the page search reads, written with it by `pages.ts`, since a search
    // index reads no sealed field: a collaborative text, so it merges as `title` does; `""` in a
    // private space.
    text: e.text(),
    icon: v.optional(v.string()),
    trashedAt: v.optional(v.number()),
    updatedAt: v.number(),
    // Who wrote the title or icon at `updatedAt`, as `lib/access.ts` `edited` stamps it.
    editedBy: v.optional(v.string()),
  })
    .index("by_space_and_parent_and_trashedAt_and_order", ["space", "parent", "trashedAt", "order"])
    .index("by_space_and_trashedAt_and_updatedAt", ["space", "trashedAt", "updatedAt"])
    .searchIndex("search_title", { searchField: "text", filterFields: ["space"] }),
  // A page's tags and lock, beside it so a block's write checks the lock without reading the page's
  // row, which a title's keystrokes write.
  meta: replicatedTable({
    space: e.audience(v.id("spaces")),
    page: v.id("pages"),
    tags: e.set(v.string()),
    locked: v.optional(v.boolean()),
  }).index("by_page", ["page"]),
```

and the pages a device pins stay on it:

<!-- sample: demos/notes/convex/schema.ts -->

```ts
  pins: localTable({ page: v.id("pages") }).index("by_page", ["page"]),
```

`replicatedTable` rows live on the deployment and on every device that reads them, `localTable`
rows never leave the device, and `defineTable` rows stay on the deployment
([Functions](../guide/functions.md)). `e.text()` and `e.set()` declare
[collaborative fields](../features/collaborative-fields.md), and `e.audience(v.id("spaces"))` names the
space whose members' devices edit a page together, directly with each other
([Peers](../features/peers.md)).

**4. Wire Embedded into the deployment** in `convex/embedded.ts`:

<!-- sample: demos/notes/convex/embedded.ts -->

```ts
import { defineEmbedded } from "@estifanos-sh/convex-embedded/server";

import { components } from "./_generated/api";
import { embeddedManifest } from "./_embedded/contract";
import schema from "./schema";

export const experimental_reuseContext = true;

const embedded = defineEmbedded({
  component: components.embedded,
  manifest: embeddedManifest,
  schema,
});

export const { push, admit } = embedded;
```

Devices replicate through `embedded:push` and `embedded:pull`, so the module is
`convex/embedded.ts` and exports `push` and `pull` under these names; a relay you run admits
devices through `embedded:admit` ([Running a relay](../features/peers.md#running-a-relay)). Its manifest
names every function a device may run, which a device's write or page names; a page reads its
query through the query's own generated read, `convex/_embedded/read/<module>.ts`.
`convex/_embedded/contract.ts` does not exist yet: the bundler writes it in step 9. Commit it, and
never edit it by hand.

**5. Write functions.** `replicated.query` and `replicated.mutation` take a Convex definition and
run on the device, against its store, and on the deployment, which runs a device's mutation again
when the write reaches it. A module imports `replicated` (and `revisions`) from its own generated
builders, `convex/_embedded/<module>.ts`, which the bundler writes in step 9
over that module's functions and the ones its handlers can call, so a change to one module leaves
every other module's deployed bundle as it was; a module that imports `convex/embedded.ts`
instead fails the build. A list grows a page at a time with Convex's own pagination, and a list
that must work offline reads only the rows it returns: a query that reads a row the device does not
hold keeps the deployment's last answer offline. In
`convex/pages.ts`, which imports `./_embedded/pages`:

<!-- sample: demos/notes/convex/pages.ts -->

```ts
/**
 * A space's pages outside the trash, most recently edited first, as `list` and `edits` read them,
 * and the caller's seat in it, which both check.
 */
async function listed(ctx: QueryCtx, space: GenericId<"spaces">) {
  const reader = await member(ctx, space, "viewer");
  const pages = ctx.db
    .query("pages")
    .withIndex("by_space_and_trashedAt_and_updatedAt", (q) =>
      q.eq("space", space).eq("trashedAt", undefined),
    )
    .order("desc");
  return { reader, pages };
}

/**
 * A space's pages outside the trash, most recently edited first, a page at a time. It reads only
 * the rows it returns, so a device runs it offline over its store and a co-member's new page shows
 * at once; each row's last edit, which reads blocks the list never returns, is `edits`'s
 * (docs/spec/queries/watches.yaml, Unreturned).
 */
export const list = replicated.query({
  args: { space: v.id("spaces"), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(pageRow),
  handler: async (ctx, { space, paginationOpts }) =>
    await (await listed(ctx, space)).pages.paginate(paginationOpts),
});
```

A collaborative field is written as a plain value. In `convex/pages.ts`:

<!-- sample: demos/notes/convex/pages.ts -->

```ts
/**
 * Adds or removes one tag. The set is written as a plain value; the engine authors the membership
 * change, so tags added on different devices are all kept.
 */
export const tag = replicated.mutation({
  args: { id: v.id("pages"), tag: v.string(), present: v.boolean() },
  returns: v.null(),
  handler: async (ctx, args) => {
    await reach(ctx, args.id, "editor");
    const tag = args.tag.trim().toLowerCase();
    if (tag.length === 0 || tag.length > TAG_LENGTH)
      throw new ConvexError({ code: "INVALID_TAG", length: TAG_LENGTH });
    const meta = await metaOf(ctx, args.id);
    const tags = meta.tags.filter((held) => held !== tag);
    await ctx.db.patch(meta._id, { tags: args.present ? [...tags, tag] : tags });
    return null;
  },
});
```

The bundler adds this export to each replicated module and to `convex/embedded.ts`, so Convex keeps
their evaluated code between calls:

<!-- sample: demos/notes/convex/pages.ts -->

```ts
export const experimental_reuseContext = true;
```

Called directly on a local deployment, the demo's `pages:children` then took 6.0 ms instead of 17.7,
and `pages:editTitle` 23.1 instead of 39.3. Convex calls this setting experimental, and a value
stored outside a function can carry over into the next request, including another person's, so keep
what a request works out inside its function. The build refuses the common mistakes.
[Keep a module's context](../guide/functions.md#keep-a-modules-context) shows the safe pattern and
what the build cannot see.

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
import { paginationOptsValidator } from "convex/server";
import { v } from "convex/values";

import { local } from "../convex/_embedded/local.js";

/** Pins or unpins a page on this device; answers whether it is pinned now. */
export const toggle = local.mutation({
  args: { page: v.id("pages") },
  returns: v.boolean(),
  handler: async (ctx, { page }) => {
    const pin = await ctx.db
      .query("pins")
      .withIndex("by_page", (q) => q.eq("page", page))
      .unique();
    if (pin) {
      await ctx.db.delete(pin._id);
      return false;
    }
    await ctx.db.insert("pins", { page });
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
      convexEmbedded({ convexDir, local: localDir, pack }),
```

Its schema seals a private space's content, so `pack` signs the device pack with the key
`.env.local` names ([Sealed fields](../features/sealed-fields.md)); an application without a sealed
field leaves it out. Add `react()` from `@vitejs/plugin-react` to the same `plugins` array. [Browser and Vite](../platform/browser.md)
lists the options and what the build writes.

An application of your own also needs the page that mounts it: an `index.html` with
`<div id="app"></div>` and `<script type="module" src="/src/main.tsx"></script>`, and a `src/main.tsx`
that renders the app under `ConvexProvider` (below).

**8. Open a client.** The demo opens one for the page in `web/src/lib/client.ts`
(`web/src/lib/exporter.ts` passes the `otel` option that posts the core's spans to the
deployment's `/telemetry`):

<!-- sample: demos/notes/web/src/lib/client.ts -->

```ts
import { ConvexEmbeddedClient, UploadFetch } from "@estifanos-sh/convex-embedded/browser";

import { Clock } from "../../../lib/clock";
import { Failures } from "../../../lib/failure";
import { Invites } from "../../../lib/invites";
import { Joins } from "../../../lib/joins";
import { Status } from "../../../lib/stance";

import { options } from "./exporter";
import { Router } from "./route";
import { Viewport } from "./viewport";

export const client = new ConvexEmbeddedClient(import.meta.env.VITE_CONVEX_URL, options);

/** Fulfills the device-local upload URLs `generateUploadUrl` answers (runtime/client.yaml, Uploaded). */
export const upload = new UploadFetch(client).fetch;

export const failures = new Failures();
```

The demo hands the client to Convex Auth's `ConvexAuthProvider` (`web/src/main.tsx`), which signs
its users in with a passkey and gives the client their tokens through `setAuth`, and Convex's own hooks read
and write through it. A query answers and every change to it re-renders, and a mutation commits on
the device at once. The demo's page reads a page with `useQuery(api.pages.get, { id })`, and its properties row
writes the page's tags (`api` comes from `convex/_generated/api`):

<!-- sample: demos/notes/web/src/page.tsx -->

```tsx
function Properties(props: {
  id: Id<"pages">;
  meta: Meta;
  sealed: boolean;
  editable: boolean;
  writable: boolean;
}): ReactElement {
  const shell = useShell();
  const tag = useMutation(api.pages.tag);
  const [draft, setDraft] = useState<string | null>(null);
  const tags = [...(props.meta?.tags ?? [])].sort();
```

The status line follows the connection with `client.connectionState()`; a write the device
committed counts in `inflightMutations` until the deployment settles it, `client.paused()` says
while sync waits to sign in or, as `account`, while another account's tab holds the session, and `client.failure()` says when sync stopped for good:

<!-- sample: demos/notes/lib/stance.ts -->

```ts
  #stance(): Stance {
    const connection = this.client.connectionState();
    const links = this.client.peers()?.links ?? 0;
    const unsent = connection.inflightMutations;
    if (this.client.protocol() !== "current") return { kind: "outdated", links };
    const failure = this.client.failure();
    if (failure !== null) return { kind: "stopped", unsent, links, code: failure.code };
    if (away(connection)) return { kind: "offline", unsent, links };
    const paused = this.client.paused();
    if (paused === "account") return { kind: "elsewhere", links };
    if (paused !== null) return { kind: "unsigned", links };
    if (connection.isWebSocketConnected)
      return unsent === 0 ? { kind: "synced", links } : { kind: "unsettled", unsent, links };
    return { kind: "dialed", links };
  }
```

A device-only function is a Convex function reference too, imported from its module instead of
`api`: the demo lists its pinned pages with `usePaginatedQuery(pinned, {}, …)` and pins one with
`useMutation(toggle)`, both imported from `local/pins`.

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

- [Functions](../guide/functions.md) and [Client](../guide/client.md), the two halves this page wired.
- [Browser and Vite](../platform/browser.md), what the build writes and how to serve it.
- [Shipping updates](../guide/updates.md), before the first release.
- [Sealed fields](../features/sealed-fields.md), end-to-end encrypted fields, and [peers](../features/peers.md),
  sharing writes between a user's devices before the deployment answers.
