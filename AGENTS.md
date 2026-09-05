- don't run the dev server, that is manually handled by another proccess
- we use vp and pnpm

--- project-doc ---

<!--VITE PLUS START-->

# Using Vite+, the Unified Toolchain for the Web

This project is using Vite+, a unified toolchain built on top of Vite, Rolldown, Vitest, tsdown, Oxlint, Oxfmt, and Vite Task. Vite+ wraps runtime management, package management, and frontend tooling in a single global CLI called `vp`. Vite+ is distinct from Vite, and it invokes Vite through `vp dev` and `vp build`. Run `vp help` to print a list of commands and `vp <command> --help` for information about a specific command.

Docs are local at `node_modules/vite-plus/docs` or online at https://viteplus.dev/guide/.

## Built-in Commands vs Scripts

`vp <name>` runs a built-in command. `vp run <name>` runs a `package.json` script or a `vite.config.ts` task. Scripts cannot overwrite built-ins, so `vp dev` and `vp run dev` may do different things. Check `package.json` and `vite.config.ts` first, and run `vp run <name>` when the project defines a script or task with that name.

## Tool Versions

Run `vp toolchain` to show versions and relationships in the active Vite+
release. Add a tool name to select part of the graph. For example, run
`vp toolchain vite`. Use `--global` to ignore the local `vite-plus` package. Use
`vp why <package>` to show the package-manager dependency graph.

## Review Checklist

- [ ] Run `vp install` after pulling remote changes and before getting started.
- [ ] Run `vp check` and `vp test` to format, lint, type check and test changes.
- [ ] Check if there are `vite.config.ts` tasks or `package.json` scripts necessary for validation, run via `vp run <script>`.
- [ ] If setup, runtime, or package-manager behavior looks wrong, run `vp env doctor` and include its output when asking for help.

<!--VITE PLUS END-->

## Lexicon — API vocabulary for @estifanos-sh/convex-embedded

This section is the authoritative naming and shape contract for public APIs,
component functions, storage interfaces, and bindings. Read it before adding or
renaming a public function, validator, argument, return field, or namespace.
Deviating from it requires updating this section in the same change. <!-- law:lexicon-authority -->

Convex API names, platform APIs, generated files, external protocols, and
tool-required configuration keep their native spellings. Embedded does not force
one vocabulary across architectural boundaries. <!-- law:native-spellings -->

### Public entity verbs

Public client APIs, server facades, and app-facing component functions use these
verbs for ordinary entity operations: <!-- law:entity-verbs -->

| Verb     | Meaning                                                     | Do not use                               |
| -------- | ----------------------------------------------------------- | ---------------------------------------- |
| `get`    | Read one entity by identity or an explicit selector         | `read`, `fetch`, `find`, `lookup`        |
| `list`   | Read a bounded or paginated collection of entities          | `read`, `scan`, `query`, `all`, `getAll` |
| `create` | Create a new durable entity                                 | `insert`, `add`, `make`                  |
| `update` | Partially update an entity; the payload argument is `patch` | `write`, `patch`, `modify`               |
| `upsert` | Idempotently create or update an entity                     | `save`, `set`                            |
| `remove` | Permanently remove a public entity                          | `delete`, `destroy`, `clear`             |

`delete` remains correct for `ctx.db.delete` and low-level storage. It is not a
public entity verb: TypeScript cannot declare `export const delete`, which
otherwise produces aliases such as `export { deletion as delete }`. <!-- law:public-delete -->

### Public domain verbs

A workflow that is more specific than CRUD uses a domain verb whose semantics
are registered here. Do not hide a meaningful state transition behind `write`. <!-- law:domain-verbs -->

- `restore`: make a retained revision the active document state. Restoration
  preserves the revision record and must restore its matching CRDT state. <!-- law:restore-semantics -->

`compact` is not a public verb. Compaction is internal representation work with
one call site, the push fold defined below; do not re-expose it. <!-- law:compact-not-public -->

Add a new domain verb here before exposing it. `squash` is not a synonym for
revision removal. `checkpoint`, `payload`, `blob`, and similar representation
terms do not become public operations merely because the implementation uses
them. <!-- law:domain-verb-registry -->

### Storage-shaped verbs

Rust stores, napi/wasm bindings, and TypeScript modules under `storage/` use the
small storage vocabulary below. These restrictions do not apply to public APIs
or native Convex calls. <!-- law:storage-verbs -->

| Verb                | Meaning                                                        | Absorbs — do not use                                                                                                       |
| ------------------- | -------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------- |
| `read`              | Read one value, a range/page, or a count                       | `get`, `scan`, `list`, `gather`, `project`, `count`, `lookup`, `find`, local `fetch`                                       |
| `write`             | Persist a value or bytes — new, whole, partial, or lease state | `store`, `set`, `insert`, `replace`, `patch`, `stage`, `import`, `put`, `persist`, `claim`, `renew`, `release`, `complete` |
| `delete`            | Remove a durable record                                        | `drop`, `prune`, durable `remove`, `deleteAll`                                                                             |
| `clear`             | Reset or empty a whole collection/scope                        | `deleteAll`, `truncate`                                                                                                    |
| `encode` / `decode` | Bytes/transport codec                                          | `serialize`, `deserialize`                                                                                                 |
| `is` / `has`        | Boolean predicate                                              | `check`, `should`, `due`                                                                                                   |
| `push` / `pull`     | Remote wire transfer (the only replication verbs)              | `replicate`, `sync`, `apply`, `ack`, `settle`                                                                              |

Whole-store and transaction-scope roots stay bare verbs: `open`, `setup`,
`commit`, `close`. Durable job lifecycle transitions stay `complete`, `fail`,
and `cancel`. <!-- law:bare-verbs -->

Within the storage and binding layers, names flatten mechanically across the
FFI: `rev.read` (TS) → `revRead` (napi/binding) → `rev_read` / `rev::read`
(Rust). A public operation maps to those primitives through an explicit adapter;
its name is not mechanically inherited from the storage method it calls. <!-- law:ffi-flattening -->

### Convex-native vocabulary

Code operating directly on Convex primitives keeps Convex's terminology:
`ctx.db.get`, `query`, `insert`, `patch`, `replace`, `delete`, `collect`, `take`,
`first`, `unique`, and `paginate`; `ctx.scheduler.runAfter` / `runAt`; and
`query`, `mutation`, and `action` for function kinds. Do not rename these through
the Embedded lexicon. <!-- law:convex-native-vocabulary -->

### Public nouns and boundaries

- `crdt`: the live replicated state belonging to one collaborative document
  field, including the causal history required to merge future operations. <!-- law:noun-crdt -->
- `rev`: a retained, restorable after-image of one Convex document. Public
  namespaces and identity fields use `rev` / `revId`, never `history`, `branch`,
  or `ref`. Internal type names and prose may use the full word `revision`. <!-- law:noun-rev -->
- `doc`: two senses, and the namespace root decides which is meant rather than the
  spelling. At the storage boundary a `doc` is a Convex document: `RuntimeStorage.doc`
  reads and writes rows, and `DocSurface`, `DocPage`, and `DocWrite` are that
  boundary's types, reachable only through a store binding and named as an export by
  no entrypoint. In application vocabulary a `doc` is a CRDT field whose value is a
  whole structural document rather than one scalar, the fourth field kind beside
  `text`, `count`, and `set`. Neither sense reaches the other's objects: no
  application `ctx` or client publishes the storage surface, and no store binding
  publishes a field kind. Do not put CRDT maintenance metadata under either one;
  `doc.get` would misleadingly imply that it returns the document, and `crdt` stays
  the maintenance namespace for stored field state. <!-- law:noun-doc -->
- `e.doc(projection)` declares a structural document field, `docField(...)` mints
  the authorization capability an app query returns, `ctx.db.doc.apply` durably
  imports one authored update, and `client.doc(...)` opens a `DocHandle`. <!-- law:doc-field -->

  The handle's nouns are `doc` (the caller's own `loro-crdt` document), `value` (the
  materialized projection), and the `dirty` / `rebind` / `error` statuses. <!-- law:doc-handle-nouns -->

  That one property is the only place a public type names the CRDT implementation,
  and it is forced: Embedded never constructs the document, so the handle and an
  editor binding are one runtime instance and no wrapper can stand in for it without
  destroying the property the field exists for. Everything else an application reads
  or writes is implementation-neutral, including the `kind` that `crdt.get` and
  `crdt.list` report. <!-- law:doc-loro-exposure -->

  The durable token stays `"loro"` — it is a column of four component tables,
  a local SQLite value, and a push-wire discriminator, so it is data rather than
  vocabulary, and it is translated at the read instead of migrated. <!-- law:doc-loro-token -->

  Do not name any of this `crdt.*`. <!-- law:doc-crdt-naming -->

  A declared CRDT field holding no causal state reads as its kind's empty value —
  `""`, `0`, `[]`, `{}` — not as an absent field, because the empty value is what
  the field holds rather than a stand-in for what it does not. <!-- law:doc-empty-value -->

  That applies only where the schema declares the field required: under
  `v.optional(e.…)` an unwritten field stays absent, so an application that needs to
  tell never-written from empty says so by declaring it optional. <!-- law:doc-optional-absent -->

  A projection an empty document cannot satisfy is refused where it is declared,
  since every unwritten row of that table would otherwise be unreadable. <!-- law:doc-empty-projection -->

  A rejected write is not a verdict on what it carried. A terminated worker, a
  suspended runtime, and an indeterminate mutation all reject a write the store
  would have accepted, so the handle first re-derives the operations durable
  state is missing and offers them once more through the same authorized
  mutation. That re-offer names the operations under the `(peer, counter)`
  identities they were authored with — it is a retry of those operations, never
  a re-authoring of them, which is the one divergence a CRDT cannot heal. <!-- law:doc-reoffer -->

  The re-offer's own outcome is then classified, not assumed. Exactly two things
  are a verdict on the operations: a terminal mutation settlement, and a
  `ConvexError` — the value application and component code raise as their own
  answer, and the one error class every boundary between that code and the
  handle rebuilds as itself. Every other failure, a terminated worker and a
  crashed handler alike, arrives as a bare `Error` and names no verdict; the
  codes in `EMBEDDED_ERROR_CODES` cannot supply one either, because each of them
  names an infrastructure disposition and so is evidence for the transient case
  rather than against it. `rebind` therefore reports only a refusal the handle
  can point to. Any other failure, including one it cannot classify, keeps the
  session and its text, reports `error`, and parks the operations to re-offer
  when the field is next writable — an unclassifiable failure must never destroy
  authored text, because preserving it is recoverable and discarding it is not.
  An authoritative settlement skips the re-offer: it has already refused those
  operations downstream of this device. <!-- law:doc-verdict -->

  `rebind` carries `discarded`, the retiring session, alongside its `cause`.
  Discarding authored text is a reportable outcome, not a silent one: the
  retiring session holds the only copy of the operations the replacement lacks,
  and it is handed to status listeners before it is dropped so a refusal can be
  shown, exported, or re-authored. A handle must never destroy authored text
  without the application seeing it first. <!-- law:doc-discarded -->

- `storage`: the implementation boundary for bytes and durable records. Do not
  place revision or CRDT lifecycle operations under a public `storage` namespace. <!-- law:noun-storage -->
- `key`, `blob`, `file`, `id`, `ledger`, `mutation`, `clock`, `schedule`,
  `upload`, and `remote` remain storage or protocol nouns unless a separately
  documented public entity genuinely exists. <!-- law:storage-nouns -->

Public namespaces use singular nouns and `noun.[noun.]verb` grammar. Nest only
true sub-resources. Do not create a public namespace for one method; put that
operation on the closest existing entity until at least two coherent operations
justify the namespace. File organization does not by itself justify a public
namespace. <!-- law:namespace-grammar -->

The canonical public maintenance vocabulary is: <!-- law:maintenance-vocabulary -->

```text
crdt.get
crdt.list
crdt.remove

rev.create
rev.get
rev.list
rev.restore
rev.remove
```

`crdt.remove` removes the CRDT state of exactly one `expectedEpoch`: the current
epoch only once the field is detached, or an epoch already superseded by
`rev.restore` while the field stays active. Removing a superseded epoch retains
the field itself. It must reject the current epoch of an attached field. <!-- law:crdt-remove-epoch -->
`rev.remove` removes one retained revision and must reject the active revision. <!-- law:rev-remove-active -->
Blocking revisions are still revisions: enumerate them through `rev.list`, not
through a single-method `blocker` namespace. Checkpoints and payloads remain
private implementation details. <!-- law:blocking-revisions -->

Embedded exposes maintenance primitives but never chooses a removal policy for
application data. It must not remove, garbage-collect, retain, or restore
application data because of a write count, byte threshold, timer, cron, or
background heuristic, and it never invokes detached-state removal or revision
removal automatically. <!-- law:no-removal-policy -->
Only an explicit application call may start `crdt.remove`, `rev.restore`, or
`rev.remove`. <!-- law:removal-explicit-call -->
An application owns any scheduling or cron policy; Embedded schedules nothing,
and its maintenance operations must not call `ctx.scheduler`. <!-- law:maintenance-no-scheduler -->
Do not add threshold-triggered maintenance beyond the in-push checkpoint fold
defined below. <!-- law:threshold-maintenance -->
True causal garbage collection is not part of the public surface. <!-- law:causal-gc-private -->

Compaction is representation, not application data, so it is internal and has no
public entry point. It is the one operation Embedded starts on its own, and only
in the bounded form named here: a push may fold one CRDT field's own checkpoint
and tail into a new checkpoint, because that push has already read both and
imported them into Wasm to verify the effect it carries. The fold reads nothing
the push did not already read, writes only that field's checkpoint, and cannot
run outside a mutation the application itself called. <!-- law:compaction-internal -->

The fold may remove exactly one record: the checkpoint its own output supersedes,
of the same field and epoch, which is unreachable because reads resolve the
highest cursor and is byte-for-byte redundant with its successor. It must skip
that removal whenever a retained revision references the checkpoint or its blob
is shared, so a pinned checkpoint can never fail the push it rode in on. No
causal effect, payload, revision, or document row is ever removed this way.
Anything wider stays prohibited: no folding a field the push did not touch, no
scheduler, and no timer. <!-- law:fold-single-removal -->

Because the fold rewrites a field's checkpoint inside one epoch, a checkpoint is
identified by `(epoch, throughCursor)` on both sides of the wire, never by epoch
alone. Every checkpoint manifest — the one `pull` reports per CRDT field and the
one each bounded checkpoint page repeats — carries `epoch`, and the local store
accepts a same-epoch checkpoint whose cursor advances, treats a repeat of the
same fold as a no-op regardless of install time, and refuses a cursor regression
or a kind change. <!-- law:checkpoint-identity -->

A CRDT field's `kind` is part of its durable identity, not a property of the
schema that declares it. Kind is immutable for as long as the field holds causal
state, on the device and on the server alike: a `text`, `count`, or `set` history
is a single mergeable container at the reserved value key, a `loro` history is
whatever containers the application authored, and neither can be read as the
other. The hosted field already refuses a pushed effect whose kind differs from
the one it records; the local store applies the same rule to durable state. <!-- law:kind-immutability -->

Three schema transitions therefore have three distinct, registered outcomes: <!-- law:schema-transition-outcomes -->

- A plain field that becomes a CRDT field (`v.string()` to `e.text()`) is a
  seeded conversion, not a kind change. The field holds no causal state, so
  nothing is reinterpreted: the row's stored plain value stays where it is and
  the first local edit seeds it under `SEED_PEER`, byte-identically on every
  device. Migration must carry this through. A row rebuilt from an after-image
  under the new schema no longer carries that plain value, so the seed exists
  only while the durable row predates the change. <!-- law:seeded-conversion -->
- A CRDT field whose kind changes while it holds causal state is refused, by the
  candidate copy, before the candidate is published and before anything is
  discarded, and the active store is preserved. Embedded does not
  reinterpret the history, and it does not silently start the field over: both
  would destroy collaborative state the application never asked it to destroy. <!-- law:kind-change-refused -->

  The failure names the table, the row id, both kinds, and the
  candidate generation. <!-- law:kind-change-message -->

  The supported route is to declare the new kind under a new field name and carry
  the value across in an ordinary replicated mutation once the store is open — not
  in `setup`, which `law:setup-device-only` forbids a replicated write; the old
  field is then removed by the ordinary `crdt.remove` path once the application has
  detached it. <!-- law:kind-change-migration -->

  A kind change on a field that holds no state is free and is never refused. <!-- law:kind-change-free -->

- A `setup` action writes device-placement rows and nothing else. It is a local
  function, so the placement rule refuses it a replicated mutation, and that refusal
  carries the migration's durability rather than merely tidying the call graph: a
  replicated row written during setup would carry no origin that survives
  `finalizePrepare`, so the very migration that created it would drop it. A device
  row is written with its own origin unconditionally and survives every later
  generation, which is what makes the candidate reset safe. <!-- law:setup-device-only -->
- A CRDT field the target schema no longer declares — dropped, or demoted to a
  plain field — keeps its state dormant in the generation rather than making the
  store impossible to open, the same disposition an incompatible originated local
  field already gets. A later release that declares the same field and kind again
  reclaims it. <!-- law:dropped-field-dormant -->

The candidate CRDT repository copy is the one part of a generation that is
transplanted rather than rebuilt from origins, so a candidate projection reset
must leave it standing and rewind the copy that produced it. Every copy write is
therefore idempotent: re-copying an identical manifest, checkpoint, or effect is
a no-op, and the same effect id carrying different causal bytes is refused. This
is a property of the copy, not of `crdt.effect` appends, which stay append-only. <!-- law:copy-idempotence -->

Expiring internal replay envelopes and protocol leases is transport correctness,
not application maintenance. A durable replay envelope references the single
staged CRDT effect or retained revision blob; it never stores a second copy of
causal bytes. Expiry may remove only uncommitted transport state or a lease; it
must never mutate or remove canonical document, applied CRDT, revision, or file
records. <!-- law:envelope-expiry -->

### Public argument and return shapes

- Public facades take `ctx` followed by one object argument. Component functions
  define one flat argument object. Do not add positional domain arguments or
  `input` / `opts` envelopes. A function whose argument is a discriminated union
  is the one exception, because a Convex `args` record spells argument names as
  its keys and so cannot carry a top-level union; that union takes the name
  `request` and no other. <!-- law:facade-arguments -->
- Use `id` for a primary entity identity, `ids` for batch identity, and
  `<entity>Id` for a foreign identity. Revision operations whose authorization
  and idempotency require the document identity use the complete
  `{ table, rowId, revId }` tuple. CRDT field operations use
  `{ table, rowId, field }` and include the expected epoch when a destructive
  transition must compare against one exact generation. <!-- law:id-argument-names -->
- `list` filters live under optional `where`. Sorting uses `orderBy` and `order`. <!-- law:list-filters -->
- Pagination input is `paginationOpts`; pagination output is exactly
  `{ page, isDone, continueCursor }`. <!-- law:pagination-shape -->
- A single `get` returns the entity or `null`. A naturally bounded `list` may
  return an array; otherwise it must paginate. <!-- law:get-list-shape -->
- Public maintenance commands are explicit, idempotent, and independently
  revalidate advisory reads. They must be directly composable with Convex crons,
  `ctx.scheduler`, Workpool, CLI calls, and retries. <!-- law:maintenance-composability -->
- Do not build a parallel request/status/cancellation system when Convex
  scheduling primitives already own orchestration. Expose durable status through
  the entity's existing `get` / `list` result when status is part of that entity. <!-- law:no-parallel-status -->

### Id currency across the replication boundary

A document has two ids and they are not interchangeable. The local id
(`table|<32 hex>`, minted by `createId`) is the application's currency: it is the
only id a replicated read may publish and the only one `v.id()` validation, an
index, or a `db.get` resolves without a lookup. The hosted Convex id is wire
currency: it belongs to the deployment, to a retained result's addresses, and to
`remote.*` functions, which run on the deployment and speak only in it. <!-- law:id-currency -->

The rule is symmetric. An application never sees a hosted id from a replicated
read, and never sees a local id from a `remote.*` function. Between them sit
exactly three translation seams, and each one is total for the values it carries: <!-- law:id-seams -->

- Reads: `reconstruct` turns one retained result entry into an application value.
  Every id it emits is local — the addresses it splices, the `_id` of a
  projection the server could not match whole, the hosted `_id` a dirty-deleted
  row's retained base carries, and every `v.id` position the function's `returns`
  validator declares. An id with no local twin is the same storage-invariant
  fault an unmapped address is, because a pull ships every row its query read;
  the tick reports it as `EMBEDDED_DESYNC` and the local compute answers instead. A retained
  entry itself keeps hosted ids: it is device-independent and outlives any one
  replica's id map, so translation belongs at the read, never in the stored entry. <!-- law:id-seam-reads -->
- Arguments: a hosted id is admissible at a `v.id` position for either function
  kind, and admission substitutes its local twin when the row is disclosed. A
  query admits an undisclosed one verbatim and runs foreign, unless its `returns`
  validator declares a `v.id`: an undisclosed id cannot be translated at the read
  seam and publishing it back is the widening `law:id-no-widening` forbids, so the
  query is refused at admission rather than after it has run. A mutation is
  refused at admission whatever it returns, so it never runs against a row it
  cannot read. <!-- law:id-seam-arguments -->
- Mutation results: the `returns` validator names the id positions a replay
  compares, so a result's ids cross as hosted and come back as local. <!-- law:id-seam-results -->

Do not resolve a mismatch by widening `v.id()`, by publishing the hosted id, or
by dropping the row. Any of the three loses the property that makes a local id
worth having: that whatever the application read, it can write back. <!-- law:id-no-widening -->

### The pull page-commit invariant

Acceptance of a delivered pull change is a statement about the local store, never
a cache of the last wire message. Convex delivers subscription _transitions_, so
a driver whose in-memory acceptance outlives the data it described is never woken
to reconsider, and a store emptied underneath it — a devtools reset, browser
storage clearing, OPFS eviction, partial corruption — could otherwise never be
refilled. A delivered change may be skipped only while the store currently holds
a projection for `(table, serverId)` carrying the same `plainHash` and `rev`, and
only while the row that projection describes is still readable. That is one
indexed point read per changed row in the delivered page, bounded by page size. <!-- law:pull-acceptance -->

The page write then holds the matching invariant: once a pull page commits, every
row that page disclosed resolves locally — its server id maps to a local id, and
that local id carries a projection whose document is readable or is a local edit
awaiting its push. Disclosure is the page's membership plus the rows it wrote
projections for; a retained result received before its first cursor stays
cache-only and claims no projection dependency. The invariant is enforced at
exactly one place, inside the `remote_page_write` transaction, so a violation
rolls the page back and is attributable to the write that created it rather than
surfacing layers later as a document missing under a server id. <!-- law:pull-commit -->

A first violation is recovered, not reported: the driver drops its in-memory pull
acceptance and reprocesses the delivered result against the store, which is
enough whenever the driver was merely behind. Only a repeat violation on the same
page is the `EMBEDDED_DESYNC` failure state. <!-- law:pull-desync-recovery -->

### Connection status values

`connectionState()` reports two independent lifecycles, and a value from one
never stands in for the other. `local` is the device runtime: `idle`,
`starting`, `ready`, `failed`, `closed`. `replication` is durable push/pull:
`disabled`, `starting`, `offline`, `online`, `blocked`, `error`, `closed`. <!-- law:connection-lifecycles -->

`blocked` and `error` name different faults and must not be collapsed. `blocked`
means replication never ran because the local runtime failed to open — a
storage, migration, or wasm fault, reported identically on `local.failed`.
`error` means replication itself failed while the local runtime is usable. An
app that renders both as one "sync error" sends its reader looking for a
replication bug that is really a local one; adding a status that conflates them
again is a regression. <!-- law:blocked-vs-error -->

### Devtools views

The devtools panel's tab identifiers are `activity`, `data`, `replication`,
`crdt`, `storage`, `scheduler`, and `functions`. `replication` renders the
`type: "remote"` diagnostic stream; `crdt` renders device-local collaborative
field state. Neither issues a network round trip: `crdt` reports only what the
local store holds and names `detached` and server-side `compaction` as
unavailable rather than fetching them. <!-- law:devtools-tabs -->

The panel renders the diagnostic stream in-page, which no terminal, headless
run, or remote session can read. `startEmbeddedDevtoolsSink` forwards that
stream to the dev server, which writes it to a local JSONL file during
`vite dev` only. TanStack's own bus carries browser events to server listeners
but not to its SSE clients, so the log is the supported way to read the stream
outside the browser. Forwarding is best-effort telemetry: it disables itself
when the collector is absent and never fails a client operation. <!-- law:devtools-sink -->

One log holds exactly one dev-server run. The prior run is renamed aside to
`*.prev.jsonl` at startup and never merged into the current file, because a log
spanning restarts cannot be read: each client's `at` clock starts at zero, so
interleaved runs produce a timeline that is not one timeline. Each line is
`{ event, seq, session }` — `session` identifies one page load, `seq` orders the
run — so reloads and concurrent tabs stay separable within a run. <!-- law:devtools-log-shape -->

### Failure reporting

An error code is a closed disposition, not a diagnosis. When several distinct
conditions settle under one code, the code is not widened — the failure carries
a `cause` alongside it. <!-- law:error-code-closed -->

- `cause` is the registered name for a bounded reason a closed disposition was
  reached, shaped `{ code?, message }`: `code` is the originating error code
  when the failure carried one, and `message` is that failure's text truncated
  to 512 characters. It is reported, never persisted — the durable record keeps
  the closed code alone, and untrusted application text never enters a wire
  shape that is closed to `code`. Do not name this `reason`, `detail`, `error`,
  or `info`. <!-- law:cause-shape -->
- A per-tick first-failure summary is `<lane>Error`: `pullError` and
  `pushError`, each a single `code: message` line for the first failure that
  lane saw in the merged tick. <!-- law:lane-error -->
- A validation message names the failing value's path, and distinguishes an
  absent required field (`… is required but absent`) from a value of the wrong
  type (`… must be a string; received a number`). A failure on a stored row also
  names the table, the row id, and the candidate generation the row was
  hydrated into. <!-- law:validation-message -->
- Every code the application can receive is registered in `EMBEDDED_ERROR_CODES`
  with the disposition it names, and a code it can receive but cannot find there
  is not closed. The two connection lifecycles each end in a residual
  disposition, and those are what make the set closed rather than open-ended: a
  local fault no narrower code names is `EMBEDDED_RUNTIME`, and a replication
  fault no narrower code names is `EMBEDDED_REPLICATION`. A narrower registered
  code always wins where the failure carries one, and neither residual is
  widened to explain itself — the reason travels in the message. <!-- law:error-code-registry -->
- `EMBEDDED_DESYNC` is the closed disposition for a replica that cannot resolve
  what the deployment disclosed to it. It is a code, never a status: it reaches
  the application as `pullError` on the tick and therefore as
  `replication: "error"`, and it must not be reported as `blocked`, whose fault
  is a local runtime that never opened. <!-- law:desync-disposition -->
  The failure names the table and the row id the pull page-commit invariant
  rejected. <!-- law:desync-message -->

Authored file and folder names under package source, tests, and scripts are one
lowercase word; use folders for broad, meaningful scopes instead of kebab-case,
camelCase, snake_case, or folder-per-test segmentation. <!-- law:file-naming -->

## Test lanes

Every lane is one of three tiers, and the tier decides what a green result is allowed to mean. <!-- law:lane-tiers -->

- **Gate lanes** run on every change and must be green: `unit`, `runtime`, `storage`, `server`,
  `surface`, `browser`, `webkit`, and `demo`. `vp run ready` and CI run all of them. <!-- law:gate-lanes -->
- **Durability lanes** are gate lanes that assert a user's characters are still there afterwards
  rather than that a pixel appeared. `demo` is the only one today. They must never be given
  `retry`: a liveness flake retried into green is a masked data-loss bug, which is the exact class
  these lanes exist to catch. <!-- law:durability-lanes -->
- **Quarantined lanes** are runnable and red — kept red on purpose rather than deleted, because the
  failures are findings. `remote` is quarantined today; `metal` is quarantined today as well. Each
  carries its own entry below. A quarantined lane is not in
  `ready` or CI, and it stays quarantined only while an entry here names what is wrong with it. <!-- law:quarantined-lanes -->

A gate lane that drives a browser needs that browser installed by the workflow that runs it, and by
`scripts/setup.ts` for the machine a person runs `ready` on. A lane whose browser is installed
nowhere does not report red, it reports nothing: it raises out of the provider before its first
test, which is the shape a lane takes when it has never run. <!-- law:gate-lane-browsers -->

A lane that can silently execute fewer tests than it holds proves nothing, so the counts live in
`packages/embedded/tests/testkit/lanes.ts` and the lane script fails a short run. A lane that wrote
no report ran nothing and is counted as the shortest run there is, never as a pass. A lane script
driving more than one lane runs every one of them, because a lane cancelled by an earlier lane's
failure is a lane that cannot fail. A lane whose inputs are environmental checks them in
`globalSetup`, before any test, so "this lane could not run" is a named failure and never a
skip. <!-- law:lane-counts -->

### The `remote` lane

`packages/embedded/tests/remote/` runs against an isolated fixture deployment, never the
application deployment. Its safety check refuses to run unless `contract:read` answers with the
fixture sentinel, and that check must not be weakened — it is the only thing between a test run and
the user's data. Satisfying it means genuinely deploying `packages/embedded/tests/fixture`: <!-- law:remote-fixture-safety -->

1. `vp run @estifanos-sh/convex-embedded#build:ts` first — `tests/fixture/convex/convex.config.ts`
   mounts the component from `dist/component`, and a stale `dist` fails in ways that read as a
   Convex bug. <!-- law:remote-fixture-build -->
2. Deploy the fixture from `packages/embedded/tests/fixture`, and put its
   `CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY` in that directory's `.env.local`. <!-- law:remote-fixture-key -->
3. Pass `VITE_CONVEX_URL=<fixture url>` in the child environment. `resolveDeploymentUrl` reads the
   process environment before the root `.env.local`, and the root `.env.local` must not be
   rewritten — the development server depends on it. <!-- law:remote-lane-setup -->

The lane is quarantined because it has drifted from the product while it was unrunnable: 25 of its
36 failures are one root cause, a hosted `documents:write` that the server now refuses because
`documents.body` became a collaborative field, so the tests cannot seed a row. <!-- law:remote-quarantine -->

### The `metal` lane

`packages/embedded/tests/metal/` drives five real browser devices against the workspace deployment
— the same `VITE_CONVEX_URL` the demo reads, not the `remote` lane's isolated fixture. Its one
correctness test covers what no gate lane covers: a late-joining device importing the history it
missed, two devices editing offline and converging on reconnect, and a `rev.create` snapshot
restored across devices. `demo` reaches the same deployment but drives two clients and no
revisions. The lane's other two files are the `bench:metal:*` benchmarks, which `scripts/bench.ts`
drives through `--project metal` and which skip unless their environment opts in.

The lane is quarantined because it drifted from the product while nothing ran it. Its first
failure — `unknown embedded function: documents:read`, from a `tests/metal/convex/` barrel whose
`export * from` produced `embeddedManifest = {}` — is fixed: the bundler resolves re-exports, and
`tests/metal/convex/embedded.generated.ts` now carries the five `documents` and two `remote`
registrations the root modules define.

Four drifts remain, none of them yet observed running, because nothing has driven the lane since
the manifest was repaired: `rev` is not re-exported into the metal directory at all, so
`rev:create` and `rev:restore` name nothing; `documents:revision`, which the snapshot preview
calls, exists nowhere; `documents:write` with `{ id, title }`, which every title edit in the
harness sends, is now refused because an existing title changes through splices; and `splices` now
edits `title` rather than `body`, while `documents:read` returns a summary carrying no `body` for
the harness's `MetalDocument.body` to read. <!-- law:metal-quarantine -->

## Fakes

A fake stands in for a real thing only when it can pass the same file the real thing passes, and
the file must be run against both. A fake that is more permissive than the thing it replaces does
not fail to catch a bug — it certifies the bug as correct, which is strictly worse than no test.
Three tests pinned the reserved WebSocket close code `1009` as expected behaviour because the fake
socket accepted any code; the transport tests now open a real `WebSocket` against a scripted
loopback server (`packages/embedded/tests/testkit/socket.ts`), and reintroducing `1009` fails four
of them. <!-- law:fake-parity -->

The same rule governs fixtures. An id a test mints must come from the production constructor or be
checked against the production grammar before the test sees it, because a fixture id that quietly
fails `isLocalIdShape` reads as a hosted id and the discriminator under test is never exercised.
`packages/embedded/tests/testkit/id.ts` is the only place tests mint ids, and `toBeLocalId` /
`toBeHostedId` (`tests/testkit/matchers.ts`) are implemented from the id-grammar module itself so
an assertion and the product can never disagree. <!-- law:fixture-ids -->

Prefer a real dependency with a scripted server over a fake with a scripted shape. Keep a fake only
for a schedule the real thing cannot physically produce, and then run the same file against both. <!-- law:real-over-fake -->

## Layout

Generated and scratch paths stay out of source control (see `.gitignore`): build
outputs live in `dist/` (bundles) and `target/` (Rust), and bench artifacts write
to `packages/embedded/tests/bench/.out/`, never the package root. <!-- law:scratch-paths -->

Root tool config is `.fallowrc.json` (dead-code baseline) and
`rust-toolchain.toml`. <!-- law:root-config -->

Test harness code — Playwright page installers, bench orchestrators, and
option/env readers — lives in `packages/embedded/tests/browser/harness/` and
`packages/embedded/tests/bench/harness/`. <!-- law:harness-placement -->

Runner-facing setup shared across lanes — `globalSetup` modules, `setupFiles`, id
fixtures, and the scripted socket server — lives in
`packages/embedded/tests/testkit/`. <!-- law:testkit-placement -->

The per-project vitest definitions sit under `packages/embedded/vite/`, so
`vite.config.ts` is imports plus one `defineConfig` assembly and nothing else. <!-- law:project-definitions -->

## Anchors

A law's prose runs from the previous HTML comment to its own `law:` anchor, so the anchor is what
makes a passage a law, and a passage carrying none is not merely unregistered — it is read as part
of the next law down and so reads as covered. Every paragraph and every list item between the first
anchor and the last therefore closes with an anchor of its own, and a table or fenced block stands
as the exhibit of the anchored passage above it. A new normative passage means a new anchor and a
new registry entry in the same change. <!-- law:anchor-coverage -->

## Findings — recorded observations, not law

Everything above this heading is normative and stays true until someone changes the code it governs.
Everything below it is an observation: it was true of one probe, on one date, and it can go stale
without anything failing. Nothing here carries a `law:` anchor or a registry entry, and nothing here
may be cited as a rule. Every entry states the date it was recorded and the artifact or probe it
came from; an entry whose evidence is older than the code it describes is a question, not an answer.

This section is last in the file on purpose. A law's prose runs from the previous HTML comment to
its own anchor, so any passage placed between two anchors is read as part of a law; after the final
anchor, nothing can scoop this up.

### The `demo` lane's failures — recorded 2026-08-31

**Superseded as a tally by the 2026-09-01 entry below; its refutations still hold.** `demo` is
currently red on six of its seven tests, and those are open product bugs, not lane bugs.
Two symptoms are recorded: `EMBEDDED_DESYNC` raised out of the retained-result read path, and a body
that does not materialize for a client that did not author it. **The cause of the first is not
established.** What follows is the evidence and the refutations, and it is deliberately short of a
diagnosis; do not read a cause into it.

Everything below about the lane's own behaviour came from one artifact,
`packages/embedded/tests/browser/.out/demo.jsonl`, which was already stale when this entry was
written — dated 2026-08-29, before the then-current `src/runtime/cache.ts` and `src/schema/id.ts`
(both 2026-08-31), with recorded strings carrying no `table/` segment, the pre-rewrite message
format. **Corrected 2026-09-02: that file no longer exists.** One log holds one run, so the three
demo runs of 2026-09-01 overwrote it; the file at that path today is the 09-01 artifact recorded
under the entry two sections down — 23 lines, eight probes, every one `errors: []`, and not one
`unmapped id` string anywhere in it. Nothing below can be re-checked against its own evidence, and
nothing in the current file corroborates it. Treat the readings in the next paragraph as a record
of what a since-destroyed artifact was read to say, not as a claim about the lane.

What the 08-29 artifact was read to show: every recorded failure carried the one signature
`unmapped id ... at /1/_id`, and the id was always the document the _preceding_ test created, never
the page's own. Index 0 is the page's own row, whose twin its push settlement minted; index 1 is
the first foreign row. It recorded one error string per probe, so how often the throw repeated
within a run was not something that file answered. Re-establishing any of this means running the
demo lane again and reading the artifact it writes; the 09-01 runs did not reproduce the signature.

Two readings this entry previously recorded as fact are false, both established by probe against
the real code:

- _"An inline id is not an address, so it is in none of the disclosure, verification, or retention
  sets."_ False. `QueryCapture.read()` (`packages/embedded/src/server/query.ts`) reports every row
  the handler read, not the subset the result echoes byte-for-byte, so a projecting query's inline
  `_id` is a page **member**; and `remote_page_disclosure_verify_unlocked`
  (`crates/storage/src/store/mod.rs`) verifies members ∪ projections. An inline `_id` for a row the
  query read is therefore already under the page-commit invariant.
- _"The failure is a missing table."_ False. The failing watch is `documents:read`, whose `returns`
  is `v.array(...)` with `_id: v.id("documents")`; `validatorIdReferences` returns
  `table: "documents"` for both `/0/_id` and `/1/_id`, so the `unknown/` fallback in
  `localizeIds` is not what this lane hits. The `v.record(v.string(), v.any())` body projection
  lives in `documentValidator`, which no watched query returns, so that `v.any()` hole does not
  touch this case.

Also ruled out: that the retained entry outlives the id mappings its inline ids need because
`READ_RESULT` filters on `KEY` alone while `READ_RESULT_PATHS`, `READ_RESULT_STALE`, and
`READ_ID_MAPPINGS` are identity-scoped. The mismatch is real in SQL and is pinned in
`tests/runtime/cache.ts`, but it is retention residue rather than a servable read: `resultCacheKey`
hashes the identity into the key, and `subscriptionDescriptor` is the single site that computes it
for both the published scope and the cache-serve lookup, so a key the read path can form under one
identity is never a key an entry was written under another. Filtering on `KEY` alone is already the
`(KEY, IDENTITY)` filter for every key the runtime can construct. Independently, the demo
authenticates nobody, so its identity never moves off `unauthenticated` for a whole run.

Also unproven: the earlier reading that a title draft is overwritten mid-keystroke. The field
converges under a concurrent stale arrival in every sequence tested, so whatever the lane is
failing on there, it is not the field.

One structural fact is worth carrying, because it is about the machinery rather than the cause:
the recovery `law:pull-desync-recovery` names runs only in the driver, on `StorageError::Desync`
out of the pull page write. The read-path throw never reaches it, and the read path's own gate
recovers nothing — see that law's registry entry. So a demo failure that looks recovered on its
first appearance has had nothing repaired.

### The `browser` and `webkit` lanes' first full run — recorded 2026-09-01

Until this date `packages/embedded/scripts/browser.ts` drove its steps through `execFileSync`,
which throws, so the first failing step cancelled every step after it. Step one was
`tests/browser/runtime.ts`, which is red, so `tests/browser/memory.ts`, `tests/browser/stress.ts`,
`tests/browser/protocol.ts`, the whole-project `browser` run, and the entire `webkit` lane had
never executed from the lane script. At that date neither `preview.yml` nor `publish.yml` named
either lane; `publish.yml` ran `stress.ts`, `memory.ts`, and three `-t`-filtered `runtime.ts` tests
on a release only. Nothing anywhere installed the WebKit browser — both workflows installed
`chromium` alone and `scripts/setup.ts` installed no browser at all — so before
`playwright install webkit` was run by hand on 2026-09-01, the `webkit` lane raised
`browserType.launchPersistentContext: Executable doesn't exist` out of the provider and reported
`Tests no tests`, which is a lane reporting nothing rather than a lane reporting red.

**Corrected 2026-09-02: the installation half of that is fixed and the CI half is fixed with a
caveat.** `scripts/setup.ts` now runs `playwright install chromium webkit` and names
`law:gate-lane-browsers` while doing it, so a machine that has run `vp run setup` has both. And
`preview.yml` now carries a `browser` job that installs `chromium webkit` and runs
`@estifanos-sh/convex-embedded#test:browser`, which is the lane script — so both lanes do run in
CI on every push and pull request. The caveat is that the job is `continue-on-error: true`: CI
reports the lanes but cannot fail on them, which is a deliberate state its own comment explains and
not the same thing as a gate. `publish.yml` is unchanged and still runs the three filtered files on
a release only. Nothing here re-measures the lane; only where it runs.

Both lanes now run to completion, and the seven failures the first full run reported are now three.
Four causes were established and fixed; two failures went away with them, and three failures remain,
two of those with a cause established here and one without. Nothing below is pinned.

**Two of the seven were the hosted seed, and are fixed.** `runtime.ts`'s "pushes the first CRDT edit
of a document created by the hosted app" and `webkit.ts`'s "initial pull delivers pre-existing
documents from the remote" both seeded through a hosted `documents:write`, which raises
`EMBEDDED_UNSUPPORTED` — "a hosted insert cannot create the collaborative field documents.body" —
the drift `law:remote-quarantine` records as the root of 25 of the `remote` lane's 36 failures. Both
now seed through a replicated mutation from a separate Embedded client that pushes the row and
closes before the client under test opens, and both `test.fails` pins are removed. The `runtime.ts`
one is renamed to "pushes the first CRDT edit of a document created by another client", because a
hosted app can no longer create such a document at all. Both pass unpinned in the lane run below.
`embeddedRemoteDocumentCreate` and `createRootDocument` are removed with it — a harness command
whose only possible outcome is `EMBEDDED_UNSUPPORTED` is not a seam worth keeping.

**`documents:read` cannot serve more than 64 rows, and the protocol harness asked for 100.**
`MAX_MATERIALIZE_FIELDS` in `packages/embedded/src/component/protocol.ts` is 128, and
`QueryCapture.projectRows` (`src/server/query.ts`) hydrates every CRDT field the table declares for
every row the handler read, in one `materialize` call per `take`. `documents` declares two — `title`
and `body` — so the ceiling is 64 rows. Probed directly against the workspace deployment on
2026-09-01: `limit: 64` succeeds, `limit: 65` throws `CRDT materialization exceeds its field bound`,
and the deployment's own failure log names the chain `documents:read` → `QueryCapture.hydrate` →
`protocol.materialize`. A watch's arguments are the pull scope the deployment re-runs under the
`live` transport, so `installMetalDevicePage`'s `documents:read { limit: 100 }` made every pull for
those pages throw server-side, and the page received nothing. This was invisible for as long as the
shared `documents` table held fewer than 65 rows, and every failing run adds to it. The harness now
scopes its list watch and its `rows()` read to `prefix: runId` — a scope it already filtered to
client-side, so nothing observable changes — which bounds the pull by the run rather than by the
deployment.

Two things about that are worth carrying beyond the harness. `documents:read` caps `limit` at
`MAX_DOCUMENTS = 1_024`, which is unreachable: the real ceiling is `MAX_MATERIALIZE_FIELDS` divided
by the table's declared CRDT field count, and nothing states it where an application would read it.
And the refusal was silent to the page — the observer's diagnostic showed empty `rows`, `idMappings`
and `projections` with `errors: []` and no `status: "error"` remote event, so a pull scope the
deployment refuses is indistinguishable from a deployment with nothing to send. The observer
diagnostic now also carries `connection` and `remoteTickTotals` so the next reader can tell those
apart.

**`writeDraft` sent an argument the deployment refuses.** It called
`documents:write { id, title }`, and `title` is create-only once a row exists — the same drift
`law:metal-quarantine` already records for the metal lane. It now reads the current row and sends a
full-replace splice. Both protocol tests reached this only after the scope fix; each fix moved the
failure one stage later, which is what establishes that both were real and neither was the whole
story.

**The lane tallies, taken 2026-09-01 after all of the above.** `browser` runs 34 passed, 3 failed,
6 skipped of the 43 it holds; `webkit` runs 3 passed, 2 failed of the 5 it holds. Both pinned tests
now pass unpinned, and the follower-incarnation timeout is gone.

Two cautions about measuring this. A concurrent edit to `packages/embedded/src/storage/binding.ts`
briefly initialised `readonly schedule` with a spread that dereferenced `this.inner` before the
field was assigned; `vp pack` baked
`TypeError: Cannot read properties of undefined (reading 'scheduleNextDue')` into `dist/browser.mjs`
and 35 of the browser lane's 37 tests failed on client open. A lane tally taken while any `src/`
edit is in flight measures that edit, not the lane. And the deployment moves under the lane:
`runtime.ts`'s "propagates a hosted delete across independent browser stores" failed at
`expected undefined to match object { title: 'delete-me' }` in one mid-session run and passed in the
lane run either side of it, on unchanged code. Treat a single red run of a replication test here as
unreplicated until it is seen twice.

**Three failures remain. Two have an established cause and one does not.**

_Established — the deployment refuses every hosted authorship of a CRDT field, not just inserts._
`protocol.ts`'s "reconnects an offline mutation…" fails on both engines at the conflict setup, where
the harness makes the deployment's authoritative edit through a `ConvexHttpClient`. Sending
`{ id, title }` is refused for being create-only; sending the splice instead is refused with
`EMBEDDED_UNSUPPORTED` — "A direct hosted call to a mutation that executes a CRDT intent method
fails unless it carries an Embedded-generated effect." The harness now sends the splice, so the
failure names the real boundary rather than the shallow one. There is no hosted route to this test's
premise: the conflicting authoritative edit has to come from a second Embedded client, exactly as
the two seeds now do. The observer page is already an independent, online Embedded browser at that
point in the flow and is the obvious writer — but see the next paragraph before assuming it is
independent on both engines.

_Established — on WebKit the "independent browser" is the same browser._
`browserCommands` builds its second page with
`const context = command.context.browser() ? await browser.newContext() : command.context`, and
Playwright's `BrowserContext.browser()` returns `null` for a persistent context. `vite/webkit.ts`
configures `playwright({ persistentContext: "node_modules/.cache/webkit-userdata" })`, so on WebKit
both the device page and its observer land in one context: one origin, one Web Locks namespace, one
OPFS, and one network state — `context.setOffline(true)` takes the observer offline together with
the device it is supposed to be observing independently. On Chromium each gets a fresh context. That
is what "the same test fails two different ways on two engines" comes to, and it is a property of
the harness rather than of the product.

_Established — one row leaving the app query's window failed the whole pull, and that is what
`runtime.ts`'s "converges alternating CRDT edits across independent browser stores and reopen" was
reporting._ It is not a CRDT defect and the direction that fails is not peer-to-peer. A lane run on
2026-09-01 reproduced the recorded symptom exactly — `expected 'abcA' to be 'abcAB'`, `first.title`
`"abcA"` against `second.title` `"abcAB"` — and the authoring replica's whole diagnostic stream
carried one failure:

```
EMBEDDED_REPLICATION: Convex protocol error: embedded:pull failed: Server Error
Uncaught Error: Embedded causal row is no longer authorized by the app query.
    at disclosedCrdtRow (dist/server.mjs:487:12)
```

`durationMs: 7946`, `pullChangesApplied: 0`, `pullDiagnostics: 1`. Its `title` manifest read back
`epoch: 0, acceptedCursor: "000000000000002", tail: 0, pending: 0, rejected: 0` — the create's seed
plus its own `A`, exactly where its push settlement left it — while the peer's read
`"000000000000003"`. So the peer's effect never arrived: it was not refused by the verifier, not
merged and read back stale, and not overwritten. Run alone under a busier window the same test fails
five stages _earlier_, at `expected undefined to be 'abc'`, with the same one error on both
replicas.

A CRDT history transfer is one hosted round trip per field, and each one re-runs the app query to
authorize the row it addresses. `documents:read` with no `prefix` returns the newest 40 rows by
`updatedAt`, the shared deployment held 100 documents on 2026-09-01, and the test's own create
enters that window at rank 1 and evicts rank 40 while the transfer for all 40 rows × 2 fields is
still in flight. `disclosedCrdtRow` then threw for the evicted row, which failed the entire pull —
every other row the page carried included. Probed directly against the workspace deployment: the
same `kind: "causal"` request under `documents:read { limit: 40 }` returns effects for a row inside
that window and throws for a row outside it, deterministically, on the same field.

That is why the failing stage moved. The refusal's probability is set by how full the window is and
by when the run's own inserts land, not by which replica authored what, so at ~40 rows it struck
after the `A` splice and at 100 rows it struck before the first import. It is the same property
behind the "propagates a hosted delete" run that was red once and green either side.

`disclosedCrdtRow` (`packages/embedded/src/server/query.ts`) now answers `stale` for the absent row
as it already did for the undeclared field. The driver has held the recovery all along:
`CausalResult::Stale` becomes `RemoteError::StaleCheckpoint`, which `prepare_pull_result` turns into
a bounded restart that re-reads the live page and re-plans against the membership that now holds.
`tests/server/surface.ts` pins the disposition and fails without the change; `driver.rs`'s
`a_stale_causal_field_restarts_from_the_live_membership` pins the restart for a field with no
checkpoint, which only the checkpoint branch had covered. The fix ships in `dist/server.mjs` and
runs on the deployment, so the browser and webkit lanes measure it only after the workspace
deployment is pushed — a lane tally taken before that push measures the old server.

Two measurement notes. `crdtStorageDiagnostic` in `tests/browser/runtime.ts` asked the devtools
snapshot for `storage.crdtHeads`, which is not a key it has, so the CRDT half of that test's failure
dump was `undefined` on every previous reading; it now reads `crdt.fields`, which is where
`acceptedCursor`, `epoch`, `tail`, and `pending` live. And two Node replicas driven against the same
deployment through `src/node/client` converge on this exact sequence, because `open()` completes the
initial history transfer before the create evicts anything — the browser test issues its create
concurrently with that transfer, which is what puts it inside the race.

_Not established — `pushAccepted` counts fewer settlements than `pushAttempted` dispatched._ Behind
the refusal above, the same test has a second failure that only becomes visible once it converges.
In two of four isolated runs on 2026-09-01 it reached `abcAB01234567` on both replicas and on the
deployment, with `pushRebases` 0, and then failed at `expected 2 to be greater than or equal to 9`.
The tick counters over the whole run read `pushAttempted 10, pushed 2, pushAccepted 2, pushFailed 0,
pushConflicts 0, pushRebases 0` on the authoring replica and a correct `1 / 1` on the peer. The two
count different units in the same direction: `push_attempted` increments once per envelope
dispatched in `dispatch_ready_remote_pushes`, and the burst dispatched eight of them in one tick
(`pending: { inflight: 8, mutations: 8 }`), so the expected reading is eight, not one. Three and a
half seconds later a single tick reports `pushAccepted: 1` with `receiptsPushed: 8` and
`storeJobs: 441`, and the durable queue is empty. So eight envelopes settled and one was counted.
The candidate is a settlement path that drains the durable envelope without reaching the
`PushOutcome::Applied` arm in `complete_remote_push` — `remote_settlement_write` skips a harvested
result outright while `replay_lane.is_discarding()`, and an authoritative pull can settle the same
envelope through `remote_settle_applied_unlocked` — but which one ran here is not established, and
`push_attempted` never repeated, which a re-dispatch would have made it do. Do not pin it.

**Corrected 2026-09-02: that reading did not hold, and both of its candidates are ruled out.**
Commit `6873222` drove the same shape in a test and found that a small accepted count beside eight
flushed receipts and an empty durable queue is the last tick of a burst draining — receipts
accumulate as envelopes settle and leave in one batch — not eight settlements with seven lost. It
rules out both candidates above: `remote_settlement_write` skipping a harvested result while
discarding is ruled out by this entry's own evidence, since a discarded result leaves the envelope
durable and forces the re-dispatch that `push_attempted` would have counted again, and the
authoritative-pull path is ruled out by the test. Read the paragraph above as the observation that
started that investigation, not as a live defect.

Two further reasons not to re-derive anything from the recorded tally. `pushed` changed units in
that same commit — it had been absorbing `apply.projection_deleted`, a pull-side quantity, into a
push-named counter, so the recorded `pushed 2` is not a push count and cannot be compared against
today's — and `received` was narrowed the same way in `28fa560`. Both now carry doc comments in
`crates/remote/src/tick.rs` stating what they do and do not count. Re-measuring means a fresh
browser-lane run reading `pushAttempted` / `pushAccepted` / `pushed` under the current definitions.

_Not established — `webkit`'s "hidden and terminated owners release storage to convergent
followers"._ On Chromium it now fails at "Timed out waiting for promoted follower mutation to reach
Convex": the owner has been hidden, the follower has been promoted, and its title splice never
reaches the deployment. On WebKit the same test fails at
`ConvexEmbeddedClient worker request "route" timed out after 30000ms`. The shared-context fact above
is a candidate for the WebKit half — three pages sharing one Web Locks namespace is a different
handoff than three pages in one dedicated context — but nothing establishes it, and nothing explains
the Chromium half. Do not pin it.

`embedded store instance wedged on … lane`, which the first full run recorded twice and which no
longer appears, is a disposition rather than a cause. `StoreRecovery.onSuspect`
(`src/browser/recovery.ts`) reaches it two ways: a `push`/`pull`/`remote-start` lane whose transport
has also been silent for the idle window gets one retry first, but a lane whose transport is _live_
is declared a wedged store instance on the first suspect. `arm()` takes no generation while
`progress()` and `transportActive()` both do, so a lane armed under one transport generation is
judged against a later generation's liveness — the shape a remote-start wedge arriving twenty
seconds after an offline window would have. That is a reading of the code, not a measurement.

The first webkit run reloaded mid-flight: the project's `optimizeDeps.include` omitted
`@tanstack/devtools`, so Vite optimized it after the run started and Vitest reported "Vite
unexpectedly reloaded a test. This may cause tests to fail, lead to flaky behaviour or duplicated
test runs." The entry has since been added, and the three failures above survived it unchanged.

### The `demo` lane's environmental blocker, and what the lane measures without it — recorded 2026-09-01

The entry above is superseded as a tally: `demo` runs 6 passed, 1 failed today, over three runs.
Its refutations still stand; its "six of seven" does not.

**None of the recorded six-of-seven was the blocker described here.** The blocker needs 65 live
documents to exist at all, and the deployment did not hold that many until 2026-09-01. Counted by
`_creationTime` over the surviving rows of `documents` on the workspace deployment: 29 by
2026-08-28, 41 by 2026-08-30, 60 by 2026-08-31, 139 by 2026-09-01. The 08-31 entry was recorded
against at most 60 rows, where the harness's `limit: 256` was served. Its own shape says the same
thing independently: it reports one test green and two different symptoms across the six red, and
under this blocker all seven die identically in `createDemoDocument` before any test logic runs.

**What the blocker was.** `DemoDeployment.listDocuments` asked `documents:read` for `limit: 256`.
`documents` declares two CRDT fields, `QueryCapture` hydrates every declared field of every row the
handler read, and `MAX_MATERIALIZE_FIELDS` is 128 counted per row, so the query is bounded at 64
rows however high `documents:read` lets `limit` go. Probed directly against the workspace
deployment on 2026-09-01 at 139 documents: `limit: 64` returns 64 rows, `limit: 65` and `limit: 128`
throw `CRDT materialization exceeds its field bound`, and `limit: 129` and above throw
`CRDT materialization exceeds its row bound` — the row check runs first, which is why the symptom
changed wording as the deployment grew rather than because a different thing broke. Every test
called `createDemoDocument` first, so the lane reported seven failures in thirteen seconds.

**The protocol harness's `prefix: runId` fix does not transfer.** `prefix` ranges over `slug`, and
the demo app creates through `client.mutation(documents:write, {})`, which leaves `slug` at
`"untitled"` for every document the demo has ever made; the title is a CRDT string and indexes
nothing. The harness also cannot slug the row before it has resolved its id, and the id has to come
from the deployment rather than from the page — `create` asserts `toBeHostedId` on it, which is the
only check standing between a replicated read leaking a local id across the boundary and nobody
noticing. So the read is bounded by ordering instead of by scope: `listDocuments` now asks for 40,
which is the window the demo page itself watches through `documents:read {}`. Nothing the lane
observes narrows. The lane only ever resolves a document it has just created, and both the create
and every title splice stamp the `updatedAt` that window is ordered by, so the row is at rank 1
while the harness is looking for it; a row outside that window is a row the page's own sidebar does
not hold either, which the very next `selectDemoDocument` would fail on regardless.

**The lane, run to completion three times on 2026-09-01 against a freshly built demo**, at 363s,
246s, and 238s. `keeps a body typed right up to a reload`, `lands every keystroke of a
multi-character title`, `accepts a second structural body write`, `settles every push applied and
archives nothing`, and `keeps a fully deleted title empty` passed in all three. `keeps writing after
a runtime restart takes over the store` failed in all three. `converges two clients on title and
body` failed in the first run only, and that run was the slowest of the three by two minutes; by
this section's own rule about a single red replication run, it is unreplicated. Its one failure was
a `selectDemoDocument` timeout on the reader — `button.documentRowSelect[title="… converge"]` never
became visible, so the row the writer created and the deployment stored had not reached the second
page's list within 60s.

**The one replicated failure is a same-store handoff losing a body, three times identically.**
`keeps writing after a runtime restart` opens a leader and a successor in one browser context, so
they share one origin and one local store. The leader types `Typed before the restart.` and closes;
the successor then selects the document — `selectDemoDocument` succeeds, so the row and its CRDT
`title` both reached it — and `readDemoBodyText` returns `''`. So the row crossed the handoff and
`documents.body` did not. That is the "a body that does not materialize for a client that did not
author it" symptom the 08-31 entry recorded, narrowed: it reproduces without a second client and
without a second store, and it is characters a user typed not being there afterwards, which is the
class this lane exists to catch. The deployment logged no failed execution across any of the three
runs, so it is not a server-side refusal. The `EMBEDDED_DESYNC` symptom the 08-31 entry also
recorded did not appear: every probe in `tests/browser/.out/demo.jsonl` reads `errors: []`,
`local: ["ready"]`, `replication: ["starting", "online"]`, `clients: 1`, and every settlement
`applied` with nothing retained. No cause is established here; do not pin one.

Neither failing test wrote a probe record, because `expectNoLoss` is the only witness site and both
failed before reaching it — so `onTestFailed` prints a witness that says nothing about the page that
failed. That is a gap in the lane's diagnostics rather than a finding about the product.

**The three bounds.** `MAX_MATERIALIZE_ROWS` and `MAX_MATERIALIZE_FIELDS` are not inconsistent with
each other; they bound different costs. A row costs one `crdtFields` index query whatever it
declares, and the row bound is what keeps a request for ten thousand rows of a table with no CRDT
fields from issuing ten thousand of them. A field costs a checkpoint read and an effect scan, which
is what the field bound counts, per row. So a table declaring F CRDT fields is bounded at 128/F
rows, the row bound is reachable only at F of one or zero, and neither number should move: they
guard a hosted function's execution budget and raising one to make a lane pass is how a deployment
starts timing out under real load. The dishonest number was the advertised one. `MAX_DOCUMENTS` in
`convex/documents.ts` read 1_024 — sixteen times what the component can serve for that table, and
not a limit any call could ever reach. It now reads 64, derived in a comment from the field bound
and the table's two declared fields. `documentLimit` clamps as it always did, so the change turns a
whole-query refusal into the truncation a `limit` cap already promised. **It is a source change
only; the owner deploys.**

**The refusal is still silent to the page, and is recorded rather than fixed.** Against a direct
HTTP call the refusal is loud — the harness read `documents:read failed …: Server Error` with the
bound named. It is the watch path that swallows it: a watch's arguments are the pull scope the
deployment re-runs, and a pull whose app query throws delivers nothing while the page's diagnostic
shows empty rows with `errors: []` and no `status: "error"`, which is indistinguishable from a
deployment with nothing to send. That swallowing is in the pull driver, not in the component, so
nothing in `src/component/protocol.ts` can close it. What the component can cheaply do it now does:
the field-bound message ends `; fields count per row`, and `MAX_MATERIALIZE_FIELDS` carries the
ceiling formula as a trailing comment on its declaration, so the one fact that made 1_024 look
reachable is stated at both places a reader arrives. Both are line-for-line replacements —
`scripts/style.ts` holds `src/component/protocol.ts` to 2223 lines and its ratchet only shrinks, so
a richer message naming the counts and the derived row ceiling could not be paid for there. Making the pull surface
the refusal to the application is unstarted.

Two neighbouring reads are still asking for more than the deployment can serve, and will start
refusing the moment they run against a table over the ceiling:
`tests/browser/harness/page.ts` watches and queries `documents:read` with `limit: queryLimit`
(100 and up) and no `prefix` at lines 1183, 1373, and 1380. They belong to the browser lane and were
left alone here.

### Which fence in `emitWorkerRemoteEvent` can actually lose a counter — recorded 2026-09-01

A diagnosis in circulation on 2026-09-01 held that `emitWorkerRemoteEvent`
(`packages/embedded/src/browser/runtime.ts`) drops whole ticks unconditionally in two places — a
generation fence and a network filter — that a dropped tick loses its counters permanently, and
that this is what made a burst which settled eight envelopes read as one. **Neither fence can
refuse an event that carries counters.** What follows is the reading and the probe that establish
that, and it displaces nothing in the entry above about `pushAccepted`.

**The network filter's three statuses are unreachable under its own condition.**
`state.remoteNetworkOnline` is assigned in exactly one place, `writeWorkerRemoteNetwork`, whose
`false` branch sets `state.remoteConnected = false` with it; `state.remoteConnected` is assigned
`true` in exactly one place, `writeWorkerRemoteConnection`, which returns before that assignment
while the network is off. So `remoteNetworkOnline === false` implies `remoteConnected !== true`,
and every producer of the three refused statuses reads one of those flags first: `workerRemoteIsIdle`
requires `remoteNetworkOnline !== false`, so `workerRemoteTickStatus` answers `starting` and can
answer neither `tick` nor `idle`; `workerRemoteLoopStatus` answers `offline` before it can answer
`connected`; the local-commit emit in `startWorkerRemoteLoop` picks `starting` on the same test; and
`writeWorkerRemoteConnection` never reaches its `connected` emit. A probe agreed: a `console.error`
on each of the two `return`s, run over the whole node suite (unit, storage, runtime, server,
surface — 77 files), printed nothing.

**The generation fence is a second copy of a fence its callers already apply.** Every caller that
passes a tick has fenced on generation before calling — `observeWorkerRemoteTick` on its first line,
and `startRemoteLoop`'s `stale()` (`src/runtime/replicate.ts`) before `consumeRemoteTick` and before
every `emit`, with no `await` in between. It is not dead code: the retirement path awaits
`rotateRetiredClient()`, which bumps the generation, and the failure emitted after that await is
refused here. That event carries no tick.

**A drop is not what separates `pushAttempted` from `pushAccepted`.** The two do arrive on different
ticks by different routes — `pushAttempted` on the dispatch tick the loop receives as the `pull`
return, `pushAccepted` seconds later on an actor `notify` — so a `notify` route that dropped ticks
would be a coherent shape for that asymmetry. It is not what happened in the recorded run: the
accepting tick was observed, reporting `pushAccepted: 1` alongside `receiptsPushed: 8`, and nothing
in that run bumped the event generation. The candidate the entry above names, in
`complete_remote_push`, still stands unpinned.

**Corrected 2026-09-02: that last sentence contradicts `6873222`, which landed before this entry
was written and ruled the candidate out.** Both this entry and that commit reach the same place from
opposite ends — the commit rules out the settlement paths and points at a browser event fence, and
this entry rules out the browser event fence — which together leave _no_ established mechanism and,
more usefully, no established loss. The commit's account is that there was nothing to lose: the
recorded tick was the tail of a draining burst. That is the reading to carry. Nothing here is
pinned either way, and settling it means a fresh browser-lane run under the counter definitions
`crates/remote/src/tick.rs` now documents.

**The refusal now narrows to the claim.** A tick carries a status claim and an accounting record and
the two have different lifetimes: offline, the claim is wrong, while the counters describe a turn
that already ran. `emitWorkerRemoteEvent` therefore reports a refused status as `offline` when the
event carries a tick, and still drops it outright when it carries none — a status claim with nothing
beside it has nothing to salvage. The refused status itself is never emitted, so no stale
`connected`/`tick`/`idle` becomes reachable, and because the filter is unreachable today the change
moves no observable behaviour: it closes a latent loss rather than repairing an observed one. The
generation fence is deliberately left as it is. A superseded incarnation's tick is refused whole and
before it is applied, by `observeWorkerRemoteTick` rather than here — `tests/unit/remote.ts` pins
that as "reaches neither the projection nor the event stream" — so from the fresh runtime's side
there is no turn that happened and no counter to keep.

Two tests in `tests/unit/events.ts` pin the surviving counters, one on the emitted event and one on
`ReplicationLog`'s totals, which is the sum the devtools Replication tab renders; both fail without
the change and report exactly the loss shape, `0` counters over `0` ticks. They reach the refusal by
setting `remoteConnected: true` beside `remoteNetworkOnline: false` on a `WorkerState` double, which
is a pairing the product cannot produce — `workerState` in `tests/unit/remote.ts` defaults
`remoteConnected` to `true` and lets any test set the network flag alone, so the impossible pairing
is one line away there too, and a test written on it certifies behaviour no client can reach.

### The `browser` and `webkit` lanes cannot run at all today — recorded 2026-09-02

Neither lane executed a test. `packages/embedded/scripts/browser.ts` calls `verifyDeployment()`
before its first step, and the workspace deployment `harmless-gnat-134` answers the identity request
with `EMBEDDED_PROTOCOL_MISMATCH`: it serves wire contract
`sha256:30bebc0e…`, the value `src/contract/generated.ts` carried from `331c65c` through `454b91c`,
while the client at `77240a8` offers only `sha256:27f06c74…`. `6628c88` moved the contract when it
added `WIRE_CHECKPOINT_MAX_BYTES` to the hashed descriptor, and nothing has pushed the component
since. So no tally taken after `6628c88` exists, and the last recorded one measures a client two
commits older than the tree.

Three things were checked so the next reader does not repeat them. `node scripts/contract.ts --check`
exits 0, so the generated file matches the tree and the drift is the deployment's, not the
checkout's. A `vp pack` at 16:54Z rewrote `dist/component` in full, and the deployment still answered
the old contract twelve probes later over three minutes, so the running `convex dev` does not
re-push this component on a `dist` change. And the top-level `.js` bundles in `dist` —
`server.js`, `browser.js`, `expo/index.js` and their chunks — are orphans from the pre-`.mjs`
naming, dated 2026-08-31 and still carrying `30bebc0e…`; `vp pack` does not clean `dist`, and only
`dist/component/convex.config.js` is on an export path, so they mislead a reader grepping for a
contract hash but are not what the deployment serves. Clearing the block needs a push of the
component at this revision, which the owner does.

**Established while the lanes were down — a hosted poll keyed on `title` through an argument that
ranges over `slug`.** `documents:read`'s `prefix` walks `by_slug`, and its own doc comment says so:
`title` is a CRDT string and cannot back an index. `MetalDeviceState.create(title)` sends
`{ slug: title, title }`, so a row's slug is fixed at its first title, and `writeDraft` sends a
`title` splice alone and never touches `slug`. Three hosted polls in
`tests/browser/harness/commands.ts` asked for a row by a `prefix` equal to its _new_ title, which
the slug can no longer match, so each was unsatisfiable by construction whatever the product did:
`prefix: handoffTitle` and `prefix: terminatedTitle` in `embeddedOwnerHandoff`, and
`prefix: authoritativeTitle` in `embeddedOfflineConflictReconnect`. The first is
`Timed out waiting for promoted follower mutation to reach Convex`, the Chromium symptom this file
already recorded for "hidden and terminated owners release storage to convergent followers" and did
not explain. Probed against the deployment on 2026-09-02: of 64 rows every one had `slug !== title`,
and for a sampled row `prefix: <its title>` returned 0 hits while `prefix: <its slug>` returned 1.
All three now address the row by `id`, which `documents:read` serves exactly. This is a harness
defect; it is unverified against a lane run, because no lane run is possible.

The two remaining protocol failures are not addressed by that. "reconnects an offline mutation…"
still has no hosted route to its premise, as this file records: the conflicting authoritative edit
has to come from a second Embedded client, and the observer page is the only candidate, but
`context.setOffline(true)` takes the observer offline with the device wherever they share a context
— which on WebKit is always, because a persistent context has no second context to give. A
per-page block, rather than a per-context one, is the shape that would let the observer stay online;
it is a redesign of a delicate test and was not attempted without a lane to measure it against.
The WebKit `worker request "route" timed out after 30000ms` half remains unestablished.

### `converges alternating CRDT edits` was three failures stacked — recorded 2026-09-03

**The `disclosedCrdtRow` fix is deployed and it works; that entry is history, not the current
failure.** `harmless-gnat-134` answers the identity request with `sha256:27f06c74…`, the contract
this tree carries, so the lanes measure the current server. Across six browser-lane runs today the
string `Embedded causal row is no longer authorized by the app query` appears nowhere, every
replica's whole diagnostic stream reads `pullDiagnostics: 0` and `errors: []`, and both replicas
reach `abcAB01234567`. `checkpoint manifest kept changing during bounded restart` did not appear
either, so the four-restart budget was never exhausted. Read the "one row leaving the app query's
window" entry above as a fixed defect.

**What it was hiding is the entry below it, and that entry's 2026-09-02 correction is wrong.**
`pushAccepted` really does count fewer settlements than were dispatched, and it is not a draining
burst read at its tail. A browser-lane run on 2026-09-03 reported
`expected 2 to be greater than or equal to 9` with the document converged on both replicas and on
the deployment; the authoring replica's whole run summed `pushAttempted 10, receiptsPushed 10,
pushFailed 0, pushConflicts 0, pushRebases 0` — and `pushAccepted 2`. A whole-run receipt total
equal to the whole-run dispatch total cannot be explained by receipts batching.

**Reproduced outside the browser, so it is not the browser event bridge.** Two node replicas driven
through `src/node/client` against the same deployment — create, one splice, then the eight-splice
burst — reported `pushAttempted 10, pushAccepted 4, receiptsPushed 1` with
`pending.settlements: 9`, i.e. ten durable settlements and four counted. `emitWorkerRemoteEvent`'s
fences are therefore exonerated a second time, and the entry two sections down that ruled them out
was right about them and wrong to conclude there was nothing to lose.

**Established by probe — two driver calls dropped the tick they had already filled.** `eprintln!`
instrumentation in `crates/remote/src/driver.rs`, rebuilt into the node artifact, printed
`complete_remote_push outcome=Applied` ten times and `remote_settlement_write tick accepted=…`
summing to ten, while only two of those ticks reached `observe`. Tagging every
`remote_settlement_write()` call site showed the lost ones arriving through `receive_once` and
`actor_io`. Both trace back to a turn that pumps the socket while waiting for a hosted result and
then discards what the pump produced: `drive_crdt_window` called
`self.receive_once_before(deadline, "query").await?` for its value's side effect only, and
`wait_for_query_result` ended `.map(|(result, _)| result)`. A mutation response harvested there is
settled by `receive_once_with_timeout`'s own `remote_settlement_write`, so the discarded tick was
carrying committed work: `settlements` — the terminal verdicts `subscribeToMutationSettlements`
publishes — plus `changed_tables`, `rows_applied`, `retained_revisions`, `received`, and the push
counters. Nothing re-derives a settlement that already committed, so the loss was permanent.

The driver now holds that work in `carried_tick` and merges it, ahead of its own, into the next tick
that leaves through `tick_release` — the one funnel every returned tick already passed through as
`pending_write`. `driver.rs`'s
`a_settlement_taken_while_the_prefetch_window_waits_is_carried_to_the_next_tick` pins it and fails
without the change. The same node probe after the change reports `pushAttempted 10,
pushAccepted 10`, and `received` rose from 2 to 70 — the transport frames those turns consumed were
being dropped with everything else.

**Measured, and it is why the lane's 15s propagation budgets keep expiring — a fresh replica's
first page costs 12.9s.** A node replica opened against the workspace deployment on 2026-09-03 with
one `documents:read { limit: 40 }` watch emitted its first and only page tick at 12785ms:
`rows=40, snap=1`, nothing before it. A page's CRDT history is one hosted round trip per field per
row, 40 rows × 2 declared fields, and the actor emits no tick at all while `prepare_page_crdt` runs.
Every browser run adds rows to that window, so this grows. Three `runtime.ts` tests waited on
cross-replica propagation inside 15s while paying it; they now scope their watch and their read to
`prefix: <their own runId>`, which both already filtered to client-side, the same fix
`installMetalDevicePage` took. The cost itself is unchanged and the `demo` lane still crosses the
whole window.

**Not established — after a close and reopen, a browser peer never receives the row's deletion.**
With the scope fix in, `converges alternating CRDT edits` fails at exactly one place in five of five
runs: `expected { …(5) } to be undefined` on the peer, after the authoring replica's delete. The
authoring replica reopens, pushes the delete at 811ms, settles it at 1300ms with
`rows: 1, pullSnapshots: 2, changedTables: ["documents"]`, and reads back `undefined`; the peer
reopens, takes its two snapshots at 1226ms, and then emits nothing at all for the remaining 15s
while its local read keeps returning the row. The row is gone from the deployment — probed
directly, `documents:read { slug }` returns `[]`. Two node replicas do not reproduce it: the same
shape converges in 403ms without a reopen and 1011ms with one, so whatever this is lives in the
browser host rather than in the shared driver. No cause is established; do not pin one.

### Three of the browser lane's five failures are lane contention, not defects — recorded 2026-09-05

After the artifact fell 7,878,270 to 5,301,915 bytes — eleven more gated turso subsystems, MVCC and
its vendored skiplist deleted outright, `build-std` with `optimize_for_size`, and the napi binding's
generic instantiations erased — the browser gate lanes were run to confirm the wasm path still
works. Only the browser lanes exercise it: the 445 Rust and 1132 vitest tests all drive the _native_
addon, which the binding macro compiles on a different `cfg` with `asyncness: [async]` and a storage
thread, so a wasm-only break would pass every one of them.

The lane reported browser 5 failed of 37 and webkit 2 of 5. **Three of the five reproduce nowhere
but under the full lane.** Re-run individually against the same deployment and the same artifact,
minutes later: `routes actions to the configured Convex deployment` passes in 2.50s against the 30s
budget it had exhausted; `pushes root documents to the configured Convex deployment from browser
remote` passes in 6.13s after failing with `worker request "mutation" timed out after 30000ms.
Worker was terminated`; `propagates a hosted delete across independent browser stores` passes in
22.84s. Two remain genuinely red and both are already recorded above: `reconnects an offline
mutation…` on both engines, which has no hosted route to its premise, and `hidden and terminated
owners release storage to convergent followers`.

So the engine cuts are cleared — nothing in the artifact broke. What the run measures instead is the
lane oversubscribing one shared deployment: several browser replicas opening at once, each paying
the first-page cost this file records at 12.9s, against 30s test budgets. The `Worker was
terminated` string is the harness reclaiming a worker after its own timeout, not a crash; the log
carries no panic, no `RuntimeError`, no unreachable, and no out-of-bounds across the whole run.

`law:durability-lanes` forbids retrying these into green, and that is right — a retry would mask the
data-loss class the lane exists to catch. But a red count that includes three tests which pass alone
is not a defect count, and reading it as one sends the next person after phantoms. Establishing
which of the five are real means re-running each failure individually, as was done here. Nothing
about the two surviving failures is changed by this entry.

<!-- convex-ai-start -->

This project uses [Convex](https://convex.dev) as its backend.

When working on Convex code, **always read
`convex/_generated/ai/guidelines.md` first** for important guidelines on
how to correctly use Convex APIs and patterns. The file contains rules that
override what you may have learned about Convex from training data.

Convex agent skills for common tasks can be installed by running
`npx convex ai-files install`.

<!-- convex-ai-end -->
