# Code comments

Do not write narration comments. A comment that restates the next line or explains a diff is
noise. Write one only for a non-obvious constraint, invariant, reason for an unusual approach, or
reference to the relevant specification. Match the surrounding comment density.

--- project-doc ---

- don't run a long-lived dev server; `vp exec convex dev --once` (codegen + push, then exit) is fine
- we use vp and pnpm
- temporary artifacts — hand-off docs, notes, design write-ups, patches, logs — never go in the repo
  tree. Write them to a `.rifts/` directory or `/tmp`. Only tracked project documentation belongs in
  the repository.
- after changing package source, run `vp run bindings`: it regenerates contracts and the
  component API, rebuilds, and touches the component config so a running `convex dev` rebundles. `convex dev` resolves the component through `dist/`
  and does not rebundle when `dist` changes.

## Tooling

Mechanical work goes through a tool, never by hand or by an agent: a tool is faster, cheaper, and
repeatable. Reach for the row below before writing a script or editing generated output.

| Job                                                 | Tool                                                                                              | Command                                                                                                                                                                                                                                                                                                                                                                           |
| --------------------------------------------------- | ------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Version control, isolated work, integration         | jj, primary (colocated; the repo is a jj workspace)                                               | `jj status`, `jj diff`, `jj log`; see "jj workflow" below                                                                                                                                                                                                                                                                                                                         |
| Isolated checkout                                   | rift (copies `.git`/`.jj`)                                                                        | `rift create --name <name>` from a clean snapshot; `rift remove <path>`; `rift gc`                                                                                                                                                                                                                                                                                                |
| Format                                              | oxfmt via vp; rustfmt                                                                             | `vp fmt`; `cargo fmt`                                                                                                                                                                                                                                                                                                                                                             |
| Lint and type check                                 | vp (oxlint + tsgolint); TypeScript 7 (`tsc` is the Go compiler; there is no TypeScript 6); clippy | `vp check`; `cargo clippy -p <crate> --tests`                                                                                                                                                                                                                                                                                                                                     |
| TS tests                                            | vitest via vp                                                                                     | `vp test run --config tests/vite.config.ts --project <unit\|storage\|server\|surface\|runtime\|remote>` from `packages/embedded`                                                                                                                                                                                                                                                  |
| Rust tests                                          | cargo-nextest (`.config/nextest.toml`)                                                            | `vp run rust:affected` runs only the crates your diff touches and their dependents; `vp run rust:nextest` for the workspace; `cargo nextest run --no-fail-fast -p <crate>` for one crate. Timing and cost gates run alone by config, so do not retry or serialize them by hand; never plain `cargo test` for suites (it stops at the first failing binary)                        |
| Test strength                                       | cargo-mutants                                                                                     | `vp run mutants:diff` on your change; `cargo mutants -f <file>` for a module. Every missed mutant gets a law-derived test or a documented exclusion                                                                                                                                                                                                                               |
| Generated code (contracts, component API, bindings) | `vp run bindings` (cached Vite Task)                                                              | one step regenerates the contracts, runs Convex component codegen, and rebuilds `dist`; each step is skipped when the files it read are unchanged (a no-op run is under a second). Run it after any change to package source; never hand-edit `_generated/`, `src/contract/generated.ts`, or other generated files. `node packages/embedded/scripts/contract.ts --check` verifies |
| Native / wasm artifact                              | repo scripts                                                                                      | `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 vp run @estifanos-sh/convex-embedded#native` locally; `#wasm` for the browser build. Never change `[profile.release]`: it is the shipped profile                                                                                                                                                                                          |
| Hosted deploy (root / test fixture)                 | Convex CLI, run outside the sandbox                                                               | `vp exec convex dev --once` from the repo root, and from `packages/embedded/tests/fixture` for the remote lane                                                                                                                                                                                                                                                                    |
| Compile cache                                       | sccache via `~/.cargo/sccache-rift`                                                               | automatic: the wrapper strips the checkout path from cache keys, so a crate built in one rift is a hit in every other. Keep `CARGO_TARGET_DIR` unset or inside the checkout                                                                                                                                                                                                       |
| Snapshot pins (Rust)                                | insta                                                                                             | `cargo insta test -p <crate>` then `cargo insta review` (or `cargo insta accept` after reading the diff); never edit a `.snap` or an expected digest by hand                                                                                                                                                                                                                      |
| Fuzzing (codec and admission)                       | cargo-fuzz (`fuzz/`)                                                                              | `vp run rust:fuzz [decode_group\|update_decode\|admission\|all] [seconds]`; seeds come from `protocol/merge`. A crash is a finding: fix it and add the input as a protocol case                                                                                                                                                                                                   |
| Unused dependencies                                 | cargo-machete                                                                                     | `cargo machete`; remove what it reports once the build and tests pass                                                                                                                                                                                                                                                                                                             |
| Task caching                                        | Vite Task (`vp run`), not just/turbo/nx                                                           | define cacheable work as a task in `vite.config.ts` (`run.tasks`; tasks cache, `package.json` scripts do not); `vp run --last-details` explains a miss; `vp cache clean` resets                                                                                                                                                                                                   |
| Cost gates                                          | work counters and allocation counts                                                               | assert on counted work, not wall time; wall-time gates flake under load                                                                                                                                                                                                                                                                                                           |

### jj workflow

jj is the primary interface to this repository: status, diffs, history, isolation, integration,
and undo all go through `jj`. Reach for raw `git` only where jj has no equivalent. The working copy
is a jj commit that jj snapshots on every command, and changes are first-class, so parallel rifts
are parallel changes that jj rebases and merges against their real common ancestor. Never
integrate with hand-written merge scripts or file copies.

- Before creating rifts: `jj commit -m "base: <what>"` in the main checkout, so every rift starts
  from the same commit.
- First command in a new rift: `jj new -m "rift: <name>"`. The rift copies the parent's `@`, so
  without its own change the two sides share a change id and merge as divergent.
- Finish in the rift: `jj describe -m "<what changed>"` and `jj bookmark set rift/<name> -r @`.
- Integrate from the main checkout: `jj git remote add <name> <rift path>` once, then
  `jj git fetch --remote <name> --branch 'rift/*'` and `jj new @ 'rift/<name>@<name>'` to merge (or
  `jj rebase -r 'rift/<name>@<name>' -d @`). jj merges three-way against the real common ancestor
  and records conflicts in the commit; resolve with `jj resolve`. Drop the remote after
  (`jj git remote remove <name>`).
- Inspect with `jj log`, `jj diff -r <change>`, `jj evolog`; undo any step with `jj op undo`.
- Parallel lanes are jj workspaces of the one repo: `jj workspace add --name <lane> <path> -r <base>`,
  then copy the untracked `.env.local` files and `pnpm install --offline`. A workspace whose change
  others build on keeps a fresh empty change on top (`jj new`) before running anything that rewrites
  tracked files (`vp run bindings`, `convex dev --once`), so the rewrite never amends a shared
  ancestor and strands the other workspaces as stale or divergent.
- Only the integration workspace deploys to the shared dev and fixture deployments. A lane that
  deploys rotates the contract under every other lane's hosted tests.
- Nothing is pushed unless asked.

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

## Lexicon

This is the naming and shape contract for public APIs, component functions, storage interfaces,
and bindings. Update it in the same change as a deliberate public vocabulary change. Convex APIs,
generated code, external protocols, and tool configuration keep their native spelling.

Public entity APIs use `get`, `list`, `create`, `update`, `upsert`, and `remove`. Storage uses
`read`, `write`, `delete`, `clear`, `encode`, `decode`, `has`, `push`, and `pull`. Do not rename
native Convex primitives such as `ctx.db.patch`, `ctx.db.delete`, `query`, `mutation`, or
`action`.

There are no `is*` functions. State derivable from an object we own is a getter on it
(`core.listening`, `change.empty`). A check on untrusted or foreign input is a decoder that returns
the typed value or `undefined` (`tableFromId`, `PageCursor.decode`, `capability`). Shared runtime state is
built once (`Core`) and handed to executors whole; executors expose one-word receivers with
one-word verbs (`watch.open`, `query.run`), never bags of callbacks.

`merge` is the subsystem that replicates one collaborative field; there is no other name for it.
A field's container kinds are `cell`, `count`, `set`, `map`, `sequence`, `text`, and `tree`.
A `group` is one actor-authored atomic unit. An `operation` belongs to one group. A `position` is
a stable causal gap, never a mutable index. `epoch` is a restorable field generation.

`field.author` is the ordinary atomic authoring boundary. It builds one synchronous typed
plan and resolves `{ id, result }` only after `mergeFieldAuthorExecute` authors it. Plan symbols,
identities, values, and field updates never escape as raw authoring inputs. `ctx.db.field.merge`
forwards one already-authored opaque field update after application authorization; callers supply
neither a root kind nor a raw import or recovery path. A `Summary` is the canonical, bounded
authorization view of one update, decoded from the same bytes that are forwarded
(`Summary.decode`); a finer rule reads it and never parses operations itself. `field.inert.list`
pages the operations the field holds but cannot render, each with its typed `InertReason`,
including tree placements the cycle law discarded (`treeCycle`), whose node renders at its next
candidate.
A `contribution` is one retained assignment to a slot: a cell, or one map key. A slot keeps every
contribution, and `operation.list` pages them in the default projection's priority order, each with
its own `disposition`, decided per contribution and never by the page it lands on: `current` (the
projection renders it), `concurrent` (maximal: no live contribution's author saw it, and the
projection prefers another), `replaced` (a live contribution's author saw it), or `retracted` (a
retraction covers it). `operation.list({ maximal: true })` pages only the `current` and
`concurrent` ones: the slot's conflict. `field.operation.get` answers one operation token of the
field, and `field.operation.replacement.list` pages the contributions that directly replaced it:
each saw it, and saw no other contribution that saw it. Every page carries a sealed `basis` naming
the slot's maximal contributions, the same on every page of every listing of the slot, and `total`
counts the listing, so a page is complete only when it holds `total` entries. A basis survives
writes to other slots and goes stale when the slot's maximal set changes. A resolution is an
ordinary `assign` in a later group that names the `basis` it read; authoring refuses it unless the
slot's maximal set is still exactly that basis, and a contribution that arrives after the
resolution was authored stays maximal beside it. The basis check is authoring-local and never a
hosted requirement: the group's causal context already names what its author saw, and a
contribution it did not see stays maximal by the merge law, so a host enforcing the basis would add
nothing. A resolution never republishes an existing dynamic container: a nested value is created
again in the resolving group. A contribution's provenance is its group: listings carry `groupId`,
never an actor or replica identity, and whether the application authorized a group is its
settlement, not a disposition; a rejected group's contributions leave every listing with it. The
author of a replaced contribution reads it as every reader does: `replaced`, with its replacement
links and unchanged payload, and `current` or `concurrent` again if its replacers are undone. A
placement slot is one element or node: its insert and every move of it, listed by the handle's
`operation.list({ id })`; the placement it renders at is `current`, and a tree placement the cycle
law refused, or a move of a node no insert introduces, is `discarded`. A text-mark slot is one
scalar and key, and is not listed yet: its conflict is the covering marks the scalar's key has,
derived per scalar from the mark index and bounded by those marks, never kept per slot, and a
mark's disposition is decided per scalar, so one mark can be `current` on one scalar and `replaced`
on the next. The default projection's total priority is a separate decision, and conflict facts
never change it.
A `Transaction` is the atomic boundary across several fields and rows:
`transaction.stage(field, plan)` authors one group per field without applying it, and
`transaction.commit(mutation, args)` runs one application mutation that forwards every staged
update beside its row writes, so they commit, push, settle, and roll back as one. Only committed
groups exist; a refused or abandoned transaction spends no actor counter.

Use `assign` for cell, map, and text-mark contributions; `add` for count and set
contributions; `insert` for sequence, text, and tree content; `move` for a new ordered placement;
and `retract` for causal absence. `capture`, `locate`, and `subscribe` are local mechanics and
never author traffic. Text indexes count Unicode scalar values. Ordered reads use stable positions;
every growing read is bounded by `paginationOpts`, with a positive safe-integer `numItems` no
greater than 64 and an opaque continuation cursor.

Public causal identities and container references are opaque, copy-owned, field-and-epoch scoped
values. They are checked at runtime as well as by their TypeScript brands. A value from another
field, epoch, container, or kind rejects. `bigint` carries exact counts and ordered indexes;
bounded offsets and page sizes are safe integers. A dynamic container is created and published
exactly once in its creating group, and only within its owning field. Its lifecycle laws are
these:

- Ownership: a container created but not published, published twice, or published under
  another kind is refused at authoring, and on ingest as `ownerNotUnique` or
  `referenceKindMismatch`.
- Retirement: when a container's publishing slot is replaced or retracted, the container goes
  dormant. An edit its author saw replaced is refused. A concurrent one is held inert as
  `targetNotLive`, and it renders again if its owner is republished.
- Dangling: an operation whose target was retracted is inert (`structuralIdentityNotLive`,
  `unknownReference`). A retracted element still anchors its neighbours.
- Identity: `move` keeps an element's or node's identity. Concurrent moves converge on one
  winner, and a cycle is broken by `treeCycle`.
- Epoch: a restore re-keys content into a new epoch. A token or group from another epoch rejects.
- Field scope: a token from another field rejects at authoring. A group's bytes carry its epoch
  but not its field, so nothing yet refuses a foreign group in a local commit (an open
  violation).

Every field has one typed root. `flush` fences local durability only. `close` is idempotent and
terminal for the handle; a store's close fences every deferred commit and runs its shutdown
checkpoint before it resolves, and rejects with either failure instead of dropping it. Field
status describes local lifecycle, draft work, and the current error; it is separate from
connection status. A rejected group is a `settled` event with
`outcome: "rejected"` on the `remote.tick` span and nothing else. A settlement keeps three
decisions apart: an applied settlement is a durable append; `EMBEDDED_INADMISSIBLE` with its
`refusal` is an append the field refused, named by the one refusal vocabulary every ingest path
and both languages share; `EMBEDDED_REJECTED` is the application's own domain decision. A set
member outside the field's declared member validator is refused as `memberSchemaMismatch`, by the
device store and by the hosted mutation before its update reaches the component. The hosted
mutation is the enforcement point: it alone holds the application schema, and it is the component's
only caller, so the component judges causal and structural law and never application schema. A
write's `Disposition` is its durable lifecycle after any restart: `absent`, `failed`, `queued`
(committed, its envelope replayed under its `replayId`), `committed` (applied or never
replicated), or `rejected` with its closed `Rejection` code, which a same-id retry answers instead
of the local result. A rejected field group moves its field's writer to a fresh actor.
`docs/content/features/guarantees/+page.md` is the normative matrix for the lifecycle. Semantic
applicability is not a settlement: an admitted operation that cannot render is inert with a
typed reason, and never blocks fold, read, or recovery. Connection status is one cell the
runtime feeds with typed frames; `connection.get` reads it and `connection.subscribe` observes it.
Diagnostics are spans: named, attributed, timed, and published to `trace.subscribe` when they open
and when they close. Connection state is never derived from a span. A listener observes an already
committed local transition and cannot change it by throwing.

A failed durable sync — a FULL commit's or a WAL fence's — ends the store instance, since the
pages it covered may already be gone from the OS cache; it is never retried in place. The call
whose sync failed answers `EMBEDDED_COMMIT_INDETERMINATE`, whose outcome only the reopened store
decides. Every later call on the ended instance — read, mutation, fence, or checkpoint — answers
`EMBEDDED_STORE_ENDED` and did nothing. Both codes ask the owner to reopen the same path; nothing
is deleted, and a retry under the same mutation id lands at most once.

Identity names are not interchangeable. `runnerId` addresses transient local browser or process
routing. `replicaId` is a durable, internal, nonzero 16-byte delivery identity scoped by the local
store identity partition. `actorId` is the field-epoch writer identity and owns that actor's group
counter. `convexClientHeader` is only the value sent in Convex's `Convex-Client` transport header.
Applications do not create, persist, or authorize with any of these identities.

Hosted mutation reclamation is scoped by the server identity and `replicaId`. The replica reports
monotonic `seenSeq` and `consumedSeq`; a mutation's `consumedSeq` is strictly below its own
`commitSeq`. Accepted progress prunes only that replica's eligible retained mutations. Replay
deduplication is keyed by its token hash and validates its fingerprint before reuse; past the
token's TTL a replay is recognized by its `replayId` and logical fingerprint, and a push at or
below the replica's `consumedSeq` is refused as `EMBEDDED_REPLAY_RECLAIMED`, never run again.
The refusal names that `consumedSeq`. Only a replica restored from an older copy of its store
receives it. That replica settles every queued envelope at or below it as rejected
`EMBEDDED_REPLAY_RECLAIMED`, keeping its local after-images as revisions for the next pull to
re-root. It then takes a fresh `replicaId` and pushes the rest of its queue under that id. It
never retries into the refusal.

Do not add compatibility aliases, numeric identity forms, hand-maintained protocol versions, or
translation paths for retired layouts. The current contract digest and physical layout identity
reject an incompatible artifact or store; regenerate or rebuild it instead. External versioned
spellings remain external where their protocol requires them.

## Shape

One design system holds in TypeScript and Rust. Data is a record; behaviour is a class. A shape
that only carries values is an `interface` (Rust: a `struct` with derives) and stays a frozen plain
object; anything with methods or state is a `class` (Rust: `impl` blocks). No method bags returned
from functions.

Construction is `new`; the only factory is `static open(...)`, for construction that does I/O
(Rust: `Type::new`, `Type::open`). There are no `createX`, `buildX`, `bindX`, or `makeX` functions.
`create` is reserved for persisted entities (`rows.create`, `revisions.create`).

Nouns are fields; `noun.noun.verb` is composition: `client.connection.subscribe`,
`store.merge.manifest.read`. Rust composes through borrowing views — `store.merge().manifest()
.read(&at)` — and the transaction is a receiver, `store.transaction(|txn| txn.merge()...)`, so
what needs the lock cannot be called without it; there are no `_unlocked` suffixes.

Ports are interfaces; adapters are classes that `implements` them (Rust: `trait` and `impl for`).
`StoreBinding` is one port with one adapter, `NativeStore`, composed over `NativeBinding`: the flat
receiver table every artifact exports and the mobile bridge reaches as `invoke(path, args)` on
that same typed table, never as a hand-maintained command table per transport. What the table
answers typed is consumed typed; the binding contract pins the declarations to the Rust behind them.

Builders are the one higher-order function: a method on a receiver that takes a definition and
returns a registered thing to export — `replicated.query(def)`, `replicated.doc(table, field)`,
`revisions(table)`. A builder keeps no state and is never a free `buildX`.

A long-lived process is an explicit state machine: a class with a `state` union and transition
methods (Rust: an `enum` and `impl`), never a closure holding locals. A check on untrusted input
is a decoder, `Manifest.decode(input)` (Rust: `Manifest::decode`), returning the value or
`undefined`; there is no `is*`, `normalize*`, `to*`, or `from*`. One observable primitive,
`Signal<T>` with `get`, `subscribe`, `write`, serves every observed value.

Lifecycle is `open` and `close`; a class holding a resource implements `Symbol.asyncDispose`
(Rust: `Drop`). There is no module-level state and no side table: what belongs to a value is a
field on it. One composition root, `new ConvexEmbeddedClient(options)`, builds the tree;
collaborators arrive through constructors. A file holds one receiver (Rust: one `impl` block per
receiver per file). A package entrypoint (`src/*.ts`) is an exit, never a module another source
file imports.

Types are the boundary: no `any`, non-null `!`, or value `as` in TypeScript. In Rust, borrow
rather than `.clone()`, return errors rather than `unwrap`/`expect`, and never waive a clippy lint
without a `reason`. Read time only through `lib/time.ts` (TypeScript) or the storage clock (Rust).

Each behaviour has one implementation. Folding a merge field's history into a checkpoint is the
component's (`Fields.fold`, run off the push path by `protocol.foldRead` / `foldWrite` when a group
lands at a `FOLD_EVERY_HEIGHT` multiple); the device engine replays checkpoints and tails and
never folds. A second implementation standing beside the product one as a "reference" or
"oracle" is dead code: the protocol fixtures under `protocol/` are the oracle, and a test asserts
against them or against the product path.
