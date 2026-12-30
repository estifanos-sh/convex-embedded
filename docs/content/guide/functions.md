---
title: Functions
description: Where a table's rows live, which builder runs where, and what a replicated write does on the device and the deployment.
---

## Schema

`defineEmbeddedSchema(tables, options?)` from `@estifanos-sh/convex-embedded/schema` takes
Convex's `defineSchema` options. Each table says where its rows live:

| Declaration                    | Rows live                                         | Read by                                                                 |
| ------------------------------ | ------------------------------------------------- | ----------------------------------------------------------------------- |
| `replicatedTable(fields)`      | on the deployment and each device that reads them | `replicated.*` on either side; plain Convex functions on the deployment |
| `localTable(fields)`           | on this device only                               | `local.*`                                                               |
| `defineTable(fields)` (Convex) | on the deployment only                            | plain Convex functions; `replicated.mutation` on the deployment         |

Each takes what Convex's `defineTable` takes: a field map, or a document validator, an object or
a union of objects (`replicatedTable(v.union(v.object({ kind: v.literal("posted"), ... }), ...))`),
whose rows are the union, validated as Convex validates them, on the device as on the deployment.
An index may name a field only some members declare. A union table holds no collaborative field:
a collaborative field (`e.text()` and the rest) is merged at its path in every row of its table, so
one inside a union member is refused `EMBEDDED_DEFINITION` when the schema is defined. A member may
declare `e.audience` and `e.sealed` fields, as an object table does, when every member names the
same audience field (`/features/sealed-fields`).

Indexes, search indexes and vector indexes work on replicated and local tables, on the device as on the
deployment; a staged index is the deployment's alone. A replicated mutation reads and
writes a table only the deployment holds as Convex does: its device run commits nothing, and the
deployment runs the call, so it answers as a plain Convex mutation does: at once online, and
offline once the deployment is reached. A replicated query that reads such a table fails
`EMBEDDED_UNSUPPORTED`, and is refused by the type checker: a replicated query's `ctx` names only
the replicated tables.

## Shared helpers

A replicated function's `ctx` is `QueryCtx` or `MutationCtx`, which each module's generated
`convex/_embedded/<module>.ts` exports over the schema's replicated tables, with their `DataModel`,
as `_generated/server` does for the whole schema. A helper that both a replicated function and a
plain Convex one call is typed on them, and a plain function's `ctx` passes for it. A hosted row
holds no collaborative field, so such a helper reads one only from a replicated `ctx`. A helper typed
on the deployment's whole data model (`QueryCtx` from `_generated/server`) refuses a replicated
`ctx`, whose queries cannot reach a hosted-only table.

<!-- sample: demos/notes/convex/lib/attachments.ts -->

```ts
export async function attachmentByToken(db: Pick<QueryCtx["db"], "query">, token: string) {
  return await db
    .query("files")
    .withIndex("by_token", (query) => query.eq("token", token))
    .unique();
}
```

## Builders

Each module imports `replicated` and `revisions` from its generated builders,
`convex/_embedded/<module>.ts`, over a manifest of the module's own functions and every function a reference in its imports can name
(`api.notes.list`, `internal.notes.archive`, `makeFunctionReference("notes:list")`; a computed
reference such as `api.notes[name]` names every function of `notes`). A module that imports
`convex/embedded.ts` or another module's generated builders fails the build. `convex/embedded.ts`
exports the `push` endpoint, over the whole manifest. The generated
`convex/_embedded/local.ts` exports `local`, and an application with a
[sealed field](../features/sealed-fields.md) also gets `convex/_embedded/keys.ts`, the device's own
keys.

| Builder                                          | Runs                                                                                                         |
| ------------------------------------------------ | ------------------------------------------------------------------------------------------------------------ |
| `replicated.query`, `replicated.mutation`        | on the device, and on the deployment, which runs each device mutation again                                  |
| `replicated.internalQuery`                       | on the device and the deployment, called by replicated functions and the deployment's own, never by a client |
| `replicated.internalMutation`                    | on the deployment, called by other functions or the scheduler                                                |
| `local.query`, `local.mutation`, `local.action`  | on the device only                                                                                           |
| `local.internalMutation`, `local.internalAction` | on the device only, as internal functions                                                                    |
| Convex's `query`, `mutation`, `action`           | on the deployment only                                                                                       |

## Keep a module's context

Convex normally builds a new JavaScript context for each call of a function, and evaluates the
function's module and all it imports in it. A replicated module imports the Embedded runtime, so
calling one of its functions directly on the deployment, from a plain Convex client, an HTTP action
or the scheduler, would pay for that evaluation each time. The bundler therefore adds this export
to each replicated module and to `convex/embedded.ts`, and Convex keeps the context for the
module's next call. A module that already declares `experimental_reuseContext` is left as it is, so
`false` turns it off for that module:

<!-- sample: demos/notes/convex/pages.ts -->

```ts
export const experimental_reuseContext = true;
```

Mean time inside the function, in milliseconds, on a local backend on 2026-12-24, 400 calls each:

| Call                                       | Without it | With it |
| ------------------------------------------ | ---------- | ------- |
| Demo's `pages:children`, a page of a list  | 17.7       | 6.0     |
| Demo's `pages:editTitle`                   | 39.3       | 23.1    |
| Read one row, replicated                   | 9.9        | 2.0     |
| Read one row, plain Convex                 | 3.4        | 1.6     |
| Read 100 rows, replicated                  | 14.0       | 4.1     |
| Read 100 rows, plain Convex                | 5.2        | 3.1     |
| Change one plain column, replicated        | 12.3       | 2.5     |
| Change one plain column, plain Convex      | 3.7        | 1.7     |
| Rewrite one collaborative text, replicated | 21.3       | 10.3    |

An Embedded device's own pushes and page reads take the same time with or without it: they reach the
module through its generated transport, which always keeps its context. So a value stored outside a
function carries over between pushes in every replicated module, and the rule below holds for each
one, with the export or without it.

Actions get a new context each time.

**Convex calls this setting experimental, and in any replicated module a value stored outside a
function can carry over into the next request, including another person's.** This module would hand
one person's name to the next:

```ts
export const experimental_reuseContext = true;

let reader = "";

export const greet = replicated.query({
  args: {},
  handler: async (ctx) => {
    const user = await ctx.auth.getUserIdentity();
    if (user !== null) reader = user.name ?? "";
    return `Hello ${reader}`;
  },
});
```

Declare what a request works out inside the function, and leave only constants outside it:

```ts
export const experimental_reuseContext = true;

const GREETING = "Hello";

export const greet = replicated.query({
  args: {},
  handler: async (ctx) => {
    const user = await ctx.auth.getUserIdentity();
    const reader = user?.name ?? "";
    return `${GREETING} ${reader}`;
  },
});
```

The build refuses the first with `EMBEDDED_DEFINITION`, naming the file, the line and the variable.
It refuses a function, in the module or in a file of yours it imports, that assigns to a variable
declared outside every function, sets or deletes a property of one, or changes an array, `Map` or
`Set` declared there. It cannot tell a harmless cache from a leak, so it refuses both: fill the cache
outside the functions, or work the value out in each call.

The build misses a value that is handed to another function, held under a second name, kept by one
function for another it returns, changed by a method of a class of your own, or kept by an installed
package. It also misses an array, `Map` or `Set` changed by its own method where it is imported or
sits inside another object, as in `state.items.push(row)`. Read those yourself.

## Replicated mutations

A replicated mutation runs on the device against what it holds and commits its rows, and the
record it will push, in one transaction before the call resolves, online or offline. The commit
is in the store's file when the call resolves, so it survives a reload, a closed tab or a killed
process; it survives a power cut once a later `client.flush()` or `close()` returns
([Guarantees](../features/guarantees.md)).

A run that throws on the device commits nothing: the deployment runs the call, after the
device's earlier writes, and its answer is the call's, as for a plain Convex mutation. Offline the
call waits for the deployment as a plain Convex mutation waits for its socket: its promise is
pending, in memory, until the deployment answers, and the writes called after it go on. The device
cannot tell a check that fails from a check over a row it does not hold, so it answers neither
itself. A call whose arguments name a hosted row the device does not hold yet runs nothing on the
device, and the deployment decides it the same way. Only a client with no deployment answers its
own throw, `EMBEDDED_UNHELD` for what its store does not hold
(`docs/spec/mutations/online.yaml`, Deployment, Offline, Unheld).

The device pushes its writes in order, and the deployment admits each once, by its replica and
counter, so a resend is answered as the first send was. The deployment runs the same handler on
what it holds, and that run is the truth: the device's rows take what it wrote, so for plain
fields the later write wins unless the handler reads and decides. The run sees the device's
clock and draws: `Date.now()`, `new Date()` and `Date()` are the time the device ran the mutation, and `Math.random`,
`crypto.randomUUID` and `crypto.getRandomValues` draw what they drew on the device.

A run the handler throws on settles `EMBEDDED_REJECTED`, one that crosses a Convex limit or a
record's bound `EMBEDDED_INADMISSIBLE`; neither writes anything on the
deployment. A write of a removed device, or one whose place a copy of the store used, settles
`EMBEDDED_REPLAY_RECLAIMED`, and the deployment may have applied it before. The device keeps its
version of each row as a `rejected` revision, which the application reads through
[revisions](../features/revisions.md#rejected-writes). A refusal is logged through the client's `logger`, as Convex's
client logs a failed mutation. Collaborative fields merge, and a collaborative write the
deployment's run decides differently is kept the same way ([the CAS model](../architecture/cas.md)).

A device runs a replicated mutation within Convex's limits plus what the deployment's run of it
will add, so a write that would cross one there is refused `EMBEDDED_INADMISSIBLE` on the device at
once and writes nothing. A local function is bound by no Convex transaction limit.

## Hosted functions

A plain Convex function runs on the deployment, as Convex's client runs it, over the one
replication socket. A hosted query loads (`undefined`) until the deployment answers. A hosted
mutation or action waits in memory for a socket signed in as the account it was made as, and is
not kept across a reload. A mutation is sent under one request id, again on each new socket of
that account until answered; an action goes once. If the socket is next signed in as another
account, a call never sent is refused `EMBEDDED_RUNTIME` and one already sent
`EMBEDDED_HOSTED_INDETERMINATE`, as a close that takes it after a socket did does. A client with
no `url` refuses all three `EMBEDDED_OFFLINE`.

## Device-only functions

`local.*` functions live in directories outside `convex/`, which the bundler takes as its `local`
option. They read and write `localTable` rows, read replicated ones, and never reach the
deployment. A public one is a Convex function reference, imported from its module where a
deployed one comes from `api`, and called as any other: `useQuery(pinned)`,
`useMutation(toggle)`, `client.mutation(toggle, { documentId })`.

A local action runs on the device with Convex's action context (`runQuery`, `runMutation`,
`scheduler`, `storage`, `auth`), online or offline, for what only the device can do: `fetch` from
it, its own secrets, its network. As in Convex it is no transaction: each `runQuery` and
`runMutation` is its own, and a replicated mutation it runs replicates as a client's does. Its
`ctx.storage.store` and `get` work offline, and the files a local function stores are
[the device's alone](../features/files.md#local-files).
A device action does not run another action: `ctx.runAction` is refused `EMBEDDED_UNSUPPORTED`,
and a `local.internalAction` is reached through the scheduler.

## Packages

A package built for Embedded is Convex's "re-mounting an API" pattern with one addition: its
tables. It exports the tables, which the installer names in its own schema, and builders for its
functions, which the installer mounts on its own builders. To Embedded they are the application's
own, so a write or rerun still crosses into `components.embedded` once and into no other component.
The demo's comments (`demos/notes/comments/index.ts`) are one:

```ts
// convex/schema.ts
export const comments = new Comments({ comments: "comments", drafts: "commentDrafts" });
export default defineEmbeddedSchema({
  comments: comments.table,
  commentDrafts: comments.drafts,
  // the application's own tables
});
// convex/comments.ts
export const { list, create, edit, react, remove } = comments.mount(replicated, access);
// local/comments.ts
export const { draft, save } = comments.mountLocal(local);
```

| What the package holds                 | Where it lives                                   | Offline                                     |
| -------------------------------------- | ------------------------------------------------ | ------------------------------------------- |
| `replicatedTable`s and their functions | The installer's schema and `replicated` builders | Optimistic, and the deployment replays them |
| `localTable`s and their functions      | The installer's schema and `local` builders      | The device decides, and nothing is pushed   |
| Deployment-only state                  | A plain Convex component the package ships       | Its calls wait, as any component call does  |
| Hosted functions                       | The installer's plain `mutation` and `query`     | As any hosted function                      |

A replicated mutation that calls the package's component is the deployment's to decide: it waits
offline and commits nothing on the device until the deployment runs it. To keep such a write
optimistic, as an aggregate or a counter usually wants, the mutation schedules a hosted
`internalMutation` that calls the component instead (`ctx.scheduler.runAfter(0, ...)`). The device
commits the write at once, and only the deployment runs the component. The cost is atomicity: the
write and the component's update land in separate transactions, so the job can fail after the write
has landed (`docs/spec/mutations/replay.yaml`, Deployment).

The installer names every table, so two packages never collide. A component the application
installs keeps only the deployment's tables: the build refuses `EMBEDDED_DEFINITION` one whose
schema declares a `replicatedTable` or a `localTable`, since a row a device holds lives in the
application's schema.

## Scheduler

A local mutation's and a local action's `ctx.scheduler` schedule and cancel local functions only
(anything else is `EMBEDDED_INVALID_ARGUMENT`), and the device runs them. As in Convex, a
mutation's jobs take effect only if it commits, an action's at once whatever its outcome, and a
scheduled action runs at most once.

A replicated mutation's `ctx.scheduler` schedules any function, a plain Convex `mutation` or
`action` included, as Convex's does: on the device the call answers a job id at once and the job
reads `pending` until the deployment's run of the mutation schedules it, inside that run's
transaction, so a refused write schedules nothing; the device then reads it `success`, and the
deployment's id names the same job, or `failed` with the refusal's code when the write is refused.
A name no function has is `EMBEDDED_INVALID_ARGUMENT` on the device, and so is a query or a local
function. A client with no `url` runs every job itself, and a job naming a hosted function fails as
an unregistered function. A finished job is kept for Convex's one-week retention
(`docs/spec/mutations/scheduler.yaml`, Named, Mapped, Unreplicated, Retention).

## Pagination

A paginated query reads as Convex's does on either side: `maximumRowsRead` and
`maximumBytesRead` bound the rows read before any filter, and a page cut by them answers
`pageStatus` `"SplitRequired"` (`"SplitRecommended"` as it nears them) with a `splitCursor`. Search
pages are not bounded by them, as in Convex.

## Where the device differs

A function on the device runs in [QuickJS](../architecture/crates/runtime.md), from the pack the bundler compiles, with Convex's
globals and Convex's errors for what Convex refuses. Four differences are deliberate:

- **No WebAssembly.** `WebAssembly` is absent on the device, and the build refuses
  `EMBEDDED_DEFINITION` an application whose device functions import a `.wasm` file or read the `WebAssembly` global.
  Put such work in a plain Convex function.
- **No signing key.** `signJwt` (from `convex/server`, or the deprecated `ctx.auth.signJwt`) signs with the deployment's key, which never ships to
  a device: a replicated mutation that calls it commits nothing on the device and the deployment
  runs the call, signing as Convex's does (offline, once it is reached); a query that calls it fails
  as Convex's does, and a local mutation or action that calls it is refused `EMBEDDED_UNSUPPORTED`.
- **No other components, no function handles.** An installed component (a rate limiter, an
  aggregate, a workpool) keeps its tables on the deployment, and a handle names a function only the
  deployment holds. A replicated mutation that calls a component other than `embedded` (Convex
  Auth's `getSession` is answered on the device), `createFunctionHandle` or `log.audit` (whose log
  is the deployment's) commits nothing on the device and the deployment runs the call, as with
  `signJwt`: offline it waits, and a device-only client refuses it `EMBEDDED_UNHELD`. A replicated
  query, one a mutation calls included, or a local function that calls one is refused
  `EMBEDDED_UNSUPPORTED`, on the device and on the deployment alike, at build time where its own
  code spells it. A `v.function()` argument or field holds a handle the deployment
  minted, checked as Convex checks it: its shape, never its `fnType`, `args` or `returns`.
- **No environment variables.** A deployment's secrets never ship to a device: `process.env`
  reads every valid name as `undefined` there, and refuses an invalid one with Convex's error. A replicated function's run on the deployment reads
  Convex's own.

`ctx.meta.getDeploymentMetadata()` answers what the deployment said when the device last
connected, so a device that has never connected refuses it `EMBEDDED_OFFLINE`.
`getRequestMetadata()` has no `ip` or `userAgent` on the device, and a local function's
`getTransactionMetrics()` reads `Infinity` for each limit nothing binds; a nested call's
`transactionLimits` binds the metrics it names.

## What a device holds

A device holds what its queries return, as a Convex client does, and a query that returns a row
whole is how a row reaches its store. Whole means the result holds an object with every key of the
row, system fields included, at the row's value; other keys beside them are fine, so
`{ ...row, url }` counts. A projection, a derived value and a row with a key deleted are not whole:
the device receives that query's answer and nothing of the row.

So return rows from the queries a screen holds, and let the rest project:

```ts
export const list = replicated.query({
  args: { paginationOpts: paginationOptsValidator },
  handler: async (ctx, { paginationOpts }) =>
    await ctx.db.query("documents").order("desc").paginate(paginationOpts),
});

export const outline = replicated.query({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => (await ctx.db.get(id))?.body ?? [],
});
```

Offline:

| What the device holds                       | A query over the row                                        | A mutation naming the row           |
| ------------------------------------------- | ----------------------------------------------------------- | ----------------------------------- |
| The row, returned whole by a query held now | runs and shows the device's writes                          | runs, and replays on the deployment |
| Only a projection                           | answers the deployment's last result until it answers again | waits for the deployment's answer   |

`outline` above needs no list of its own: while `list` or any other held query returns the document,
it runs offline over the stored row. Drop the last such query and the row leaves the store, and
`outline` keeps the deployment's last answer through a local write, showing the write once the
deployment answers, while a query returning its rows whole shows it at once. Online nothing is refused: a watch answers the
deployment's copy, and the deployment runs a mutation naming a row the device does not hold. A
device-only query naming such a row has no copy to answer: it loads until a held query returns the
row.

Four patterns are worth knowing:

- **A check before a write reads a row too.** A mutation guarded by `ctx.db.get(parent)` needs
  `parent` held to resolve offline; without it the call waits for the deployment and its write shows
  when the deployment answers. Hold what your mutations read, not just what a screen shows.
- **An indexed read names no row.** A mutation or query reading a range runs over the rows the
  store holds, with withheld ones missing, and only the deployment's replay of the mutation
  corrects what it decided from them. `.first()` or `.collect()` over rows the device does not hold
  answers `null` or a shorter list offline, as the same read does on rows no query ever listed.
- **A whole row brings all its fields.** A list returning rows sends every field of every listed
  row to the device. Keep what a list should not carry in a table of its own, which a detail query
  returns, as the notes demo keeps a document's likes and tags in `meta`.
- **Hold only what the caller may see.** A row returned is a row on the device, so the access
  check goes in the handler, before the row is returned; a row a query reads and does not return
  stays on the deployment. Return `null` or filter a row out and nothing of it travels but its id.

## Testing

`@estifanos-sh/convex-embedded/test` registers the component with a
[`convex-test`](https://docs.convex.dev/testing/convex-test) instance (0.0.62 or later), as
`app.use(embedded)` does in `convex.config.ts`, and returns the component's API. The component's
modules are the ones Convex deploys, so a test runs the deployment's side of each function.

```ts
import { convexTest } from "convex-test";
import { register } from "@estifanos-sh/convex-embedded/test";

const t = convexTest(schema, modules);
register(t);
```

## Further reading

- [Client](./client.md), how a call reaches these functions.
- [Collaborative fields](../features/collaborative-fields.md), [sealed fields](../features/sealed-fields.md)
  and [revisions](../features/revisions.md).
- [Shipping updates](./updates.md), deploying a change while older builds still write.
- Convex's [functions](https://docs.convex.dev/functions), [scheduling](https://docs.convex.dev/scheduling)
  and [pagination](https://docs.convex.dev/database/pagination), which these builders keep.
