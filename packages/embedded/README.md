# Convex Embedded

`@estifanos-sh/convex-embedded` runs your Convex queries and mutations on the device, against a
durable local store, and replicates them with your Convex deployment. A replicated mutation
commits locally at once, online or offline, and the deployment replays the same handler when the
device reconnects. Collaborative fields (text, counters, sets, documents) merge concurrent edits
instead of overwriting them.

The browser runs the storage engine compiled to WASM in a dedicated worker over OPFS. Node and Bun
run the same engine as a native library on a worker thread, and React Native as a native library.

The documentation covers each platform ([browser](../../docs/content/platform/browser/+page.md),
[React Native](../../docs/content/platform/native/+page.md), [Node and Bun](../../docs/content/platform/node/+page.md)),
[collaborative fields](../../docs/content/features/collaborative-fields/+page.md) and the
[guarantees](../../docs/content/features/guarantees/+page.md); this README is the quickstart and
the API at a glance.

## Install

```sh
npm install @estifanos-sh/convex-embedded convex
npm install --save-dev vite typescript
```

`convex` 1.46 or newer and Node 20.19 or newer are required. The package has no root import: a
client comes from its platform entrypoint (`/browser`, `/node`, `/bun`, `/native`) and the build
adapter from `/vite`, `/metro` or `/unplugin`.

## Quickstart

This walks through a Vite app step by step. Every sample below comes from the notes demo,
[`demos/notes`](../../demos/notes) in the repository, and is checked against it: its Convex
functions are in [`convex/`](../../demos/notes/convex), its device-only functions in
[`local/`](../../demos/notes/local), the browser app in [`web/`](../../demos/notes/web) and the
React Native app (an Expo app) in [`native/`](../../demos/notes/native).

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
    body: order(),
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

- `replicatedTable` rows live on the deployment and on every device that reads them.
- `localTable` rows never leave the device.
- `defineTable` rows stay on the deployment, as in any Convex app.

`e.text()`, `e.count()` and `e.set()` declare collaborative fields, and `e.doc()` with a nested
`e.list()` the demo's block order (see [Collaborative fields](#collaborative-fields)).

**4. Wire Embedded into the deployment** in `convex/embedded.ts`:

<!-- sample: demos/notes/convex/embedded.ts -->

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

export const { page, push, pull } = embedded;

export const { replicated, revisions } = embedded;
```

`page`, `pull` and `push` are the endpoints devices replicate through; export them
under these names. `convex/embedded.generated.ts` does not exist yet: the bundler writes it in
step 9. Commit it, and never edit it by hand.

**5. Write functions.** `replicated.query` and `replicated.mutation` take a Convex definition and
run on the device, against its store, as well as on the deployment, which replays a device's
mutation when it syncs. In `convex/documents.ts` (importing `paginationOptsValidator` and
`paginationResultValidator` from `convex/server`, `v` from `convex/values` and `replicated` from
`./embedded`):

<!-- sample: demos/notes/convex/documents.ts -->

```ts
/** Every document, most recently updated first, a page at a time. */
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(summaryValidator),
  handler: async (ctx, args) => {
    const result = await ctx.db
      .query("documents")
      .withIndex("by_updatedAt")
      .order("desc")
      .paginate(pageOptions(args.paginationOpts));
    return { ...result, page: result.page.map(summary) };
  },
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
hosted: the client calls it on the deployment, and it fails `EMBEDDED_OFFLINE` while the device is
offline. In `convex/remote.ts`:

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
import { local } from "../convex/embedded.generated.js";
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

**7. Configure Vite** in `vite.config.ts`. The adapter discovers your functions, writes
`convex/embedded.generated.ts`, and bundles the worker and the WASM engine. The demo's web app
lives beside its functions, so it names their directories (`convexDir` and `local` are paths, and
`schema` is the default export of `convex/schema.ts`):

<!-- sample: demos/notes/web/vite.config.ts -->

```ts
      convexEmbedded({
        convexDir,
        generatedPath,
        local: localDir,
        schema,
      }),
```

`convexDir`, `schemaPath` and `generatedPath` override the conventional paths. `generatedPath` is
relative to `convexDir` and checked in beside the schema, never inside `_generated/`, which
Convex's code generator empties of every file it did not write; the adapter refuses it there. The
store runs in
one dedicated worker and shares no memory with the page, so it needs no cross-origin isolation
headers.

**8. Open a client.** The demo opens one for the page in `web/src/lib/client.ts` (its `Session`
signs the demo's users in):

<!-- sample: demos/notes/web/src/lib/client.ts -->

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

import { Session } from "./session";

export const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });

export const session = new Session(client);
session.open();

export const clientReady = client.open();
```

The client is a drop-in for Convex's `ConvexReactClient`: the demo hands it to `ConvexProvider`
(`web/src/main.tsx`), and Convex's own hooks read and write through it. A query answers and every
change to it re-renders, and a mutation commits on the device at once. The demo's document
details read a document's likes and tags and write them (`api` comes from
`convex/_generated/api`):

<!-- sample: demos/notes/web/src/document-meta.tsx -->

```ts
/**
 * A document's likes, tags and review status. Likes and tags are collaborative values written as
 * plain ones, so every device's likes add up and tags merge; the status is a plain field changed
 * only by a signed-in reviewer.
 */
export function DocumentMeta(props: {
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
  const tags = held?.tags ?? [];

  const run = (write: Promise<unknown>): void => void write.catch(reportError);
  const addTag = (): void => {
    const tag = tagDraft.trim();
    if (tag === "") return;
    setTagDraft("");
    run(updateTags({ id: documentId, tag, present: true }));
  };
```

The page follows the connection's state with `useConvexConnectionState()`; a write the device
committed counts in `inflightMutations` until the deployment settles it:

<!-- sample: demos/notes/web/src/app.tsx -->

```tsx
function RemoteStatus(props: {
  body: EditorStatus | null;
  connection: ConnectionState;
}): ReactElement {
  const { body, connection } = props;
  const link: Link = connection.isWebSocketConnected
    ? "online"
    : connection.hasEverConnected || connection.connectionRetries > 0
      ? "offline"
      : "starting";
```

A device-only function is called by its import (the demo pins a document with
`client.mutation(toggle, { documentId })`, `toggle` imported from `local/pins`), everything else
through Convex's `api`.

**9. Generate, deploy and run**, in this order:

```sh
npx vite build   # writes convex/embedded.generated.ts
npx convex dev   # pushes the schema and functions; keep it running
npx vite         # in a second terminal; open the URL it prints
```

The bundler reads `convex/_generated` (step 1), and `convex dev` bundles
`convex/embedded.generated.ts`, so the first `vite build` comes before the first full
`convex dev`. From then on the running `vite` keeps the generated file current and `convex dev`
pushes each change. Stop the deployment and the page keeps working: mutations commit locally and
replicate when it returns.

## Schema

| Declaration                    | Rows live                                         | Read by                                                                 |
| ------------------------------ | ------------------------------------------------- | ----------------------------------------------------------------------- |
| `replicatedTable(fields)`      | on the deployment and each device that reads them | `replicated.*` on either side; plain Convex functions on the deployment |
| `localTable(fields)`           | on this device only                               | `local.*`                                                               |
| `defineTable(fields)` (Convex) | on the deployment only                            | plain Convex functions                                                  |

`defineEmbeddedSchema(tables, options?)` takes Convex's `defineSchema` options. Indexes and search
indexes work on replicated and local tables, on the device as on the deployment. A replicated
function that reads a table which is not replicated fails `EMBEDDED_UNSUPPORTED`.

## Collaborative fields

A collaborative field (`e.text()`, `e.count()`, `e.set()`, `e.doc()` with nested `e.list()`,
`e.tree()` and `e.cell()`) is a column a query returns as a plain value and a mutation writes with
`ctx.db.insert`, `ctx.db.patch` or `ctx.db.replace`; concurrent writes merge instead of
overwriting, and a set reads in Convex's value order.
[Collaborative fields](../../docs/content/features/collaborative-fields/+page.md) covers each kind,
how it merges, and the limits a write must respect.

## Functions

| Builder                                          | Runs                                                                 |
| ------------------------------------------------ | -------------------------------------------------------------------- |
| `replicated.query`, `replicated.mutation`        | on the device, and on the deployment, which replays device mutations |
| `replicated.internalMutation`                    | on the deployment, called by other functions or the scheduler        |
| `local.query`, `local.mutation`, `local.action`  | on the device only                                                   |
| `local.internalMutation`, `local.internalAction` | on the device only, as internal functions                            |
| Convex's `query`, `mutation`, `action`           | on the deployment only                                               |

A replicated mutation commits locally and resolves without waiting for the deployment, as a
Convex optimistic update. When it syncs, the deployment re-runs the handler on what it holds, and
that run is the truth: the device's rows take what it wrote, so for plain fields the later sync
wins unless the handler reads and decides. A replay the handler throws on settles
`EMBEDDED_REJECTED`, and the device keeps its version as a revision. Collaborative fields merge and
never conflict.

A local action runs on the device with Convex's action context (`runQuery`, `runMutation`,
`runAction`, `scheduler`, `storage`, `auth`), online or offline, for what only the device can do:
`fetch` from it, its secrets, its network. As in Convex it is no transaction: each `runQuery` and
`runMutation` is its own, and a replicated mutation it runs replicates as a client's does. Its
`ctx.storage.store` and `get` work offline, and a file it stores uploads as any device file does.
The client calls a public one by its import with `client.action`, as step 8 calls `toggle` with
`client.mutation`; a `local.internalAction` is reached through `ctx.runAction` or the scheduler.

A local mutation's and a local action's `ctx.scheduler` schedule and cancel local functions only
(anything else is `EMBEDDED_INVALID_ARGUMENT`), and the device runs them. As in Convex, a
mutation's jobs and cancels take effect only if it commits, an action's take effect at once
whatever its outcome, and a scheduled action runs at most once.

A paginated query reads as Convex's does on either side: `maximumRowsRead` and `maximumBytesRead`
bound the rows read before any filter, and a page cut by them answers `pageStatus`
`"SplitRequired"` (`"SplitRecommended"` as it nears them) with a `splitCursor`. Search pages are
not bounded by them, as in Convex.

## Client

<!-- sample: demos/notes/web/src/lib/client.ts -->

```ts
export const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });
```

The client is Convex's `ConvexReactClient` to `ConvexProvider`, the `convex/react` hooks
(`useQuery`, `useMutation`, `useAction`, `usePaginatedQuery`, `useConvexConnectionState`),
`@convex-dev/react-query`'s `ConvexQueryClient` and auth providers that call `setAuth`. It has
Convex's members, and a few of its own:

| Member                                                | Does                                                                                                 |
| ----------------------------------------------------- | ---------------------------------------------------------------------------------------------------- |
| `open()`                                              | opens the local store and starts replication; resolves once local work can run (a call opens it too) |
| `query(ref, args)`, `mutation(ref, args, options?)`   | run a function where its placement allows: on the device when it can, else on the deployment         |
| `action(ref, args)`                                   | runs a local action on the device, or a hosted Convex action on the deployment                       |
| `watchQuery(ref, args)`                               | Convex's stateless `Watch`: `onUpdate(callback)` returns an unsubscriber, `localQueryResult()` reads |
| `prewarmQuery({ query, args })`                       | subscribes a query until its first answer                                                            |
| `connectionState()`, `subscribeToConnectionState(fn)` | Convex's `ConnectionState` (below)                                                                   |
| `setAuth(fetchToken, onChange?)`, `clearAuth()`       | authentication, as Convex's                                                                          |
| `url`, `logger`                                       | the deployment's URL and the client's logger, as Convex's                                            |
| `trace.subscribe(listener)`                           | every diagnostic span the client and its runtime produce                                             |
| `reset()`, `flush()`                                  | deletes the whole local store and reopens it empty (below); makes committed writes durable           |
| `close()`                                             | lets accepted mutations commit, then closes; idempotent                                              |

`connectionState()` is Convex's shape. `isWebSocketConnected`, `hasEverConnected`,
`connectionCount` and `connectionRetries` describe the replication session's socket.
`inflightMutations` counts each write the device committed and the deployment has not yet
settled, from its commit, online or offline, plus each request of the session's own on its
socket until a transition reflects it, as Convex counts its mutations; `inflightActions` counts
the deployment's actions in flight; `hasInflightRequests` is either being above zero, and
`timeOfOldestInflightRequest` the oldest one's time. So `hasInflightRequests === false` means no
write this device made is still only on it. `useQuery` loads (`undefined`) while a query has no
answer; a `usePaginatedQuery` list is its pages in order up to the first still loading.

A `mutation`'s `optimisticUpdate` is laid over the client's queries for a mutation the deployment
runs (a plain Convex mutation), as Convex's client lays it, until the mutation returns. A
replicated or local mutation commits on the device and its watches answer the commit itself, so
its optimistic update is not run.

Reads are deterministic. While replication is online, a query or watch answers once the
deployment's copy of what it reads has landed on the device, and is loading (`undefined`, as
Convex's `useQuery`) until then; offline it answers from the local store, which is then the
device's whole truth. A paginated query shows its pages whole, in order, up to the first still
loading. A collaborative field the device holds only as a manifest (no query it holds has read
it) loads while online and is refused `EMBEDDED_FIELD_PENDING` offline, never read as empty.
The local store and the calls it serves end by an event, never because time passed: a store slow
by any amount is waited for. Only a call to the deployment has a timeout, and it answers
`EMBEDDED_HOSTED_INDETERMINATE` (a write) or `EMBEDDED_OFFLINE` (a read).

`reset()` deletes everything this device holds that the deployment may not: unsynced writes,
local tables, revisions only this device keeps, and files not yet uploaded. Use it when `open`
fails `EMBEDDED_STORE_INCOMPATIBLE` (a store an incompatible version wrote); it works at any time,
and calls made while it runs wait for the fresh store.

Each platform's client takes its own options beside Convex's client options:

| Entrypoint      | Options                                                                                                              |
| --------------- | -------------------------------------------------------------------------------------------------------------------- |
| `/browser`      | `url?`; the Vite adapter supplies the functions and the worker                                                       |
| `/node`, `/bun` | `application` (the generated `convex/embedded.generated.ts`, which the worker thread loads), `path`, `url?`, `otel?` |
| `/native`       | `path?`, `url?`, `otel?`; the Metro adapter supplies the functions                                                   |

Of Convex's options, `logger`, `verbose`, `unsavedChangesWarning` and
`skipConvexDeploymentUrlCheck` work as in Convex. `webSocketConstructor`,
`onServerDisconnectError`, `reportDebugInfoToConvex`, `authRefreshTokenLeewaySeconds`,
`expectAuth` and `initialAuthTokenReuse` are refused `EMBEDDED_UNSUPPORTED`: the replication
socket is opened where the store runs (a page's worker, Node's and Bun's worker thread, the native
host), and the core fetches a token when the deployment asks for one, on no clock.

A browser app loads offline once it has loaded once: every bundler adapter emits an app-shell
service worker over the build's files, and the browser client registers it (Metro builds native
apps, which need none).

`otel` is your `@opentelemetry/api` module; every span is mirrored into its tracer. See
[Browser and Vite](../../docs/content/platform/browser/+page.md),
[Node and Bun](../../docs/content/platform/node/+page.md) and
[React Native and Metro](../../docs/content/platform/native/+page.md).

## Revisions

`revisions(table)` returns the revision helpers of a replicated table. They are not functions of
their own: the application calls them from inside its own replicated queries and mutations, after
checking that the caller may reach the row, as it checks any other read or write.

The demo keeps the revisions of its documents (`history` is `revisions("documents")`):

<!-- sample: demos/notes/convex/rev.ts -->

```ts
// The demo's access rule: every document is shared, so a caller may reach the revisions of any
// document that exists. An application with owners checks them where each handler checks this.
export const get = replicated.query({
  args: { id: v.id("documents"), revId: v.string() },
  returns: v.union(revisionResult, v.null()),
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    return await history.get(ctx, id, revId);
  },
});

export const list = replicated.query({
  args: { id: v.id("documents"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { id, paginationOpts }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    return await history.list(ctx, id, paginationOpts);
  },
});
```

Every helper takes `ctx` first and the row's `Id<table>`:

- `create(ctx, id)` keeps the row's values as they stand, collaborative ones as a read renders
  them (an empty or never-written field is kept as its empty value). A revision is named by the
  hash of that state, the row and every id in its values named as every replica names them, so
  one state of a row is kept once and has one `revId` on the device and the deployment.
- `list(ctx, id, paginationOpts)` returns a `PaginationResult` of the row's revisions, newest
  first, as `.paginate()` does: `maximumRowsRead`, `maximumBytesRead`, `endCursor`,
  `splitCursor` and `pageStatus` included, and a cursor from another row is refused, and `get(ctx, id, revId)` one of them or `null`. They include
  every write the deployment refused (its `origin` is `rejected`), which the device keeps on its
  own. A page of a query that lists them discloses them, so they read offline and reactively.
- `restore(ctx, id, revId)` patches a revision's values back over the row with `ctx.db.patch`,
  keeping the row as it stood as a `displaced` revision, so a collaborative field merges with
  whatever other writers changed since and the restore is itself undoable. It replays as the
  replicated mutation that called it.
- `remove(ctx, id, revId)` deletes a retained revision. Nothing else does: a revision is kept until
  it is removed.

Each throws a `ConvexError` whose `data.code` is `EMBEDDED_INVALID_ARGUMENT` for a missing row or
revision, or an id of another table. All of them work offline.

## Files

Convex's file storage works on the device, offline included: `ctx.storage.generateUploadUrl`,
`getUrl`, `delete` and `getMetadata` in replicated functions, and `ctx.db.system.get` and
`ctx.db.system.query` on `_storage` and `_scheduled_functions`. A file stored offline has its `Id<"_storage">` at once and
uploads when the device reconnects, before any replay that names it. A page uploads through
`UploadFetch`, a `fetch` that fulfills a device-local upload URL and forwards every other request,
or stores the bytes in a device-only action, as the demo attaches a file to a document:

<!-- sample: demos/notes/local/attachments.ts -->

```ts
/**
 * Stores a file on this device and attaches it to a document, online or offline: the device
 * uploads the file before the attachment's replay reaches the deployment.
 */
export const attach = local.action({
  args: {
    bytes: v.bytes(),
    contentType: v.string(),
    documentId: v.id("documents"),
    name: v.string(),
    token: v.string(),
  },
  returns: v.string(),
  handler: async (ctx, { bytes, contentType, documentId, name, token }) => {
    const storageId = await ctx.storage.store(new Blob([bytes], { type: contentType }));
    const stored = await ctx.storage.get(storageId);
    if (stored === null || stored.size !== bytes.byteLength) {
      throw new Error("The stored file does not match the chosen one.");
    }
    await ctx.runMutation(api.files.attach, {
      contentType,
      documentId,
      name,
      size: stored.size,
      storageId,
      token,
    });
    return token;
  },
});
```

`getUrl` answers a device-local URL while the device holds the bytes.

A file created on the deployment or on another device reaches the device through the rows that
name it: when a held page's rows name it, the device downloads it, checks its size and sha256, and
installs it under the id the row names. Online, a query reading it loads (`undefined`) until it
lands; offline, it reads as the store holds it. It leaves the device once no held page names it,
and a delete on the deployment takes it off every device.

The sha256 is encoded as the deployment encodes it: base64 in a `_storage` document, hex from
`ctx.storage.getMetadata`, and base64 in `ctx.storage.store(blob, { sha256 })`, which refuses a
blob whose digest differs.

## Search

A `searchIndex` on a replicated or local table is kept on the device too, and `withSearchIndex`
ranks rows with Convex's own algorithm over the rows the device holds. Its search field may be a
collaborative `e.text()`:

<!-- sample: demos/notes/convex/documents.ts -->

```ts
/** The documents whose collaborative title matches `query`, most relevant first, a page at a time. */
export const search = replicated.query({
  args: { query: v.string(), paginationOpts: paginationOptsValidator },
  returns: paginationResultValidator(summaryValidator),
  handler: async (ctx, args) => {
    const result = await ctx.db
      .query("documents")
      .withSearchIndex("search_title", (q) => q.search("title", args.query))
      .paginate(pageOptions(args.paginationOpts));
    return { ...result, page: result.page.map(summary) };
  },
});
```

Every answer reads one state of the store, as a Convex query reads one timestamp: the ranking reads
the rows a `take` or a page asks for in the same read, and one whose filters leave it short ranks
again with twice the rows, at most a logarithmic number of times. Iterating a search reads its rows
in growing chunks at the state its ranking read, so a loop that stops at the first match reads
about one row; a write that moves the rows it already took makes the query run again rather than
answer from two states. Scores use the statistics of the rows each side holds, so a device holding part
of a table matches the same rows as the deployment but can rank them differently.

## Errors and limits

Every error the package throws is an `EmbeddedError` with a stable `code`; the deployment throws a
`ConvexError` whose `data.code` is the same code. Branch on the code, never on the message.

The demo's error boundary branches on the code of a store that failed to open
(`EMBEDDED_STORE_INCOMPATIBLE`, thrown into it by the first read) and offers to reset it:

<!-- sample: demos/notes/web/src/startup-error.tsx -->

```tsx
function OlderStoreNotice(): ReactElement {
  const [confirming, setConfirming] = useState(false);
  const [resetting, setResetting] = useState(false);
  const [failure, setFailure] = useState<string | null>(null);
  const reset = async () => {
    setResetting(true);
    try {
      await client.reset();
      location.reload();
    } catch (error) {
      setFailure(error instanceof Error ? error.message : String(error));
      setResetting(false);
    }
  };
```

| Code                                                | Means                                                                                                          |
| --------------------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| `EMBEDDED_INVALID_ARGUMENT`                         | the call passed input the API does not accept; a refused capability's `refusal` (a `CapabilityCode`) names why |
| `EMBEDDED_INADMISSIBLE`                             | a collaborative write crossed a bound; `refusal` (an `AdmissionCode`) names it                                 |
| `EMBEDDED_FIELD_PENDING`                            | a collaborative field not yet on the device, read offline or written; it works once a query loads it           |
| `EMBEDDED_REJECTED`                                 | a synced write the deployment did not apply; a same-id retry answers the same code                             |
| `EMBEDDED_OFFLINE`, `EMBEDDED_HOSTED_INDETERMINATE` | a hosted call could not run, or its outcome is unknown                                                         |
| `EMBEDDED_STORE_INCOMPATIBLE`                       | an incompatible version wrote the store; `reset()` it                                                          |
| `EMBEDDED_COMMIT_INDETERMINATE`                     | a durable sync failed; the commit may or may not have landed, and the reopened store decides                   |
| `EMBEDDED_STORE_ENDED`                              | the call reached a store that had ended and did nothing; issue it again once the store has reopened            |
| `EMBEDDED_DEFINITION`                               | a schema or function definition the runtime cannot use                                                         |
| `EMBEDDED_INVARIANT`                                | a bug in Embedded, to report                                                                                   |

A write past a limit is refused whole and writes nothing; the
[limits table](../../docs/content/features/collaborative-fields/+page.md#limits) gives each limit
and its code, and [Guarantees](../../docs/content/features/guarantees/+page.md) states what an
acknowledged write means.

## Exports

| Entrypoint                                                | Exports                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| --------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `/browser`, `/node`, `/bun`, `/native`                    | `ConvexEmbeddedClient` and its `ConvexEmbeddedClientOptions`; `EmbeddedError`, `EmbeddedErrorCode`, `AdmissionCode`, `CapabilityCode`; `EmbeddedConnectionState`, `EmbeddedLocalConnectionState`, `EmbeddedReplicationConnectionState`, `EmbeddedConnectionError`, `EmbeddedConnectionErrorCode`; `Watch`; `EmbeddedRevision`; `UploadFetch`, `ConvexEmbeddedUploadFetch`; `EmbeddedSpan`, `EmbeddedSpanEvent`, `EmbeddedSpanAttributes`; `OpenTelemetry`, the type of the `otel` option; `EmbeddedSchema` (as a type) |
| `/node/worker`, `/bun/worker`                             | the store's worker thread each client starts; not for applications                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `/bun/native`                                             | `native`, the addon the Bun worker thread loads; not for applications                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| `/schema`                                                 | `defineEmbeddedSchema`, `replicatedTable`, `localTable`, `EmbeddedSchema`; the data models `DeviceDataModel`, `ReplicatedDataModel` and `ServerDataModel` of a schema; `EmbeddedTableValidator`                                                                                                                                                                                                                                                                                                                        |
| `/values`                                                 | `e` (`text`, `count`, `set`, `doc`, `list`, `tree`, `cell`); `EmbeddedValue`, `RichText`                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `/server`                                                 | `defineEmbedded` and the `Embedded` it returns (`replicated`, `revisions`, `page`, `pull`, `push`), `DefineEmbeddedOptions`; `Replicated`, `EmbeddedQueryCtx`, `EmbeddedMutationCtx`; `Revisions`, `Revision`; `Pull`, `Push`; `revisionValidator`, `revisionPageValidator`, `revisionOriginValidator`, `revisionStatusValidator`, `EmbeddedRevision`                                                                                                                                                                  |
| `/local`                                                  | types of device-only functions: `Local`, `LocalQuery`, `LocalMutation`, `LocalAction`, `LocalQueryCtx`, `LocalMutationCtx`, `LocalActionCtx`, `LocalFunction`, `LocalFunctionArgs`, `LocalFunctionReturns`, `LocalBuilder`, `PublicLocalQuery`, `PublicLocalMutation`                                                                                                                                                                                                                                                  |
| `/vite`                                                   | `convexEmbedded` (also the default export), `ConvexEmbeddedPluginOptions`                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `/metro`                                                  | `withConvexEmbedded`, `ConvexEmbeddedMetroOptions`                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `/unplugin`                                               | `convexEmbeddedUnplugin` (also the default export) for esbuild, Rollup, Rolldown, Rspack, webpack and Bun; `ConvexEmbeddedUnplugin`, `ConvexEmbeddedPluginOptions`                                                                                                                                                                                                                                                                                                                                                     |
| `/devtools`                                               | `EmbeddedDevtools.open(client, options?)`, a browser panel of the client's spans, connection and store; `EmbeddedDevtoolsOptions`                                                                                                                                                                                                                                                                                                                                                                                      |
| `/convex.config`                                          | the Convex component, for `app.use`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `/internal/local`, `/_generated/component.js`, `/bundler` | read by generated code, Convex's codegen and the adapters; not for applications                                                                                                                                                                                                                                                                                                                                                                                                                                        |
