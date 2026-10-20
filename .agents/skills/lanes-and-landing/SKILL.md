---
name: lanes-and-landing
description: How work moves through Convex Embedded's jj repository -- starting a lane as a jj workspace under ~/dev/.rifts/convex-embedded, finishing it (format, regenerate, the checks, the scale gates, describe, bookmark rift/<name>), landing lanes onto main by hand from the default (integration) workspace (rebase, regenerate generated-file conflicts, re-run the checks and --race scale, move main, clean up), and the jj rules (no git integration, fresh change before rewriting shared work, never edit another lane's workspace, nothing pushed). Use when creating, finishing, rebasing or landing a lane, resolving a jj conflict, moving a bookmark, or when a task says "lane", "rift", "land" or "main".
---

# Lanes and landing

jj is the interface to this repository: status, diffs, history, isolation, integration and undo
all go through `jj` (`jj status`, `jj diff`, `jj log`, `jj evolog`, `jj op undo`). Raw `git` only
where jj has no equivalent. Parallel lanes are parallel changes that jj rebases against their real
common ancestor: never integrate with merge scripts, patches or file copies.

## Start a lane

From any workspace of the repository (`~/dev/convex-embedded` is the default, integration one):

```sh
jj workspace add ~/dev/.rifts/convex-embedded/w-<name> -r main --name <name>
cp ~/dev/convex-embedded/.env.local ~/dev/.rifts/convex-embedded/w-<name>/
cp ~/dev/convex-embedded/packages/embedded/.env.local ~/dev/.rifts/convex-embedded/w-<name>/packages/embedded/
cd ~/dev/.rifts/convex-embedded/w-<name>
pnpm install --offline
(cd packages/embedded && vp run build:ts)   # dist/, which vp check resolves the package through
jj describe -m "rift: <name>"
```

A lane starts from `main`, never from the integration checkout's `@`, which a landing moves. The
lane's tracked generated files already match `main`, so a fresh lane passes its checks without
regenerating. Work only in your own lane's workspace: never edit the default workspace or another
lane's, and never revert an edit you did not make. A new piece of work is a new lane, not a reused
bookmarked one.

## Work in a lane: write the code, compile it, land

A lane writes the code to its plan, compiles and type checks it, and lands. Its only loop is
`cargo check -p <crate>` (debug), `cargo clippy -p <crate>` and `vp check`. A lane runs no
release, wasm, native or mobile build, Gradle, xcodebuild, simulator, emulator, bench,
`--race scale`, `diagnose.ts` or full `vp run checks`: those are the end audit's, run once from
the integration workspace over everything landed. The one exception is a measurement a design
decision or a speed, memory or size claim depends on (`spike-method`): it runs once, through the
machine-wide lock so it is quiet and never contends (`lockf /tmp/heavy.lock <command>`), and a
claim not measured is labelled "not measured". Report each slice as soon as it compiles, so it
lands; a large lane is several slices, never one report at the end.

## Finish a lane

1. `cargo fmt` and `vp fmt` from the lane root.
2. `node scripts/generate.ts` if the change touches package source, declarations, the schema or
   anything generated derives from (it is cheap to run when unsure).
3. `cargo clippy -p <crate>` on each touched crate and `vp check`, all green.
4. Rebase onto the current `main` right before bookmarking, so the landing stacks cleanly:
   `jj rebase -b @ -d main`, then resolve (below) and re-run what the rebase touched.
5. `jj describe -m "<title>"` with a title of at most 72 characters, a blank line, and a wrapped
   body saying what changed and why, and what was run. Then `jj bookmark set rift/<name> -r @`.

Agents never move `main` unless landing is the task they were given.

## Land lanes (integration workspace)

Landing is done by hand from the default workspace, `~/dev/convex-embedded`, one lane at a time,
in order:

```sh
cd ~/dev/convex-embedded
jj status                                  # the working copy must hold nothing; jj new if it does
jj rebase -b rift/<name> -d main
```

- **A generated-file conflict** (any `_generated/`, `embedded.generated.ts`, `embeddedSearch.ts`,
  `embeddedTransport/`, the contract outputs, `pnpm-lock.yaml`, `Cargo.lock`) is regenerated, never hand-merged:
  `jj new rift/<name>`, `pnpm install --offline` for a lockfile, `node scripts/generate.ts`, then
  `jj squash` into the lane's change.
- **A hand-written conflict** goes back to the lane: the lane rebases onto `main` and resolves it
  there (`jj resolve`, or edit the conflict markers), re-runs its checks, and sets its bookmark
  again. The landing moves on to the next lane.

Then, on the rebased lane (`jj new rift/<name>` to work on top of it, or `jj edit` when nothing
else builds on it):

1. `pnpm install --offline`, `node scripts/generate.ts`, and squash anything it rewrote.
2. `cargo check --workspace --all-targets --locked` and `vp check`. The full checks, scale gates,
   platform builds and product runs are the end audit's, not each landing's.
3. Only when green: `jj bookmark set main -r rift/<name>`.
4. Clean up: `jj bookmark delete rift/<name>`, `jj workspace forget <name>`, and remove
   `~/dev/.rifts/convex-embedded/w-<name>` once nothing in it is missing from `main`.

A batch of lanes lands the same way, each stacked on the one before. If anything fails, `jj op
undo` back to where the landing started; `main` moves only after its checks pass. Land green lanes
promptly and often: small landings stay mechanical.

## jj rules

- A workspace whose change others build on gets a fresh empty change on top (`jj new`) before
  anything that rewrites tracked files (`node scripts/generate.ts`, `vp exec convex dev --once`),
  so the rewrite never amends a shared ancestor and strands other workspaces as stale or divergent.
- A stale workspace (`jj workspace update-stale`) is updated before work continues; never resolve
  staleness by copying files.
- A commit another workspace builds on is copied (`jj duplicate`), not rewritten, when it must move.
- Only the integration workspace deploys to the shared dev deployment (`vp exec convex dev --once`
  from the root): a deploy rotates the wire contract under everything running against it. A lane
  that needs a backend uses the bench's private local backend (`--venue backend`).
- No long-lived `convex dev` or dev server left running in a lane.
- Nothing is pushed unless asked.
- Temporary artifacts (hand-offs, notes, patches, logs) never go in the tree: `.rifts/` or `/tmp`.
