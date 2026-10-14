# Convex Embedded

`@estifanos-sh/convex-embedded` runs your Convex queries and mutations on the device, against a
durable local store, and replicates them with your Convex deployment. A replicated mutation
commits locally at once, online or offline, and the deployment replays the same handler when the
device reconnects. Collaborative fields (text, counters, sets, documents) merge concurrent edits
instead of overwriting them.

The browser runs the storage engine compiled to WASM in a dedicated worker over OPFS. Node, Bun
and Expo run the same engine as a native library.

The documentation covers each platform ([browser](../../docs/content/platform/browser/+page.md),
[Expo](../../docs/content/platform/expo/+page.md), [Node and Bun](../../docs/content/platform/node/+page.md)),
[collaborative fields](../../docs/content/features/collaborative-fields/+page.md) and the
[guarantees](../../docs/content/features/guarantees/+page.md); this README is the quickstart and
the API at a glance.

## Install

```sh
npm install @estifanos-sh/convex-embedded convex
npm install --save-dev vite typescript
```

`convex` 1.46 or newer and Node 20.19 or newer are required. The package has no root import: a
client comes from its platform entrypoint (`/browser`, `/node`, `/bun`, `/expo`) and the build
adapter from `/vite`, `/metro` or `/unplugin`.

## Quickstart

This builds a small notes app with Vite. The finished app is
[`demos/quickstart`](../../demos/quickstart) in the repository, and every sample below is checked
against it.

**1. Create a deployment.** In an empty project, let Convex create its `convex/` directory and a
deployment (choose a local deployment, or log in for a cloud one):

```sh
npm pkg set type=module
npx convex dev --once
```

This writes `.env.local` with `VITE_CONVEX_URL` and generates `convex/_generated`, which the
Embedded bundler reads in step 9.

**2. Install the component** in `convex/convex.config.ts`:

<!-- sample: demos/quickstart/convex/convex.config.ts -->

```ts
import embedded from "@estifanos-sh/convex-embedded/convex.config";
import { defineApp } from "convex/server";

const app = defineApp();
app.use(embedded);
export default app;
```

**3. Define the schema** in `convex/schema.ts`. Each table says where its rows live:

<!-- sample: demos/quickstart/convex/schema.ts -->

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
  notes: replicatedTable({
    title: v.string(),
    body: e.text(),
    likes: e.count(),
    tags: e.set(v.string()),
    photo: v.optional(v.id("_storage")),
    updatedAt: v.number(),
  })
    .index("by_updatedAt", ["updatedAt"])
    .searchIndex("search_body", { searchField: "body" }),
  drafts: localTable({ noteId: v.id("notes"), text: v.string() }).index("by_noteId", ["noteId"]),
  events: defineTable({ kind: v.string(), at: v.number() }),
});
```

- `replicatedTable` rows live on the deployment and on every device that reads them.
- `localTable` rows never leave the device.
- `defineTable` rows stay on the deployment, as in any Convex app.

`e.text()`, `e.count()` and `e.set()` declare collaborative fields (see
[Collaborative fields](#collaborative-fields)).

**4. Wire Embedded into the deployment** in `convex/embedded.ts`:

<!-- sample: demos/quickstart/convex/embedded.ts -->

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

export const { page, pull, push } = embedded;
export const { replicated, revisions } = embedded;
```

`page`, `pull` and `push` are the endpoints devices replicate through; export them
under these names. `convex/embedded.generated.ts` does not exist yet: the bundler writes it in
step 9. Commit it, and never edit it by hand.

**5. Write functions.** `replicated.query` and `replicated.mutation` take a Convex definition and
run on the device, against its store, as well as on the deployment, which replays a device's
mutation when it syncs. In `convex/notes.ts` (importing `paginationOptsValidator` from
`convex/server`, `v` from `convex/values` and `replicated` from `./embedded`):

<!-- sample: demos/quickstart/convex/notes.ts -->

```ts
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) =>
    await ctx.db.query("notes").withIndex("by_updatedAt").order("desc").paginate(paginationOpts),
});
```

<!-- sample: demos/quickstart/convex/notes.ts -->

```ts
export const create = replicated.mutation({
  args: { title: v.string() },
  handler: async (ctx, { title }) =>
    await ctx.db.insert("notes", {
      title,
      body: "",
      likes: 0,
      tags: [],
      updatedAt: Date.now(),
    }),
});

export const write = replicated.mutation({
  args: { id: v.id("notes"), body: v.string() },
  handler: async (ctx, { id, body }) => {
    await ctx.db.patch(id, { body, updatedAt: Date.now() });
  },
});
```

A plain Convex function (`query`, `mutation` or `action` from `./_generated/server`) stays
hosted: the client calls it on the deployment, and it fails `EMBEDDED_OFFLINE` while the device is
offline. In `convex/events.ts`:

<!-- sample: demos/quickstart/convex/events.ts -->

```ts
export const record = mutation({
  args: { kind: v.string() },
  handler: async (ctx, { kind }) => {
    await ctx.db.insert("events", { kind, at: Date.now() });
  },
});
```

**6. Write device-only functions** in a directory outside `convex/`, here `local/drafts.ts`. They
read and write `localTable` rows, read replicated ones, and never reach the deployment:

<!-- sample: demos/quickstart/local/drafts.ts -->

```ts
import { v } from "convex/values";

import { local } from "../convex/embedded.generated";

export const save = local.mutation({
  args: { noteId: v.id("notes"), text: v.string() },
  handler: async (ctx, { noteId, text }) => {
    const draft = await ctx.db
      .query("drafts")
      .withIndex("by_noteId", (q) => q.eq("noteId", noteId))
      .unique();
    if (draft === null) await ctx.db.insert("drafts", { noteId, text });
    else await ctx.db.patch(draft._id, { text });
  },
});
```

**7. Configure Vite** in `vite.config.ts`. The adapter discovers your functions, writes
`convex/embedded.generated.ts`, and bundles the worker and the WASM engine:

<!-- sample: demos/quickstart/vite.config.ts -->

```ts
import { convexEmbedded } from "@estifanos-sh/convex-embedded/vite";
import { defineConfig } from "vite";

import schema from "./convex/schema.ts";

export default defineConfig({
  plugins: [convexEmbedded({ schema, local: "local" })],
  server: {
    headers: {
      "Cross-Origin-Opener-Policy": "same-origin",
      "Cross-Origin-Embedder-Policy": "require-corp",
    },
  },
});
```

The engine needs cross-origin isolation, so production responses must send the same two headers.
`convexDir`, `schemaPath` and `generatedPath` override the conventional paths.

**8. Open a client** in `src/main.ts`, loaded by an `index.html` holding a `<ul id="notes">`
(`api` comes from `../convex/_generated/api`, and `drafts` is `import * as drafts from
"../local/drafts"`):

<!-- sample: demos/quickstart/src/main.ts -->

```ts
const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });
await client.open();

client.connection.subscribe(({ local, replication }) => {
  document.title = `Notes (${local.status}, ${replication.status})`;
});

const list = document.querySelector("#notes") ?? document.body;
const notes = client.watch(api.notes.list, { paginationOpts: { numItems: 20, cursor: null } });
const render = () => {
  const page = notes.localQueryResult()?.page ?? [];
  list.replaceChildren(
    ...page.map((note) => {
      const item = document.createElement("li");
      item.textContent = `${note.title}: ${note.body} (${note.likes} likes)`;
      return item;
    }),
  );
};
notes.onUpdate(render);
render();

const id = await client.mutation(api.notes.create, { title: "First note" });
await client.mutation(api.notes.write, { id, body: "Written on this device." });
await client.mutation(api.notes.like, { id });
await client.mutation(drafts.save, { noteId: id, text: "Not synced anywhere." });
```

A device-only function is called by its import, everything else through Convex's `api`.

**9. Generate, deploy and run**, in this order:

```sh
npx vite build   # writes convex/embedded.generated.ts
npx convex dev   # pushes the schema and functions; keep it running
npx vite         # in a second terminal; open the URL it prints
```

The bundler reads `convex/_generated` (step 1), and `convex dev` bundles
`convex/embedded.generated.ts`, so the first `vite build` comes before the first full
`convex dev`. From then on the running `vite` keeps the generated file current and `convex dev`
pushes each change. The page lists the note with its like, and its title reads
`Notes (ready, online)` once replication connects. Stop the deployment and the page keeps
working: mutations commit locally and replicate when it returns.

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
The client calls a public one by its import with `client.action`, as step 8 calls `drafts.save`
with `client.mutation`; a `local.internalAction` is reached through `ctx.runAction` or the
scheduler.

A local mutation's and a local action's `ctx.scheduler` schedule and cancel local functions only
(anything else is `EMBEDDED_INVALID_ARGUMENT`), and the device runs them. As in Convex, a
mutation's jobs and cancels take effect only if it commits, an action's take effect at once
whatever its outcome, and a scheduled action runs at most once.

A paginated query reads as Convex's does on either side: `maximumRowsRead` and `maximumBytesRead`
bound the rows read before any filter, and a page cut by them answers `pageStatus`
`"SplitRequired"` (`"SplitRecommended"` as it nears them) with a `splitCursor`. Search pages are
not bounded by them, as in Convex.

## Client

<!-- sample: demos/quickstart/src/main.ts -->

```ts
const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });
await client.open();
```

| Member                                            | Does                                                                                           |
| ------------------------------------------------- | ---------------------------------------------------------------------------------------------- |
| `open()`                                          | opens the local store and starts replication; resolves once local work can run                 |
| `query(ref, args)`, `mutation(ref, args)`         | run a function where its placement allows: on the device when it can, else on the deployment   |
| `action(ref, args)`                               | runs a local action on the device, or a hosted Convex action on the deployment                 |
| `watch(ref, args)`                                | a `Watch`: `onUpdate(callback)` returns an unsubscriber, `localQueryResult()` the latest value |
| `connection.get()`, `connection.subscribe(fn)`    | the local store's state and replication's state (below)                                        |
| `auth.set(fetchToken, onChange?)`, `auth.clear()` | hosted authentication, taking what `ConvexClient.setAuth` takes                                |
| `trace.subscribe(listener)`                       | every diagnostic span the client and its runtime produce                                       |
| `reset()`                                         | deletes the whole local store and reopens it empty (below)                                     |
| `close()`                                         | lets accepted mutations commit, then closes; idempotent                                        |

`connection.get()` returns `{ local, replication }`. `local.status` is `idle`, `starting`,
`ready` (with `durable: true`, or `false` where the browser gives no durable storage: no OPFS, an
insecure context, blocked site data or a private window; the store then runs in memory and the
`runtime.open` span names the cause), `failed` or `closed`. `replication.status` is `disabled` (no `url`), `starting`, `offline`,
`online` (with `sync: "queued"` or `"idle"`), `blocked`, `error` or `closed`; `failed`, `blocked`
and `error` carry an `error` with its `code`.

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

Each platform's client takes its own options:

| Entrypoint      | Options                                                                                                                              |
| --------------- | ------------------------------------------------------------------------------------------------------------------------------------ |
| `/browser`      | `url?`; the Vite adapter supplies the functions and the worker                                                                       |
| `/node`, `/bun` | `schema`, `modules` (the Convex modules by name), `local?` (device-only module loaders), `path`, `url?`, `otel?`; Bun also `native?` |
| `/expo`         | `path?`, `url?`, `otel?`; the Metro adapter supplies the functions                                                                   |

A browser app loads offline once it has loaded once: every bundler adapter emits an app-shell
service worker over the build's files, and the browser client registers it (Metro builds native
apps, which need none).

`otel` is your `@opentelemetry/api` module; every span is mirrored into its tracer. See
[Browser and Vite](../../docs/content/platform/browser/+page.md),
[Node and Bun](../../docs/content/platform/node/+page.md) and
[Expo and Metro](../../docs/content/platform/expo/+page.md).

## Revisions

`revisions(table)` returns the revision helpers of a replicated table. They are not functions of
their own: the application calls them from inside its own replicated queries and mutations, after
checking that the caller may reach the row, as it checks any other read or write.

<!-- sample: demos/quickstart/convex/history.ts -->

```ts
const history = revisions("notes");

// Every note is shared in the quickstart, so a caller may reach the revisions of any note that
// exists. An application with owners checks them where each handler checks this.

export const restore = replicated.mutation({
  args: { id: v.id("notes"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Note not found.");
    return await history.restore(ctx, id, revId);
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
uploads when the device reconnects, before any replay that names it. Upload through
`UploadFetch`, a `fetch` that fulfills a device-local upload URL and forwards every other request:

<!-- sample: demos/quickstart/src/main.ts -->

```ts
const uploads = new UploadFetch(client);

export async function attach(note: Id<"notes">, file: File): Promise<void> {
  const url = await client.mutation(api.files.generateUploadUrl, {});
  const response = await uploads.fetch(url, {
    method: "POST",
    headers: { "Content-Type": file.type },
    body: file,
  });
  const { storageId } = (await response.json()) as { storageId: Id<"_storage"> };
  await client.mutation(api.files.attach, { id: note, photo: storageId });
}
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

<!-- sample: demos/quickstart/convex/notes.ts -->

```ts
export const search = replicated.query({
  args: { text: v.string() },
  handler: async (ctx, { text }) =>
    await ctx.db
      .query("notes")
      .withSearchIndex("search_body", (q) => q.search("body", text))
      .take(10),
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

<!-- sample: demos/quickstart/src/main.ts -->

```ts
export async function write(note: Id<"notes">, body: string): Promise<void> {
  try {
    await client.mutation(api.notes.write, { id: note, body });
  } catch (error) {
    if (error instanceof EmbeddedError && error.code === "EMBEDDED_INADMISSIBLE") {
      console.warn(`The write was refused: ${error.refusal}`);
      return;
    }
    throw error;
  }
}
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
| `/browser`, `/node`, `/bun`, `/expo`                      | `ConvexEmbeddedClient` and its `ConvexEmbeddedClientOptions`; `EmbeddedError`, `EmbeddedErrorCode`, `AdmissionCode`, `CapabilityCode`; `EmbeddedConnectionState`, `EmbeddedLocalConnectionState`, `EmbeddedReplicationConnectionState`, `EmbeddedConnectionError`, `EmbeddedConnectionErrorCode`; `Watch`; `EmbeddedRevision`; `UploadFetch`, `ConvexEmbeddedUploadFetch`; `EmbeddedSpan`, `EmbeddedSpanEvent`, `EmbeddedSpanAttributes`; `OpenTelemetry`, the type of the `otel` option; `EmbeddedSchema` (as a type) |
| `/node`, `/bun`                                           | also `ConvexModules` and `ConvexLocalModules`, the types of the `modules` and `local` options                                                                                                                                                                                                                                                                                                                                                                                                                          |
| `/bun/native`                                             | `native`, the addon a `bun build --compile` binary passes as `native` to embed it                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| `/schema`                                                 | `defineEmbeddedSchema`, `replicatedTable`, `localTable`, `EmbeddedSchema`; the data models `DeviceDataModel`, `ReplicatedDataModel` and `ServerDataModel` of a schema; `EmbeddedTableValidator`                                                                                                                                                                                                                                                                                                                        |
| `/values`                                                 | `e` (`text`, `count`, `set`, `doc`, `list`, `tree`, `cell`); `EmbeddedValue`, `RichText`                                                                                                                                                                                                                                                                                                                                                                                                                               |
| `/server`                                                 | `defineEmbedded` and the `Embedded` it returns (`replicated`, `revisions`, `page`, `pull`, `push`), `DefineEmbeddedOptions`; `Replicated`, `EmbeddedQueryCtx`, `EmbeddedMutationCtx`; `Revisions`, `Revision`; `Pull`, `Push`; `revisionValidator`, `revisionPageValidator`, `revisionOriginValidator`, `revisionStatusValidator`, `EmbeddedRevision`                                                                                                                                                                  |
| `/local`                                                  | types of device-only functions: `Local`, `LocalQuery`, `LocalMutation`, `LocalAction`, `LocalQueryCtx`, `LocalMutationCtx`, `LocalActionCtx`, `LocalFunction`, `LocalFunctionArgs`, `LocalFunctionReturns`, `LocalBuilder`, `PublicLocalQuery`, `PublicLocalMutation`                                                                                                                                                                                                                                                  |
| `/vite`                                                   | `convexEmbedded` (also the default export), `ConvexEmbeddedPluginOptions`                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `/metro`                                                  | `withConvexEmbedded`, `ConvexEmbeddedMetroOptions`                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| `/unplugin`                                               | `convexEmbeddedUnplugin` (also the default export) for esbuild, Rollup, Rolldown, Rspack and webpack; `ConvexEmbeddedUnplugin`, `ConvexEmbeddedPluginOptions`                                                                                                                                                                                                                                                                                                                                                          |
| `/devtools`                                               | `EmbeddedDevtools.open(client, options?)`, a browser panel of the client's spans, connection and store; `EmbeddedDevtoolsOptions`                                                                                                                                                                                                                                                                                                                                                                                      |
| `/convex.config`                                          | the Convex component, for `app.use`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| `/internal/local`, `/_generated/component.js`, `/bundler` | read by generated code, Convex's codegen and the adapters; not for applications                                                                                                                                                                                                                                                                                                                                                                                                                                        |
