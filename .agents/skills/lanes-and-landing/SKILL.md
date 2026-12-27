---
name: lanes-and-landing
description: How work moves through Convex Embedded's jj repository -- a lane in its own orb starts from main@origin and pushes rift/<name> for the coordinator, who stacks, regenerates, checks once and moves main -- plus the jj rules and the command table. Use when starting, finishing or landing a lane, resolving a jj conflict, moving a bookmark, looking up a build, check or bench command, or when a task says "lane", "rift", "land" or "main".
---

# Lanes and landing

## A lane

The project's pre-setup script leaves a lane's orb with the checkout under jj and its dependencies
installed.

```sh
jj git fetch --remote origin
jj new main@origin
(cd packages/embedded && vp run build:ts)   # dist/, which vp check resolves the package through
```

When the work passes its own rows:

```sh
jj rebase -b @ -d main@origin
jj describe -m "<title of at most 72 characters>" -m "<what changed, why, and what ran>"
jj bookmark set rift/<name> -r @
jj git push --remote origin -b rift/<name>
```

A new piece of work is a new lane, not a reused bookmarked one. A large lane sends each slice as it
is ready, never one report at the end. A measurement that a design decision or a speed, memory or
size claim depends on (`spike-method`) is the one exception to the lane's build ban, and runs once.

## A small change goes straight to main

A small change has no lane branch, review or landing batch. Whoever makes it commits on
`main@origin`, runs one check over what it touched and pushes `main`:

```sh
jj git fetch --remote origin && jj rebase -b @ -d main@origin
cargo clippy -p <crate> --all-targets --all-features   # Rust; `vp check` for TypeScript; prose needs neither
jj bookmark set main -r @ && jj git push --remote origin -b main
```

A refused push means `main` moved: run the three lines again. The next landing regenerates, runs
every check and mirrors to GitHub, and what it finds is fixed forward. A change is not small when it
moves a protocol message, a record layout, an access check or what happens to a write: those land
below, as does every sweep.

## Land (the coordinator)

A branch lands when its reviews and its own rows pass; only a lost write or a disclosure holds one.
The oracle's seeds and the gates (`--race gates`), by one runner, the
sweeps, repeat runs and the Swift and Kotlin builds run behind `main`, and what they find is fixed
after. A lost write or a disclosure found there is fixed or reverted before the next deploy; it does
not stop landings.

The coordinator lands reviewed commits from the integration workspace:

```sh
node tools/land.ts <commits, oldest first>
```

It stacks the commits on `main`, regenerates and runs 13 checks once: fmt, gen, cargo, shipped,
pack, check, shape, spec, clippy, android, dead, dupes, lean; and engines, bans and deps, each only
where the batch changed a file it reads. When all are green, and they wrote no
tracked file, it moves `main`, pushes it to `origin` and mirrors it to GitHub
(`estifanos-sh/convex-embedded`); a red batch leaves `main` where it was, its logs in
`target/land/`. It needs `git-filter-repo` and `flock`, and sets
cargo's and lake's jobs from the machine's memory and cores.

It refuses a batch, before any check runs, for:

- a local `main` that holds what `origin`'s does not;
- a title over 72 characters, or a co-author trailer;
- `Review: 5` or higher;
- a commit already on `main`, or a conflict it cannot settle, which goes back to its lane. It
  settles generated files, the `tools/dupes` baselines and additions beside each other;
- a commit that moves the wire or link identity or a record layout with neither a change under
  `lean/` nor a `Model: none, because …` line.

A second call waits its turn, but only on the same machine with the same `TMPDIR`, where the lock
is. From anywhere else, `origin` refuses the push that lost the race.

## jj rules

- A workspace whose change others build on gets a `jj new` before anything rewrites tracked files
  (`node tools/generate.ts`, `vp exec convex dev --once`), so the rewrite never amends a shared
  ancestor.
- A stale workspace is updated (`jj workspace update-stale`) before work continues, never by copying
  files.
- A commit another workspace builds on is copied (`jj duplicate`), not rewritten.
- A conflict is resolved with `jj resolve`, or `jj file edit -r <commit> <path>`, which rebases the
  descendants.
- `jj undo` takes back the last operation. Workspaces share the operation log, so take back one
  named operation with `jj op revert <op>`, never `jj op restore` to an older one, which reverts
  the others' work too.
- Divergence (one change id on two commits) is `jj converge -r <revs>` (`--no-interactive` only
  reports), not a hand-picked abandon; review it with `jj op show -p`.
- `jj bisect run --range '<good>..<bad>' -- <command>`: check both ends first; exit 125 skips a
  commit.
- Only the coordinator deploys to the shared dev deployment: a deploy rotates the wire contract
  under everything running against it. A lane that needs a backend uses a private local one
  (`tools/backend.ts`), and leaves no `convex dev` or dev server running.

## Commands

AGENTS.md, "How a task runs", says which of these a lane runs. A task is a plain command; only what
is more than one is a program, a TypeScript file run by `node`. Never add a wrapper around a command
this table names. `vp <name>` is a Vite+ built-in; `vp run <name>` a `package.json` script or a
`vite.config.ts` task.

| Task                                 | Command                                                                                                                              |
| ------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------ |
| Every static check                   | `vp run checks` (the tasks in `vite.config.ts`; `hosts` compiles the Swift and Kotlin libraries, `lean` the proofs)                  |
| Gates                                | `node packages/embedded/bench/run.ts --race gates` (`--rows` picks groups; `--help` lists them)                                      |
| Seeded oracle                        | `node packages/embedded/bench/run.ts --race oracle` (`--n`, `--seed`, `--side deployment\|device`; `packages/embedded/bench/SPEC.md`) |
| Fetch the external C and C++ sources | `node tools/build.ts sources`                                                                                                        |
| Regenerate everything derived        | `node tools/generate.ts` (`--check` fails on drift)                                                                                  |
| Format                               | `cargo fmt`; `vp fmt`                                                                                                                |
| Lint and type check                  | `vp check`; `cargo clippy -p <crate>`                                                                                                |
| Shape rules, docs links and samples  | `vp run shape`                                                                                                                       |
| Dead code                            | `vp run dead`                                                                                                                        |
| Duplication                          | `vp run dupes` (baselines in `tools/dupes` only shrink)                                                                              |
| Unused crates                        | `cargo machete`                                                                                                                      |
| TypeScript build                     | `vp run build:ts` in `packages/embedded` (`vp run --last-details` explains a miss)                                                   |
| Browser module, Node addon, mobile   | `node tools/build.ts wasm` (`--names`, `--heap`), `sequence` (the component's engine), `native` (`--heap`), `mobile <ios\|android\|verify> [--prepare]`; macOS is arm64 only |
| What `npm pack` ships                | `pnpm pack` in `packages/embedded` (its `prepack` builds every artifact)                                                             |
| Demos                                | `vp run build:ts` in `packages/embedded`, then `vp dev` in `demos/notes/web` or `vp exec expo start --dev-client` in `demos/notes/native`                   |
| Deploy the demo backend              | `vp exec convex dev --once` from the root                                                                                            |
| Convex bundle report                 | `vp exec bundle-analyzer summary` (or `insights`, `modules <path>`) from the root, after the TypeScript build                           |
| Dependency updates                   | `vp update -r --latest`, `cargo update`, `rust-toolchain.toml`'s nightly; the checks; report what the release notes offer |

- `node tools/build.ts sources` fetches what `tools/sources.ts` pins by digest into `target/sources`
  (`CONVEX_EMBEDDED_SOURCES` moves it). Every `build.ts` target and `vp run clippy`, `engines` and
  `checks` run it first; a build script never downloads.
- Setup on a Mac: `cp .env.example .env.local` and set `VITE_CONVEX_URL`; `brew install elan-init`
  for `lake`.
  Mobile builds: `brew install --cask android-commandlinetools`,
  `sdkmanager 'ndk;28.1.13356709' 'platforms;android-37.0' 'build-tools;36.0.0'`,
  `brew install gradle openjdk@17`, `ANDROID_HOME=/opt/homebrew/share/android-commandlinetools`,
  `JAVA_HOME=/opt/homebrew/opt/openjdk@17/libexec/openjdk.jdk/Contents/Home` (Gradle rejects JDK
  27); `expo prebuild` writes the demo's gitignored `ios/` and `android/`.
