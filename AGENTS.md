# Code comments

Do not write narration comments. A comment that restates the next line or explains a diff is
noise. Write one only for a non-obvious constraint, invariant, reason for an unusual approach, or
reference to the relevant specification. Match the surrounding comment density.

--- project-doc ---

- don't run a long-lived dev server; `vp exec convex dev --once` (codegen + push, then exit) is fine
- we use vp and pnpm for TypeScript, cargo for Rust, and uv (`uv run tool`) for everything that drives them
- temporary artifacts — hand-off docs, notes, design write-ups, patches, logs — never go in the repo
  tree. Write them to a `.rifts/` directory or `/tmp`. Only tracked project documentation belongs in
  the repository.
- after changing package source, run `uv run tool bindings`: it regenerates contracts and the
  component API, rebuilds, and touches the component config so a running `convex dev` rebundles. `convex dev` resolves the component through `dist/`
  and does not rebundle when `dist` changes.

## Tooling

Mechanical work goes through a tool, never by hand or by an agent: a tool is faster, cheaper, and
repeatable. Reach for the row below before writing a script or editing generated output.

| Job                                                         | Tool                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | Command                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| ----------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Orchestration (everything that drives the other toolchains) | uv + Python (`tools/`, the `tool` command; ruff, ty)                                                                                                                                                                                                                                                                                                                                                                                                                                                         | `uv run tool --help` lists every command; each row below names its own. Rust owns the crates, TypeScript owns `packages/embedded/src`, its tests, the demos and the Convex functions, and `tool` owns what manages them: a script that drives cargo, copies artifacts, or runs lanes is a `tool` command, never a new TypeScript or shell script. `uv run ruff format tools && uv run ruff check tools && uv run ty check tools` keeps it clean                                                                                                                                                                                                                                                          |
| Version control, isolated work, integration                 | jj, primary (colocated; the repo is a jj workspace)                                                                                                                                                                                                                                                                                                                                                                                                                                                          | `jj status`, `jj diff`, `jj log`; see "jj workflow" below. `uv run tool integrate <message> <tip>...` merges lane tips onto `@` and regenerates every generated-file conflict; `uv run tool resolve <base> <top>` resolves a rebased stack bottom-up the same way and stops at the first hand-written conflict                                                                                                                                                                                                                                                                                                                                                                                           |
| Isolated checkout                                           | rift (copies `.git`/`.jj`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | `rift create --name <name>` from a clean snapshot; `rift remove <path>`; `rift gc`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| Lane workspace                                              | `tool lane` over jj                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | `uv run tool lane new <name> [--base <rev>]` adds a jj workspace at `~/dev/.rifts/convex-embedded/w-<name>` (or `$CONVEX_EMBEDDED_LANES`), copies every `.env.local`, runs `pnpm install --offline`, and names its change `rift: <name>`                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| Definition of done for a lane                               | `tool verify`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | `uv run tool verify` runs the contract check, `vp check`, the Rust tests the change affects, and cargo-mutants over the change, and writes one report; a lane is done when it passes                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Setup                                                       | `tool setup`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | `uv run tool setup` writes `.env.local`, installs the Playwright browsers and records the deployment URL; `--mobile` reports the iOS and Android toolchain                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Format                                                      | oxfmt via vp; rustfmt; ruff                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | `vp fmt`; `cargo fmt`; `uv run ruff format tools`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Lint and type check                                         | vp (oxlint + tsgolint); TypeScript 7 (`tsc` is the Go compiler; there is no TypeScript 6); clippy; fallow                                                                                                                                                                                                                                                                                                                                                                                                    | `vp check`; `cargo clippy -p <crate> --tests`; `uv run tool check` runs every static gate (contracts, rustfmt, `vp check`, dead code, clippy), or name some: `uv run tool check dead clippy`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Shape rules                                                 | ast-grep (`sgconfig.yml`, `.ast-grep/rules/`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                | `vp run shape` fails on an exported object literal with methods (`no-namespace-object`); `ast-grep run --rewrite` for mechanical rewrites                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| TS tests                                                    | vitest via vp, run by `tool test`                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | `uv run tool test <lane>`: a vitest project (`unit`, `demo-unit`, `storage`, `runtime`, `server`, `surface`, `cost`, `remote`, `demo`, `soak`, `gauntlet`, `wal-fence`), `browser`, `bun`, `smoke`, `stress`, or `mobile <ios\|android>`; no lane runs the default ones. A lane fails when its JSON report is missing or shows a failure, a skip, or no test at all; its counts come from that report, never from a hand-kept number                                                                                                                                                                                                                                                                     |
| Rust tests                                                  | cargo-nextest (`.config/nextest.toml`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | `uv run tool rust affected` runs only the crates the working-copy change (`jj diff`) touches and their dependents; `uv run tool rust` for the workspace; `uv run tool rust release` for the release-profile cost gates; `uv run tool rust hygiene` fails a run that leaves TMPDIR entries; `cargo nextest run --no-fail-fast -p <crate>` for one crate. Timing and cost gates run alone by config, so do not retry or serialize them by hand; never plain `cargo test` for suites (it stops at the first failing binary). Tests build on the optimized dev profile in `Cargo.toml` (about 5x faster runs); a test that fails only there is a race or a cost bug it exposed, never a reason to deoptimize |
| Full validation                                             | `tool validate`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | `uv run tool validate [name]` runs the suite step by step (install, bindings, gates, native, wasm, deploy, Rust, every lane, browser, smoke), logs each step and writes `report.json` and `summary.txt` from nextest JUnit and vitest JSON; `--no-deploy`, `--skip <step>...`, `--only <step>...`. Only the integration workspace runs the deploy step                                                                                                                                                                                                                                                                                                                                                   |
| Test strength                                               | cargo-mutants                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | `uv run tool mutants` scores the working-copy change (written to `target/change.diff`, which `tool rust affected` reads too); `uv run tool mutants --file <file>` a module. Tests are assumed green (`tool verify` runs them first), so the baseline is skipped and the timeout fixed at 120 s; up to `cores/3` mutants run in place, more across `cores/3` tree copies; each mutant is judged by its own crate's tests, and survivors again by merge and storage together. Every missed mutant gets a law-derived test or a documented exclusion                                                                                                                                                        |
| Generated code (contracts, component API, bindings)         | `tool bindings`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | one step regenerates the contracts, runs Convex component codegen, and rebuilds `dist` through the cached `build:ts` task. Run it after any change to package source; never hand-edit `_generated/`, `src/contract/generated.ts`, or other generated files. `node packages/embedded/scripts/contract.ts --check` (or `uv run tool check contract`) verifies                                                                                                                                                                                                                                                                                                                                              |
| Native / wasm / mobile artifact                             | `tool build` over cargo, napi and wasm-opt                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 uv run tool build native` locally (`--features testkit` for the equivalence hooks); `uv run tool build wasm` for the browser build (`--testkit` for the memory gates); `uv run tool build mobile <ios\|android\|verify>`; `uv run tool build all` is what `npm pack` ships. Cargo's incremental build is the cache; never delete `dist/` to force one. Never change `[profile.release]`: it is the shipped profile                                                                                                                                                                                                                                               |
| Hosted deploy (root / test fixture)                         | Convex CLI, run outside the sandbox                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | `vp exec convex dev --once` from the repo root, and from `packages/embedded/tests/fixture` for the remote lane                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Demos                                                       | `tool demo`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  | `uv run tool demo <dev\|build\|preview\|upload\|deploy>` for the browser demo, `uv run tool demo <dev\|ios\|android> expo` for Expo, `uv run tool demo convex` for `convex dev` after a package build                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Benchmarks                                                  | `tool bench`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | `uv run tool bench [run\|causal\|size\|fold-cost\|merge]`; flags go to the suite (`uv run tool bench run --smoke --layer memory`, `uv run tool bench causal --rounds 1`, `uv run tool bench size --compare <report.json>`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Compile cache                                               | sccache via `~/.cargo/sccache-rift`                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | automatic: the wrapper strips the checkout path from cache keys, so a crate built in one rift is a hit in every other. Keep `CARGO_TARGET_DIR` unset or inside the checkout                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Snapshot pins (Rust)                                        | insta                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        | `cargo insta test -p <crate>` then `cargo insta review` (or `cargo insta accept` after reading the diff); never edit a `.snap` or an expected digest by hand                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Frame fixtures (`protocol/merge`)                           | merge corpus generators                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | `MERGE_CORPUS_WRITE=1 cargo nextest run -p merge -E 'binary(codec_corpus) \| binary(semantic_corpus) \| binary(observation)'`; a recorded frame is generated from its case's `frame`/`prelude` source, a bundle from its `bundle` members (its fingerprint and member expectations derived from the generated bytes), and a workload member from its `prelude` recipe part, so a wire or corpus change reruns the generators and never edits or hand-merges a frame                                                                                                                                                                                                                                      |
| Fuzzing (codec and admission)                               | cargo-fuzz (`fuzz/`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | `uv run tool fuzz [decode_group\|update_decode\|admission\|checkpoint_page\|cross_index\|device_restore\|all] [seconds]`; seeds come from `protocol/merge`. A crash is a finding: fix it and add the input as a protocol case                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Unused dependencies                                         | cargo-machete                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                | `cargo machete`; remove what it reports once the build and tests pass                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Task caching                                                | Vite Task (`vp run`), not just/turbo/nx                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | only the TypeScript build is a task (`build:ts` in `packages/embedded/vite.config.ts`); cargo's incremental build caches the Rust artifacts. `vp run --last-details` explains a miss; `vp cache clean` resets                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Cost gates                                                  | work counters and allocation counts                                                                                                                                                                                                                                                                                                                                                                                                                                                                          | assert on counted work, not wall time; wall-time gates flake under load                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| Memory gates                                                | `testkit::Heap` (`crates/testkit`), the one counting allocator: bytes, blocks, live and peak per thread and per process. Chosen over `dhat`, whose testing mode is one process-global profiler that backtraces every allocation, so parallel tests cannot each measure their own thread. Memory lints in `[workspace.lints.clippy]`. Leak gates in `crates/storage/tests/memory.rs` (a reopened store, a repeated checkpoint) and in the browser on the `--testkit` WASM artifact, which exports `Heap.read` | `#[global_allocator] static HEAP: Heap = Heap::new();` then `HEAP.measure(\|\| ..)` in a Rust gate; `cargo clippy --workspace --all-targets --all-features`; `uv run tool build wasm --testkit` then `vp test run --config tests/vite.config.ts --project browser tests/browser/memory.ts` from `packages/embedded` (a store reopened in one instance and a watch opened and stopped must return live heap bytes to their baseline)                                                                                                                                                                                                                                                                      |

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
- Finish in the rift: `uv run tool verify` passes, then `jj describe -m "<what changed>"` and `jj bookmark set rift/<name> -r @`.
- Integrate from the main checkout: `jj git remote add <name> <rift path>` once, then
  `jj git fetch --remote <name> --branch 'rift/*'` and `jj new @ 'rift/<name>@<name>'` to merge (or
  `jj rebase -r 'rift/<name>@<name>' -d @`). jj merges three-way against the real common ancestor
  and records conflicts in the commit; resolve with `jj resolve`. Drop the remote after
  (`jj git remote remove <name>`).
- Inspect with `jj log`, `jj diff -r <change>`, `jj evolog`; undo any step with `jj op undo`.
- Parallel lanes are jj workspaces of the one repo: `jj workspace add --name <lane> <path> -r <base>`,
  then copy the untracked `.env.local` files and `pnpm install --offline`. A workspace whose change
  others build on keeps a fresh empty change on top (`jj new`) before running anything that rewrites
  tracked files (`uv run tool bindings`, `convex dev --once`), so the rewrite never amends a shared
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
  `field.operation.get`). Shared runtime state is built once (`Core`) and handed to receivers
  whole, never as a bag of callbacks.
- Derivable state is a getter on the object that owns it (`change.empty`); there are no `is*`
  functions.
- A decoder takes untrusted input and returns the typed value or `undefined`; a wire decoder
  throws a typed refusal instead. It is `X.decode` when `X` is a class (`PageCursor.decode`,
  `Update.decode`), and `decodeX` when `X` is a record or union (`decodeCapability`,
  `decodeRequirement`).

### Fields

`merge` is the subsystem that replicates one collaborative field. A field has one typed root and
container kinds `cell`, `count`, `set`, `map`, `sequence`, `text`, and `tree`. A `group` is one
actor-authored atomic unit; an `operation` belongs to one group. A `position` is a stable causal
gap, never a mutable index. An `epoch` is a restorable field generation.

Authoring verbs: `assign` (cell, map, text-mark), `add` (count, set), `insert` (sequence, text,
tree), `move` (a new ordered placement, keeping identity), `retract` (causal absence). `capture`,
`locate`, and `subscribe` are local and never author. Text indexes count Unicode scalar values.
Every growing read takes `paginationOpts` with a safe-integer `numItems` from 1 to 64 and an opaque
cursor. `bigint` carries exact counts and ordered indexes.

`field.author` builds one synchronous typed plan and resolves `{ id, result }` once the group is
authored; plan symbols, identities, and updates never escape as raw inputs. A `Transaction` spans
fields and rows: `transaction.stage(field, plan)` authors one group per field without applying it,
and `transaction.commit(mutation, args)` runs one application mutation that forwards every staged
update beside its row writes, so they commit, settle, and roll back as one. A refused or abandoned
transaction spends no actor counter.

Authorization is ordinary code in the application's query and mutation handlers. A client opens a
field with `client.doc({ query, mutation, args })` (`text`, `count`, and `set` alike): the query
checks access and returns the field's capability; the mutation checks access again and forwards
the whole update with `ctx.db.field.merge`, which takes no root kind and no import or recovery
path. The component's admission is the one judge of what an update contains; the hosted mutation
alone holds the application schema, so a set member outside the declared member validator is
refused there as `memberSchemaMismatch`, and the device store refuses it the same way.

A hosted job authors through `ctx.db.field.author(table, id, field, { action, intent })` in a
mutation no device carried (an internal or scheduled mutation, a cron, or an action through
`ctx.runMutation`), with the intent a device would carry (`splice`, count `add`, set `add` or
`delete`). It resolves `{ id, applied }`. A replayed device mutation and the device runtime refuse
it with `EMBEDDED_UNSUPPORTED`.

| Law         | Guarantee                                                                                                                                                            |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Identity    | A job authors as its field epoch's hosted writer; it cannot name, and no device can claim, that actor (`actorMismatch`).                                             |
| Idempotency | One `action` applies at most one group; a retry answers it with `applied: false`; another intent under it is `EMBEDDED_MUTATION_ID_REUSE`.                           |
| Atomicity   | The group and the mutation's row writes commit or roll back together.                                                                                                |
| Counter     | A refused or rolled-back authoring spends no counter.                                                                                                                |
| Concurrency | Two jobs authoring one field serialize under OCC; a group derived from a stale snapshot is refused `duplicateIdentity` at placement, never forks the writer's chain. |
| Convergence | A job's group merges with concurrent device groups exactly as a device's would.                                                                                      |

### Conflicts

A `contribution` is one retained assignment to a slot (a cell, or one map key). `operation.list`
pages a slot's contributions in the default projection's priority order, each with its own
`disposition`: `current` (rendered), `concurrent` (no live contribution's author saw it, and the
projection prefers another), `replaced` (a live contribution's author saw it), or `retracted`.
`operation.list({ maximal: true })` pages the slot's conflict: its `current` and `concurrent`
contributions. `field.operation.get` answers one operation token, and
`field.operation.replacement.list` pages the contributions that directly replaced it. Every page
carries a sealed `basis` naming the slot's maximal contributions and a `total`; a page is complete
when it holds `total` entries. A resolution is an `assign` naming the `basis` it read; authoring
refuses it unless the slot's maximal set is still that basis, and a contribution arriving later
stays maximal beside it. A contribution's provenance is its `groupId`, never an actor or replica,
and a rejected group's contributions leave every listing. A placement slot is one element or node,
listed by `operation.list({ id })`; a tree placement the cycle law refused, a move of an element or
node no insert introduces, and a sequence placement whose anchor left the field are `discarded`
(a discarded placement no live placement saw stays maximal). A text-mark slot is one scalar and one
key, listed by `operation.list({ scalarId, key })`: every mark naming the scalar or covering it
unseen, derived per scalar from the mark index and never stored; its dispositions are decided per
scalar and never `retracted`. A mark basis seals the key and its maximal marks, so one basis holds
across a run with the same conflict, and `assign({ basis })` on marks is refused unless every scalar
it names still has that maximal set. Conflict facts never change the projection's priority.

`field.inert.list` pages the operations a field holds but cannot render, each with its
`InertReason`. Inertness is not a settlement and never blocks fold, read, or recovery.

### Identity and lifecycle laws

Causal identities and container references are opaque, copy-owned, and scoped to one field and
epoch, checked at runtime as well as by brand; one from another field, epoch, container, or kind
rejects.

- Ownership: a dynamic container is created and published exactly once, in its creating group and
  field; otherwise it is refused at authoring and on ingest (`ownerNotUnique`,
  `referenceKindMismatch`).
- Retirement: a container whose publishing slot is replaced or retracted goes dormant. An edit its
  author saw replaced is refused; a concurrent one is inert (`targetNotLive`) and renders again if
  its owner is republished.
- Dangling: an operation whose target was retracted is inert (`structuralIdentityNotLive`,
  `unknownReference`); a retracted element still anchors its neighbours.
- Identity: concurrent moves converge on one winner; a tree cycle is broken as `treeCycle`.
- Epoch: a restore re-keys content into a new epoch; a token or group from another epoch rejects
  (`foreignEpoch`), and a device behind installs the new checkpoint and settles as
  `EMBEDDED_REBASE`.
- Lineage: a field's lineage key is the provisional key of the insertion that created its row
  offline, else its final key. Every pull discloses it, and a replica scopes every token it mints
  to it. A token minted under a superseded key is `scopeMismatch`; there are no aliases. A field
  no pull has disclosed is `EMBEDDED_LINEAGE_PENDING`.
- Field scope: a group belongs to one field and epoch, and an actor writes one field at one epoch.
  A token from another field is `scopeMismatch`, a forged one `unknownIdentity` or `unknownGroup`,
  and every ingest path refuses a group authored for another field as `foreignField`.
- Row deletion: deleting a row detaches its fields; their history is kept for the revisions that
  can restore the row, nothing renders or pulls it, and a group that reaches it is `targetNotLive`.
  Values in other rows that name it are application data and never cascade.
- Bounds: a field's projection holds at most 1024 fields per object, 8192 items per array, and
  1 MiB of JSON; an update that would cross one is `limitExceeded` and lands nothing.

### Settlement and durability

A settlement keeps three decisions apart: applied (a durable append); `EMBEDDED_INADMISSIBLE` with
its `refusal` (the field refused the append, in the one refusal vocabulary both languages share);
and `EMBEDDED_REJECTED` (the application's own decision). A rejected group is a `settled` event with
`outcome: "rejected"` on the `remote.tick` span, and moves its field's writer to a fresh actor. A
write's `Disposition` is its durable lifecycle: `absent`, `failed`, `queued`, `committed`, or
`rejected` with its `Rejection` code, which a same-id retry answers.
`docs/content/features/guarantees/+page.md` is the normative matrix.

`flush` fences local durability only. `close` is idempotent and terminal; a store's close fences
every deferred commit and runs its shutdown checkpoint, and rejects rather than drops a failure. A
failed durable sync ends the store instance: that call answers `EMBEDDED_COMMIT_INDETERMINATE`,
every later call answers `EMBEDDED_STORE_ENDED`, and the owner reopens the same path.

Field status (lifecycle, draft work, current error) is separate from connection status, one cell
read by `connection.get` and observed by `connection.subscribe`. Diagnostics are spans published to
`trace.subscribe` when they open and close; connection state is never derived from one. A listener
observes a committed transition and cannot change it by throwing.

### Retention and recovery

A field's current epoch — every effect and group row, and its latest checkpoint — is never
collected. A superseded checkpoint and every row of an earlier epoch are collectable, except while
a retained revision needs them. A `hold` names a field epoch or checkpoint for a `reason`
(`restore`, `export`, `read`) until its `expiresAt`. `protocol.collect(fieldId, limit)` and
`protocol.orphans(cursor, limit)` each delete a bounded, resumable slice and never touch what an
unexpired hold names; collection is scheduled by the component, never left to a caller. A reader
whose checkpoint was collected is answered `stale`.

`store.recovery().inventory().list` pages every merge field with its settlement counts and one
`FieldDisposition` (`unheld`, `rejected`, `stranded`, `expired`, `pending`, `settled`). `rejected`
and `stranded` drafts are terminal and retained; `expired` ones are pushed again as fresh requests.
A store whose contract names another layout is `incompatible` and is left untouched.
`store.recovery().cut().read(at)` takes a `FieldCut`: a field's history in canonical order with a
`digest`, byte-identical across replicas that hold the same history; `cut().restore(at, cut)`
reinstates only that field, through the ordinary restore commit.

A replica restored from an older copy of its store can push below its reclaimed sequence; that push
is refused as `EMBEDDED_REPLAY_RECLAIMED`, and the replica settles those envelopes as rejected, takes
a fresh `replicaId`, and pushes the rest.

### Identities

`runnerId` routes a transient local browser or process. `replicaId` is a durable internal delivery
identity. `actorId` is a field epoch's writer and owns its group counter. `convexClientHeader` is
only the `Convex-Client` header value. Applications never create, persist, or authorize with any of
them.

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
`store.merge.manifest.read`. Rust composes through borrowing views — `store.merge().manifest()
.read(&at)` — and the transaction is a receiver, `store.transaction(|txn| txn.merge()...)`, so
what needs the lock cannot be called without it; there are no `_unlocked` suffixes.

Ports are interfaces; adapters are classes that `implements` them (Rust: `trait` and `impl for`).
`StoreBinding` is one port with one adapter, `NativeStore`, composed over `NativeBinding`: the flat
receiver table every artifact exports and the mobile bridge reaches as `invoke(path, args)` on
that same typed table, never as a hand-maintained command table per transport. What the table
answers typed is consumed typed; the binding contract pins the declarations to the Rust behind them.

Builders are the one higher-order function: a method on a receiver that takes a definition and
returns a registered thing to export — `replicated.query(def)`, `replicated.mutation(def)`,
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
