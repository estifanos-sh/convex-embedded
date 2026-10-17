# Code comments

Do not write narration comments. A comment that restates the next line or explains a diff is
noise. Write one only for a non-obvious constraint, invariant, reason for an unusual approach, or
reference to the relevant specification. Match the surrounding comment density.

--- project-doc ---

- don't run a long-lived dev server; `vp exec convex dev --once` (codegen + push, then exit) is fine
- we use vp and pnpm for TypeScript, cargo for Rust and jj for version control; every task is a
  plain command (the table below)
- temporary artifacts — hand-off docs, notes, design write-ups, patches, logs — never go in the repo
  tree. Write them to a `.rifts/` directory or `/tmp`. Only tracked project documentation belongs in
  the repository.
- after changing package source, run `node scripts/generate.ts`: it regenerates contracts, the
  component API and the notes demo's API (`convex codegen` against a private backend), rebuilds
  `dist`, and touches the component config so a running `convex dev` rebundles (`convex dev`
  resolves the component through `dist/` and does not rebundle when `dist` changes). Never
  hand-edit a generated file.
- shipped artifacts build through `node scripts/build.ts`, which verifies the shipped profiles from
  cargo's log; a direct `cargo build` does not

## Tooling

A task is a plain command. Only what is more than one command is a program, each one TypeScript
file run by `node`: `scripts/generate.ts`, `scripts/build.ts`, `packages/embedded/bench/run.ts`
and `packages/embedded/bench/native/diagnose.ts`. Never add a wrapper around a command this
table names.

| Task                                                                                    | Command                                                                                                                                                                                                                                                      |
| --------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Start a lane                                                                            | `jj workspace add ~/dev/.rifts/convex-embedded/w-<name> -r main --name <name>`, copy `.env.local` and `packages/embedded/.env.local` into it, then there `pnpm install --offline`, `vp run build:ts` in `packages/embedded`, `jj describe -m "rift: <name>"` |
| Finish a lane                                                                           | the checks below pass, `cargo fmt`, `vp fmt`, `node scripts/generate.ts`, then `jj describe -m "<title>"` and `jj bookmark set rift/<name> -r @`                                                                                                             |
| Scale gates (before landing a lane that touches the engine, the store or the component) | `node packages/embedded/bench/run.ts --race scale`: every quadratics audit gate and the G9, G19, G20, G21 cost laws at N and 10N, one table, failing on any red (about a minute)                                                                             |
| Checks (definition of done; landing runs the same)                                      | `vp check`; `vp run shape`; `vp run dead`; `node scripts/generate.ts --check`; `cargo fmt --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`, again with `--all-features`                                                            |
| Land lanes (integration workspace)                                                      | `jj rebase -b rift/<name> -d main`; on a generated-file conflict, `jj new rift/<name>`, `node scripts/generate.ts`, `jj squash`; run the checks there; `jj bookmark set main -r rift/<name>`; `jj bookmark delete rift/<name>`; `jj workspace forget <name>` |
| Regenerate contracts, the component's and the notes demo's API, applications' modules   | `node scripts/generate.ts` (`--check` fails on drift instead)                                                                                                                                                                                                |
| Format                                                                                  | `cargo fmt`; `vp fmt`                                                                                                                                                                                                                                        |
| Lint and type check                                                                     | `vp check` (oxfmt, oxlint, tsgolint, TypeScript 7); `cargo clippy -p <crate>`                                                                                                                                                                                |
| Shape rules and docs citations                                                          | `vp run shape` (ast-grep rules in `.ast-grep/rules`, then `scripts/citations.ts`: every docs link names a file and every `<!-- sample: path -->` block is verbatim in it)                                                                                    |
| Dead code                                                                               | `vp run dead` (fallow)                                                                                                                                                                                                                                       |
| TypeScript build                                                                        | `vp run build:ts` in `packages/embedded` (cached Vite Task; `vp run --last-details` explains a miss)                                                                                                                                                         |
| Browser module                                                                          | `node scripts/build.ts wasm` (`--names` keeps function names, `--heap` links the counting allocator; neither ships)                                                                                                                                          |
| Node addon                                                                              | `node scripts/build.ts native` (`--heap` as above); `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16` for a faster local build                                                                                                                                        |
| Mobile libraries                                                                        | `node scripts/build.ts mobile <ios\|android\|verify> [--prepare]`                                                                                                                                                                                            |
| Everything `npm pack` ships                                                             | `pnpm pack` in `packages/embedded` (its `prepack` runs `node ../../scripts/build.ts all`)                                                                                                                                                                    |
| Deploy the demo backend (integration workspace only)                                    | `vp exec convex dev --once` from the root                                                                                                                                                                                                                    |
| Dependency updates                                                                      | `pnpm update -r --latest` (catalog in `pnpm-workspace.yaml`), `cargo update`, the nightly date in `rust-toolchain.toml`; then the checks                                                                                                                     |
| Unused crates                                                                           | `cargo machete`                                                                                                                                                                                                                                              |
| Inspect history                                                                         | `jj log`, `jj diff -r <change>`, `jj evolog`; undo a step with `jj op undo`                                                                                                                                                                                  |

The bench, the demos and their diagnostics are under "Bench and demos" below.

- Every dependency version is a range in the pnpm catalog (`pnpm-workspace.yaml`) or
  `[workspace.dependencies]` (root `Cargo.toml`); a `package.json` names `catalog:` and a crate
  `workspace = true` plus its features, never a version. A named catalog (`catalog:<name>`) is
  allowed only where a platform pins a version apart from the default catalog's: the Expo SDK
  fixes React for React Native, so the browser demo takes the current React from `catalog:web`.
- There is one npm package, `@estifanos-sh/convex-embedded`, carrying one Node addon per target at
  `dist/native/<target>/convex-embedded.node` (`darwin-arm64`, `linux-<arch>-gnu`, `win32-x64`),
  which `Artifact.open` (`src/storage/artifact.ts`) and the Bun entry (`src/bun/addon.ts`) load
  from beside the bundle. macOS is arm64 only. Publishing to npm has no workflow yet.
- Never change `[profile.release]`: the shipped profiles inherit it ("Size").
- sccache (`~/.cargo/sccache-rift`) strips the checkout path from cache keys, so a crate built in
  one lane is a hit in every other; keep `CARGO_TARGET_DIR` unset or inside the checkout.
- There are no test suites (the owner's decision, 2026-10-09): a lane is done when the checks pass,
  and quality comes from cross-model code review.

### jj workflow

jj is the interface to this repository: status, diffs, history, isolation, integration and undo
all go through `jj`; raw `git` only where jj has no equivalent. Parallel lanes are parallel changes
that jj rebases against their real common ancestor; never integrate with merge scripts or file
copies.

- A lane is a jj workspace on its own `rift: <name>` change, started from `main` (never the
  integration checkout's `@`, which a landing moves), finished with its bookmark `rift/<name>`.
- Resolve a hand-written conflict in the lane by rebasing it onto `main`; a generated file's
  conflict is resolved by running `node scripts/generate.ts` on the rebased change.
- A workspace whose change others build on keeps a fresh empty change on top (`jj new`) before
  running anything that rewrites tracked files (`node scripts/generate.ts`, `convex dev --once`),
  so the rewrite never amends a shared ancestor.
- Only the integration workspace deploys to the shared dev deployment: a deploy rotates the wire
  contract under everything running against it.
- Nothing is pushed unless asked.

### Bench and demos

The bench is one program, `node packages/embedded/bench/run.ts` (`--help` lists its options;
lists are comma-separated). `packages/embedded/bench/SPEC.md` specifies the races and the product
checks; reports land under `target/bench/`.

| Task                                                                              | Command                                                                                                                                                                                                                                                    |
| --------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Linear store race (browsers)                                                      | `node packages/embedded/bench/run.ts` (quick: `--scales 1000 --operations 20 --trials 1 --browsers chromium`)                                                                                                                                              |
| Linear store race (Node or Bun on the addon)                                      | `node packages/embedded/bench/run.ts --host node` (or `--host bun`)                                                                                                                                                                                        |
| Product checks and replication workloads (private local backend)                  | `node packages/embedded/bench/run.ts --host node --venue backend --workloads converge,kinds,drain-text`                                                                                                                                                    |
| Merge trace race, engine and kinds parity                                         | `node packages/embedded/bench/run.ts --race merge` (`--host node`: native and parity only)                                                                                                                                                                 |
| Scale gates                                                                       | `node packages/embedded/bench/run.ts --race scale` (the harness modes it runs print one `gate` line each: `device scale`, `kinds scale`, `g9`/`chains`, `g19`, `g20`, `g21`, `parity scale`, the `lsm` `scale` example, walker `v2 scale` and `v2 chains`) |
| Expo memory diagnostics, headless on the checkout's own simulator or the emulator | `node packages/embedded/bench/native/diagnose.ts <ios\|android>` (`--reconnect` runs the reconnect check against a private backend)                                                                                                                        |
| Setup                                                                             | `cp .env.example .env.local` and set `VITE_CONVEX_URL`; `vp exec convex dev --once --configure` provisions a dev deployment; `vp exec playwright install chromium webkit` in `packages/embedded`                                                           |
| `convex dev` for the demos' backend                                               | `vp run build:ts` in `packages/embedded`, then `vp exec convex dev` from the root                                                                                                                                                                          |
| Browser demo                                                                      | `vp run build:ts` in `packages/embedded`, then `vp dev`, `vp build` or `vp preview` in `demos/notes/web`                                                                                                                                                   |
| Browser demo deploy                                                               | `node scripts/build.ts wasm`, `vp exec convex deploy --cmd "cd demos/notes/web && vp build" --cmd-url-env-var-name VITE_CONVEX_URL`, then `vp exec static-hosting deploy --skip-build --skip-convex --dist demos/notes/web/dist`                           |
| Expo dev                                                                          | `vp exec expo start --dev-client` in `demos/notes/native` (`EXPO_PUBLIC_CONVEX_URL` in `demos/notes/native/.env.local`)                                                                                                                                    |
| Expo on a device or simulator                                                     | `node scripts/build.ts mobile ios --prepare`, then `vp exec expo run:ios --no-bundler` in `demos/notes/native` (Release: `--configuration Release`); Android: `run:android` (`--variant release`) with `JAVA_HOME` at JDK 17                               |
| Expo export                                                                       | `vp exec expo export --platform <ios\|android> --output-dir dist/<os>` in `demos/notes/native`                                                                                                                                                             |
| Wipe the dev deployment                                                           | `vp exec convex import --replace-all --yes <empty.zip>`, again with `--component embedded`                                                                                                                                                                 |

--- project-doc ---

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
- [ ] Run `vp check` to format, lint and type check changes.
- [ ] Check if there are `vite.config.ts` tasks or `package.json` scripts necessary for validation, run via `vp run <script>`.
- [ ] If setup, runtime, or package-manager behavior looks wrong, run `vp env doctor` and include its output when asking for help.

## Principles

Every design question is decided by these, in order; the laws below are their consequences. A
question one of them answers is decided, not asked: only a new public API shape, a new error code
no existing one fits, a paid service or credential, or shared infrastructure goes to the owner.

1. Convex is the specification. An application reads and writes plain Convex: queries, mutations,
   `ctx.db`, pagination, file storage and their errors behave as Convex's do, and where the device
   must differ (offline) it differs in the one way stated in the law, never by a mode or option.
2. One clean path. Each behaviour has one implementation and one rule. No arbitrary number, no
   threshold that switches algorithms, no fallback, no second read path. A bound exists only where
   something outside us imposes it (a Convex transaction or document limit, an approved protocol
   law such as 256 commands a record), and crossing it is a typed refusal
   (`EMBEDDED_INADMISSIBLE` `limitExceeded`, naming the bound) that writes nothing. Code no
   product path reaches is deleted, not excused.
3. Events, never elapsed time. An outcome is decided by causal facts, counts or explicit state:
   a store ends by a failure event, a request by its answer or its worker's end, a lease by its
   owner. Timers only schedule retries and wakes whose result does not depend on when they ran.
   A wait with no event ends when its event comes, however long that is.
4. Reads are deterministic. Online, an answer is the deployment's copy of what it reads, and
   loading (`undefined`) until it lands; offline, it is the store, the device's whole truth. A
   page appears whole, a list is the in-order prefix of loaded pages, and nothing renders a stand-in
   that later swaps. A field the device holds only as a manifest is waited for online and refused
   `EMBEDDED_FIELD_PENDING` offline, never read as empty.
5. No write is lost. A write is applied, or refused with a typed code and kept on its device as a
   `rejected` revision; it never vanishes, never applies silently partial, and never retries
   forever. A record the deployment cannot run (a bound crossed) settles with the deployment's own
   verdict.
6. Authorization is the application's code. A query discloses exactly what its handler returns
   and a mutation checks access again; the device holds only what a held query disclosed, and a
   held query keeps its rows until the application drops it.
7. Cost is what is touched. Every path costs what it reads, writes or returns times a logarithmic
   factor, over every size it could multiply; a quadratic is a bug. Inside the system a value keeps one representation: nothing is translated
   between formats or copied between shapes unless an outside party requires it.
8. Typed and measured. Every visible failure is a typed lexicon code. Problems are found by
   reading the paths (an audit, a sweep, cross-model code review); there are no test suites. Size
   is reported, never gated.
9. Nothing ships for compatibility before release. A protocol or layout change rotates its
   contract and the old path is deleted; there are no aliases or translation paths.

## Lexicon

The naming contract for public APIs, component functions, storage interfaces, and bindings. A
deliberate vocabulary change updates it in the same change. Convex APIs, generated code, external
protocols, and tool configuration keep their native spelling.

### Patterns

- Entity verbs: `get`, `list`, `create`, `update`, `upsert`, `remove`. The application names its
  functions with them: `documents.body`, `documents.updateBody`.
- Storage verbs: `read`, `write`, `delete`, `clear`, `encode`, `decode`, `has`, `push`, `pull`.
  Native Convex primitives (`ctx.db.patch`, `ctx.db.delete`, `query`, `mutation`, `action`) keep
  their names.
- Receivers are one-word nouns and compose as `noun.noun.verb` (`watch.open`, `query.run`,
  `store.fields.read`). Shared runtime state is built once (`Core`) and handed to receivers
  whole, never as a bag of callbacks.
- Derivable state is a getter on the object that owns it (`change.empty`); there are no `is*`
  functions.
- A decoder takes untrusted input and returns the typed value or `undefined`; a wire decoder
  throws a typed refusal instead. It is `X.decode` when `X` is a class (`ReplicaId.decode`;
  Rust `Id::decode`), and `decodeX` when `X` is a record or union (`decodeStanding`).

### Fields

`sequence` is the subsystem that replicates one collaborative field (`crates/sequence`,
`src/sequence`). A field has one typed root and container kinds `text` (with or without marks),
`list`, `tree`, `map` (`doc`), `set`, `count` and `cell`. A `record` is one replica's atomic write,
across every field one mutation writes; an `edit` is one change it authors at a container's
`path`, positional against the view it was authored on. An `entry` is one place in a field's log,
its `seq`; an `op` is one canonical change in it, positional at the canonical state before it and
carrying the ids it expects. A `writer` authors records; an `Id` (its writer and clock) names a
scalar or an item it minted. Text indexes count Unicode scalar values. None of these nouns is
application surface: there is no standalone field API.

A collaborative field is a plain value of its row. A query returns it as Convex returns any column,
and a mutation writes it with `ctx.db.insert`, `ctx.db.patch` or `ctx.db.replace`, as it writes any
column; there is no `ctx.db.field`, no verb, no position, no `locate`, and no `client.doc`. The
schema kind decides only how concurrent writes merge. The engine turns each write into the edits
its record carries by diffing the value the mutation wrote against the base, the field as the
mutation found it, per kind:

| Kind                | Value                                                                        | A write authors                                                                                                                                                                                                                                                                                                                                                                         |
| ------------------- | ---------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `text`              | a string                                                                     | a scalar diff: the common prefix and suffix are trimmed, and the window between is one hunk, a `Delete` of the base's scalars there and then an `Insert` of the value's, at the prefix's rank                                                                                                                                                                                           |
| `text` with marks   | `{ text, marks: { from, to, key, value }[] }`, `from`/`to` character offsets | the text diff, then per key each maximal run of characters whose written mark differs from what renders there after the text diff (the base's marks on the characters it keeps, none on those it inserts): a `Mark` of the written value, or of none, which retracts the key, over a framed range of those characters                                                                   |
| `count`             | a number                                                                     | a `Count` of the written value minus the base, an integer (`EMBEDDED_INVALID_ARGUMENT` otherwise); nothing when equal                                                                                                                                                                                                                                                                   |
| `set`               | an array of members                                                          | a `Remove` of each member the base held that the value drops, then an `Add` of each member the base lacks, members compared by Convex's index key (`crates/sequence/src/key.rs`, convex-backend `crates/value/src/sorting.rs`), in Convex's value order, which is the order a set renders in                                                                                            |
| `map`, `doc`        | an object                                                                    | per plain key: an `Assign` of each key whose value changed (compared by its one encoding, `Value::encode`), an `Unset` of each key the value drops; a plain value is replaced whole, and a key the schema declares a nested kind is diffed by that kind's law (a nested cell the value drops is cleared)                                                                                |
| `cell`              | any value                                                                    | a `Cell` of the written value when it differs from the base                                                                                                                                                                                                                                                                                                                             |
| `list` (`sequence`) | an array of plain objects                                                    | each item carries the engine's element identity under the reserved key `_id`, as a Convex document does: an item with no `_id` is placed after the item before it (the start when there is none), an `_id` the value drops is retracted, and a reorder moves only the items outside the longest run the base already orders (LIS, O(n log n)); an item's other keys are diffed as a map |
| `tree`              | an array of plain objects with `children`                                    | each node carries `_id` and nests its children under the reserved key `children`: the list law per sibling array, where a node whose parent changed is a move under its new parent, and a dropped `_id` retracts its subtree                                                                                                                                                            |

This diff law has two implementations, held to one output byte for byte: the device's, in Rust
(`crates/sequence/src/diff.rs`), which reads the field itself, a container at a time by path
(`Base`), and which the device's field store (`crates/storage/src/fields`) runs against the overlay
it holds when a mutation authors its record, and the deployment's, in TypeScript
(`packages/embedded/src/sequence/diff.ts`), which reads its `B` the same way (`Base`, which a text's
folded view and any other kind's v2 `Field` implement) and compiles the run of a device's record
against the same base (model A, below, `component/sequenced/compile.ts`). A change to either is a change to both, and `bench/run.ts --race merge`
holds the two ports to one output, line for line, over every kind's generated histories.

A list of plain values (`e.list(v.id("blocks"))`, a row order) is its own identity: a dropped
value is retracted, a new one inserted after the value before it, and only values outside the
longest run the base already orders move; a value held twice is told apart by its occurrence.
An `_id` is opaque (`crates/sequence/src/id.rs` `Id::text`): an application reads and writes it
back, never builds or parses it. An `_id` a list or tree value names that the base does not hold
is `EMBEDDED_INVALID_ARGUMENT`;
the engine assigns every `_id` when the mutation commits, and the next read of the row carries it.
A document declares its nested kinds in its projection validator (`e.doc(v.object({ blocks:
e.tree(v.object({ type: v.string(), content: e.text({ marks: true }) })) }))`): a key or item field
the schema types as a kind is that container, and every other value is plain.

Every kind above is written this way: `e.list`, `e.tree`, `e.cell` and `e.text({ marks: true })`
declare nested kinds inside an `e.doc` projection (declaring one outside a document is
`EMBEDDED_DEFINITION`), and `e.text`, `e.count` and `e.set` nest the same way. A mark covers exactly
the characters its writer marked: a character any writer inserts beside it later stays unmarked
unless its own writer marked it. `e.text({ marks: true })` is also a field of its own, read and written as `{ text, marks }`; its insert seeds its characters alone, so a rich text's
initial value carries no marks (`EMBEDDED_INVALID_ARGUMENT` otherwise).

There are no paged fields. A large document is normalized as Convex normalizes one: its blocks are
rows of their own table, each with its own rich text, its order is an `e.list(v.id("blocks"))` on
the parent row (and on each block for its children), and it is read with an ordinary paginated
query over the blocks. A record holds at most 256 commands, so one write creates a bounded number of
list items with nested containers; rows hold the rest.

The base `B` is the field as the mutation found it, read or not: a write with no read (a blind
`patch`) compiles against the same `B` as a read-then-write. On the device it is the overlay the
mutation runs on: canonical(S) with the replica's own pending records folded on in counter order,
in memory only (`crates/storage/src/fields`). On the deployment a text's is `C_w(S) ⊕ fold(O)`
(`component/sequenced/branch.ts`, `base.ts`): `C_w(S)` is the newest version at or below S
(`versions`) with the entries of the batch S falls inside through S, the writer's own placed as
they were placed and every other writer's applied, under the writer's own overrides; `O` is the
writer's records from the record's `since` that canonical(S) lacks, each folded once, in counter
order, at its own floor: a merged record as authored, a Head'ed one as the deployment wrote it (its
Head entry, queued or placed), a `none` or rejected one not at all, which is Convex's in-order
mutation semantics. Nothing recurses: no record is replayed at its own base. A base the floor has
passed (a record its device authored before its pin landed, or after its pin was released) stands
on the oldest version the field keeps, the floor's, and folds only what that version lacks. Any
other kind's is the same law on its v2 `Field` (`component/sequenced/composite.ts`, `kinds.ts`):
the newest version at or below S, read whole, with the log's entries through S stepped on (the
writer's own placed as they were placed, every other writer's applied) and `O` folded on at each
record's own floor. `B` is handed to the compile sealed by the deployment's secret, so the compile
stands on exactly what the handler read: a text's as its folded view, any other kind's as a frame
of the pages its folds changed over the version, which the compile opens, and as the value it
renders, which the handler reads. A mutation that
writes a field more than once authors one record of it, from the base to the last value written,
and a read of the row later in the same mutation returns the value written (Convex's
read-your-writes). A write that leaves the value equal to its base authors nothing. A field the device holds only as a manifest, which no held query discloses,
has no base on the device, so a write to it is refused `EMBEDDED_FIELD_PENDING` ("Disclosure"): the
query that reads it is what authorizes the device to hold it. A `replace` names every collaborative
field (`EMBEDDED_INVALID_ARGUMENT` otherwise, as Convex refuses a missing field), so no field is
dropped by a writer that never read it. A row's insert starts each field it names empty at seq 0
under the row's lineage, the value it seeds being that field's first write. A record holds at most
256 commands on the device and the deployment alike (`EMBEDDED_INADMISSIBLE` `limitExceeded` past
that). A mutation that throws on the device authors nothing.

A device's record carries its counter, its first clock and `since` (the oldest of its replica's
records unresolved when it was authored), and for each field it writes its `fieldRef`, the seq S
its edits stand on and its edits; the batch it is pushed in (`embedded:push`) runs its replicated
mutation once on the deployment, and the run decides it (model A, protocol §2.2, §4.4). Edits are
in resolved-identity form (`crates/sequence/src/v2/ops.rs`, `sequence/v2/ops.ts`), resolved on the
view they were authored on: an insert names its left and right origins and mints its ids, a list
or tree placement names its origins by placement key and a move mints its new placement's key in
the same walk, and a delete, mark or retraction is a framed range, exactly the identities visible
in that view between its first and last, two ids however fragmented what lies between. An id names
one place on every state, so a record carries no view root, and the same bytes on another `B` are
the same write:

| Law     | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Base    | The run's reads of a collaborative field answer its `B` at the seq the device's run read it at: the record's for a field it writes, the push's for one it only read, and the head for one the device did not name. A text's `B` carries its frame, sealed with it (`component/sequenced/frame.ts`): the version it stands on, its order's top, the order pages `B` changed, and its overrides, own-authored-delete marks and aliases, which the compile opens, reading every other order page by its exact key or through `ids` at that version. Plain reads answer the deployment's state.                                                                                                                                                                                                                                                                                                                                                                                                             |
| Merge   | When the run's compile of every field the record writes against that field's `B` (the write law, its changes resolved on `B` under the record's writer and clock) is the record's edits for that field byte for byte, and the run writes no field the record does not carry, the record's edits become canonical as authored: its field's sequencer places them on the record's writer's branch, merged with every other writer's entry since S. Ids never move between states, so the same bytes on another `B` are the same write, and a record that stood on a state the deployment does not hold (an own record Head'ed, a record its device dropped as doomed) resolves to other ids there and Heads. A keyed edit (an assignment, a set's member, a count's difference, a cell's value) means the same on any `B`, so key-addressed kinds merge across bases as before (protocol §2.2).                                                                                                           |
| Head    | Otherwise the run's writes stand: each field's compile, its ids minted at the push under the record's Head writer (`0x02 ‖ H(author, lp("head") ‖ lp(writer) ‖ u64be(counter))`) from clock 0 and never renamed, is placed on the record's writer's branch as that writer's own, as an entry the deployment names that carries `headOf` (the record's writer and counter); every field the record wrote gets one, empty where the run left it as `B` held it, and the device archives the version it showed as a `rejected` revision once the entry lands. A run that writes nothing a field does not already hold is `none`: its plain writes apply, and the device archives the same way.                                                                                                                                                                                                                                                                                                             |
| Refusal | A handler that throws settles its record `rejected`, and a run that crosses a Convex limit or a record bound alone `EMBEDDED_INADMISSIBLE` `limitExceeded`: either writes nothing but the receipt, spends the record's counter, and the device archives its version. A text record whose placement alone crosses a Convex limit at the head is placed as a Head of its Head writer that writes nothing (`component/sequenced/place.ts`), never in part: its plain writes stand, and its device archives its version.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Hosted  | A mutation no device ran (internal, scheduled, cron, a client's direct call) writes with the same `patch`: each field it writes is compiled against the head (`sequencer.hosted`), and authored as a record of that field's hosted writer (`0x02 ‖ H(author, lp("hosted") ‖ lp(field))`) that the field's sequencer places at the head in the mutation's own transaction (`sequencer.write`), so every query run after the mutation reads its write, as Convex's read-your-writes holds. A text's write resolves on the head itself, opened lazily, so its hosted read loads none of its order. That placement writes no queue entry or record row and collects nothing below the floor, leaving the floor to the floor pass it schedules (`sequencer.floor`), so a hosted write reads and writes what moves the field's value (its head row and version, and another kind's rendered value) and its writer's admission row, and nothing a push or a pin writes. A device's record never authors as it. |

The hosted write laws:

| Law         | Guarantee                                                                                                                                                                                                                    |
| ----------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Identity    | A hosted write authors as its field's hosted writer, which no replica's writer derives.                                                                                                                                      |
| Idempotency | A hosted mutation's idempotency is the mutation's own: Convex runs a scheduled mutation once.                                                                                                                                |
| Atomicity   | The record and the mutation's row writes commit or roll back together.                                                                                                                                                       |
| Counter     | A refused or rolled-back write spends no counter: the writer's counter and clock are its admission row's.                                                                                                                    |
| Concurrency | Two hosted writes of one field serialize on the writer's admission row, and a hosted write and a sequencer batch meet only on what both move: the field's value, as two Convex mutations writing one document do, under OCC. |
| Convergence | A hosted record is placed by its field's sequencer exactly as a device's merged record is.                                                                                                                                   |

A write's cost is linear in the value, never quadratic: the handler holds and writes the whole
value, as Convex rewrites the whole row, so the compile scans the base and the value, and the
engine work (ops, ids, bytes) is bounded by the scalars, members or keys that changed. A keystroke in
a large plain text is one scan and one hunk. A text's `B` reads immutable documents, never anything
a batch writes: one `versions` row; its view pages (and a rich text's mark view pages) whole, a
level at a time, since the handler reads the whole value; its order lazily (`Descent`), each
position a step, a fold or the compile resolves costing the order path to it, read by exact key or
through `ids` at the version, never the whole order; at most one log page; and `O`, the writer's
own records it authored the record on (those pending on its device then), from their `records`
rows by field, writer and counter, or the writer's fold cursor. A push reserves each record's reads
by that law before it runs it (`Tops.reserve`): the version's stored view pages, plus
`(commands + 1) × (h + LEVELS)`, `h` the order's height and `LEVELS` the `ids` levels. A call its
meter cut hands its fold on as the writer's fold cursor (`folds`, `sequencer.fold`): a root over
the pages the fold changed, in the writer's own space over the shared tree, so a drain folds each
record once, whatever the calls it is cut into. A field of any other kind is read whole, within the
inline bounds (`fits`): its `B` is the newest version at or below S (`Kinds`), every page it
reaches read a level of its trees at a time, the log past it stepped on (the writer's own entries
placed as its own, every other applied) and `O` folded on (`Composite.read`), handed to the compile
as a frame of the pages it changed and to the handler as the value it renders; a push reserves the
version's pages for it. Its pages pack its small containers into its directory's rows ("App tables
and the component"), so it costs about its stored bytes over the page budget in documents. A batch
names the replica's pending records once, and each record's `B` folds on only the batch-mates since
the record before it read the field.

Authorization is ordinary code in the application's query and mutation handlers: a query returns
the fields it may, and every write is the application's own mutation, which checks access again.
The run on the deployment is the one judge of what a record writes; the replicated mutation holds
the application schema, so a value its field cannot hold (a set member outside the declared member
validator, a text that is not a string) is `EMBEDDED_INVALID_ARGUMENT` there, as on the device.

### Conflicts

There is no conflict inspection surface. A read of a collaborative field returns its merged value
and nothing else: no listing of concurrent writes, no `basis` and no resolution that names one. An
application that wants to show or settle a conflict keeps the facts it needs in its own rows. A
field's sequencer orders every record it places once, in the field's log (the canonical order, by
`seq`), and these laws decide the merged value from it (`crates/sequence/src/v2`,
`src/sequence/v2`):

- Keyed slots: a cell, a map key and a set member render the last write the canonical order places
  on them, an `Assign`, `Unset`, `Add`, `Remove`, `Cell` or `Clear`, whichever writer authored it;
  an unset key and a cleared nested cell render absent. A count sums the differences its records
  carry: each is placed at the head as the count it reaches there.
- Positions: a text's scalars and a list's or tree's placements are integrated into the field's
  order tree by FugueMax from the origins their records resolved, and two writes into one gap are
  ordered by the rank law (protocol §2.8): canonical entries by `seq`, a replica's own unsequenced
  records after every sequenced entry, in their author's order, and an own record once answered at
  its `seq`. A replica may re-key a record as it learns its place and never reorders two. A
  scalar or item deleted renders nothing and still anchors its neighbours, a tombstone in the order
  until collection drops it ("Retention and recovery").
- Branches: a writer's branch is the shared order with its own overrides. Where FugueMax put one of
  its items after a tombstone the shared order puts after it, the item's run carries its place in
  its author's branch (`under`), and a delete the writer authored is kept on the runs it took
  (`authored`), even one another writer's delete got to first; its later records resolve and place
  on that branch (`sequence/v2/frame.ts`). Both expire at the floor of the record that reads them,
  the lowest base among its writer's records pending when it was authored, so the device and the
  deployment frame every record alike, and a run an override carries or names is never purged while
  the override stands.
- Placements: the sequencer then applies the laws no position states, as fixup ops of the same
  entry (`fixup`): an item two moves placed renders at the newest placement and the others are
  taken out; a retracted item is taken out of every placement and never renders again, a tree node
  with its subtree, a later move of it included; and at the head a tree move that closes a cycle is
  reverted, the node placed back where it stood before it (at the root when that is now under it).
  A device's view makes the same repairs on its own records and keeps each with the record it
  authored on it (`Fix`), so a later replay stands where the record did.
- Marks: a mark covers exactly the scalars visible in its `B` between its range's first and last:
  a scalar deleted since renders nowhere, and one any writer inserts among them later is not
  covered. Per scalar and key, the mark latest in canonical order renders, and one of no value
  renders the key absent. A rich text holds them as a view tree of runs beside its text's
  (`sequence/v2/marks.ts`).
- Retired containers: an edit of a retracted item's fields applies to its container, which is kept
  for its life, and renders nothing, as the item does not.

### Identity and lifecycle laws

Ids are opaque and scoped to one field. A writer is a namespace byte and a 16-byte author: `0x01` a
replica's, `0x02` the deployment's. A scalar, list item or tree node is its writer and that
writer's clock (`Id`), minted in order from the record's `clock`; a path names a nested container
for its life: a map key, or a list item or tree node. Every op carries the ids it expects (an
insert's left neighbour, a delete's, mark's or unplace's first and last), and applies only where
they hold, so no op lands by position alone.

- Containers: a document's nested containers are its schema's, made with the field; a list item's
  or tree node's is made by the op that places the item, under its id, and kept for the field's
  life, its item retracted or not.
- Mismatch: an op whose expected ids do not hold where it applies, or an edit naming a container
  or item the state does not hold, is `EMBEDDED_INVARIANT` (`Error::Mismatch`). On the device a
  feed page that does not hold writes nothing and installs a snapshot instead; on the deployment
  a batch that throws places nothing and its field runs again half as large, down to the one
  record, which stays queued with every record of its field behind it (`Driver`).
- Lineage: a field is named for its life by its `fieldRef`,
  `H(field-lineage-key, 0x00 ‖ lp(lp(table) ‖ lp(lineage) ‖ lp(field)))`, where the row's lineage is the id the replica that inserted it
  offline minted for it, else its hosted id. A replica that inserts a row names its fields itself,
  in the commit that inserts it; any other field it holds only once a page discloses it, under the
  name the page gives. A `fieldRef` has no aliases; the writer aliases a reclaim adds live inside a
  field's state ("Retention and recovery").
- Row lineage: an id inside a collaborative value (a `v.id` its validator declares, in a cell, a
  list, a set, a nested object, or a tree node's `children`) is written into the record's bytes as
  the row's lineage id: the id the replica that inserted the row offline minted for it, else its
  hosted id. Bytes never change after authoring. The replay carries each insert's minted id, the
  deployment records it beside the hosted row it inserts, and every pull discloses it, so a
  pulling replica adopts it as the row's local id. Each side renders a collaborative value through
  its own ids: the deployment maps lineage ids to hosted ids before a handler reads them, and
  compiles the hosted ids a handler writes back to lineage ids before it compiles or authors a
  record, so a replay's compile and the device's bytes agree; a device renders a hosted lineage id
  as the id a pull gives that row, and authors it back as the hosted id. A lineage id no replay has
  inserted yet stays as it is in what the deployment renders, and is never refused: a device's
  replays run in order, so the replay that inserts a row it names always runs first.
- Owner: a replica writes every field as one writer, `0x01 ‖ H(author, lp(replicaId))` cut to 16
  bytes (`Writer::replica`), which names no deployment, so a store authors before it learns one: its
  one counter numbers its records and its one clock names the scalars and items they mint, across
  its fields. The deployment's writers (`0x02`) name Head outcomes and hosted writes, and no replica
  writes as one. A replica's owner is its root, the replica id its partition was first minted
  with, which a reclaim's fresh replica id keeps (`ReplicaRecord`, `Replica::root`); a push
  carries both ids (`replicaId`, `replicaRoot`). The first insert under an id prefix binds the
  prefix to the owner of the replica that inserted it (`minters`), and a replay claiming an id
  under another owner's prefix, a lineage another row holds, or a counter another row holds, is
  `EMBEDDED_INVALID_ARGUMENT`. So a reclaim leaves every prefix authoring: a record it moves to
  the fresh writer inserts under the prefixes its replica already holds. Two signed-out replicas
  never share a writer or an owner.
- Field scope: a record names each field it writes (its `fieldRef`), and one record writes
  several fields under one counter. A feed or a snapshot answers one field: the device applies an
  entry only to the field whose feed delivered it, checks every op's expected ids and the field's
  root after each answer page, and installs a snapshot of a field whose page does not hold. Only a
  batch's last entry carries the field's root (one log page a batch, one root a page): a feed
  answers whole log pages, so every answer page ends at an entry that carries one, and a page
  whose last entry the device applied carries none is a page that does not hold.
- Identity partition: a device keeps one partition per authenticated user and one signed out,
  each a replica of its own (its `replicaId`, rows, id mappings and copy of every field). Signing
  in, switching user or signing out moves the device to that user's partition and leaves the
  others as they were. Each partition holds its own copy of every field it reads and authors its
  records under its own replica's writer, so a record any partition pushes reaches every partition
  that reads its field through the field's feed, and every partition converges with the
  deployment. Resetting a partition drops its fields and records with its rows.
- Partition switch: a mid-session `client.auth.set` or `clear` that moves the store to another
  partition leaves the client as an open on that partition would. Every watch and page re-reads
  that partition's rows, and nothing of the partition it left (rows, results, fields) is
  served. Replication restarts there: a replication session authenticates with the one token
  provider it started under, so an auth change starts a new session, and a session that moved the
  partition is replaced by one started on it (its replica, pulls and pushes). A write the left
  partition holds unpushed stays with it and lands once, under the identity it was made under.
  An application holding state across the move (an open document) drops it when the move is
  accepted, as it would on open. `set` and `clear` take one path: the identity the client ran as
  is withdrawn the moment either is called, so every local query, mutation, action and upload
  waits, and every watch reads loading, until the next identity is admitted, and none runs as
  the identity it replaced or in that identity's partition. `clear` admits signed out at once, its
  partition known offline. `set` admits the identity the deployment negotiates for the new
  provider, in a session started under it, which moves the store to that identity's partition;
  before that answer, the identity the store already holds is admitted only when the provider's
  token names its issuer and subject (Convex's `tokenIdentifier`), read from the token unverified
  and never used to enter a partition, so a start or token refresh under the same user runs
  offline while any other provider waits for the deployment, however long that is. Until the
  application first calls `set` or `clear`, the client runs as the identity the store last
  accepted, and a store holding a signed-in identity starts no replication session, on every host,
  since a session with no provider would sign it out; a signed-out store replicates at once. With no deployment configured, a provider naming any other identity refuses every
  call `EMBEDDED_OFFLINE`. `onChange` reports as Convex's `setAuth` does, once per provider:
  `true` when an identity is admitted, `false` when the provider names no one (a null token,
  then a null forced refresh, which signs the device out) or the deployment refuses its token
  (after Convex's two fresh-token confirmation attempts the session runs unauthenticated, and the
  identity it negotiates is signed out); a provider waiting for the deployment reports nothing.
  A replication session is bound to the partition it found on its first store job, or the one its
  own identity negotiation moved the store to, and none of its store jobs runs once anything else
  moved the store (`Fenced`, `crates/remote/src/store.rs`), so it never pushes, uploads or pulls
  one partition's data under another identity's token. The runtime answers a call or watch only
  while its store stands in the partition of the identity it was made as: a call waits, and a
  watch neither runs nor answers, until it does. Every entry point is fenced the same way, each check and the
  store work it guards in one store-queue operation: an upload (its URL keeps the partition it
  was minted in, and a move spends every URL of the partition left and revokes its files' object
  URLs), devtools' rows, a local action's `runMutation`, `runQuery`, `ctx.storage` and
  `ctx.scheduler` (fenced to the partition the action began in), and a scheduled job, whose run,
  completion and failure are fenced to the partition it was leased in; a query or watch run that
  spans a move is read again. The tabs of one origin share one store and so
  one partition: the session takes its tokens from the page that last installed or cleared a
  provider (its `claim`), or, once that page is gone, another replicating page; a session no page
  has claimed starts only while the store stands signed out, so a leader never authenticates the
  shared store as its own page's identity. A claim ranks within a leader's term (`Standing`):
  `fresh` (a `set` or `clear`, or the page whose claim held the session before a failover or
  before its worker was replaced) always takes the session, `held` (a page re-asserting, once the
  page that held it went with the old leader, the identity the store holds) takes it from a
  standby, and `standby` (a page whose identity the store left, offering itself then, or the page
  a departing holder hands the session to) only from another standby. A holder that leaves or
  stops replicating takes its standing with it in the step that hands the session to its
  successor, so no claim of a page that is gone outranks one that is not, and a holder
  re-claiming keeps the higher of its standings; so after a failover the
  latest claimant, or a page of the identity it left the store in, holds the session again, and
  a page that attaches learns the partition and the session's page as an attached one did. Every
  move of the partition reaches every page, and a page that has installed or cleared a provider runs only
  while the store holds its own identity (its token's, or signed out), waiting with its watches
  loading otherwise, so no tab is served another identity's data. In the browser
  the worker's session takes its tokens from the page: each `set` and `clear` installs a new
  token provider, a session is bound to the provider of its first token, and the page refuses it
  any later provider's, so it never authenticates past an identity change and restarts under the
  new provider instead.
- Row deletion: deleting a row detaches its fields, leaving them to nothing that reads them: no
  query reaches them through the row, and a replay that writes one fails as Convex's `patch` of a
  missing document does, settling its record `rejected`. A revision that can restore the row
  holds its values, never its fields' documents. The mutation that deletes the row hands its
  fields to the component (`sequencer.detach`), which collects each one whole ("Retention and
  recovery"). Values in other rows that name it are application data and never cascade.
- References: a device has one id system. Every id a device's query or mutation sees or stores
  is the device's id for that row or file. A hosted row lands with each id its table's validator
  types `v.id` (nested in objects, arrays, records and unions, `_storage` ids alike) rewritten to
  the local id of the row or file it names, so an index, search filter or page over a reference
  matches by local id. An id whose row or file the device does not hold yet lands as a stable
  alias, recorded as that hosted id's mapping, and the row adopts it when it arrives. A push names
  hosted ids: a replay's arguments, after-images and read rows are bound at dispatch,
  each local id mapped to its hosted id.
  Localizing a row costs the references it holds, never the size of a table. A row the device wrote stays held by its write until it settles, and then until every held page has answered after the deployment committed it (an answer at the same time is no proof it was read after), and from then only while a held query lists it, so a row another device deletes before any of this device's pages lists it still leaves. A device's delete
  never erases the hosted id its row maps to: a settlement that maps the row while the deleting
  mutation runs is kept, so a later replay naming the row still binds to it.
- Bounds: a collaborative value a write leaves holds at most 1024 fields per object, 8192 items
  per array, and 1 MiB of JSON as it will render (`fits`, list items and tree nodes with the `_id`
  and `children` they render with, measured alike in both languages as the text the wire carries,
  `JSON.stringify(convexToJson(value))`: an int64 `{"$integer":…}`, bytes `{"$bytes":…}`, a
  float JSON has no number for `{"$float":…}`; `crates/sequence/src/fits.rs`,
  `src/sequence/fits.ts`); the write law measures it before it authors (`Fits`), so a write that
  would cross one is `limitExceeded` and lands nothing, in a device's mutation and in the
  deployment's compile of its run alike. Only a write is measured: a value concurrent writes merge
  past a bound, each within it, renders as merged. A record whose counter or clock would pass
  2^53 − 1, which the deployment holds exactly, is `limitExceeded` too. A record's write of a field is logged as one row of its batch's log page, one Convex document: its entry (the ops placed, none larger than the edits they place) and its edits, a text's inserted text held once, in the entry, and read back from it wherever the record form is replayed. A write whose row, measured Convex's way with every key and envelope a row takes, could pass `documentBytes` on a page of its own is `limitExceeded` with nothing written, checked by one function in each language (`Logged`, `crates/sequence/src/logged.rs`, `src/sequence/logged.ts`) when the device authors the record and when the deployment compiles a run or a hosted write, so it binds before `fits` at the edge (a plain text of ASCII passes up to 1,048,075 characters). A batch places records while its log page stays within `documentBytes` and the next record waits for the next batch; the runs its drops take are cut to the room left; and a first record whose placed row still passes it, which only an interval a placement splits can cause, is refused as a Head that writes nothing (D12). A feed answers whole log pages, the first always, and a next one while twice its page's bytes keep the answer within a function's 16 MiB result (`functionResultBytes`). A row is one Convex document, held to Convex's own document
  limits measured Convex's way (`fits` is the projection's bound alone): its size by convex-js
  `getDocumentSize` and convex-backend `size.rs` (a scalar's marker, 9 bytes a number or int64,
  text and bytes their length plus 2, each field its UTF-8 name plus 1), with `_creationTime` and
  the `_id` the deployment gives the row, at most 1 MiB (`src/lib/size.ts`, and the binding's
  `sized` in Rust, which agree). Every hosted id of one table has its table number's length (31
  to 37 characters, `lib/table.ts`). A device reads it off the rows the deployment answers: a
  page or settlement carrying a row of the table at snapshot `at` shows the length of the
  incarnation live then, and the device keeps the length the latest snapshot showed and measures
  that table's rows with it, offline included (`Hosted::length`), so it learns numbers for exactly
  the tables it touches and no handshake reads one per table. A row of an earlier snapshot (an
  older page staged late) never replaces it, and a reference, which may outlive the incarnation
  it names, never counts, so a table the deployment deletes and recreates under another number
  is measured exactly from the first answer that carries one of its new rows. Before any, and for
  a device table, a row is measured with the shortest id, which never refuses what the deployment
  accepts.
  A hosted insert reads its table's first row when the bound depends on it; at most 1,024
  top-level
  fields with `_id` and `_creationTime` among them; no other top-level field starting with `_`;
  and 16 levels of nesting, where any other value (a function's arguments, inside their one array,
  and its return) holds 64. Every object key follows convex-js `validateObjectField` (at most 1,024
  characters, no leading `$`, non-control ASCII). A device write or a hosted replicated mutation
  whose row crosses one is `EMBEDDED_INVALID_ARGUMENT` with Convex's text and writes nothing,
  instead of failing untyped at the deployment's commit.
  A transaction is bounded by Convex's own limits and nothing else: a replay, a hosted replicated
  mutation or a replicated query that would cross one (documents scanned, data read, index ranges
  read, documents written, data written; https://docs.convex.dev/production/state/limits) is
  refused `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's own text for the limit, before
  Convex fails it untyped, whether the handler crosses it or the compile and placement after it
  do (a hosted mutation's limit is its whole transaction's). A replay runs under what its push has
  left less what settling a refusal spends (`Meter.SETTLE`, `component/meter.ts`, which reads
  Convex's `getTransactionMetrics`), so a first record that crosses one settles refused there, its
  device archives it as a `rejected` revision, and it is never retried; a later one ends the call
  at a record boundary ("Settlement and durability"). A device's own run of any query
  or mutation, its nested `runQuery` and `runMutation` included, is held to the same limits and
  to the scheduling ones (functions scheduled, their arguments' total bytes), counted as Convex
  counts them (`runtime/meter.ts`), and refused `EMBEDDED_INADMISSIBLE` `limitExceeded` with
  Convex's own text as its message. Both meters read the generated `LIMITS` and one table of
  Convex's refusal text (`lib/limit.ts`).
- Widths: a writer is a namespace byte and a 16-byte author (17 bytes); a record is its writer
  and the replica's counter, and a scalar, list item or tree node its writer and the replica's
  clock (25 bytes each), with no ordinal or offset. A list item's or tree node's `_id` is its 25
  bytes, base64url without padding: opaque, and written back only as it was read.

### Admission laws

A record's verdict is a function of its bytes, its replica's admission row and its handler's run on
the deployment, never of delivery order or of the path it arrives by (`component/sequenced/replicas.ts`).

- Writer: a push admits only records of the writer its replica id derives (`Writer.replica`),
  which names no deployment, so a store authors before it learns one; another is
  `EMBEDDED_INVALID_ARGUMENT`.
- Counter: a replica's records are admitted in its one counter's order, across its fields. The next
  is `readyThrough + 1`; one past it is answered `out-of-order` with `readyThrough`, which writes
  nothing and settles nothing, and its device resends from `readyThrough + 1`.
- Clock: a record mints from at least its replica's clock, or is answered `clock` with that clock,
  writing nothing; every settled record moves the clock past every id it minted, whatever its
  outcome, so no id is minted twice.
- Claim: a record's claim is `record-claim` (protocol §P6) over the record and its mutation's
  envelope (deployment, replica, mutation id, logical fingerprint, runtime, function, arguments, id
  paths, time, seed, schedules, uploads, revisions, inserts). A resend of
  a settled counter with the same claim is answered its receipt; with another, `reclaimed`
  (`EMBEDDED_REPLAY_RECLAIMED`); at or below the counter its device acknowledged, `acked`. A
  device that keeps its word is answered neither: either names a copy of its store that pushed
  under its replica, so once a record of a batch is answered either, every later record of the
  batch past `readyThrough` is answered `out-of-order`, writing nothing, and goes again under the
  fresh replica its device takes ("Retention and recovery").
- Receipts: a replica's receipts are documents of their own (`receipts`, by writer and counter)
  above the newest counter its device acknowledged (`acked`, kept on its admission row, through
  which they retire), each with its outcome, what its run did besides (the rows its inserts took,
  the functions it scheduled, the upload URLs and revisions it made) and a refused record's error,
  so a resend is answered as the first send was, and settling a record writes its own receipt
  alone.
- Empty: a mutation that writes no collaborative field is a record of no field, admitted in the
  same counter; one whose run writes nothing is `none`.
- Verdict: `merge`, `head` or `none` apply the run's writes; `rejected` (its handler threw) and
  `limitExceeded` (it crossed a Convex limit or a record bound alone) write nothing but the
  receipt, and still spend the counter. Each is decided per record, a batch's records one after
  another as if they ran back to back.

### App tables and the component

An app row holds only the fields the application declared. Every piece of protocol state lives
in the component: each collaborative field's head, log and versions, keyed by its `fieldRef`; the
lineage id of a row a replica inserted offline; each replica's admission row; pages and holders.
Nothing is added to an app table's schema.

- A collaborative field's head lives in the component (`heads`, `component/sequenced/fields.ts`):
  its kind and seq, the row and name it renders under, and its version's tops: a text's `roots`
  (the order's, the view's, a rich text's mark view's, and the field's aliases) and the view pages
  its tops reach; any other kind's `tops` (`Field.persist`: its directory's top and the next page
  container) and every page they reach. A text's standing overrides and FIX 4 marks are rows of
  their own (`tracks`, `component/sequenced/standing.ts`), one an entry with the seq it was placed
  at, its floor and the ids an override names: the placement that places an entry writes its row,
  and the one whose floor expires it, or a reclaim that renames it, deletes or rewrites it. A
  placement reads the writers it places and those its new floor may expire, and of every other
  writer only whether an entry names a dropped run's ids and the least floor, each one index range
  (`Held`'s `Outside`); a `B` reads its own writer's placed at or below its version. So a batch
  costs the entries it changes, never every writer's, and no head read carries them.
  Everything else is documents of its own, written once and never changed: each version
  (`versions`, one a batch: a text's `roots`, any other kind's `tops`); its order and view pages
  (`orderPages`, `viewPages`), each version of a
  node a row at its tree position, `(field, space, position, from)`, a parent naming its children's
  exact keys, so a reader follows keys from a root and reads no range a batch writes; its id index
  (`ids`), a row a writer's bucket of clocks at one level as a version left it, naming the page that
  holds each piece (`component/sequenced/segments.ts`, `ids.ts`), so an id at version V is one read
  a level; each version's retirement entry, naming the rows it replaced (`pageRetirements`); and each
  writer's fold cursor (`folds`); and every field's log (`logPages`, one page a sequencer batch).
  A field of any other kind is its containers' trees under a directory, a view tree of one entry a
  container or sibling list, keyed by its path, whose level-0 pages close about every page budget
  (24 KiB) by their entries' bytes (`Digest.sized`). A container whose level-0 pages fit the budget
  lives in its entry, a map's or set's as its leaves and top digest, a text's or sibling list's as
  its pages, so the directory's rows pack small containers as they pack its entries; past the
  budget it takes rows of its own, and moves back as it shrinks. A view leaf's bytes that its data
  or its nested container gives back (a value's digest, a nested container's slot root, a tree
  node's children's tree) are left out of every stored page and restored on open, so a field's
  stored bytes are about its values, ids and keys. Only a placement writes a field's head row and its
  version: a sequencer batch, or a hosted write in its own transaction; a push writes its own
  records and queue rows and its replica's admission row. The call's first read-ahead reads on
  the push's own snapshot (`useStaleSnapshot`), so a batch that places or collects what it read
  meets no push; what that read stands on and another commit can move the push reads again in its
  transaction: its admission row (each record's settle, or `begin` at the call's end, with its
  pins, when no record ran), and in each record's settle the oldest version its `B` stands on
  (`Tops.stood`), which only a floor passing it deletes. A hosted write's record has no row or queue entry; a replica's record, merged or
  Head, stays, since that replica's later pushes fold on it while its device names it pending: a
  push that moves the replica's release point (the lowest counter its device still names, kept on
  the admission row) carries it on its first queue row, and the batch that places that row deletes
  the replica's records below it as far as its meter allows (`component/sequenced/release.ts`), a
  later move taking the rest, so a push spends nothing on it but that point.
- A snapshot hold (`snapshots`) is one a replica and field: a replica's open of a field replaces
  the hold its earlier open left, so a retried or abandoned open pins collection no further than
  the replica's newest.
- A collaborative field's value lives in the component alone, except a text a `searchIndex`
  names: its row also keeps the rendered text as a plain string, because Convex's index reads
  only the row. A component writes no app table, so the bundler generates, beside every
  application's `embedded.generated.ts`, a Convex module of its own (`embeddedSearch.ts`) whose
  internal mutation `write` patches that string into its row; the push or hosted write that
  starts the field hands its handle (`createFunctionHandle`) and the row and field to the head
  (`heads.search`), and every placement that moves the text (a sequencer batch, or a hosted write's
  in its own transaction) calls it with the text it placed, in that transaction (`runMutation`).
  No run of a mutation writes the copy: a hosted search reads sequenced text, never text a run
  wrote that nothing placed. A record of
  any other field writes nothing to the app row, so it runs again no query that reads only the
  row.
- A text's value is its head's view: the view tree holds the visible content and its digest
  together, so a placement splices the view leaves it changes and rehashes their path, and nothing
  holds the value a second time. Beside the head of a field of any other kind, the component keeps
  what a hosted read of its row renders (`rendered`, `component/sequenced/rendered.ts`): the
  field's `fieldRef`, its head's seq and its value, filed under its row's table, hosted id and field
  name; and for a row a replica inserted, whatever its fields, the lineage id it minted. The value is
  a string (Convex JSON) held in the documents of a tree (`sequenced/rope.ts`): leaves of at most
  1,024 scalars under interior nodes naming at most 32 children and their scalar counts, every
  leaf at one depth, so no
  value is bounded by a document. The transaction that starts a field writes its first (empty at
  seq 0), and every placement that moves it splices what changed in its transaction: the splices
  between its JSON before and after (content-defined chunks matched by patience diff,
  `sequenced/splices.ts`), each reading the nodes on its path and rewriting those it changes, so a
  batch writes what it changed and a logarithmic path, never the whole value. The insert of a
  minted row files its lineage, and the transaction that first moves a field's head past seq 0
  (a batch's or a hosted write's) files its start, the field's name and `fieldRef`, under its row,
  of any kind; neither is written again. No push reads them, so they meet only the placements of
  their own field and the hosted reads.
- A hosted read of replicated rows (a query, a page run) reads, one call a read batch of rows
  (`sequencer.render`), each row's lineage and starts in one index range of `rendered`, and at its
  head only each field the run builds: one of any other kind in one range of `rendered`, a text's head in
  one range of `heads` (`by_table_and_rowid_and_name`) and its view pages from the head's tops by
  their exact keys, a level at a time (a rich text's marks also read the order pages its marks'
  ends stand in, each once). It answers each field's `fieldRef`, and for one it builds its seq, value
  and the capability the page discloses; a field it does not build answers seq 0 and its capability
  until its start, and its `fieldRef` alone, a manifest, from then. A mutation's reads answer
  each field's `B` ("Fields"), read ahead for a batch's records in the call that admits them
  (`sequencer.prepare`). A push names the seq of every field its device's run read (every field
  of each row it read, as a mutation builds them all) or wrote blindly, and each is read at that
  seq from immutable documents; a field the deployment's run reads that its device's run did not
  is read at its head, which only a run that reads otherwise than its device's does.
- A page whose run read a field runs again whenever the field's sequencer moves it, since the
  rendered value it read is rewritten; a field its run did not read moves it only at its start.

### Search

A `searchIndex` on a replicated or local table is kept by the device store as well as by the
deployment, and the device answers `withSearchIndex` with Convex's own algorithm, over the rows it
holds. The algorithm is read from convex-backend at `306d92ae7c6dd52069ada3cf191f3688895a34a9`
(`crates/search/src/{constants,lib,query,aggregation,convex_query}.rs`,
`searcher/searcher.rs`, `memory_index/{mod,term_table,term_list}.rs`,
`crates/database/src/query/search_query.rs`) and get-convex/tantivy at
`2bb95afa29cc2ac94e303ea68ca4e16222d8e777` (`tokenizer/{simple_tokenizer,remove_long,
lower_caser}.rs`, `query/bm25.rs`, `fieldnorm/code.rs`):

- Terms (`convex_en`): a field's text splits at every character that is not alphanumeric
  (`char::is_alphanumeric`); a token of 32 UTF-8 bytes or more is dropped before lowercasing
  (`RemoveLongFilter` keeps `len < 32`); each character is lowercased alone, so `Σ` folds to `σ`
  wherever it stands. Every row of the table is in the index, a row whose field holds no string
  with no tokens.
- Query: its first 16 tokens, repeats kept. Each token matches the term it spells, and the last
  also every longer term it prefixes. The index terms scored are chosen as Convex's
  `TokenMatchAggregator` chooses them: every spelled term some row holds and every filter term,
  then the terms the last token prefixes in byte order, until 64 distinct terms. A spelled term
  weighs 1 and a term only the prefix reaches weighs 0.5. There is no typo tolerance. An empty
  query matches nothing.
- Match: a row matches when it holds a scored term and every `eq` filter holds (`undefined`
  names a missing field); at most 8 filters.
- Rank: Tantivy's `Bm25Weight` in `f32`: per scored term `idf × 2.2 × weight × tf / (tf + 1.2 ×
(0.25 + 0.75 × norm / avg))`, `idf = ln(1 + (N − df + 0.5) / (df + 0.5))`, where `N` counts
  every row, `avg` their tokens over `N`, `df` every row holding the term whatever the filters,
  and `norm` the row's token count rounded down to what a one-byte field norm encodes (exact to
  40). A row's score sums its terms in byte order. Rows order by score, then the newer row, then
  the greater internal id (a deployment id's sixteen bytes; an id minted offline orders below
  every deployment id).
- Results: a search ranks its first 1024 rows (`MAX_CANDIDATE_REVISIONS`). A read from the start
  that asks past the 1024th fails `EMBEDDED_INVALID_ARGUMENT` with Convex's
  `SearchQueryScannedTooManyDocumentsError` text, whether or not more rows match; a page past a
  cursor ends at the last of them. `order` on a search is refused. A page's cursor is the last
  row's (score, creation time, id); pages chained by `continueCursor` tile the answer while the
  table is unchanged, and a write between pages moves the statistics every score reads.
- Consistency: postings are written in the commit that writes the row, merged by the engine's own
  compaction, and never rebuilt on open. A mutation's search reads its own staged writes as a query
  run after it commits would, as Convex's `TransactionTextSnapshot` does. Every answer is one
  store state's: the ranking reads the bodies of the rows it was asked for in the same read, and
  each later chunk of twice as many reads its bodies only while the store stands at the version the
  ranking read (the engine's commit count, `Engine::version`; the engine keeps no older state to
  read). A chunk the store moved under ranks again with every body up to it and carries on only when
  the rows already taken stand as they were; otherwise a query that has handed none to its handler
  starts over on the new ranking, and one that has runs again (`Disclosure.stale`), answering
  nothing. A mutation cannot run twice, so it holds the store's gate for its run (`store.gate`,
  `crates/storage/src/store/views/gate.rs`), taken behind every job already posted (on the
  calling thread when none is queued or running, under the serving lock every store job runs
  under, `storage::Jobs::behind`; else as a store job) and before its handler's first read, since its reads answer on the calling thread from the last
  commit and a job still running would land between them and its commit: the gate counts its
  holders, and every job the replication client posts (a pulled page, a settlement, a file it installs) waits behind it, in
  order, and runs once the last holder has committed or failed, however runs overlap. Every
  other write to a table runs in the runner's queue behind the mutation. Nothing but the mutation's own staged writes, which its search reads from
  the start, changes a table under it; a commit that writes no table (a receipt, a cached result,
  a leader fence) moves the version, and the chunk ranks again and finds its rows standing. So a
  mutation's search streams its chunks as a query's does, and a taken row that does not stand
  there is `EMBEDDED_INVARIANT`. So a `take`, a page or a `collect` is one read, a short one
  re-ranks a logarithmic number of times, and an iteration that stops at its first match reads
  one body, in a query and a mutation alike. A watch of a search re-runs on every write to its
  table.
- Cost: a search reads the postings of the terms it scores (the prefix scan stops at the first
  row of the 65th term), the head of each row they name, the index's totals and the rows it
  returns, never the table; a row's write costs its own terms. It ranks document at a time:
  each scored term's document frequency is counted first, then the terms' postings are merged in
  row order, a chunk of each at a time, each row's score summed over its terms in byte order, and
  only the best 1024 rows (`MAX_CANDIDATE_REVISIONS`) are held, so its memory is the terms and
  those rows, never every row it matches.
  The index keeps postings `[term][row] → frequency`, each row's terms `[row][term] → frequency`
  and its head (creation time, length, filter values), so a rewrite moves only the terms whose
  frequency changed.

- Collaborative text: a `searchIndex` may name a collaborative text (`e.text()`) as its search
  field; its filter fields stay plain. The device indexes the field's rendered text, the overlay
  a read renders, in the transaction that moves it (`store/fields.rs` `index`): a mutation's
  record on the overlay, an answer page applied, a refused record leaving it, a snapshot
  installed; it keeps the row's creation time and filter values, and a write of the row's plain
  fields moves those and keeps the text's terms. The deployment keeps a searched text's rendered
  text, and nothing else of a collaborative field, as a plain string in the app row
  (`v.optional(v.string())` in the hosted schema), written by the placement that moves the text
  through the application's generated mutation, so Convex's own index covers the sequenced
  text ("App tables and the component"). A device search and a hosted search over the same
  titles agree once the device holds what the deployment does (`bench/run.ts --host node --venue backend
--workloads search`). A plain text's edit is indexed by what it changed: the overlay's text
  before the operation and after it, two versions of one rope sharing every subtree the
  operation left, are told apart by walking both from either end a shared subtree at a time,
  and the window between widened on either side to the nearest character that is not
  alphanumeric (`Rope::window`, `crates/sequence/src/v2/rope.rs`); only the terms whose count
  that window moved, the row's length and the totals are read and written. So indexing an edit
  reads and writes keys, and reads text, bounded by the words it changed and the paths to them,
  never by the text's length or its terms; a text built whole (a snapshot, a repair that replaced
  a prediction) shares nothing with the text before it and is compared whole, and only the terms
  whose frequency changed move.

The same rows and queries give the same rows in the same order on the device and on the
deployment. Where they can part, precisely:

- Statistics are over the rows each side holds. A device that holds a subset of a table (its
  sync scope) ranks by that subset's `N`, `avg` and `df`; the match set is the same.
- Convex's in-memory index (the writes since its last segment flush) counts a term held only by
  a row deleted or rewritten since that flush as a term the index holds, so with more than
  `64 − spelled − filters` terms under the last token, a dead term can take one of the 64 places
  on the deployment; the device counts live terms only.
- A score that sums three or more terms is added in an order Tantivy's union scorer (and the
  memory index's term ids) decide from segment layout, so two rows whose sums are equal but for
  `f32` rounding may order either way; the device sums in byte order. Sums of one or two terms
  are exact.

### Disclosure

A replicated function declares nothing about the collaborative fields it reads: what its handler
reads is what it discloses. A field is built on first read, by one rule on the device and the
deployment (`Disclosure`, `src/schema/disclosure.ts`): each row a query's handler receives is a
plain object whose collaborative fields are accessors until their first read and data properties
after it, so a property read, a spread, `JSON.stringify`, `structuredClone` and the row returned
each read the fields they touch, and see what a plain row holding them would. An `in` test or an
enumeration of the row's keys reads only which fields the row holds, which no field's value
decides, and builds none; which optional ones each row holds the store answers for every row a
read answered together in one read (`Disclosure.holding`), before any is handed out. A first read records the field as read and builds it; the handler runs
once. A run that fails on a field the device has not caught up on still read it, whether its handler
read it or the row it returned, so its watch runs again when the field lands. On the device that read builds the field from the store on the calling thread, in one read,
in every row the store answered with it that holds it unread (a page's rows, a search's), so a
page whose rows the handler reads costs one read of the store, not one a row; a row gone since the
run read it reads as the run found it. On the deployment a mutation's row carries every field's
`B`, one call a read batch, and a query's row the rendered value at its head of each field its run
builds: those its page's last run read (`built`, kept on the page), every field it declares for a
run no page holds. The deployment has no store to read on the calling thread, so a first read of a
field its run did not build ends the run, which goes again with that field built: up to the read it
reads what the run before it read, its one paginated read the one that run took, so a handler may
branch on a collaborative value before it paginates. On the device a run goes again only where the
store moved under a search's rows it had already handed out (`Disclosure.stale`, "Search"). Every page run
builds the fields it reads; none counts rows with its fields read as empty. A field no run reads is never built and replicates as a lazy manifest, so its edits never
re-run the query, and a list page's work does not grow with the fields it never reads. Disclosure is the field's authorization: a page discloses `{seq, cap}` for
each field its run reads (`cap(I, F, s)`, the deployment's keyed seal of the caller's identity, the
field and the seq), and a field's feed and snapshot answer only a caller showing a capability of
that field at or past the log's floor, so a field the application's queries withhold never reaches
a device. A field at seq 0, one no write has started included, holds its kind's empty value, which
discloses nothing the schema does not, so every page holding its row discloses it at seq 0, read or
not (with no `cap` while the deployment holds no secret, which the first field to start makes): the
device holds it empty, as it holds a field of a row it inserts, and pins it at seq 0 as at any seq
(a record on base 0 merges only with the field's log since its start, which only a pin keeps), and
follows its feed, which answers nothing until the field starts, only while a record of it drains,
since its start runs every such page again. Once it starts, a page whose run does not read it
discloses it lazily again, and the device drops what it held of it (one it holds with no page
behind it, of a row it inserted or from before it reopened, included), so it is never read as the
empty value it held. A replica's own write authorizes it too: a push answers each merged or
Head'ed record with `{seq, cap}` for every field the record writes (`follow`), sealed at the seq
the write stands on, so the push reads nothing a sequencer batch writes, and the replica
follows that field's feed under it, and pins it, until the record resolves, then releases it if no
held page discloses it, so a record in a field no page reads never stalls the replica's pushes (a
push mints the deployment's secret, so a field the device held unsealed is sealed by its first). A
device loads every field its pages disclose as the rows land, and holds
a field no held page discloses only as its manifest, never as its empty value: a query or watch
reading it loads while connected, its own page disclosing the field, and answers once it lands;
offline it is refused `EMBEDDED_FIELD_PENDING`; and a mutation reading or writing it, a blind
`patch` included, is refused `EMBEDDED_FIELD_PENDING` with nothing committed, online or offline,
since no page authorizes its history and its record would stand on a state the device never held. A mutation cannot run twice without discarding its effects, so it
builds every field of a row it reads (never of a row it only patches); a device's record names the
seq it read each one at, which its run on the deployment reads as `B`.

### Read cost laws

A collaborative field is read whole, as Convex reads a column: a read costs the value it returns
and a logarithmic factor, never the field's hidden or deleted history. On the device every field is
held on the v2 engine as the pages of its canonical version under a generation
(`crates/storage/src/fields`, `paged.rs`), and a mutation's overlay folds the pending records on in
memory. A decoded field is a cache over its pages, as a block is: the device holds both within one
budget, the block cache's (8 MiB on a phone and in the browser, 32 MiB elsewhere), least recently
used first, and a field that leaves is read again from its pages; one with a record pending or a
snapshot installing never leaves, and the one in use stays even alone past the budget. On the
deployment a hosted read reads a text's view pages at the head and any other kind's rendered value
from its rope ("App tables and the component"), and a mutation's run its `B` ("Fields"). A rich
text's marks are a view tree of runs beside its text's, so a read of one renders the runs it
returns and no mark history.

### Errors

Every error a caller can see is typed: an `EmbeddedError` with its `EmbeddedErrorCode` on the
device, and a `ConvexError` whose data carries the code on the deployment, which Convex forwards
where it redacts any other error. A caller branches on the code, never on a message. A write past a
bound, on the device or the deployment, is `EMBEDDED_INADMISSIBLE` with its `refusal` from the one
vocabulary both sides share (`ADMISSION_CODES`, `lib/refusal.ts`: `limitExceeded`): the device's
`EmbeddedError.refusal` and the deployment's `data.refusal` name the same bound for the same
write, a value past the inline bounds and a record past 256 commands among them; a value no
record could spell (one its kind refuses, a set member outside its validator, an `_id` its base
does not hold) is the caller's malformed input, `EMBEDDED_INVALID_ARGUMENT`. A feed read or a
snapshot whose capability the deployment did not mint for the caller, field and seq, a feed read
under one minted at a seq the field's log no longer keeps (a snapshot serves the head, not the log,
so a capability of the caller and field at any seq discloses it), and a first pin whose capability
it did not mint for the caller and field (answered beside the push, never thrown) are that too, and
carry their `refusal` from `CAPABILITY_CODES` (`capabilityMissing`, `capabilityForeign`,
`capabilityStale`, the last a feed read's alone). A write the
deployment settled without applying rejects a same-id retry with its settlement code
(`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`,
`EMBEDDED_REPLAY_RECLAIMED`). An application error the deployment catches to settle a record or
refuse a page (`redacted`) reaches the device only as Convex's production redaction gives it
(convex-backend `application/src/redaction.rs`, `into_error_payload`): every error's message
reads `[Request ID: <id>] Server Error` (a query, which cannot read its request's id, `Server
Error`), a `ConvexError` alone keeping its data beside it and any other error none, while the
deployment's log keeps it whole. A replay settled
`EMBEDDED_REJECTED` because its handler threw a `ConvexError` carries that error's data in its
settlement (`error.data`), as Convex sends a client `errorData`; the device keeps it on the
mutation's receipt beside its code, and the `EmbeddedError` a replay of the id fails with exposes
it as `data`, the value a Convex client reads as `ConvexError.data`. It stays a Convex value
inside the system and is JSON only on the Convex wire. No other code carries data. A function cannot learn whether its
deployment redacts, so every deployment does. `lib/error.ts` is the one place that constructs an `Error`; `vp run shape` refuses one
anywhere else in the package (`.ast-grep/rules/no-untyped-error.yml`). Beside the runtime,
storage, replication and settlement codes, three name who is at fault:

- `EMBEDDED_INVALID_ARGUMENT`: input a developer passed that the API does not accept — a missing
  document, an ID of another table, a system field written, a value its validator or its
  collaborative kind refuses. Where Convex answers the same input with a documented
  error, the message keeps Convex's text.
- `EMBEDDED_INVARIANT`: an engine or binding assumption broke; no caller can reach it, and its
  message names what broke. It is a bug to report, never a condition to handle.
- `EMBEDDED_DEFINITION`: a schema or function definition the runtime cannot use, or an
  application the bundler cannot build.

`EMBEDDED_FIELD_PENDING` names a collaborative field whose row the device holds while it holds
only the field's manifest, because no page the device holds discloses it ("Disclosure"): a query
reading it is refused only offline, and a mutation reading or writing it always, with nothing
committed. A query that reads the field (online) loads it, after which both succeed.

Two codes name an outcome the caller cannot learn from the call itself:

- `EMBEDDED_STORE_INCOMPATIBLE`: the path holds a store another physical layout wrote, or bytes
  no engine store holds. Open refuses it and leaves every byte as it was, and it opens only after
  the application resets it.
- `EMBEDDED_HOSTED_INDETERMINATE`: a hosted mutation or action returned no definitive result
  before the hosted timeout; the deployment may have committed it, so it is not retried blindly.
  A hosted query in the same case is `EMBEDDED_OFFLINE`, since a read changes nothing.

### Settlement and durability

A settlement keeps its decisions apart: applied, as `merge`, `head` or `none` ("Fields");
`EMBEDDED_INADMISSIBLE` with its `refusal` (a bound the record or its run crossed, in the one
refusal vocabulary both languages share); `EMBEDDED_REJECTED` (the application's own decision, its
handler threw); and `EMBEDDED_REPLAY_RECLAIMED` (another copy of the store pushed the counter,
"Admission laws"). A refused record is a `settled` event with its `outcome` on the `remote.tick`
span; its replica's writer is unchanged. A write's
`Disposition` is its durable lifecycle: `absent`, `failed`, `queued`, `committed`, or `rejected`
with its `Rejection` code and, for `EMBEDDED_REJECTED`, the `ConvexError` data its handler threw
("Errors"), which a same-id retry answers as `EmbeddedError.data`. A rejection whose data
would carry the deployment's receipt, or the device's, past Convex's
document bounds, 16 levels of nesting or 1 MiB (measured Convex's way, `Value.measure` and
`storage::DocumentSize`, the
ledger's `_id` read off its first row only when the bound depends on it, as a hosted insert reads
it, and the receipt's the shortest) settles `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's own text and
no data instead, so no commit fails untyped, and its device keeps the write as a `rejected`
revision as it does for any refusal.
`docs/content/features/guarantees/+page.md` is the normative matrix.

A device authors each replicated mutation's record in the transaction that commits it
(`fields().author`): each collaborative value the mutation wrote diffed against its field's overlay,
at the seq S the overlay stands on, under the replica's next counter and clocks, held unsent; a
mutation that writes no field, or changes none, has a record of no field. A record is judged at the
base it was authored on: it is authored again only over a snapshot it installs, and its ids are
minted again only for a `clock` answer or a reclaim ("Retention and recovery"). A device pushes
its records in batches (protocol §4.4, D43): while a merged record of its replica awaits its
entries through the feed it sends nothing new, and then sends every queued mutation with its
record as authored, as one call of `embedded:push`. The call
first admits every record ("Admission laws") and reads ahead the `B` of every field of each row each
reads, as it stands once the records before it merged as authored (`sequencer.prepare`, one query a
sequencer batch of records, `LIMITS.sequencerBatch`, under half of what the call holds, read again as
the call reaches the end of the last, so no query folds more records than one batch; the first on
the push's own snapshot, outside its conflicts, and the rest, which read what the call's records
wrote, in its transaction); then each
admitted record runs its replicated mutation once,
under the reserved argument `embeddedReplay`, in a nested `ctx.runMutation` of its own, under what
the call has left less what settling a refusal spends (`Meter.SETTLE`). A record applies or is
refused alone, and the batch commits as if its records ran back to back, in the order the device
committed them. A handler that throws settles its record `rejected` (`sequencer.refuse`), which
spends its counter so the records behind it are admitted; a record after the first that the call's
budget cannot hold, or that crosses a Convex limit, ends the call, which answers the records it ran,
and the device sends the rest in its next; the first record of a call that crosses a limit is
refused `limitExceeded`, since no fresher call would hold it. A record whose push would cross
Convex's limit on a function's arguments travels as a stub (its counter and clock, the mutation and
the size) and is refused `limitExceeded` with Convex's text, which spends its counter so the records
behind it run. A batch names its replica's pending records once: a record's are those and the
batch's records before it, and each field's `B` folds on only the batch-mates since the record
before it read the field. Each answer carries the record's
settlement and every row the deployment's run of its handler wrote, as the deployment holds it:
only that run authorizes disclosing a row, so a receipt or a refusal answers none.

A replica pushes over its one session, one batch call at a time (`crates/remote`, `driver/dispatch.rs`):
it sends the next only once the last is answered and no merged record of it awaits its entries
through the feed, but for the records past what a call answered (a split at a record boundary, an
`out-of-order` answer, which it sends again from `readyThrough + 1`, or a `clock` answer, after
which it and every record behind it mint again from past the clock named, each id they minted
renamed wherever they and their fields name it), which go at once, as every queued record
does while a feed page or a snapshot waits for one of the replica's records to be answered. A
replica answered `reclaimed` or `acked` takes a fresh one before it sends past what the deployment
settled ("Retention and recovery"). A call carries the
queued mutations, oldest first, each with the record its mutation authored, in the replica's counter
order, as many as one Convex array holds and its arguments hold within Convex's bound on a
function's arguments (`functionArgumentBytes`, measured as Convex measures them), and names the
newest counter whose answer the device holds (`acked`); the records a bound held back go at once
once it is answered. Only the records a call carries are marked sent; one held back, for a bound,
an upload or a row an earlier record inserts, goes later as it was authored. A
record that alone crosses the bound goes as its stub (its counter and first clock, no edits or
arguments, and `oversize`), which the deployment refuses `limitExceeded` in Convex's words,
spending its counter, and the device archives it as any refusal. Each answer settles
its mutation and its record in one store transaction, in that order, so a record leaves the device
only once answered and, merged, once the feed brings its entries; one the deployment admitted whose
answer the device lost goes again byte for byte, its claim unchanged, and is answered from its
receipt, or as reclaimed once retired. A snapshot is opened only on the session the pushes go on,
after them, so `held` names exactly the pending records the deployment placed; no batch is sent
while one installs, and after a refusal, a Head, a `none` or an install the next batch waits until
the feeds reach the deployment's state at that answer.

Plain fields are plain Convex. A device runs a mutation optimistically on what it holds, and its
replay re-runs the same handler on what the deployment holds; that run is the truth, so for plain
fields the later sync wins unless the handler reads and decides. No plain read is witnessed: a
replay that reads a range the device never fully held runs over the deployment's whole range. A
replay the application's handler throws on is `EMBEDDED_REJECTED`. A settlement answers every
row the deployment's run wrote, one whose collaborative fields alone it wrote included, as the
deployment left it (its plain fields, beside the record's `follow`: the ref and seq of each field it moved), and the device writes each over its
optimistic write in the settlement's transaction, unless a later local write still stands on the
row; a row its own run wrote that the answer leaves out the deployment's run left as it was, and
the device settles it onto the row's base, the version its pages hold, and a row with no base
(one it inserted that no run made) leaves the device; a page that
reaches the device while a write of a row is queued updates the row's base and leaves the
optimistic row in place, as a Convex optimistic update stays until its mutation settles. The run wins on inserts too: within each table
the device's inserts take the run's in order, except that when the run made more rows of a table
than the device inserted, a device insert takes the first unused run row holding every value it
seeded, else the next in order (with equal counts, strict order); the settlement names each it took by the device's
ordinal, and the device binds those to their hosted ids and drops every row of its own the run did
not make in the settling transaction; a row the run made beyond them is the deployment's, seeded
by it as a hosted insert is, and reaches every device by sync. Collaborative fields merge and
never conflict: a record whose run compiles what it carries merges with every other writer's entry
since its base, and one whose run writes otherwise is Head ("Fields"); nothing is sent again.
Mutations resolve locally;
nothing waits on a verdict. When a write resolves, every subscribed watch it changed has already
answered at or after it, and no answer read before it follows, on every runner: in process, and
across a browser worker's leader and its followers. A write committed at any point before or during a remote's start, on
any leader the store passes to, is pushed exactly once after that start completes.

A refused write is never lost, and it is recovered through revisions alone:

| Law       | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Archive   | A replay settled `EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE` or `EMBEDDED_REPLAY_RECLAIMED`, or applied as a Head or `none` (its record not merged, so the deployment holds the run's write and not the device's), keeps, on its device, one revision per row it wrote (a Head or `none`, per row whose collaborative fields it wrote): the row's whole after-image, every field the row holds: its plain values and each collaborative value the write changed as the device rendered them after the write, and every other collaborative value as the device holds it when the write is archived. The push names the collaborative fields its write changed and carries none of their values: the device's field store renders each at the write's record while it is pending (protocol §2.7), so queuing a write costs what it changed, never the field. A refused record is archived at its answer; a Head'ed one stays shown until the deployment's write for it lands, and is archived then.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| Origin    | The revision's origin is `rejected`, and its `mutationId` the refused write's; a savepoint or displaced revision a device's mutation retained names that mutation on every replica.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| Denial    | A refused write is never stored on the deployment, which would hold what it denied: its revision stays on its device alone, listed under the device's archive id, named by the refused write and the row (`refused_rev_id`, `archive:` and 32 hex digits), never by content, so the settlement's listing, the device's archive and the replay of its restore name it alike; it shares no id space with a content address.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| One id    | A revision is named by its content: `revId` is the hash of its table, its row and its values (`revisionAddress`), the row and every id its table types in the values named by lineage id, so one state of a row is one revision with one `revId` on every replica, and a `create` or `retain` of a state already held is that revision. A replica holds one row per `revId`, whichever copy reached it first. Each side derives the address from what it holds, and the deployment never takes one from a replay: a savepoint the device created and the deployment's copy of it its replay made are one revision whenever the run found the row as the device did, and the settlement names the revision the run made for each `create` and `retain` the replay carried, so a device copy the run did not make leaves the device in the settling transaction, as a row the device inserted and the run did not make does, and the deployment's copy reaches it through its pages. A revision is held per row (`by_table_and_rowid_and_revid`).                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Replicas  | A revision the deployment holds replicates like any row: a page of the application's replicated query that reads a row's revisions (calling `list` or `get` of `revisions(table)`) discloses each one it returns, and every revision the row gains, changes or loses re-runs that page. So every replica whose query reads the row's history pulls it, holds it offline and lists it under the one `revId`, and nothing is disclosed that the query would not return.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Restore   | `restore` of any revision is a write of the replicated mutation that calls it: it marks the revision `active`, and the one active before it `retained` (a refused write's revision, which its device alone holds, changes no revision's status, so every replica keeps the deployment's `active` one), keeps the row as it stands as a `displaced` revision when the value differs, a restore of a refused write included (a version a retained revision already holds is that revision), so every restore is itself undoable; a replay names that decision before the refused revision it carries, and the deployment decides it again from the row its run holds, and writes its value over the row (or deletes it) with `ctx.db.patch`: every plain field the value leaves out is cleared, a collaborative field it does not hold is left as it stands, and each collaborative value it holds is the record's write, which model A diffs against `B` ("Fields"), so it lands as one record and merges with what landed since wherever the value does not touch it. A savepoint holds the row's values, collaborative ones as a read renders them, and restores the same way: a concurrent edit merges with it. A list item or tree node the revision holds that the field has dropped since is written back as a new item at its saved place, under a fresh `_id` the next read carries; one the field still holds is kept and moved. A restore whose record would hold more than 256 commands is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, as any such write is, writes nothing and keeps its revision retained. A refused write's replay carries the revision, so the deployment replays a restore of a write it never held; an id the table types in the value names the restoring replica's row on the device and the hosted row on replay. The refused bytes are never offered again. |
| Empty     | A savepoint holds every field its row held, an empty or never-written collaborative field as its empty value, and its restore writes that back: such a field restores as empty on both sides.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Helpers   | `revisions(table)` registers no function: it returns a receiver whose `create`, `get`, `list`, `restore` and `remove` take the calling query's or mutation's `ctx` first, so a revision is read or written only inside the application's own replicated function, after its own access check (Principle 6), on the device and the deployment alike.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| Retention | A revision is kept until the application `remove`s it; nothing collects one, and the active one is never removed. A deleted row's revisions are kept too: collecting its fields ("Retention and recovery") never touches one.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |

`flush` fences local durability only: `client.flush()` resolves once every write the client
committed before it is synced, in the browser by the store's leader for every tab, and at once on a
store in memory (`durable: false`), with nothing to sync. `close` is idempotent and terminal; a store's close
captures its target, the log's end when close is called, and refuses every later commit
`EMBEDDED_STORE_ENDED`. It fences every commit up to the target and runs its shutdown checkpoint
to the target, never past it, in bounded steps, and rejects rather than drops a failure. A failed
durable sync ends the store instance: that call answers `EMBEDDED_COMMIT_INDETERMINATE`, every
later call answers `EMBEDDED_STORE_ENDED`, and the owner reopens the same path. A panic inside a
store job ends it the same way, on every host: that call answers `EMBEDDED_INVARIANT` naming the
panic, and nothing waits on the dead job. The native artifacts unwind, so the Node addon's and the
mobile library's store thread catch it at the job boundary (`EmbeddedStore::job`) and serve on;
the browser module aborts, so the call traps and the worker's `WasmInstance` answers in its place,
never entering the module again, and settles every call still waiting on it. A store instance ends only by an event: a
failed durable sync, a panic or trap, a thread of the browser module raising `error` or
`messageerror`, or its owner's close. Elapsed time never ends one: a store slow by any amount is
waited for, and one that stops with no event hangs, as a page's own infinite loop would; a socket
that stays silent is closed once and reconnected, a retry that changes no outcome.

Inbound frames are bounded by the actor reading them. A host queues each frame its socket
received on the actor's ingress and is answered once the actor has taken it (`HostIngress::frame`,
or `frame_blocking` on a socket thread of its own); a host that can hold its socket back reads the
next frame only then, so the ingress holds one frame and the rest wait in the socket, whose TCP
window slows the deployment. The deployment computes a new transition only while fewer than two
wait in its send buffer (convex-backend `SYNC_MAX_SEND_TRANSITION_COUNT`), and the next covers
everything since, so a device that reads slowly receives fewer, coarser transitions and loses
nothing; it closes a socket that has answered nothing for 120 s (`CLIENT_TIMEOUT`), which the actor
reconnects. A deadline does not pass while a frame the socket received waits for the actor. The
browser has no inbound backpressure: only Chromium ships `WebSocketStream`, and one path rules out
a second beside the WHATWG `WebSocket` every engine has, so a browser device queues each frame as it
arrives, one copy of it, behind the deployment's two-transition bound, until every engine ships it.

Maintenance (folding the log, merging segments) is the engine's one state machine
(`lsm::Maintenance`), which keeps its debt (work commits paid for and not yet done) and extent (work
under way or called for) as counters, hands out at most one step at a time, and is counted, never
timed. A commit
does no fold or merge work: it accrues debt in proportion to the bytes it appends, at a pace of
twice the store's levels (eight at least; twice that while a fold is under way and the log is past
its backlog or the fold waits on the file bound), and steps pay it. Steps run one at a time under
the engine's work lock, never the store's: a step slices its fold or merge holding that lock alone,
and takes the state lock commits take only to read what it slices and to publish (a freeze of a log
past its backlog, or a finished segment named by a synced manifest, and the version readers pin),
LevelDB's and RocksDB's compaction discipline, so a commit or a wake waits on a publish at most and
a read on nothing. A commit pays its share at once only as backpressure, while its log is past its
backlog and that log's fold is under way or the step that freezes it has not run, so the logs an
open replays stay within three backlogs. No commit or step folds a whole log or runs a merge to its
end: every job occupies a bounded step of work units (bytes read and written, and each sync at its
weight) that grows only with the store's depth, and an author waits behind at most one step. A host learns of work through
`store.maintenance`: a commit's result carries the budget of one step to queue at the tail of its
store jobs (`maintenance.due` for a host whose commit returns only a sequence), a host whose queue
drained asks `maintenance.wake("idle")`, and a native host's store thread (the Node addon's and the
mobile library's) runs those idle steps itself between jobs, checking its queue after each. No host
paces maintenance by a timer: the browser's `Recovery` issues each step the machine asks for as one
store job behind those already queued, and one idle wake when a run of steps ends. Only a log past
its backlog, or a close, calls for a fold: an idle wake runs work already under way or called for
and never creates any. The log is synced only by a fence (`flush`, close, a FULL commit), and a
fence with nothing appended since the last sync syncs nothing, so one sync answers every fence of a
drained queue. Maintenance only orders its writes (the log before the manifest naming the next, a
segment before the manifest naming it, a manifest before the files it retires). A fold at the
file bound waits on the merges under way. A close finishes the merges under way, so no merge begun is
written again from its start once the store reopens. A fold is a merge whose newest source is the frozen
memtable: it takes in the newest segments the tier rule would merge it with, while its work stays
within what the commits filling the next log pay at their pace, so no segment is written only to
be merged at once. The engine sizes the file bound to the store's depth, four
segments and merge outputs per level, within what its files hold: every host's store is a pool of 48 files
(in the browser, OPFS sync access handles), reused rather than created and unlinked by each fold
and merge, two of them the file arenas (`Options::reserved`), which leaves the engine enough for a
store of ten levels, and WebKit refuses one past about 250. So at any depth the files stay within the
bound and the logs an open replays within three backlogs. A file's bytes lie outside the engine,
in the arenas ("Files", Store): the active one takes every append, and once its dead bytes (records
neither a descriptor nor an open stage holds) weigh as much as what those hold, it is sealed and
the other made active. Cleaning then copies each content the sealed arena still holds into the
active one, in the steps the same wakes hand out (a step's budget less the engine's work), names
the copy only where the descriptor still names the records it copied, then moves the records of
every stage still appending there, so no stage, however long it stays open, holds the arena back,
and once none is left truncates the
sealed arena behind one fence (the active arena synced, then the log), since a release or a copy
must be durable before the records it let go of are. So cleaning never copies more than it frees,
the arenas hold at most about twice their live bytes, and nothing is timed: a release, a discard
or a deduped publish is what calls for a look. A read pins the engine's version (the
live memtable up to its last commit, the frozen one and the segments), swapped whole by each
commit, fold and merge, and takes no engine lock: the memtable has one writer and readers on any
thread (LevelDB's contract), and holds its values, about twice the backlog at most, so no read
touches the log; a segment a merge replaces is deleted once no pinned version reads it. Each appended byte is written about once
per level of the store; a merge orders its sources by a heap, a logarithm of them in comparisons per
entry, and reads each byte of them once, however many steps it spans; and it caches each block it writes over blocks reads were hitting, so a merge keeps the hot
set cached.

A power cut keeps each file's synced bytes plus any subset of its later writes. These hold for
every such cut after every file operation, reopened:

| Law       | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Fence     | A write is durable once `flush` or `close` returns, or once a migration's FULL cutover commit returns: a fence syncs the log (`F_FULLFSYNC` on Apple, which flushes the device cache, so everything written before it is durable). Maintenance syncs only to order its writes (`F_BARRIERFSYNC` on Apple): a power cut may lose its latest fold or merge, which the log or the segments before it still hold, never a commit a fence returned. A leader fence is not a durability point. |
| Atomicity | Every image holds a prefix of committed transactions, each whole, and accepts, fences, and checkpoints later work.                                                                                                                                                                                                                                                                                                                                                                       |
| Order     | A checkpoint syncs the WAL before its first database write, and the database before it restarts, truncates, or publishes the log as backfilled.                                                                                                                                                                                                                                                                                                                                          |
| Ownership | The statement that starts a checkpoint owns it: its reset, drop, interrupt, or failure drains the IO, then releases the guards; nothing else can.                                                                                                                                                                                                                                                                                                                                        |

A browser leader's fence is visible to the origin's peers once written and need not survive a
power cut: only in-browser peers read it and a power cut ends every one of them, so its write
syncs nothing.

A page that freezes or hides terminates its store worker without a close, and loses no
acknowledged write: a commit returns only once its log frame is written through the OPFS sync
access handle, which sets the file's bytes (File System Standard, `write()`; Chromium's
`base::File::Write`, WebKit's `FileHandle::write` and Firefox's file stream write them to the
file, outside the worker), and `flush()` only makes written bytes survive a power cut. So a
terminated worker's acknowledged commits are in the file, as a crashed tab's are, and a mutation
it accepted and had not answered settles indeterminate. A store running in memory (`durable: false`) holds
its bytes in the worker, so its worker is kept through a suspension.

Field status (lifecycle, draft work, current error) is separate from connection status, one cell
read by `connection.get` and observed by `connection.subscribe`. A `ready` local state carries
`durable`: `false` only where the browser gives no durable storage and the store runs in memory,
which opens anyway, with no error; the `runtime.open` span names the check that failed and its
error. Node, mobile and an OPFS store report `true`. Diagnostics are spans published to
`trace.subscribe` when they open and close; connection state is never derived from one. A listener
observes a committed transition and cannot change it by throwing.

### Commit timestamps

`db.vars.commitTs` and `ctx.meta.getSnapshotTs()` read one clock per store, in nanoseconds, its
floor kept durably (`commit_ts_floor_ns`, `store/documents.rs`). A commit that writes
`db.vars.commitTs` takes `max(wall, floor + 1)` and raises the floor to it, and a page or
settlement that lands rows raises it to the newest deployment timestamp its session has seen (a
transition's or mutation response's), which no row it lands was committed after; so every row the
store holds, a hosted one included, carries a commit timestamp at or below the floor, and the next
one allocated follows it. A query's or mutation's `getSnapshotTs()` is the floor, read on its first
call and shared with every query and mutation it nests (`runtime/snapshot.ts`): a mutation runs in
the store's queue behind its gate, so nothing moves the floor under it, and its own commit allocates
past it. Convex's law holds on the device: every row a run reads carries a `commitTs` at or below
its snapshot, and no commit after it, its own included, allocates one at or below it. A replicated
function's run on the deployment reads Convex's own. A table's `.staged()` validator is the
deployment's: the hosted projection stages it reduced to the row's server fields, and the device
enforces the table's own validator, as Convex does until the staged one is moved into
`defineTable`.

### Function metadata

A device's `ctx.meta` holds every member Convex's holds for the function's kind, each answering
as convex-backend does (`isolate/src/environment/udf/async_syscall.rs`):

- `getFunctionMetadata()`: the function's name as Convex prints it (no `.js`, a default export
  by its module alone), its component path (`""` for the application), its kind and visibility
  (`runtime/metadata.ts`).
- `getTransactionMetrics()` (queries and mutations): each of Convex's eleven metrics, its use by
  the device's meter and what is left of the limit in force (`Meter.metrics`); the four file
  metrics, which only an action spends, read zero use.
- `getDeploymentMetadata()`: what the deployment answered when the store last connected to it,
  carried on `embedded:pull`'s identity answer and kept in the store (`deployment` in the
  bootstrap table); a store that has never connected refuses it `EMBEDDED_OFFLINE`.
- `getRequestMetadata()` (mutations and actions): a device's run is no HTTP request, so `ip` and
  `userAgent` are null; the request id is minted per top-level run as Convex mints one, before any
  handler runs, and every function the run calls shares it; a scheduled job's run names its job;
  and `authToken` is the token the client's provider last handed the replication session, held in
  memory alone (`RunRequest`, `Host.token`), null when the run has no identity or the session has
  none.

A nested `runQuery` or `runMutation` takes Convex's `transactionLimits`: each metric it names may
grow that much past what the transaction has spent, never past the limit in force, until the call
ends (`Meter.within`, convex-backend `TransactionLimits::from_budget`). A mutation's
`runQuery(..., { useStaleSnapshot: true })` reads the store as the mutation found it, without the
writes it staged, on a meter of its own whose reads are never charged to the mutation
(`Meter.stale`); a device holds one store state, so its stale snapshot is the current one, and a
query refuses the option as Convex's does. On the deployment, a replicated function's nested calls
forward both to Convex's own.

### Tabs

The tabs of one origin share one store: one dedicated worker leads it under a term (its fence and
id) and every other tab's worker follows. A `BroadcastChannel` frame reaches every open channel of
its name in every worker, listening or not, so the workers talk only over names that hold no more
than the frame needs (`Channel` in `src/browser/coordinator/protocol.ts`, part of the `browser`
contract): `control`, which every worker hears, carries only a term's `lead` and `resetting`;
`door`, which the leader alone hears, takes a worker's `seek` and `attach` on a handle closed in the
task that opened it; and each follower's pair (`worker:<id>`), one handle on each side, carries
everything else. A `MessagePort` cannot cross a `BroadcastChannel`, and a `SharedWorker` hub would
need a fallback where it is missing, so the pairs are named channels. Nor can a `SharedWorker` hold
the store: measured (2026-10-08), Chromium exposes no `Worker` in a
`SharedWorker`, and WebKit's nested store worker dies with the page whose connection started it.

| Law      | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| -------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Failover | A failover is delivered linearly in the tabs and their watches, however long the successor takes to promote: one `lead` to each worker, then each follower's attach and replay over the door and its pair. No worker beacons: a follower sends one `attach` per term and waits for the next `lead`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Request  | A follower's request and its answer each reach exactly one worker; no other worker of the scope is handed either.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Watch    | A watch answer reaches each subscriber once and no worker without one.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Handoff  | Every request a page made settles once: under the term that answered it, replayed to the next when its replay is safe, else indeterminate. A mutation's replay, replicated or device-placement, is safe because the term that ran it keeps its answer as a receipt of the worker that asked, which a replay of its id answers until that worker acknowledges the answer over its pair or ends. A leader opens one pair per follower and term, so no request is handed to it twice or dropped by a reopened pair. A replicated mutation's record is authored in the commit that settles its receipt, so the batch push that carries it belongs to the store, never to a term: the successor's driver sends again, on its one session, every queued record its predecessor's batch left unanswered, from the counter it holds, and the deployment answers each record it already settled with its receipt ("Admission laws"), so a failover mid-push neither loses a write nor applies one twice. |
| Term     | Every frame carries its term: a stale one is dropped, one fence under two leaders fails the scope, a leader that hears a higher term fails, and a promotion's fence rises above every term its worker heard, so a store that lost its fences (a reset one, or one in memory that went with its leader) never repeats one.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| Build    | A frame of another coordination contract fails the scope closed. A worker that has heard no term a probe interval after it seeks asks once on `control`, where a leader of another build hears it.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |

### Pages

A paginated query reads as Convex's does, online and offline. A page watch's first complete answer
pins the page's end, as Convex's query journal does: a page not done at its `continueCursor`, a
done page at the end of the range, which then grows with every row written past its start. While
the device is connected, every watch with a hosted subscription, paginated or not, answers only
once the deployment's copy of what it reads has landed, and is loading (`undefined`, as Convex's
`useQuery`) until then; while it is offline, it answers from the store, which is then the device's
whole truth. A query with no hosted subscription (local-only) answers from the store as ever. So no
application renders, or saves against, an answer the store holds only part of online, however its
queries subscribe, drop and subscribe again. So a list read as `usePaginatedQuery` reads one, its pages in order up to the
first still loading (`LoadingMore`), is a gapless prefix of the deployment's order while
connected and of the store's while offline, and a connectivity flip moves it between the two,
never to a mixture. An answer the store gave before the deployment's copy of the page reached the device is
not complete: a done one pins nothing, so a device that answers before its rows land never pins
its first page to the whole table. Every cursor an application
sees is a device cursor; the deployment's own cursors never leave row sync. A done page's
`continueCursor` is its provisional end, wherever the page first pins, never a key the device may
later contradict: a page chained from it starts at the end of the range until then and re-anchors
in place at the pin, so pages tile whatever order their loads and the first complete answer come
in. The device sends its
pin with the page's subscription, the deployment's page ends there too, and a pin that moves
keeps the pages that already end there (a deployment page holds the end its open tiled, which is
where a first complete answer pins it) and otherwise reopens them in place, the pages it leaves
released only behind the new pages' writes (and never a page the deployment answers again under
its old id), so no row or field an answered new page holds leaves the store or its feed. A page member the device holds no id mapping for is a row to adopt, never
a desync: the device lands the row the page carries under a mapping again; no refusal is a resting state: a page the deployment refuses, or the store refuses even after one whole re-read, has its refusal reported once and is asked again, each wait twice the last up to 30 s, until it lands, never on every turn. A page the deployment refuses keeps the rows, files and fields it held until it answers again: only its record and its part of the result change, a part with no page, so its query loads. A device keeps a row only while a query it holds lists it or its own write to it is pending: a row an applied settlement wrote that no held page lists leaves the device once every held page has answered at or after the settlement's deployment time. A row leaves only by such a release, never because a page dropped it: a page that stops listing a row the device's own pending write stands on leaves the row in place, held by that write. Its settlement queues it for release: applied, at the deployment time the run committed at, whether the answer carries the row or the write touched only collaborative fields (which no answer carries; the row then takes the deployment's last answer if one landed while the write was pending); refused, with nothing committed, as soon as the next release runs, the row back at the deployment's last answer and the write's version archived as a `rejected` revision. A release runs only once every held page has landed and nothing is opening, closing or untaken, and lets go of each queued row no held query lists then. A page whose watch's latest answer the device has taken up answers at every later transition, since Convex sends a query's result only when it changes. A page the app releases stops on the deployment at once, but its rows leave the store only once every scope entry holds a page again, its release staged after the writes of the pages the same scope write opened: a query swapped for another in one scope write (a list for its detail) never takes a row out from under the page that discloses it next, as Convex answers the queries one query set change adds in the transition that drops the ones it removes. No run of a page's query asks for more
rows than the device asked for. A row in the store is replaced only by a version read at
a later snapshot: a page's rows carry the snapshot they were read at (the transition or mutation
response that answered them), never one the turn reached afterwards, so an older page staged after
a settlement never overwrites the settled row.

A paginated query's retained result is held on the device a part per page: each page's own
result and the rows it holds, written with the page (the parts of every page of a query one turn
answers land in one write, so no read joins one page's new part beside another's old one), and
joined in page order on read (`ResultEntry::join`). A page the deployment has not answered yet
(a tiling's pending piece, or one refused and asked again) holds a part with no page, and parts that
do not join are no result: the query's watch loads, and pins nothing, until every page of it has
answered. A page that leaves keeps its part, and the rows
it discloses, until the next write of its query's result replaces or drops it in that write's
transaction, so a reopened entry's result never shrinks before it grows. The page's record keeps
only whether it answered and where a later page continues it, never a second copy of its part. A
page that arrives costs that page, never the whole list; a read costs the result it returns.

A result holds a collaborative value by reference: any value of it equal to a collaborative value
the run read at seq S, or to a member of one, is answered as where it stands in the result and the
field and seq it names (`resultFields`), never its bytes, which the field's feed already carries;
the device reads it from its own field store at exactly S (`field.read`, the canonical version
without its pending records), and its watch loads until the field reaches S, so the answer is still
the deployment's copy at its snapshot. A device's own write reads back at once, online and offline,
as a Convex optimistic update does: a watch whose run read a field holding a record of this replica
the deployment has not placed back answers from its local evaluation, as it does for a plain field
its pending write changed (`field.ahead`, read for every field the run read in one call).

A page answers from its rows and each collaborative field's head ("App tables and the component"),
read with the rows' collaborative values in one call a read batch: the lineage id of a row a replica
inserted offline, and each field's `fieldRef`, the seq its head stands at and, for a field the run
read, the capability that discloses it (`{seq, cap}`, protocol §3.6). Those reads are the page run's,
so its watch runs again when the sequencer moves a field its run read, or another field of its rows
starts. A page's answer discloses
exactly that: each row's lineage, and each field's kind and `fieldRef` with its `{seq, cap}`, or as a
lazy manifest (no seq, no capability) for a field no run read. Opening a page reads its rows and
their page membership whatever their fields hold. A device follows each field a held page discloses
through the field's feed (`embedded:pull` `feed`): the canonical entries past the seq it holds, one
answer page at a time, under the newest capability a page or a feed answer handed it, each answer
handing the capability of the seq it reaches. A feed read or a snapshot under no capability or
another caller's or field's, and a feed read under one minted at a seq below the log's floor, is
`EMBEDDED_INVALID_ARGUMENT` (`capabilityMissing`, `capabilityForeign`, `capabilityStale`), and a
fresh page answer discloses the field again; a device refused so reports it, keeps the field's
snapshot owed and opens it again once a page discloses the field under another capability, and no
refusal ends its replication. A field the device never held, or one whose log is collected past the seq it holds,
installs a snapshot instead, as does one it holds at seq 0 and one whose feed answers nothing past
the seq it holds under a capability past it, since the log keeps every entry from the floor up:
`embedded:push` `open` pins the head's version under a hold (its seq, root and tops, and which of
the device's pending records it already holds), `embedded:pull` `snapshot` pages it, one answer
from where the last left off (its place on the path down the version's trees, so an answer reads
the pages it returns and the path above the first, never the tree again), each page
`key ‖ page` in the engine's page codec, an order page carrying only the opener's own writers'
overrides and marks (a text's order, view and mark view pages; any other kind's directory pages and
the pages of each container that has rows of its own, the rest travelling in its directory's
entries, `Kinds.snapshot`), and `close` releases it once installed; the device then follows the
feed from the hold's seq.

A device keeps each page it holds current by watching it: `embedded:pull`'s `watch` of the page is
a Convex query subscription, which Convex runs again at a snapshot whenever what it read changes,
and the device diffs each answer against the page's held members. `embedded:page` opens a page and
tiles one that no longer fits (`split`); it registers a watched page without holders, so no write
fans to it. The fan and the inbox keep only the pages a device holds without watching them.

| Law      | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Converge | Once writes stop, every watched page a device holds lists exactly its span's rows, each as the deployment holds it, whatever the writers and devices and however they interleave.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Race     | A watch is a query: it reads at a snapshot and never loses an OCC race to a writer of what it reads.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Fan      | A write costs the deployment nothing per device watching a page it reaches beyond Convex's own re-runs of those watches; the fan visits only unwatched pages' holders, and of those only the ones whose range holds the write's key: a topic's ranges, of every replica, are filed in layers of disjoint ranges (`Holders`), so a write reads one range a layer, as many as the most distinct ranges that cross, and the holders it dirties.                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Cost     | A watch's re-run costs what the page returns: its rows and their fields within a log factor, never the table beneath them.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Catch-up | A page a device holds but does not watch (offline, reopened) is caught up by its watch once the device watches again, or by the inbox while it keeps holders; a field a page disclosed is caught up by its feed from the seq the store holds it at, or, when the feed cannot continue that seq, by a snapshot.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Held     | A query's pages leave the device only when the app drops it: a scope written this session names it and a later one does not. A page the store held at open stays held, its rows kept and caught up by the inbox, whatever partial scopes the app writes while it subscribes again, online or offline, so nothing it served leaves under a mutation that reads it. The cost: a query the app never subscribes to again keeps its rows until the partition is reset. A field is held, and its feed followed, exactly while a held page's last landed answer discloses it, or while a record of the device is pending in it; once neither holds, its feed ends and the field leaves the store (the after-images of its refused writes stay), a manifest again. A store opened, or moved to a partition, follows every field it holds again, each held until every page the store held then has landed again. |
| Taken    | A page's disclosure of a field is held only once the page's rows land, and a field's feed answer is taken up only once the store has applied its entries in one transaction; an answer that does not continue the seq the store holds installs a snapshot instead, and the field's feed follows on from the seq it installed.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |

### Files

Convex's file storage works on a device as on the deployment, offline included: `generateUploadUrl`
and an upload to it, `ctx.storage.store`, `get`, `getUrl`, `delete`, `getMetadata`, and
`ctx.db.system.get("_storage", id)` with Convex's `{ _id, _creationTime, sha256, size, contentType }`.
The digest is encoded as the deployment encodes it, whatever its documentation says: base64 in a
`_storage` document (convex-backend `file_storage/virtual_table.rs`, for convex 1.9.0 on), lowercase
hex from `getMetadata` (`storage_get_metadata`), and base64 in `store(blob, { sha256 })`, which
Convex reads as a `Digest: sha-256=` header (`common/src/sha256.rs`). `getUrl` answers `null` only for a file that does not exist, or, offline, a hosted file whose bytes
have not reached the device; while the device holds its bytes it answers a device-local URL
(`blob:` where the platform has object URLs; on iOS and Android a `file://` copy in the store's own cache directory, removed when its URL is given up, as an object URL is revoked). A file's bytes never change under its digest, so on every host a `get` or `getUrl` while a Blob over the same bytes lives shares them, and reads the store again only once every such Blob is collected. On Android, React Native holds a Blob's bytes as one array on the Java heap, so `get` copies the file there once (a read while a Blob over the same file lives shares its bytes), and a file the heap's growth limit cannot hold, read or stored, is refused `EMBEDDED_INADMISSIBLE` `limitExceeded`, naming that limit and the file's size, with nothing written.

| Law       | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| --------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Store     | A blob stored on a device answers its `Id<"_storage">` at once, online or offline. Its bytes never pass through the engine's log, memtable or merges: a stage appends them a chunk (1 MiB) at a time, each a checksummed record, to the active one of two file arenas in the store's pool (`crates/storage/src/arena.rs`), and one commit publishes its metadata, its pending upload and the content its bytes hashed to (a small descriptor naming where its records lie), ordered after the records, so a crash keeps the file whole or not at all; a stage no commit published, a content its digest dedupes and a torn append leave dead bytes, never an entry; `_creationTime` is the store clock, as a row's is.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| One id    | A file keeps the id its device minted (`_storage\|…`) there for its whole life, as a row keeps its local id; its upload maps it to the deployment's id, and nothing rewrites a row that names it. Every file read on the device answers the local id and the hosted id it maps to alike, as `ctx.db.get` does for rows, and the deployment only ever sees its own ids.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Order     | A replay never runs ahead of the upload of a file it names: a record naming a file whose upload the device still holds, in its arguments or a revision it carries, waits for it, however many uploads are queued, and the batch carrying the records before it ends before it. One naming a file no upload will map settles `EMBEDDED_REJECTED` and is archived, as an unresolved row is.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Delete    | `ctx.storage.delete` applies when its mutation commits, and reads answer `null` at once. A file deleted while its upload is held is still uploaded, so replays queued before the delete reach it and the delete's own replay removes it on the deployment; its bytes leave the device once the upload maps it. Deleting a row that names a file does nothing to the file.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Integrity | An upload sends the bytes its digest names, verified when the store published them and by the deployment before it binds them; `store(blob, { sha256 })` refuses a blob whose digest differs.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Upload    | A device uploads a file through the push endpoint that carries its batches, beside them on the one session; there is no upload function. `upload` reserves the file under the caller's identity key and replica by its local id, sha256 and size, and answers an upload URL, or the file an earlier attempt bound to the reservation. `uploaded` binds the `_storage` file that URL stored once the sha256 and size Convex recorded for it are the reserved ones, and is refused `EMBEDDED_INVALID_ARGUMENT` otherwise: a file bound elsewhere, one stored before the reservation, no reservation, or a mismatch. A refused binding deletes nothing, since a storage id proves nothing about who uploaded it, and the device uploads again on a later turn. A replica's upload lane moves one file at a time, so a replica holds at most one unbound reservation and a new one retires it. The host's POST runs beside the replication actor, never in its turn: pushes, feeds and pages carry on while the bytes move, and the POST's answer is the event that binds the file (`driver/uploads.rs`). A bound reservation is the file's provenance and lasts as long as the file: a retried reserve or bind answers it, and the mutation that deletes the file through `ctx.storage` (the device's own delete replay among them) forgets it. A bound file is the deployment's copy of a file its device holds, whether or not a row names it yet, so no reference is waited for and nothing collects it but that delete. There is no quota: nothing outside the application bounds how many files a device stores, and who may push at all is its authorization. |
| Durable   | A transient upload failure releases the upload for a later turn, which the lane owes once its retry wait ends; nothing is dropped. The file a POST stored is kept with its upload (its receipt) before anything binds it, so a binding that fails, or an actor that ends, leaves a retry that file to bind, first among the replica's uploads, and its bytes are posted once; only a refused binding forgets it. Every way a native actor ends, an unwinding panic included, releases what its upload lane holds claimed; an upload a trapped browser module left claimed is claimed again by the store's next owner, since its lease names an ended owner.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Hosted    | A file created on the deployment or on another device reaches a device through the rows that name it: a held page discloses every file its rows type `v.id("_storage")`, and the deployment answers, where it runs the page, the file's metadata and a URL for its bytes, which authorizes nothing the page did not already disclose. The device reads the bytes from that URL, checks their size and sha256, and installs blob and metadata in one commit under the id the row's reference was mapped to. Online, a query reading the file loads until it lands; offline, it reads as the store holds it. The page's watch reads the file, so a delete on the deployment runs it again and takes the file off every device that holds it, after which it reads as missing. The device keeps which files each held page names, as it keeps the page's rows, and a file no held page names any longer, once its row stops naming it or its page is dropped, leaves the device with its bytes while its id stays mapped. The read runs beside the replication actor, as an upload's POST does, a file at a time (`driver/downloads.rs`). A failed transfer leaves the file waiting for a later turn.                                                                                                                                                                                                                                                                                                                                                                                                                                                               |

### Offline shell

An app built with embedded loads with no network once it has loaded once; there is no flag and
no API. Every bundler the unplugin adapter serves (Vite, Rollup, Rolldown, webpack, Rspack,
esbuild) emits `convex-embedded-sw.js` at the build's base, precaching every file the build
wrote but source maps (the HTML entry, the hashed JS and CSS, the workers and the WASM), and the
browser `ConvexEmbeddedClient` registers it with `updateViaCache: "none"`. Embedded owns the
origin's service worker. A dev server or watch build emits none, and its client unregisters one
an earlier build left, so nothing answers its modules but the dev server. Metro builds native
apps and has no service worker.

| Law     | Guarantee                                                                                                                                                                                                                 |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Serving | A precached file is answered from the cache. A navigation goes to the network and, when that fails, to the precached page at its URL or the HTML entry. Everything else, Convex traffic included, is the network's alone. |
| Atomic  | The cache is named by the content of every file it holds; a new build installs its whole cache or none.                                                                                                                   |
| Update  | A new build's worker takes over as soon as its cache is installed and deletes the old one: a page already open keeps the code it loaded, and the next load runs the new build. No build waits for every tab to close.     |
| Cold    | Loaded once online, the app starts again in a fresh browser process with no network and no server, reads what its device holds, and a write made then reaches the deployment once it reconnects.                          |

### Retention and recovery

A collaborative field is sequenced (protocol §4.2): a push decides each record and queues it
(`queue`, beside the immutable `records` row), and one driver action, started by a push's wake (one
a call: its first record to queue a write schedules it for every record the call commits) and
running under a term (`Driver`, `component/sequenced/driver.ts`), places every field's queue in
batches: a query lists every queue at once (a snapshot read that meets no push), each field with
records and no batch running starts one, and each batch is one transaction that places its records
at the head, each merged on its writer's branch, writes one immutable log page, the field's own
state and its head row once for the batch, and deletes the replica records below a release point
its records carried ("App tables and the component"). The driver stops only by clearing its row under its
term, then lists once more, and resumes for a record queued before its stop; a record queued after
it wakes a fresh driver. A push's first read-ahead reads on its snapshot, so a batch meets a push
only by moving a floor past the oldest version a record's `B` stands on, or under a later read-ahead
segment or `ahead`, which read in the push's transaction what the call's own records wrote.
The bounds the driver and its answers keep are declared protocol bounds (`LIMITS`:
`sequencerBatch`, `sequencerListing`, `sequencerRelay`, `snapshotPages`, `snapshotBytes`,
`copyRebase`, `copySpan`); everything else is metered against Convex's own limits (`Meter`).

Each batch writes its field's version, once for the batch: the pages its placements changed, as
new rows of their positions at its seq, one `versions` row, one log page, the head row, and one
retirement entry naming the page rows (and a text's `ids` rows) the version replaced; nothing
written is changed again, so a later push reads its `B` from documents a batch only adds to past
its head. A text's batch places on its order and view (`component/sequenced/place.ts`), any other
kind's on its v2 `Field` opened whole (`composite.ts`, `Kinds.write`), a hosted write the same in its
own transaction. A field keeps the newest version at or below its floor and everything past it, so
canonical state at every seq from the floor up is built: the floor is the lowest of its pins, its open snapshots' seqs and its queued records'
`needs` (the oldest seq a placement reads), and never moves down. A field's floor is a row of its
own (`floors`), which only a batch and the floor pass write: the pass (`sequencer.floor`) runs on an
event that may let the floor move with no batch to move it (a pin released, a hold closed, a hosted
write) and writes nothing while a record of the field is queued, so no hosted write or push meets
the floor. A batch reads the queue only below where the pins and holds let its floor go, since a
pinned replica's records need nothing below its pin, so a push of one meets no batch's floor read.
A field's collection below a floor runs in metered slices of its own (`sequencer.collect`,
`component/sequenced/sweeps.ts`), one sweep a field at a time: a floor move starts one unless one
owns the field (its `sweeps` row, standing from its scheduling through its last slice), and the
last slice reads the floor again and carries on below one moved since. A slice reads no head, pin
or queue: the rows
the retirement entries at or below the floor's version name, then those entries, the versions and
log pages below it, and the fold cursors standing below the floor. A row a version replaced is read
by no version from that one on, so collection never takes a row a retained version reads.

Inside a text, a list or a tree, collection is a causal event (`component/sequenced/drops.ts`,
`sequence/v2/collect.ts`). When a batch moves the floor, every writer's overrides and marks at or
below it expire, and a tombstone whose delete and `named` watermark the floor has passed, and that
no queued record names (`named`: an insert's origins and a range's ends, filed when the record is
queued and unfiled when it is placed), is dropped by an entry of the deployment's writer at its own
seq, which takes it out of every view from that seq on, on every replica. A record standing below
the drop reads through it: its right origin is the first placement after it that no drop took out.
A dropped run's bytes are purged once the floor has passed its drop and its `named` watermark (the
newest seq a placement made it readable at as an origin, or as a tombstone in the gap an insertion
point opens), unless an override carries or names it: the items it parents take its place under its
parent, and no origin naming it is rewritten. A device applies drops from its feed and purges on
its own events, once no pending record of its own stands below; when either side purges changes
no result.

A deleted row's fields are collected whole (`detached`, `component/sequenced/detached.ts`): each
field its row's deletion detached is deleted by a pass of its own, its head first, so every path
that finds a field by its head reads it as gone from the first slice, then its floor, log,
versions, standing tracks, fold cursors, id index, pages and retirement entries, the ids its queued records named,
rendered rope, and its hosted writer's admission row. Each
slice is one mutation, bounded by its meter, that schedules the next with `ctx.scheduler`; nothing
collects them from a caller. The pass never runs while a pin or a snapshot hold of the field
stands or a record of it waits in the queue: it waits, with nothing scheduled, for the event that
ends the last of them (a pin released, a hold closed, a batch placed), never for time. A revision
holds its row's values, never a field's documents, and a restore writes them over a row that
stands, which a deleted row does not, so no revision holds a deleted row's fields back, and every
revision of the row is kept ("Settlement and durability", Retention). The row's lineage
(`insertions`, `mints`) is kept, so no later row claims it.

A replica pins each field its device holds (`pins`, `component/sequenced/pins.ts`): every push
carries, for each field whose pin the deployment holds otherwise, the lowest floor among the
device's unresolved records of the field (a record's floor is its base, and a text record's the
lowest base among its writer's records pending when it was authored, which its `B` folds) and the
lowest floor a queued mutation's read of it folds (its envelope's `bases`: the lowest pin of the
field's pending records when it ran, held until the mutation is answered, whether or not those
records resolved on the device since), or the seq it holds the field at when it has none, so no
record the device may still push, offline or behind a slow push, stands below it. The pins are a table of their own that only the replica's
pushes write, and a batch reads them only below where its floor would move, so no push meets a
batch. A pin moves only up, and only by an event, never by
time: its device raises it once the feed's `kept` (the oldest seq the field keeps but for pins)
passes it, a field leaving the device releases it, and every pin of a replica that will never push
again goes with it: one a push of whose writer is answered `reclaimed` or `acked`, and one its device retired
(a cleared store), whose removal (`rows.remove`) the device sends from the store's record of the
replicas it left, kept until the deployment takes it, so a retired replica's pins never hold a
floor. A first pin shows the capability a page or feed handed the device, so a replica pins only
what was disclosed to it; a push takes up as many pins as half of what it has left holds and
answers each, in order: taken, or a first pin refused for its capability (`EMBEDDED_INVALID_ARGUMENT`
with its `CAPABILITY_CODES` refusal), which pins nothing; the device carries the rest again. The
device keeps only the pins the deployment took, in its store (`FieldPins`), so a reopened replica
raises or releases a pin of a field it no longer holds, and no pin stays behind its replica; a
replica the store takes on (a clear, a partition move) holds none of another's and pins every field
it holds. A refused first pin is held nowhere: as a refused feed read does, its device reads the
pages that disclose the field again and pins it once one discloses it under another capability. A
pin covers the branch a later `B` loads: each of the device's pending records holds it at its
floor, the lowest of its own base and the floors of the records pending when it was authored, which
its `B` places at those floors (the device's `floor`, the deployment's `Folds.resume`), so no
record a pending record's `B` folds falls below the pin. An offline replica so holds the floor where
it left it: the field keeps every version, page and log entry written past its pin until it
returns. A `B` reads its writer's own records from their rows, kept while a record its device may
still send names them, never the other writers' entries between them, and a batch places a
writer's consecutive records on one branch, replaying the log past the branch's floor once. A
branch never loads below the floor: a writer's entry standing on an older base, or a record whose
pin was released or never landed, stands on the floor's state, so a device naming its pending
records wrongly changes only its own outcome, never what the sequencer can place. A snapshot hold
(`snapshots`) pins its version's rows, and is ended by an event, never a timer: its device's
`close`, its next `open`, or a reset.

The device holds one lineage per field (`crates/storage/src/fields`): its canonical version, the
shared tree its feed builds with its replica's own unexpired overrides and marks, verified per answer
page (each op's expected ids, then the root); and its own pending records, each its resolved edits
on its base and the records before it, folded on in memory into the overlay a handler reads. A
field of every kind is stored as one checkpoint of its canonical version (its pages and tops, under
the field's generation, `paged.rs`) and the steps past it (`[FieldSteps]`, `fields/steps.rs`): each
answer page's entries as they changed the canonical version (another writer's ops by id, an own
record or Head with the placing and mint it was placed with) and the pin its expiry and purge ran
at, which an open replays on the checkpoint. A new checkpoint is written once the steps since the
last weigh as much as it wrote, so an answer page stores what its entries changed, never the pages
they dirty, and an open replays at most one checkpoint's weight. It installs a snapshot page by
page under the field's next generation and swaps it in once the root checks, carrying its pending
records over (the ones the open holds leave, the rest are authored again on the snapshot); a
snapshot's switch or a reclaim writes a checkpoint. A pending record's after-image is rendered only
when an archive asks for it, from the checkpoint its version stood on and the steps through that
version, one replay serving every record authored on it; that checkpoint's pages and steps stay
until no such record names it.

A revision restore is a write, never a reinstated history: a revision holds values, a restore
patches them over the row as the restoring mutation's record, and the field's log keeps every
entry that ever landed. Nothing a revision carries is placed as a record of its own.

A replica restored from an older copy of its store can push below its reclaimed sequence; that push
is refused as `EMBEDDED_REPLAY_RECLAIMED`, and the replica settles those records as rejected, takes
a fresh `replicaId`, and pushes the rest. Precisely (`driver/dispatch.rs` `reclaim`,
`store/fields.rs` `fields_rotate`), each record the copy holds unresolved under the old writer ends
one way, and none is lost or pushed twice:

- At or below the counter the deployment settled the replica through (`readyThrough`), a record
  is sent under the old writer until it is answered: a receipt when the copy pushed it as this store
  holds it (its true outcome, settled as any answer), and otherwise `reclaimed`, or `acked` once
  its receipt retired, both `EMBEDDED_REPLAY_RECLAIMED`: settled rejected, its write archived as a
  `rejected` revision, never sent again. The counter is marked on the replica in the store
  (`reclaimed`), so a restart before the rotation still takes it.
- Past it, a record the batch carried is answered `out-of-order` and is not settled; one the batch
  did not carry is held. Once none at or below the counter is unanswered and no record a push
  answered awaits its entries (only the writer that pushed it takes them as its own), the store
  takes a fresh replica in one transaction (`Replica::rotate`): a fresh id under the root it keeps
  (`ReplicaRecord`), the writer that id derives, and every unresolved record moved to it, its clocks
  kept, each id it minted renamed to the fresh writer's in the record and in its fields' pending
  state, and held for the next batch. The device keeps counting its records where it was; the wire
  counts the fresh writer's from 0 (`Replica.base`, the counter of its first record, which a push,
  a snapshot's `pending` and `held`, and a feed's entries of the writer are translated by). A
  moved record whose renamed ids resolve otherwise on its `B` on the deployment settles Head: the
  deployment's run of its handler stands and its after-image is archived.
- The fresh writer takes the old one's frame, and no run moves. A field's reclaims are a map from
  each retired writer to the writer holding its frame now (`Aliases`, `sequence/v2/aliases.ts`,
  `crates/sequence/src/v2/aliases.rs`), resolved as each pair is added, so a chain of reclaims is
  one lookup; every own-run test reads a run's author through it, and a version's tops carry it, so
  the head, every version and snapshot, and the device's canonical version hold the same. The
  retired writer's overrides and marks become the fresh writer's. The device adds its pair in the
  rotation's transaction; the deployment adds it to the head at the first batch placing a record
  of the fresh writer, and to every `B` of it, from the writers its root pushed as before
  (`ancestry`, filed by each writer's first admitted push). A reclaim costs its overrides, marks and
  pairs, never the order.
- The replica it left is retired: the rows lane opens every page again under the fresh one and asks
  the deployment to remove the old one's pages, holders and pins (`rows.remove`, which the
  deployment also starts at the answer). The store holds no pin of the fresh replica (`FieldPins`
  cleared), so the push lane pins every field it holds again.

Until the answer, the device cannot tell its own record from the copy's under the same writer and
counter, so a feed page holding an entry of the replica's writer for a record its push has not
answered waits unread (`Fed::Wait`), and a snapshot whose `pending` would name one is not opened,
until the push answers it; the push lane sends meanwhile, whatever records await their entries.
Two live copies of one store each rotate on their first reclaimed answer.

### Identities

`runnerId` routes a transient local browser or process. `replicaId` is a durable internal delivery
identity, one a partition, which a reclaim replaces. A `writer` authors records: a replica's is
derived from its `replicaId` (`Writer::replica`) and numbers every record of the replica, across its
fields, with its one counter; the deployment's are a field's hosted writer and a record's Head
writer. `mutationId` names one mutation from its commit to its receipt. `convexClientHeader` is
only the `Convex-Client` header value. Applications never create, persist, or authorize with any of
them.

### Contracts

A contract identity guards one boundary between things built or deployed apart. `scripts/generate.ts`
derives every identity from what a compiler, the encoder, or the declaration (`packages/embedded/src/contract/declaration.ts`, evaluated by Node) says, never from source text:
comments, formatting and body-only refactors never rotate one, and an edit to a signature or a
declaration cannot fail to. There is no hand-kept version number to forget.

| Contract  | Guards                                                                  | Digest of                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| --------- | ----------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `wire`    | a device's artifact against a deployment (`EMBEDDED_PROTOCOL_MISMATCH`) | `WIRE_DECLARATION`'s transport surface (with the digest of each endpoint's exported validators, `scripts/contract/validators.ts`), `LIMITS_DECLARATION` and `DIGEST_DECLARATION`; the sha256 of the records and entries the Rust codec writes for its fixed histories (`crates/sequence/examples/frames.rs`, run at derivation time); rustdoc JSON of the `sequence` crate's record, entry and answer items and the `remote` crate's push, pull, page and upload shapes; the declarations `tsc` emits for the TypeScript codec (`src/sequence/op.ts`) |
| `storage` | the package's JavaScript against its native or WASM artifact            | rustdoc JSON of `binding`, `node`, `storage` and `value` (public item paths and signatures), the declarations `tsc` emits for the binding's boundary (`src/storage/call.ts`, `native.ts`, `artifact.ts`, `src/browser/store.ts`), and `BINDING_DECLARATION`, `PUSH_DECLARATION`, `LIMITS_DECLARATION` and `DIGEST_DECLARATION`                                                                                                                                                                                                                        |
| `mobile`  | the Expo JavaScript against the mobile library                          | rustdoc JSON of `mobile` (private items too: the crate is the bridge), the Expo side's emitted declarations (`src/expo/runtime.ts`, `store.ts`), and the declarations `storage` digests                                                                                                                                                                                                                                                                                                                                                               |
| `browser` | tabs and workers of different bundles coordinating one store            | the emitted declarations of the coordinator protocol's boundary (`src/browser/coordinator/protocol.ts`, `src/browser/protocol.ts`, `identity.ts`): its frames and its `Channel` layout                                                                                                                                                                                                                                                                                                                                                                |

The rustdoc projection drops docs, spans, source order and rustdoc's numeric ids and names every
type by its canonical path. Declarations are emitted with comments removed, and a side's boundary is only what its roots export and those declarations name, transitively (`scripts/contract/reach.ts`): tsc emits every module a root imports, a body's imports too, and a module the boundary never names moves no identity. A generated identity that appears
in its own surface (a public constant, a literal type) is masked, so the derivation is a fixed
point. Every bound both languages enforce (Convex's document and transaction limits, the sequenced
protocol's) is declared once, in `LIMITS_DECLARATION` (`src/contract/limits.ts`), which the `wire`
and `storage` identities digest, and generated as `LIMITS` (`src/lib/limits.ts`) and
`value::Limits` (`crates/value/src/limits.rs`); neither language declares a copy. Every hash
is `H(domain, framed parts)` under a domain declared once, in `DIGEST_DECLARATION`
(`src/contract/digest.ts`), which the `wire` and `storage` identities digest, and generated as
`Domain` and `Keyed` in both languages (`src/lib/domain.ts`, `crates/value/src/domain.rs`); a domain's constructor is private to its generated module, so no derivation can
name an unregistered one. Each language has one `Hasher` (`src/lib/digest.ts`,
`crates/value/src/digest.rs`): SHA-256 with `u32` big-endian length framing, HMAC-SHA256 for a
keyed domain, and one `Hex`.
`scripts/generate.ts` derives each domain's digest over fixed parts (`crates/value/src/digests.txt`)
and fails unless both languages' `Hasher` reproduce it. The generated call table (`crates/binding/src/call.rs`, `src/storage/call.ts`) holds both sides of
every transport, the mobile bridge's included, to `BINDING_DECLARATION`'s operations. A store's physical layout is not a contract: the store derives its layout identity at
runtime from the DDL it creates and the bytes its record codecs write (`StoreContract`): a
record of every kind, and of every enum variant, optional branch and bootstrap state a codec
writes differently, is written from fixed values by the product's own writers
(`storage::Samples`, `crates/storage/src/store/records.rs`; each enum's samples a chain through a
match over its variants, each bootstrap state key's values an enum, so a new one does not compile
unsampled). `scripts/generate.ts` writes their bytes to `crates/storage/src/keyspace/records.txt`, which
`PINNED` digests at compile time, so a codec change moves the identity at the next generate and
`node scripts/generate.ts --check` refuses a stale file. It refuses a store written under
another as `incompatible`: `EMBEDDED_STORE_INCOMPATIBLE`, with the store preserved until the application resets
it. Writes the old store never sent cannot be offered across a layout change.

Do not add compatibility aliases, numeric identity forms, hand-maintained protocol versions, or
translation paths for retired layouts; an incompatible artifact or store is rebuilt.

## Shape

One design system holds in TypeScript and Rust. Data is a record; behaviour is a class. A shape
that only carries values is an `interface` (Rust: a `struct` with derives) and stays a frozen plain
object; anything with methods or state is a `class` (Rust: `impl` blocks). No method bags returned
from functions.

Construction is `new`; the only factory is `static open(...)`, for construction that does I/O
(Rust: `Type::new`, `Type::open`). There are no `createX`, `buildX`, `bindX`, or `makeX` functions.
`create` is reserved for persisted entities (`rows.create`, `revisions.create`).

Nouns are fields; `noun.noun.verb` is composition: `client.connection.subscribe`,
`store.remote.pending.read`. Rust composes through borrowing views — `store.remote().pending()
.read()` — and the transaction is a receiver: a view reaches the store only through its lock, a
`Txn`, whose keyspace is handed to a closure (`driver.keys(&mut |keys| ..)`), so what needs the
lock cannot be called without it; there are no `_unlocked` suffixes.

Ports are interfaces; adapters are classes that `implements` them (Rust: `trait` and `impl for`).
`StoreBinding` is one port with one adapter, `NativeStore`, composed over `NativeBinding`: the flat
receiver table every artifact exports and the mobile bridge reaches as `invoke(path, args)` on
that same typed table, never as a hand-maintained command table per transport. What the table
answers typed is consumed typed; the binding contract pins the declarations to the Rust behind them.

Builders are the one higher-order function: a method on a receiver that takes a definition and
returns a registered thing to export — `replicated.query(def)`, `replicated.mutation(def)`. A
builder keeps no state and is never a free `buildX`.

A long-lived process is an explicit state machine: a class with a `state` union and transition
methods (Rust: an `enum` and `impl`), never a closure holding locals. A check on untrusted input
is a decoder, `ReplicaId.decode(input)` (Rust: `Id::decode`), returning the value or
`undefined`; there is no `is*`, `normalize*`, `to*`, or `from*`. One observable primitive,
`Signal<T>` with `get`, `subscribe`, `write`, serves every observed value.

Lifecycle is `open` and `close`; a class holding a resource implements `Symbol.asyncDispose`
(Rust: `Drop`). There is no module-level state and no side table: what belongs to a value is a
field on it. Each component function module exports `experimental_reuseContext`, so Convex keeps
its evaluated context for the next call it serves and a warm call evaluates no module; that is
sound only because no module keeps state. One composition root, `new ConvexEmbeddedClient(options)`, builds the tree;
collaborators arrive through constructors. A file holds one receiver (Rust: one `impl` block per
receiver per file). A package entrypoint (`src/*.ts`) is an exit, never a module another source
file imports.

Types are the boundary: no `any`, non-null `!`, or value `as` in TypeScript. In Rust, borrow
rather than `.clone()`, return errors rather than `unwrap`/`expect`, and never waive a clippy lint
without a `reason`. Read time only through `lib/time.ts` (TypeScript) or the storage clock (Rust).

No path is quadratic. Every read, write, sync, fold, admission and recovery path costs work
bounded by what it touches or returns times a logarithmic factor, never by the product of two
sizes (history × marks, table × lookups, keys × pages), including the distinct writers per field
as well as the history. A quadratic path found in existing code is a bug, never a slow path to
live with.

Each behaviour has one implementation. Placing records is the sequencer's (`Place` for a text,
`Composite` for any other kind, in the batch that places them); the device applies canonical entries and snapshots and compiles
nothing for any other writer. The engine has two ports and no third, `crates/sequence` on the
device and `src/sequence` on the deployment, held to one output line for line by `bench/run.ts
--race merge` (the v2 engine over every trace and generated history, and model A and the v2 field
over every kind's).
A second implementation standing beside the product one as a "reference" or "oracle" is dead
code, and dead code is deleted.

Where the specification is Convex's own algorithm, the device runs that algorithm as Convex does,
as Search runs Convex's ranking. `.filter` is the expression convex-js serializes
(`server/impl/filter_builder_impl.ts`) evaluated as convex-backend's `Expression::eval` evaluates
it (`crates/common/src/query.rs` at `35d505238218a365d24b381a12c4410cc0716943`): its operations,
its index value order and its refusals, word for word. It has two hosts and no third:

- On the device, the store, in Rust (`crates/storage/src/query/expression.rs`): its query
  executor's index reads, and the rows of a search and of a virtual system table, which the
  runtime hands it.
- On the deployment, TypeScript (`src/server/expression.ts`), for the rows it rebuilds a page
  from.

A generative parity harness holds the two equal. Neither side evaluates a filter anywhere else.

## Size

Every shipped artifact should be as small as it can be, and speed is never bought with size without
a measurement (brotli bytes beside the bench). One Rust source builds four artifacts: the
browser WASM, the Node addon, and the iOS and Android libraries. The browser WASM is the one users
download, so it sets the bar.

How Rust turns source into bytes decides the size; this is advice for writing it:

- The build. `[profile.release-wasm]` links the whole program at once (`lto = "fat"`) and
  optimizes for size (`opt-level = "z"`), except the crates every read and write runs through,
  `lsm`, `storage`, `value`, `binding` and `sha2`, which its package overrides build for speed
  (`opt-level = 3`). That is speed bought with measured size: fat LTO keeps each function's own
  optimization level in the merged module, so those crates run as a whole-module `opt-level = 3`
  build does (Chromium at 100,000 rows, warm medians: load −22%, hydrate −22%, list −21%, write
  −21%, text −18%, filter −15%) for about half its size cost (+19% brotli, against +34%), while `std`,
  `sequence`, `remote` and the root stay small. `[profile.release-native]` is `release` (every crate at
  `opt-level = 3`) with fat LTO for the Node addon and the mobile libraries. `scripts/build.ts wasm` also
  rebuilds `std` size-optimized (`build-std`, `optimize_for_size`), compiles every crate, `std`
  included, with the `simd128` target feature (LLVM lowers `memcpy` and `memset` to `v128`
  loads and stores, which made the module 2% smaller in brotli at no cost in speed; Safari 16.4
  added WASM SIMD in the release that made OPFS sync access handles synchronous, and Chrome and
  Firefox had it before their sync handles), and runs `wasm-opt -Oz --enable-simd`, leaving
  one-caller inlining to LLVM.
  A shipped artifact builds through `cargo rustc --lib --crate-type cdylib` (`staticlib` for iOS),
  never `cargo build`: beside the `rlib` crate type, cargo silently
  drops the profile's LTO. `scripts/build.ts` reads every rustc invocation back from cargo's `-v` log
  and fails unless the root got the profile's opt-level, LTO, codegen-units, panic and strip, each
  package override its own opt-level (and for wasm, `build-std` with `optimize_for_size`, and
  `simd128` on the root and `core`), and fails if `wasm-opt` left the module unchanged. Those
  settings shape each function but cannot merge copies or split a large one, so the code's shape
  decides what is left.
- Monomorphization. A generic function is compiled once per distinct type argument, and a closure
  is its own type, so a method taking `F: FnOnce` is copied at every call site. A generic function
  is a thin shell that converts its arguments and calls one non-generic body. Closures reach that
  body as `&mut dyn FnMut` or `&dyn Fn`. `dyn` is the default off a hot path; a hot path stays
  generic only where the bench shows it pays. This keeps the receiver shapes above, such as
  `driver.keys(&mut |keys| ..)`, at one compiled body.
- Async. An `async fn` compiles to one state machine that holds every local live across an
  `.await`, and an awaited `async fn` is inlined into its caller's machine. An async function only
  awaits: its logic lives in synchronous helpers, and a nested future at a lane boundary is boxed.
- Serialization. `#[derive(Serialize, Deserialize)]` generates a visitor per type, and
  `serde_json` pulls in a generic parser. Shipped paths encode with the generated binary codec.
  JSON is written and read only at the Convex sync edge, by a decoder sized to its messages.
- Errors and panics. One concrete error type per crate; no `anyhow` in shipped code. Error
  construction is `#[cold]` and `#[inline(never)]`, so failure paths stay out of the fast path.
  Formatting (`format!`, `Debug`) never runs on a success path.
- Dependencies. A crate earns its bytes. The host already provides sockets, HTTP, TLS, timers and
  randomness, so no runtime, TLS stack or HTTP client ships where the host provides one.

A device's JavaScript is held to the same bar: its store worker parses every byte it bundles
before the store opens. A device's build of the application reads the package's `server` entry
as `internal/device` (`src/server/device`; the bundler's plugin and the Metro resolver map it):
the replicated builders and revision helpers, registered as the application defined them, and
never the deployment's run of a record or a page, nor its `pull`, `push` and `page` endpoints,
which no device calls (`Registrar`, `src/server/replicated.ts`).

Size is not gated: no gate or landing fails on bytes, and no lane is sent back to shrink.
Optimization is deliberate work, never a limit a change must pass.

<!-- convex-ai-start -->

This project uses [Convex](https://convex.dev) as its backend.

When working on Convex code, **always read
`demos/notes/convex/_generated/ai/guidelines.md` first** for important guidelines on
how to correctly use Convex APIs and patterns. The file contains rules that
override what you may have learned about Convex from training data.

Convex agent skills for common tasks can be installed by running
`npx convex ai-files install`.

<!-- convex-ai-end -->
