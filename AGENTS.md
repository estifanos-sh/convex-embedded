- don't run the dev server, that is manually handled by another proccess
- we use vp and pnpm

--- project-doc ---

<!--VITE PLUS START-->

# Using Vite+, the Unified Toolchain for the Web

This project is using Vite+, a unified toolchain built on top of Vite, Rolldown, Vitest, tsdown, Oxlint, Oxfmt, and Vite Task. Vite+ wraps runtime management, package management, and frontend tooling in a single global CLI called `vp`. Vite+ is distinct from Vite, and it invokes Vite through `vp dev` and `vp build`. Run `vp help` to print a list of commands and `vp <command> --help` for information about a specific command.

Docs are local at `node_modules/vite-plus/docs` or online at https://viteplus.dev/guide/.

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
Deviating from it requires updating this section in the same change.

Convex API names, platform APIs, generated files, external protocols, and
tool-required configuration keep their native spellings. Embedded does not force
one vocabulary across architectural boundaries.

### Public entity verbs

Public client APIs, server facades, and app-facing component functions use these
verbs for ordinary entity operations:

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
otherwise produces aliases such as `export { deletion as delete }`.

### Public domain verbs

A workflow that is more specific than CRUD uses a domain verb whose semantics
are registered here. Do not hide a meaningful state transition behind `write`.

- `compact`: rewrite CRDT representation while preserving the visible value,
  causal history, and mergeability. Compaction may fold payloads into a new
  checkpoint; it never performs causal garbage collection.
- `restore`: make a retained revision the active document state. Restoration
  preserves the revision record and must restore its matching CRDT state.

Add a new domain verb here before exposing it. `squash` is not a synonym for
revision removal. `checkpoint`, `payload`, `blob`, and similar representation
terms do not become public operations merely because the implementation uses
them.

### Storage-shaped verbs

Rust stores, napi/wasm bindings, and TypeScript modules under `storage/` use the
small storage vocabulary below. These restrictions do not apply to public APIs
or native Convex calls.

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
and `cancel`.

Within the storage and binding layers, names flatten mechanically across the
FFI: `rev.read` (TS) → `revRead` (napi/binding) → `rev_read` / `rev::read`
(Rust). A public operation maps to those primitives through an explicit adapter;
its name is not mechanically inherited from the storage method it calls.

### Convex-native vocabulary

Code operating directly on Convex primitives keeps Convex's terminology:
`ctx.db.get`, `query`, `insert`, `patch`, `replace`, `delete`, `collect`, `take`,
`first`, `unique`, and `paginate`; `ctx.scheduler.runAfter` / `runAt`; and
`query`, `mutation`, and `action` for function kinds. Do not rename these through
the Embedded lexicon.

### Public nouns and boundaries

- `crdt`: the live replicated state belonging to one collaborative document
  field, including the causal history required to merge future operations.
- `rev`: a retained, restorable after-image of one Convex document. Public
  namespaces and identity fields use `rev` / `revId`, never `history`, `branch`,
  or `ref`. Internal type names and prose may use the full word `revision`.
- `doc`: a Convex document. Do not use `doc` as a namespace for CRDT maintenance
  metadata; `doc.get` would misleadingly imply that it returns the document.
- `storage`: the implementation boundary for bytes and durable records. Do not
  place revision or CRDT lifecycle operations under a public `storage` namespace.
- `key`, `blob`, `file`, `id`, `ledger`, `mutation`, `clock`, `schedule`,
  `upload`, and `remote` remain storage or protocol nouns unless a separately
  documented public entity genuinely exists.

Public namespaces use singular nouns and `noun.[noun.]verb` grammar. Nest only
true sub-resources. Do not create a public namespace for one method; put that
operation on the closest existing entity until at least two coherent operations
justify the namespace. File organization does not by itself justify a public
namespace.

The canonical public maintenance vocabulary is:

```text
crdt.get
crdt.list
crdt.compact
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
the field itself. It must reject the current epoch of an attached field.
`rev.remove` removes one retained revision and must reject the active revision.
Blocking revisions are still revisions: enumerate them through `rev.list`, not
through a single-method `blocker` namespace. Checkpoints and payloads remain
private implementation details.

Embedded exposes maintenance primitives but never chooses a maintenance policy.
It must not compact, remove, garbage-collect, retain, or restore application data
because of a write count, byte threshold, timer, cron, or background heuristic.
Only an explicit application call may start one of the operations above. An
application owns any scheduling or cron policy; Embedded maintenance operations
must not call `ctx.scheduler`. `crdt.compact` is an action that returns only after
its requested Wasm compaction finishes. True causal garbage collection is not
part of the public surface.

Expiring internal replay envelopes and protocol leases is transport correctness,
not application maintenance. A durable replay envelope references the single
staged CRDT effect or retained revision blob; it never stores a second copy of
causal bytes. Expiry may remove only uncommitted transport state or a lease; it
must never mutate or remove canonical document, applied CRDT, revision, or file
records.

### Public argument and return shapes

- Public facades take `ctx` followed by one object argument. Component functions
  define one flat argument object. Do not add positional domain arguments or
  `input` / `opts` envelopes.
- Use `id` for a primary entity identity, `ids` for batch identity, and
  `<entity>Id` for a foreign identity. Revision operations whose authorization
  and idempotency require the document identity use the complete
  `{ table, rowId, revId }` tuple. CRDT field operations use
  `{ table, rowId, field }` and include the expected epoch when a destructive
  transition must compare against one exact generation.
- `list` filters live under optional `where`. Sorting uses `orderBy` and `order`.
- Pagination input is `paginationOpts`; pagination output is exactly
  `{ page, isDone, continueCursor }`.
- A single `get` returns the entity or `null`. A naturally bounded `list` may
  return an array; otherwise it must paginate.
- Public maintenance commands are explicit, idempotent, and independently
  revalidate advisory reads. They must be directly composable with Convex crons,
  `ctx.scheduler`, Workpool, CLI calls, and retries.
- Embedded never invokes compaction, detached-state removal, or revision removal
  automatically. Do not add threshold-triggered maintenance.
- Do not build a parallel request/status/cancellation system when Convex
  scheduling primitives already own orchestration. Expose durable status through
  the entity's existing `get` / `list` result when status is part of that entity.

Authored file and folder names under package source, tests, and scripts are one
lowercase word; use folders for broad, meaningful scopes instead of kebab-case,
camelCase, snake_case, or folder-per-test segmentation.

## Layout

Generated and scratch paths stay out of source control (see `.gitignore`): build
outputs live in `dist/` (bundles) and `target/` (Rust), and bench artifacts write
to `packages/embedded/tests/bench/.out/`, never the package root. Root tool config
is `.fallowrc.json` (dead-code baseline) and `rust-toolchain.toml`. Test harness
code — Playwright page installers, bench orchestrators, and option/env readers —
lives in `packages/embedded/tests/browser/harness/` and
`packages/embedded/tests/bench/harness/`; the per-project vitest definitions sit
under `packages/embedded/vite/`, so `vite.config.ts` is imports plus one
`defineConfig` assembly and nothing else.

<!-- convex-ai-start -->

This project uses [Convex](https://convex.dev) as its backend.

When working on Convex code, **always read
`convex/_generated/ai/guidelines.md` first** for important guidelines on
how to correctly use Convex APIs and patterns. The file contains rules that
override what you may have learned about Convex from training data.

Convex agent skills for common tasks can be installed by running
`npx convex ai-files install`.

<!-- convex-ai-end -->
