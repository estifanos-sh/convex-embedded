---
name: lanes-and-landing
description: How work moves through Convex Embedded's jj repository -- starting a lane as a jj workspace under ~/dev/.rifts/convex-embedded, finishing it (format, regenerate, the checks, the scale gates, describe, bookmark rift/<name>), landing lanes onto main by hand from the default (integration) workspace (rebase, `jj run` to regenerate and check every commit of a stack, move main, `jj workspace remove`, push main to the `artifacts` remote when asked), the jj config that makes it so, and the jj rules (no git integration, fresh change before rewriting shared work, never edit another lane's workspace, never push to GitHub). Use when creating, finishing, rebasing or landing a lane, resolving a jj conflict, moving a bookmark, or when a task says "lane", "rift", "land" or "main".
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

A lane writes the code to its plan, compiles and type checks it once at the end
(`cargo clippy -p <crate> --all-features`, `vp check`), and lands: no compile loop between edits.
A lane runs no release, wasm, native or mobile build, Gradle, xcodebuild, simulator, emulator,
`--race scale`, `--race merge`, any other race or parity sweep, `diagnose.ts`, generate or full
`vp run checks`: the landing gate (`land.sh`) runs the checks, and the end audit's runs happen once
from the integration workspace over everything landed. A lane runs only the exact rows its task
names, each once before and once after, and at most its own domain's
`--race trace --domain <d>`; red first and green after is the oracle's seeds
(`--race oracle`), and a live run on cloud previews is the release audit's alone (owner,
2026-11-29); a red row is reported, not chased (owner, 2026-11-26: "make sure
those agents are just editing code and not looping on ci and tests"). The one exception is a measurement a design
decision or a speed, memory or size claim depends on (`spike-method`): it runs once, through the
machine-wide lock so it is quiet and never contends (`lockf /tmp/heavy.lock <command>`), and a
claim not measured is labelled "not measured". Report each slice as soon as it compiles, so it
lands; a large lane is several slices, never one report at the end.

## Finish a lane

1. `cargo fmt` and `vp fmt` from the lane root. A stack of several commits is formatted commit by
   commit with `jj fix -s 'roots(main..@)'` (the `fix.tools` below: rustfmt and `vp fmt` on stdin,
   only the files each commit changed, descendants rewritten without new conflicts).
2. Nothing for generated files: the landing gate runs `node tools/generate.ts`.
3. `cargo clippy -p <crate> --all-features` on each touched crate and `vp check`, once, all green.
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

- **A generated-file conflict** (any `_generated/`, `_embedded/`, the contract outputs) is regenerated, never hand-merged. Leave
  the conflicted commits in the stack and run the generator in every commit of the lane, oldest
  first, each in a private working copy that `jj run` rewrites into the commit:

  ```sh
  export CONVEX_EMBEDDED_SOURCES=$PWD/target/sources
  jj run -r 'main..rift/<name>' --restore-descendants --passthrough -- sh -c \
    'set -e; test -e .git || git init -q; test -d node_modules || pnpm install --offline --frozen-lockfile >/dev/null; (cd packages/embedded && vp run build:ts >/dev/null 2>&1); node tools/generate.ts'
  ```

  `--restore-descendants` is required: each commit keeps what the generator wrote for its own tree.
  Without it `jj run` rebases the descendants' diffs, and the contract identities, which every
  commit rotates, conflict again in the second commit. A conflicted commit is checked out with its
  markers and the generator overwrites them (jj reports the conflict resolved); a failing command
  stops the run and names the revision. A lockfile conflict (`pnpm-lock.yaml`, `Cargo.lock`) is not
  generated: `jj new rift/<name>`, `pnpm install --offline`, then `jj squash`.
- **A duplication baseline conflict** (`tools/dupes/*.json`) is re-saved on the rebased lane with
  `node tools/dupes.ts --baseline`, never hand-merged.
- **A hand-written conflict** goes back to the lane: the lane rebases onto `main` and resolves it
  there (`jj resolve`, or `jj file edit -r <commit> <path>` to edit one file's markers in any
  commit with its descendants rebased), re-runs its checks, and sets its bookmark again. The
  landing moves on to the next lane.
- **What the copies need.** They live in `~/dev/convex-embedded/.jj/run/default/<job>/` (jobs
  default to 1; one copy per job, reused between runs, 3.1 GB with `target/`; `rm -rf` the
  directory to reclaim it), so a copy has no `node_modules` and no `target/sources` (hence the
  install and `CONVEX_EMBEDDED_SOURCES` above) and `vp check` finds nothing to format inside `.jj/`
  unless the copy has a `.git` (`.jj/.gitignore` ignores everything below it). The first run on a
  copy pays `pnpm install --offline` (7 s) and a cold Rust build (minutes, sccache helps); later
  runs only rebuild what a commit changed. Two lanes landing at once would share the copies: land
  from the integration workspace, one landing at a time.

Then, on the rebased lane (`jj new rift/<name>` to work on top of it, or `jj edit` when nothing
else builds on it):

1. `pnpm install --offline`, `node tools/generate.ts`, and squash anything it rewrote (a stack
   already ran the `jj run` above).
2. `cargo check --workspace --all-targets --locked` and `vp check`. The full checks, scale gates,
   platform builds and product runs are the end audit's, not each landing's. A stack that must stay
   bisectable runs the per-commit checks in the same private copies, changing nothing
   (`--ignore-changes` also permits immutable commits):

   ```sh
   jj run --ignore-changes -r 'main..rift/<name>' --passthrough -- sh -c \
     'set -e; test -e .git || git init -q; cargo fmt --check; (cd packages/embedded && vp run build:ts >/dev/null 2>&1); vp check; node tools/generate.ts --check'
   ```

   Warm, that is about 40 s a commit; `--passthrough` allows one job (`-j` would run the generator's
   private backends side by side).
3. Only when green: `jj bookmark set main -r rift/<name>`.
4. Clean up: `jj bookmark delete rift/<name>`, then `jj workspace remove <name>`: it deletes the
   workspace's directory `~/dev/.rifts/convex-embedded/w-<name>` and its colocated Git worktree
   entry together, and snapshots whatever the directory still held into a commit, so check
   `jj log -r 'main..<name>@'` is empty first. Never `jj workspace forget` plus `rm -rf`.
5. Only when asked: `jj git push` pushes `main` to the `artifacts` remote (see Config). Landing
   alone pushes nothing.

A batch of lanes lands the same way, each stacked on the one before. If anything fails, `main` has
not moved (it moves only after its checks pass) and `jj undo` takes back the last operation; the
operation log is shared by every workspace, so `jj undo` refuses an operation another workspace made
(0.46) and `--allow-cross-workspace` or `jj op restore` to an older operation, which would revert
other lanes' work too, is never used: `jj op revert <op>` undoes one named operation. Land green lanes
promptly and often: small landings stay mechanical.

## jj rules

- A workspace whose change others build on gets a fresh empty change on top (`jj new`) before
  anything that rewrites tracked files (`node tools/generate.ts`, `vp exec convex dev --once`),
  so the rewrite never amends a shared ancestor and strands other workspaces as stale or divergent.
- A stale workspace (`jj workspace update-stale`) is updated before work continues; never resolve
  staleness by copying files.
- A commit another workspace builds on is copied (`jj duplicate`), not rewritten, when it must move.
- Only the integration workspace deploys to the shared dev deployment (`vp exec convex dev --once`
  from the root): a deploy rotates the wire contract under everything running against it. A lane
  that needs a backend uses the bench's private local backend (`--venue backend`).
- No long-lived `convex dev` or dev server left running in a lane.
- Nothing is pushed unless asked, and never to GitHub (`origin`): see Config.
- Divergence (one change id on two commits, after two workspaces rewrote it) is `jj converge -r
  <revs>` (`--no-interactive` to only report), not a hand-picked abandon; review it with `jj op show -p`.
- `jj bisect run --range '<good>..<bad>' -- <command>` needs the command to succeed on every head of
  the range and fail on every parent outside it (exit 125 skips a commit); check both endpoints with
  `jj run --ignore-changes -r '<good> | <bad-parent>'` before trusting the answer.
- Temporary artifacts (hand-offs, notes, patches, logs) never go in the tree: `.rifts/` or `/tmp`.

## Config

jj has no checked-in config; the repository's lives in `jj config path --repo`
(`~/.config/jj/repos/<id>/config.toml`, shared by every workspace). It holds, beside the
`trunk()` alias and snapshot limit:

```toml
[git]
push = "artifacts"

[remotes.artifacts]
auto-track-bookmarks = "main"

[revsets]
git-push = "main"

[fix.tools.rustfmt]
command = ["rustfmt", "--emit", "stdout", "--edition", "2024"]
patterns = ["glob:'**/*.rs'"]

[fix.tools.oxfmt]
command = ["$root/node_modules/.bin/vp", "fmt", "--stdin-filepath=$path"]
patterns = ["glob:'**/*.{ts,tsx,mts,cts,js,mjs,cjs,json,jsonc,md}'"]
```

- Without `git.push`, a bare `jj git push` targets `origin`, the GitHub remote, because the
  repository has several remotes and `origin` is the default. With it a bare `jj git push` and
  `jj git push -b main` go to `artifacts` and only `main` is pushed; a lane bookmark is never
  tracked there, so it is refused, not sent. `origin` also has no tracked `main`, so
  `--remote origin` is refused too. Run `jj bookmark track main --remote artifacts` once if
  `main@artifacts` is not tracking. `--dry-run` shows what a push would send.
- Depot (`depot`, Trestle/embedded) only where allowed (sandbox lanes), named explicitly:
  `jj bookmark track <name> --remote depot`, then `jj git push --remote depot -b <name>`.
- `jj fix` runs the tools on the files a revision changed; `rustfmt` takes the edition from this
  line, since stdin carries no `Cargo.toml`; keep it equal to `edition` in the root `Cargo.toml`.

## Integrator commands and setup (moved from AGENTS.md)

The integration workspace runs these; a lane runs none of them (AGENTS.md, "How a task runs").

A task is a plain command. Only what is more than one command is a program, a TypeScript file run
by `node`: `tools/generate.ts`, `tools/build.ts`, `packages/embedded/bench/run.ts`,
`packages/embedded/bench/native/diagnose.ts`. Never add a wrapper around a command this table
names. `vp <name>` is a Vite+ built-in; `vp run <name>` a `package.json` script or a
`vite.config.ts` task.

| Task                                       | Command                                                                                                                                                                                                                                                                                                                                                                                                             |
| ------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Checks (definition of done; landing too)   | `vp run checks` (`vite.config.ts`: `vp check`, shape, dead, dupes, `generate.ts --check`, spec, `cargo fmt --check`, engines, clippy with and without `--all-features` and `node tools/build.ts clippy` (the browser module's crates for wasm32-wasip1), `cargo deny check bans`, `node tools/build.ts hosts`: the Swift and Kotlin libraries compile; lean: `lake build` in `lean/`, the register's proofs, none `sorry`) |
| Scale gates (engine, store or component)   | `node packages/embedded/bench/run.ts --race scale` (the quadratics gates and cost laws at N and 10N, about a minute)                                                                                                                                                                                                                                                                                                |
| Fetch the external C and C++ sources       | `node tools/build.ts sources` (a bare `cargo` needs it once per workspace; `vp run sources`)                                                                                                                                                                                                                                                                                                                        |
| Regenerate everything derived              | `node tools/generate.ts` after any package source change (`--check` fails on drift)                                                                                                                                                                                                                                                                                                                                 |
| Format                                     | `cargo fmt`; `vp fmt`                                                                                                                                                                                                                                                                                                                                                                                               |
| Lint and type check                        | `vp check` (oxfmt, oxlint, tsrs-lint, TypeScript 7.1 through tsrs); `cargo clippy -p <crate>`                                                                                                                                                                                                                                                                                                                       |
| Shape rules, docs links and samples        | `vp run shape` (`.ast-grep/rules`, then `tools/citations.ts`)                                                                                                                                                                                                                                                                                                                                                       |
| Dead code                                  | `vp run dead` (fallow)                                                                                                                                                                                                                                                                                                                                                                                              |
| Duplication                                | `vp run dupes` (`tools/dupes.ts`: fallow for TypeScript, jscpd for Rust, Swift and Kotlin; baselines in `tools/dupes` that only shrink, re-saved by `node tools/dupes.ts --baseline`)                                                                                                                                                                                                                               |
| TypeScript build                           | `vp run build:ts` in `packages/embedded` (cached; `vp run --last-details` explains a miss)                                                                                                                                                                                                                                                                                                                          |
| Browser module, Node addon, mobile         | `node tools/build.ts wasm` (`--names`, `--heap`); `node tools/build.ts native` (`--heap`); `node tools/build.ts mobile <ios\|android\|verify> [--prepare]`                                                                                                                                                                                                                                                          |
| What `npm pack` ships                      | `pnpm pack` in `packages/embedded` (its `prepack` builds every artifact)                                                                                                                                                                                                                                                                                                                                            |
| Bench                                      | `node packages/embedded/bench/run.ts --help`; races and product checks in `packages/embedded/bench/SPEC.md`, reports under `target/bench/`                                                                                                                                                                                                                                                                          |
| Merge trace race and engine parity         | `node packages/embedded/bench/run.ts --race merge`                                                                                                                                                                                                                                                                                                                                                                  |
| Product checks (private local backend)     | `node packages/embedded/bench/run.ts --race product --host node --venue backend --workloads converge,kinds,drain-text,taken,readlag`                                                                                                                                                                                                                                                                                |
| Mobile memory diagnostics                  | `node packages/embedded/bench/native/diagnose.ts <ios\|android>`                                                                                                                                                                                                                                                                                                                                                    |
| Demos                                      | `vp run build:ts` in `packages/embedded`, then `vp dev` in `demos/notes/web`, or `vp exec expo start --dev-client` in `demos/notes/native`                                                                                                                                                                                                                                                                          |
| Deploy the demo backend (integration only) | `vp exec convex dev --once` from the root; never a long-lived `convex dev` in a lane                                                                                                                                                                                                                                                                                                                                |
| Dependency updates                         | `vp update -r --latest`, `cargo update`, the nightly in `rust-toolchain.toml`; then the checks; then read the key tools' release notes from the old version to the new and record adoptable features in arch/tools.md beside the lane workspaces                                                                                                                                                                    |
| Convex bundle report (deployment side)     | `vp exec bundle-analyzer summary` (or `insights`, `modules <path>`) from the root, after `vp run build:ts` in `packages/embedded`                                                                                                                                                                                                                                                                                   |
| Unused crates                              | `cargo machete`, in `vp run checks` (the `deps` task): the `cargo::unused_dependencies` lint reports nothing yet                                                                                                                                                                                                                                                                                                    |

- Every dependency version is a range in the pnpm catalog (`pnpm-workspace.yaml`) or
  `[workspace.dependencies]` (root `Cargo.toml`): a `package.json` names `catalog:` and a crate
  `workspace = true`, never a version. A named catalog (`catalog:web`) only where a platform pins
  a version apart (the Expo SDK fixes React for React Native).
- `node tools/build.ts sources` fetches wasi-sdk 34, ICU4C 77.1 and QuickJS-ng 0.17.0 by the
  digests in `tools/sources.ts` into `target/sources`, the verified archives beside the
  `<name>-<version>` trees it extracts and patches from them: the network only for an absent
  archive, `cargo clean` resets it (`CONVEX_EMBEDDED_SOURCES` moves it). Every `build.ts` target
  and `vp run clippy`, `engines` and `checks` run it first; a bare `cargo` needs it run once, and
  fails saying so, for a build script never downloads.
- Shipped artifacts build only through `tools/build.ts`, which verifies the profiles from
  cargo's log; never change `[profile.release]` (`docs/engineering/size.yaml`, Profiles). macOS is arm64 only.
- sccache (`~/.cargo/sccache-rift`) strips the checkout path from cache keys; keep
  `CARGO_TARGET_DIR` unset or inside the checkout.
- Setup: `cp .env.example .env.local` and set `VITE_CONVEX_URL`; `brew install elan-init` for `lake` (elan fetches the Lean `lean/lean-toolchain` pins on its first build); `vp exec playwright install
  chromium webkit` in `packages/embedded` for the bench. Mobile builds: `brew install --cask android-commandlinetools`, `sdkmanager 'ndk;28.1.13356709' 'platforms;android-37.0' 'build-tools;36.0.0'`, `brew install gradle openjdk@17`, `ANDROID_HOME=/opt/homebrew/share/android-commandlinetools`, `JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home` (Gradle rejects JDK 27); `expo prebuild` writes the demo's gitignored `ios/` and `android/`.

