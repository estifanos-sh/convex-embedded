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
- after changing package source, run `uv run tool generate`: it regenerates contracts and the
  component API, rebuilds, and touches the component config so a running `convex dev` rebundles. `convex dev` resolves the component through `dist/`
  and does not rebundle when `dist` changes.
- lanes run heavy work (cargo, nextest, vitest, cargo-mutants, fuzz, artifact builds) only through
  `uv run tool`, which holds the machine budget; a direct `cargo` or `vp test` ignores it

## Tooling

Mechanical work goes through a tool, never by hand or by an agent: a tool is faster, cheaper, and
repeatable. Reach for the section below before writing a script or editing generated output.

### Orchestration (everything that drives the other toolchains)

Tool: uv + Python (`tools/`, the `tool` command; ruff, ty)

`uv run tool --help` lists every command; each section below names its own. Rust owns the crates, TypeScript owns `packages/embedded/src`, its tests, the demos and the Convex functions, and `tool` owns what manages them: a script that drives cargo, copies artifacts, or runs lanes is a `tool` command, never a new TypeScript or shell script. Every CI workflow step and `package.json` script runs `uv run tool <command>`: a workflow keeps only setup actions and the `npm publish` and `npm dist-tag` registry writes, and a script exists only as a hook another program calls (`prepare`, `prepack`, the EAS build hooks), never to restate a `tool` command. Python style is ruff with every rule selected (`select = ["ALL"]` in `tools/pyproject.toml`); an ignore names the project policy it serves, and every other finding is fixed. Ruff also owns every convention it can express: banned escape hatches, each allowed only in its owner (`subprocess` in `core/shell.py`, `print` in `core/screen.py` through T201 (`Output` shows everything through it with rich: a header, a line per command that spins then turns ✓/✗ with its time, ⧗ for a wait on a lock or slot and who holds it, framed failure blocks and error panels, a closing line; plain text when stderr is not a TTY or `NO_COLOR` is set), `sys.exit` in `cli.py`, `os.path` nowhere, `tempfile` in `Workspace`, which keeps every log, report and lock in the checkout's own `target/tool` and every temporary directory under `$TMPDIR/convex-embedded/<checkout key>`), absolute imports, strict type-only imports, and pylint and mccabe limits pinned at the current worst function. ast-grep owns what ruff cannot express, such as no module-level function and file naming. `uv run tool check py` runs ruff format and check, ty, and the `tools/tests` suite

### Version control, isolated work, integration

Tool: jj, primary (colocated; the repo is a jj workspace)

`jj status`, `jj diff`, `jj log`; see "jj workflow" below. `uv run tool stack <lane-or-rev>... [--onto <rev>]` stacks the lanes linearly onto the local `main` by default (`trunk()` names the never-pushed remote), moving each named revision and only its ancestors the destination lacks; a lane name means its `rift/<lane>` bookmark, else its working copy when that is not empty, and is refused otherwise: a commit no other work builds on is rebased and keeps its change id, and one another commit or workspace builds on is copied (`jj duplicate`) with a warning naming the workspace, so nothing outside the stack is rewritten; a later stack of that lane finds the copies already in the destination (a version of the same change, a commit `jj evolog` shows was rewritten from it, or the same description with every line its patch changes outside the generated files, so an integration fixup or regenerated contracts keep the match), moves only the rest and abandons the originals still visible; a commit with the same title that is not a copy is warned about as a near match and stacked again; it then resolves it bottom-up, regenerating every generated-file conflict, and stops at the first hand-written conflict, naming the lane whose rebase onto the destination fixes it

### Landing

Tool: `tool land` over `tool stack` and `Validate.landing`

`uv run tool land <lane>...` from the integration (`default`) workspace lands lanes in order. It updates a stale working copy, refuses one holding changes (naming their files) and starts from an empty change on `main`. It stacks the longest prefix of the lanes that rebases onto `main` with no hand-written conflict (generated files are regenerated; lanes may share files, AGENTS.md included) as one batch; a lane that conflicts with one before it starts the next batch, and one that conflicts with `main` itself is refused, naming the lane and files, for the lane's own rebase to fix, and the lanes after it still land. For each batch it runs `pnpm install --offline`, then the stacked tree's own `uv run tool generate` and `uv run tool validate land-<lanes> --landing main` as child processes, so a lane that changes `tools/` is judged by its own code. A stack whose diff onto `main` touches a path no lane commit changed (generated files aside) is refused before it validates.

A landing certifies only fast, deterministic steps, chosen from the batch's diff (`Validate.landing`): the static gates the paths select (`Validate.GATES`: contract, shape, `vp check`, py, dead, rustfmt and clippy), the Rust tests of the crates the diff reaches, the node vitest lanes `Vitest.affected` selects (`unit`, `storage`, `runtime`, `server`, `surface`, `demo-unit`), and the native build (the WASM build only for `surface`). It deploys nothing, holds no dev lease, and never runs mutants (the lanes did), `remote`, `demo`, the browser projects, `cost`, smoke or the Expo export: `tool main` certifies those against main's head after the landing. Its validate stops at the first failed step and releases its slots at once.

On success it moves `main` (onto the regenerated change, `land: regenerate for ...`, when generation changed anything) only while `main` is still the commit it stacked onto, deletes each lane's `rift/` and `base/` bookmarks, forgets its workspace and removes its directory when nothing in it is missing from `main`, abandons copies the stack no longer needs, and deletes the `rift/` and `base/` bookmarks of every other lane main already holds, copies included; when the validation built the browser WASM it prints how the module's size moved, never as a verdict. On any failure (a conflict, a failed generate or validate, an exception or an interrupt) it rolls the repository back to where the batch started (`jj op restore`, or `jj op revert` of its own operations when a lane ran jj meanwhile), so `main`, every bookmark and every workspace stay as they were, and carries on with the lanes after it: a lane that conflicts with `main` by hand is refused for a rebase, and a batch whose generate or validate fails is reported failed. It ends with one line per lane (landed, refused with the files to rebase, or failed validation) and fails when any lane did not land. It snapshots every other workspace first and carries each one's edits and deletions across any update it forces, so it never deletes or reverts a path a lane did not touch (`tools/tests/land.py`). The checkout's landing lock (`target/tool/land.lock`) serializes landings. `--full` runs every validate step instead.

### Main

Tool: `tool main` over `tool validate` and `tool bisect`

`uv run tool main` certifies main's head with what a landing leaves out: `remote`, `demo`, the browser and WebKit projects, `cost`, smoke and the Expo export, run in the scratch workspace `w-main` on main's head. By default each hosted lane runs against a private local backend of its own (`core/backend.py`: the Convex CLI's cached `convex-local-backend` on free ports, the fixture or the demo app deployed to it from that tree, stopped after), as a child `tool test` beside the others (`suite/private.py`), with no dev lease and nothing shared touched; that certifies the tree's component and sync path against Convex's own backend, not the cloud deployments' configuration or network. `--cloud` instead deploys to the shared dev and fixture deployments under the dev lease, wiping them first, and runs the lanes there, for a periodic check of the real cloud. When every lane passes it records main's head in `target/tool/main/green`; when one fails it names the failing steps and runs `tool bisect <green> <head> --lane <step>` (with `--cloud` when it ran so) for each, printing the first failing commit. It never moves or rewrites `main`.

### Lane workspace

Tool: `tool lane` over jj

`uv run tool lane <name> [--base <rev>]` adds a jj workspace at `~/dev/.rifts/convex-embedded/w-<name>` (or `$CONVEX_EMBEDDED_LANES`), copies every `.env.local`, runs `pnpm install --offline`, builds `dist` through the cached `build:ts` task (about 2 s cold; `vp check` resolves the package through it, and the lane's tracked generated files already match), and names its change `rift: <name>`, so `validate --changed` passes on a fresh lane without `tool generate`; it records the commit it started on as the bookmark `base/<name>`, which jj carries through every rewrite of that commit and `tool stack` deletes once the lane lands

### Definition of done for a lane

Tool: `tool validate --changed`

`uv run tool validate --changed` runs the contract check, rustfmt, `vp check`, clippy (both feature sets, test targets included), the `dead` gate when the change touches `packages/`, `demos/` or `tools/`, the Rust tests the change affects, the node vitest lanes it can break (`Vitest.affected`, `tools/src/tool/suite/vitest.py`: `unit`, `storage`, `runtime`, `server`, `surface`, `demo-unit`; any other package path selects every node lane) on the native build (`surface` on the WASM build too), and the Expo export when the change reaches what Metro bundles, then cargo-mutants over the change, and the TypeScript mutation rules over its package sources once all of those passed, in one report; a lane is done when it passes. The hosted, browser and counted lanes run against main's head (`tool main`)

### Setup

Tool: `tool setup`

`uv run tool setup` writes `.env.local`, installs the Playwright browsers and the size profilers (twiggy through cargo; `nm` comes with the platform toolchain) and records the deployment URL; `--profilers` installs only the profilers; `--mobile` reports the iOS and Android toolchain; `--browsers <chromium|webkit>...` installs only those browsers with their system dependencies, as a CI runner needs

### Format

Tool: oxfmt via vp; rustfmt; ruff

`vp fmt`; `cargo fmt`; `uv run ruff format tools`

### Lint and type check

Tool: vp (oxlint + tsgolint); TypeScript 7 (`tsc` is the Go compiler; there is no TypeScript 6); clippy; fallow

`vp check`; `cargo clippy -p <crate> --tests`; `uv run tool check` runs every static gate, grouped by language: `contract`, `shape`, `ts` (`vp check`), `py` (ruff, ty, pytest), `dead` (fallow), `rust` (rustfmt, clippy); or name some: `uv run tool check dead rust`

### Shape rules

Tool: ast-grep (`sgconfig.yml`, `.ast-grep/rules/`)

`vp run shape` fails on an exported object literal with methods (`no-namespace-object`) and on a module-level function under `tools/src/tool` other than `cli.py`'s `main` (`no-module-function`); `uv run tool check shape` runs it; `ast-grep run --rewrite` for mechanical rewrites

### TS tests

Tool: vitest via vp, run by `tool test`

`uv run tool test <lane>`: a vitest project (`unit`, `demo-unit`, `storage`, `runtime`, `server`, `surface`, `cost`, `remote`, `demo`, `soak`, `gauntlet`, `wal-fence`), `browser`, `bun`, `smoke`, `stress`, `mobile <ios|android>`, `expo` (the Expo demo's node tests over the built addon), or `rust` (below); no lane runs the default ones. `--built` runs the browser lane over `dist` as it is (a CI job's downloaded artifact), and `--require-deployment` fails before running when no deployment URL is configured, so a missing CI secret never passes as skipped hosted tests. `--soak <seed>` runs the remote lane as the model machine's long pass (`tests/remote/model.ts`) at that Hegel seed: `--cases` cases (15) of up to `--steps` steps (40), so a failing case shrinks, with `--latency`, `--devices` and `--pages` (the weight of `page` and `more`) fixed when given and drawn otherwise, and it prints the steps drawn per kind; the default pass is unchanged. A lane fails when its JSON report (kept at `target/tool/vitest/<project>.json`) is missing or shows a failure, a skip, or no test at all; its counts come from that report, never from a hand-kept number. A test run holds the checkout's built package shared (`target/tool/dist.lock`) and `tool generate`, `tool build` and `vp pack` hold it exclusively, so a rebuild waits for running lanes and never swaps `dist/` under one

### Rust tests

Tool: cargo-nextest (`.config/nextest.toml`)

`uv run tool test rust` runs the workspace; `--changed` only the crates the working-copy change (`jj diff`) touches and their dependents; `--cost` the release-profile cost gates; every run is under a private TMPDIR and fails if it leaves an entry there; arguments after `--` go to nextest; `cargo nextest run --no-fail-fast -p <crate>` for one crate. Timing and cost gates run alone by config, so do not retry or serialize them by hand; never plain `cargo test` for suites (it stops at the first failing binary). Tests build on the optimized dev profile in `Cargo.toml` (about 5x faster runs); a test that fails only there is a race or a cost bug it exposed, never a reason to deoptimize

### Full validation

Tool: `tool validate`

`uv run tool validate [name]` runs every step (install, generate, gates, native, wasm, deploy, Rust, every lane, each browser project, the Expo export, smoke) as a dependency graph: a step starts once what it needs has passed, so independent steps run at once under the budget. A step whose inputs (the tracked files it depends on, fingerprinted with generated contract IDs masked) are unchanged since it last passed is a `hit` and does not run; `--no-cache` runs everything and still records verdicts. `--dev` is the development loop: one host build and the Node lanes, with the limits certifications at a tenth of their size; the WASM, deploy, hosted, browser and Expo export steps run in the full validate and `tool main`. On a terminal it redraws one table of the graph (each step waiting, running with its current command and test count, or done) and ends with a summary table; it writes `report.json` and `summary.txt` from nextest JUnit and vitest JSON to `target/tool/validate/<name>`; `--no-deploy`, `--skip <step>...`, `--only <step>...`. Only the integration workspace runs the deploy step

### Machine budget

Tool: `tool budget` (`tools/src/tool/core/budget.py`, `jobserver.py`, `lock.py`), shared by every `tool` process on the machine from any lane

Builds draw from one machine-wide GNU make jobserver: a named FIFO (`--jobserver-auth=fifo:`, GNU make 4.4; cargo reads it since rust-lang/cargo#11767) under `~/.cache/convex-embedded/budget`, holding `tokens` (default: the core count). `tool` hands every cargo it runs `MAKEFLAGS="-j --jobserver-auth=fifo:<path>"` with `CARGO_MAKEFLAGS` and `CARGO_BUILD_JOBS` unset, because cargo honours an inherited jobserver only when `-j`/`build.jobs` is unset; cargo, rustc codegen (rustc book, "Jobserver"), build scripts and `cc` then share one pool, and `tool` holds a token for cargo's implicit one. A FIFO keeps its bytes only while open, so one detached owner (`python -m tool.core.jobserver`, an `flock` on `owner.lock`) holds it, refills it to `tokens` whenever no build holds `users.lock` (so tokens a killed build took come back), and exits after 10 idle minutes. A landing's steps (`tool land` sets `CONVEX_EMBEDDED_LANDING` for its child validate) take first from `reserved` slots past the shared ones (default 2) that lane work never takes, so lane work holding every shared slot never delays a landing. Work that does not speak the jobserver takes a slot, an `flock` on `slot-<n>.lock` the kernel drops on exit or kill (default 3 slots of cores/3): nextest `--test-threads` (`NEXTEST_TEST_THREADS`), vitest `--maxWorkers`, cargo-mutants `--jobs` and fuzz. `tool mutants` takes `--jobs` slots (default half), and `tool validate` holds none itself. The budget is taken last: lock order is the tree, the dev lease, `dist`, then slots and tokens, and `Budget.ordered` refuses a lease or lock asked for while holding either, since a holder of slots waiting on a lock can wait on a lock holder who waits for those slots; a `validate` that scores no mutants holds the tree for its whole graph, ahead of the lease. Each build holding a token names itself in `builds/<pid>-<n>.lock`, which its descendants inherit, so a wait for tokens names the builds that hold them. `Budget.exclusive` (a wall-clock measurement) holds every slot and waits for every token, never measuring on a partial drain: while no live build holds the missing tokens (a killed build took them) it hands back what it holds so the owner can refill, and after 20 minutes without them all it refuses and names the builds that kept them: each step that runs tests takes its own slot while it runs, so no lane stalls every other. Configure with `CONVEX_EMBEDDED_BUDGET_{SLOTS,CORES,TOKENS,DIR}` or `config.toml` (`slots`, `cores`, `tokens`) in the budget directory; `uv run` passes the environment through. Background QoS (`taskpolicy -b`, which confines work to the 12 efficiency cores behind `hw.perflevel1.physicalcpu`) is not applied, by measurement (2026-10-01, other lanes running, load 4 to 10): a native build after touching `crates/storage` took 46.8 s at default QoS and 135.9 s at background (2.9x), and the `unit` vitest lane 63.0 s and 83.2 s (1.3x), while the machine stayed as responsive at default QoS as at background (a foreground 10 ms sleep overshot by 2.5 to 5 ms, and spawning `/usr/bin/true` took 2.9 ms at the median and under 10 ms at worst, in both), since the budget already caps what `tool` runs; the slots and tokens are the lever, not QoS

### Test strength

Tool: cargo-mutants for Rust; the ast-grep mutation rules (`.ast-grep/mutants/`) for TypeScript

`uv run tool mutants` scores the working-copy change (written to `target/change.diff`, which `tool test rust --changed` reads too): in a lane, the commits above its `base/<name>` bookmark, so unlanded work it started on is never scored as its own; without that bookmark, or once it is no longer below `@`, it says so and scores everything since the lane's fork with the integration checkout; `uv run tool mutants --file <file>` a module. Tests are assumed green (`tool validate --changed` runs them first), so the baseline is skipped and the timeout fixed at 120 s; up to `cores/3` mutants run in place, more across `cores/3` tree copies; an in-place pass holds the checkout's tree alone (`target/tool/tree.lock`), which every other `tool` command and `validate` step holds shared, so nothing reads a tree with a mutant in it (copies share it while they copy); each mutant is judged by its own crate's tests, survivors again by merge and storage together, and what survives both by their `cost` and `bench` binaries too: the nextest `mutants` profile leaves those binaries out, and `mutants-cost` runs them. Verdicts come from cargo-mutants' `mutants.out`, never its exit code alone (3 means a timeout, whether or not others were missed); each later pass judges exactly the previous pass's missed mutants, dropping a caller's `--re` and keeping its `--exclude-re`, and the run passes only when the last pass missed none. A timeout cannot be told from a mutant the tests caught by looping forever, so it counts as caught; the report lists every timeout so a slow test can be found. Every missed mutant gets a law-derived test or a documented exclusion. `uv run tool mutants --missed` re-scores only the mutants the last run in this checkout missed (read from `target/mutants.out`), named as the `--re` set through every pass; with no earlier run, or once one of them has left the change, it says so and scores the whole change. `tool validate --changed` keys its mutants step on the Rust sources and the change's diff, and records in its cache (`mutants.scoring.json`) what each run scored, what it missed, and the non-test sources and diff it scored; while only tests changed since a run that missed some, it re-scores just those, and any other source change scores the whole change

`uv run tool mutants --ts` scores the same change's TypeScript under `packages/embedded/src` (`--file <path>` a whole file; never a test, a declaration or a generated file) with the rules under `.ast-grep/mutants/`, each an ast-grep rule with a `fix` (a comparison or `&&`/`||` swapped, a condition made `true` or `false`, `+`/`-` swapped, a returned value made `undefined` or `[]`, a call statement deleted, a boundary number (0, 1, an integer limit such as 255 or 65,536) moved by one, a `!` dropped), kept apart from the shape rules and named by `.ast-grep/mutants.yml`; a match is a mutant only on a line the change adds. Each mutant is judged in a copy of the checkout under the `Workspace` temporary directory, never in place: the package's sources, tests and configuration copied, everything else linked, made while holding the tree shared; one copy per budget slot it holds (half by default), judging one mutant at a time under the `dist` lock as a test run does. A mutant `tsc` refuses is unviable and runs nothing; otherwise the Node vitest lanes `Vitest.affected` selects for its file run with it written, narrowed to the test files that import that file directly: a mutant only a distant test catches is not covered by its file's own tests, so it is missed; a file no test imports is judged by what `vitest related` reaches instead, and a judging run that executes no test is an error, never a verdict. A mutant `.ast-grep/equivalent.toml` lists (by file, rule and the trimmed text of the line it starts on, never a line number, each with its reason) is judged by nothing and shown with its reason; only a true equivalence is listed, and a mutant in code no input reaches is a reason to delete that code. `--test <file>` judges by the named test files instead, to score one test file against the source it covers; `--deep` judges what the importing tests missed again by what `vitest related` reaches, then by the whole lanes, which for a widely imported source is every test file, so neither `tool mutants --ts` nor `validate` runs it by default. Verdicts come from each run's vitest JSON report: a failed test, or a run that fails without one, catches it; a passing run misses it; a run past three times its file's unmutated run (and a minute) is stopped and counted as a timeout, caught and listed. `--missed` re-scores what the last run missed (`target/tool/mutants/ts/missed.txt`), and the report, the verdict lists and each pass's counts are kept under `target/tool/mutants/ts/`. `tool validate --changed`'s mutants step scores both languages when the change touches each, keyed on the package as well as the Rust sources, and caches each language's scoring apart (`mutants.ts.scoring.json`), so while only tests change it re-scores just the TypeScript mutants the last run missed

### Generated code (contracts, component API, bindings)

Tool: `tool generate`

one step regenerates the contracts, runs Convex component codegen (against a private local backend of its own on free ports, `core/backend.py`, never a fixed port or the shared cloud deployment), and rebuilds `dist` through the cached `build:ts` task. Run it after any change to package source; never hand-edit `_generated/`, `src/contract/generated.ts`, or other generated files. `uv run tool contract` alone regenerates the contracts (see Contracts) and `uv run tool check contract` verifies

### Release packaging

Tool: `tool release` over npm

`uv run tool release <step>`: `build-version`, `prepare`, `platforms`, `verify-platforms`, `pack-platforms`, `pack`, `verify`, `verify-tarball`, `qualify`, `published-readme`, and the workflow's own gates: `gate` (whether a run builds, its mode, ref and tag), `source` (the pinned commit), `digest`, `tag` (the release tag bound to the package digest), `preview` (the GitHub prerelease), `resolve`, `stage-platforms` and `stage` (verified directories for `npm publish`), each writing its step outputs; `publish.yml` runs them and keeps `npm publish` and `npm dist-tag` itself

### Native / wasm / mobile artifact

Tool: `tool build` over cargo, cargo-ndk and wasm-opt

`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 uv run tool build native` locally (`--features testkit` for the equivalence hooks); `uv run tool build wasm` for the browser build (`--testkit` for the memory gates); `uv run tool build mobile <ios|android|verify>`; `uv run tool build all` is what `npm pack` ships. Cargo's incremental build is the cache; never delete `dist/` to force one. Never change `[profile.release]`: the shipped profiles inherit it and the cost gates build it; how a shipped artifact builds, and what `tool build` verifies, is under "Size"

### Hosted deploy (root / test fixture)

Tool: Convex CLI, run outside the sandbox

`vp exec convex dev --once` from the repo root, and from `packages/embedded/tests/fixture` for the remote lane

### Shared deployments lease

Tool: `tool dev` (`core/deployments.py`)

a deploy rotates the wire contract under every hosted test, so the deploy step, `tool dev deploy <rev>` and every run against the shared dev or fixture deployment (`tool test remote`/`demo`/`gauntlet`, the hosted `browser` and `webkit` projects, and a `validate` that deploys, held for its whole graph) hold one lease: an `flock` on `dev.lock` in the budget directory, which the kernel drops when its holder dies. A waiter is told who holds it and for how long; a nested step inherits its parent's lease, and `CONVEX_EMBEDDED_HOSTED=local` takes none. `uv run tool dev status` names the holder and the deployments; `uv run tool dev deploy <rev>` deploys a revision from the scratch workspace `w-deploy`, a fresh change on it, installed and built; `uv run tool dev wipe` empties the dev and fixture deployments' app and `embedded` component tables (an empty snapshot imported with `--replace-all`; static hosting and migrations are kept), and every validate graph's deploy step (`tool main`'s, a full validate's, a bisect's; a landing deploys nothing) runs that wipe inside its lease before it deploys, while `tool dev deploy` does not; and `tool test demo` wipes the dev deployment before every run, since documents earlier runs left skew its durability counts (thousands of them turned 22/24 into 12/24), while a graph's `demo` step leaves that to the deploy step it waits on, since the hosted browser steps running beside it read rows a wipe would delete. The demo lane builds the WASM artifact (the bundle serves it from `assets/wasm`) and `dist`, then bundles the demo and runs holding `dist` shared, and a graph's `demo` step needs the `dist` and `wasm` steps

### Bisection

Tool: `tool bisect`

`uv run tool bisect <good> <bad> --lane <lane>` finds the first commit of a line `good..bad` at which a test step fails (`unit`, `storage`, `server`, `surface`, `runtime`, `remote`, `demo-unit`, `demo`, `browser`, `webkit`, `paged-chromium`, `paged-webkit`, `smoke`, `cost`, `expo-export`, `rust`). Each midpoint is put on a fresh change in the scratch workspace `w-bisect`, installed, its `dist` built; the lane runs with only the builds it needs (`Validate.hosted`), a hosted one against a private local backend deployed from the midpoint (under `--cloud`, the shared deployments, deployed first under the dev lease), uncached; the midpoint passes only when every step does. `--file <filter>` (repeatable) and `--name <pattern>` narrow a vitest lane as `tool test` does, so a midpoint passes when the tests they name pass and another failing test does not steer the bisection. Each trial's report and `steps.json` land in `target/tool/bisect/<time>`

### Demos

Tool: `tool demo`

`uv run tool demo <dev|build|preview|upload|deploy>` for the browser demo, `uv run tool demo <dev|ios|android|export> expo` for Expo, `uv run tool demo convex` for `convex dev` after a package build; both demos share one backend under `demos/app` (`convex/` functions, `local/` device-only functions), which the root `convex.json` names for the Convex CLI

### Benchmarks

Tool: `tool bench`

`uv run tool bench` is the Linear store race, the one benchmark: each subject (`embedded`, its dev-server build `embedded-dev`, `lsm-engine`, `indexeddb`, Turso's published browser build `turso`, and the `opfs-floor` they are read against) loads and queries the same Linear-shaped data at each scale (`--scales`, default 10,000 and 100,000) in each browser (`--browsers`), and each browser writes a JSON report (`target/tool/bench/linear.<browser>.json`, or `--out`), shown as a table with each workload's fastest subject marked. Turso is a devDependency of the bench alone: `no-bench-subject-import` refuses it in shipped code and the demos. `--smoke` races 1,000 issues and 20 operations on one slot, to show the race runs; the full race holds every budget slot and jobserver token while it measures (`Budget.exclusive`), so other lanes' tests, mutants and build jobs wait instead of skewing its wall-clock rows; it refuses rather than measure while a build keeps a token, and each browser's report records under `quiet` the tokens held as the measurement began and ended and any other heavy process it saw outside the budget (a cargo, rustc or test runner), which the run also prints. The TUI's Results screen (`c`) lists the reports and charts each one (`tool/chart/`: a bar per subject per workload, scale and phase, a line per subject across scales, stored size) and exports it beside the report: `s` an SVG screenshot, `h` a self-contained HTML page in the palette's light and dark tokens, `d` the charts' data as JSON; `uv run tool bench --export <svg|html|json>` writes the same for every browser's report at the prefix without racing. Package sizes, each export and the whole payload, are `uv run tool size package`. What a deleted suite once timed is guarded by counted gates: `tool test rust --cost` and the `server` and `cost` lanes

### Size report

Tool: `tool size` over twiggy (WASM) and `nm` (native)

`uv run tool size [wasm|native|package|all]` breaks the shipped bytes down: raw, gzip and brotli totals, then code by crate, module and function, and the generic bodies compiled many times (monomorphization groups), with the delta against main's last report, biggest movers first. It writes `target/tool/size/report.json` and prints a summary; `uv run tool` then `s` opens the Size screen, sortable, charted and drilled from crate to module to function. A report taken over main's tree is recorded in the integration checkout's `target/tool/size/main.json`, which every later report compares against (`--compare <report.json>` names another). It is a report, never a gate (see Size)

### Compile cache

Tool: sccache via `~/.cargo/sccache-rift`

automatic: the wrapper strips the checkout path from cache keys, so a crate built in one rift is a hit in every other. Keep `CARGO_TARGET_DIR` unset or inside the checkout

### Snapshot pins (Rust)

Tool: insta

`cargo insta test -p <crate>` then `cargo insta review` (or `cargo insta accept` after reading the diff); never edit a `.snap` or an expected digest by hand

### Engine parity and merge laws (Hegel)

Tool: `tool laws`; `tool laws --long`

histories are drawn as step lists, authored once in Rust by `merge::testkit::History` (`testkitMergeAuthor` from TypeScript), and read by both engines, which must agree on value, verdicts and refusal codes. Every scaling gate in both languages runs beside them (see Cost gates). The lane pass is derandomized; `--long` runs parallel workers on distinct seeds (`HEGEL_SOAK`, `HEGEL_SEED`, `HEGEL_CASES`, `HEGEL_DB`), each with a Rust and a TypeScript worker for the laws and another pair for the scaling gates at `--scaling-cases` (50). A divergence is an engine bug, reported with its shrunk history; no fixture is added for it, and a scaling gate a soak breaks is a quadratic, fixed red-first

### Fuzzing (codec and admission)

Tool: cargo-fuzz (`crates/fuzz/`)

`uv run tool fuzz [decode_group|update_decode|admission|checkpoint_page|cross_index|value_decode|all] [seconds]`; seeds are the fixed Hegel-drawn set of histories (`crates/merge/examples/drawn.rs`), generated at run time. A crash is a finding: fix it and pin the input as an explicit example in the law it breaks

### Dependency versions

Tool: the pnpm catalog (`pnpm-workspace.yaml`) and `[workspace.dependencies]` (root `Cargo.toml`)

every version is a range in one of those two tables; a `package.json` names `catalog:` and a crate `workspace = true` plus its features, never a version. Nothing is held: `uv run tool update [rust|package|demos|tools]...` (every scope when none is named) moves each to its latest release, and what that breaks surfaces in the following `uv run tool validate`. `rust` owns the cargo dependencies, `Cargo.lock` and the dated nightly (its rustdoc JSON is what the contract IDs digest), and recreates rust-lld's libLLVM link for a new nightly; `package` owns every catalog entry a non-demo workspace declares, shared ones included, those manifests' ranges and patches, sets each `@vitest/*` to exactly what vite-plus pins so the lock never holds two, and installs the Playwright browsers when Playwright moved; `demos` owns the ranges only the demos declare and the Expo SDK set, which `expo install --fix` aligns and the update folds back into the catalog; `tools` owns the uv lock. `rust` and `package` then run `tool generate`. Every run ends by writing the release notes of each direct dependency it moved, old to new, to `target/tool/update/changelog.md` (and `changelog.json`), grouped by scope with each package's breaking changes, features and fixes, trimmed and linked (npm: GitHub releases through its `repository`, else its tarball's changelog; a crate: its registry source's changelog, else GitHub releases; PyPI: the GitHub releases its project URLs name; the nightly: rust-lang's release notes and merged rustdoc-JSON, wasm and relnotes pull requests; read concurrently and cached under `target/tool/update/notes/`), then adoption candidates: new features whose notes name an identifier our source uses, our TODO and workaround comments naming a moved package, and every override, patch and exact pin we hold. The TUI opens the report when an update passes (`u` reopens it); `uv run tool update --changelog` rewrites it, moving nothing, for what moved since before the latest commit titled `deps: move …`, which opens an update's stack. An upgrade lane reads the report and adopts each feature or fix that simplifies our code (deleting the workaround, override or pin it replaces), one commit each, beside the version moves

### Unused dependencies

Tool: cargo-machete

`cargo machete`; remove what it reports once the build and tests pass

### Task caching

Tool: Vite Task (`vp run`), not just/turbo/nx

only the TypeScript build is a task (`build:ts` in `packages/embedded/vite.config.ts`); cargo's incremental build caches the Rust artifacts. `vp run --last-details` explains a miss; `vp cache clean` resets

### Cost gates

Tool: work counters and allocation counts, judged by the scaling law (`testkit::Scaling` in `crates/testkit/src/scaling.rs`, `Scaling` in `packages/embedded/tests/testkit/scaling.ts`)

a scaling gate is a Hegel property: it names every dimension the path could multiply (history, writers per field, marks, rows, held pages, watches, tabs, value size), each `constant` (the same work beside any amount of it), `flat` (that times a logarithm) or `linear` (in proportion, times a logarithm); each case draws a size per dimension and one dimension to multiply tenfold (`factor`), runs the path at both shapes with the others held, and fails when a counter outgrows the dimension's law plus its `slack` (a `steady` counter stays level whatever grows), shrinking to the smallest shape and naming the dimension and counter. A slack that covers a bounded effect (a cache that fills to its bound, a window every 64 groups) says what it covers. Every scaling gate's name ends in `as it scales` (Rust `_as_it_scales`), which is how `tool laws` finds them. Assert on counted work, not wall time; wall-time gates flake under load. No test asserts wall time: protocol timing is asserted in simulated time (fake timers, the tabs model, `StepClock`) or as counts and order, and a test's timeout is only a hang guard; `tool check shape` refuses a wall-time assertion (`.ast-grep/rules/no-wall-time-assert*.yml`), and any clock read in `tools/tests`, whose tests wait on the condition itself (a `select`, a join, a process exit)

### Memory gates

Tool: `testkit::Heap` (`crates/testkit`), the one counting allocator: bytes, blocks, live and peak per thread and per process. Chosen over `dhat`, whose testing mode is one process-global profiler that backtraces every allocation, so parallel tests cannot each measure their own thread. Memory lints in `[workspace.lints.clippy]`. Leak gates in `crates/storage/tests/cost/memory.rs` (a reopened store, a repeated checkpoint) and in the browser on the `--testkit` WASM artifact, which exports `Heap.read`

`#[global_allocator] static HEAP: Heap = Heap::new();` then `HEAP.measure(|| ..)` in a Rust gate; `cargo clippy --workspace --all-targets --all-features`; `uv run tool build wasm --testkit` then `vp test run --config tests/vite.config.ts --project browser tests/browser/memory.ts` from `packages/embedded` (a store reopened in one instance and a watch opened and stopped must return live heap bytes to their baseline)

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
- Finish in the rift: `uv run tool validate --changed` passes, then `jj describe -m "<what changed>"` and `jj bookmark set rift/<name> -r @`.
- Integrate from the main checkout: `jj git remote add <name> <rift path>` once, then
  `jj git fetch --remote <name> --branch 'rift/*'` and `jj new @ 'rift/<name>@<name>'` to merge (or
  `jj rebase -r 'rift/<name>@<name>' -d @`). jj merges three-way against the real common ancestor
  and records conflicts in the commit; resolve with `jj resolve`. Drop the remote after
  (`jj git remote remove <name>`).
- Inspect with `jj log`, `jj diff -r <change>`, `jj evolog`; undo any step with `jj op undo`.
- Parallel lanes are jj workspaces of the one repo: `jj workspace add --name <lane> <path> -r <base>`,
  then copy the untracked `.env.local` files and `pnpm install --offline`. A workspace whose change
  others build on keeps a fresh empty change on top (`jj new`) before running anything that rewrites
  tracked files (`uv run tool generate`, `convex dev --once`), so the rewrite never amends a shared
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
  `Update.decode`), and `decodeX` when `X` is a record or union (`decodeCapability`).

### Fields

`merge` is the subsystem that replicates one collaborative field. A field has one typed root and
container kinds `cell`, `count`, `set`, `map`, `sequence`, `text`, and `tree`. A `group` is one
actor-authored atomic unit; an `operation` belongs to one group. A `position` is a stable causal
gap, never a mutable index. Text indexes count Unicode scalar values. None of these nouns is application surface: there is no standalone field API.

A collaborative field is a plain value of its row. A query returns it as Convex returns any column,
and a mutation writes it with `ctx.db.insert`, `ctx.db.patch` or `ctx.db.replace`, as it writes any
column; there is no `ctx.db.field`, no verb, no position, no `locate`, and no `client.doc`. The
schema kind decides only how concurrent writes merge. The engine turns each write into the group it
authors by diffing the value the mutation wrote against the base, the field as the mutation found
it, per kind:

| Kind                | Value                                                                        | A write authors                                                                                                                                                                                                                                                                                                                                                                           |
| ------------------- | ---------------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `text`              | a string                                                                     | a scalar diff: the common prefix and suffix are trimmed, and the window between is diffed minimally (Myers) into hunks; each hunk retracts the base scalars it removes and inserts its text after the base scalar before it (the start when there is none)                                                                                                                                |
| `text` with marks   | `{ text, marks: { from, to, key, value }[] }`, `from`/`to` character offsets | the text diff, then each mark whose `(key, value)` covers a character the base's does not, or no longer covers one it did, as `mark.assign` / `mark.retract` over the runs that changed, its ends mapped through the text diff                                                                                                                                                            |
| `count`             | a number                                                                     | `add` of the written value minus the base, an integer (`EMBEDDED_INVALID_ARGUMENT` otherwise); nothing when equal                                                                                                                                                                                                                                                                         |
| `set`               | an array of members                                                          | `add` of each member the base lacks and `retract` of each it held that the value drops, members compared by canonical JSON, in canonical order                                                                                                                                                                                                                                            |
| `map`, `doc`        | an object                                                                    | per key: `assign` of each key whose value changed (canonical JSON), `retract` of each key the value drops; a plain value is replaced whole, and a key the schema declares a nested kind is diffed by that kind's law                                                                                                                                                                      |
| `cell`              | any value                                                                    | `assign` of the written value when it differs from the base                                                                                                                                                                                                                                                                                                                               |
| `list` (`sequence`) | an array of plain objects                                                    | each item carries the engine's element identity under the reserved key `_id`, as a Convex document does: an item with no `_id` is inserted after the item before it (the start when there is none), an `_id` the value drops is retracted, and a reorder moves only the items outside the longest run the base already orders (LIS, O(n log n)); an item's other keys are diffed as a map |
| `tree`              | an array of plain objects with `children`                                    | each node carries `_id` and nests its children under the reserved key `children`: the list law per sibling array, where a node whose parent changed is a move under its new parent, and a dropped `_id` retracts its subtree                                                                                                                                                              |

A list of plain values (`e.list(v.id("blocks"))`, a row order) is its own identity: a dropped
value is retracted, a new one inserted after the value before it, and only values outside the
longest run the base already orders move; a value held twice is told apart by its occurrence.
An `_id` is opaque (`crates/merge/src/author.rs` `item_id`): an application reads and writes it
back, never builds or parses it. An `_id` a list or tree value names that the base does not hold
is `EMBEDDED_INVALID_ARGUMENT`;
the engine assigns every `_id` when the mutation commits, and the next read of the row carries it.
A document declares its nested kinds in its projection validator (`e.doc(v.object({ blocks:
e.tree(v.object({ type: v.string(), content: e.text({ marks: true }) })) }))`): a key or item field
the schema types as a kind is that container, and every other value is plain.

Every kind above is written this way: `e.list`, `e.tree`, `e.cell` and `e.text({ marks: true })`
declare nested kinds inside an `e.doc` projection (declaring one outside a document is
`EMBEDDED_DEFINITION`), and `e.text`, `e.count` and `e.set` nest the same way. A mark a write
assigns is fixed at both ends, so text inserted beside it later stays unmarked. A rich text renders
by its field's shape in both projections, so a document holding one reads through the arena's
view on the deployment, which holds its marks. `e.text({ marks: true })` is also a field of its
own, read and written as `{ text, marks }`; its insert seeds its characters alone, so a rich text's
initial value carries no marks (`EMBEDDED_INVALID_ARGUMENT` otherwise).

There are no paged fields. A large document is normalized as Convex normalizes one: its blocks are
rows of their own table, each with its own rich text, its order is an `e.list(v.id("blocks"))` on
the parent row (and on each block for its children), and it is read with an ordinary paginated
query over the blocks. A group holds at most 256 commands, so one write creates a bounded number of
list items with nested containers; rows hold the rest.

The base is the field as the mutation found it, read or not: a write with no read (a blind
`patch`) diffs against the same base as a read-then-write, so both author the same group. On the
device that is the field's value when the mutation commits, which is exactly the cut its group's
context names. A mutation that writes a field more than once authors one group, from the base to
the last value written, and a read of the row later in the same mutation returns the value written
(Convex's read-your-writes, with no preview). A write that leaves the value equal to its base
authors nothing. A field the device holds only as a manifest, which no held query discloses, has
no base on the device, so a write to it is refused `EMBEDDED_FIELD_PENDING` ("Disclosure"): the
query that reads it is what authorizes the device to hold it. A `replace` names every collaborative field (`EMBEDDED_INVALID_ARGUMENT`
otherwise, as Convex refuses a missing field), so no field is dropped by a writer that never read
it. A row's insert carries its initial values as its seed; a write in the mutation that inserts
the row replaces the value it seeds. A group holds at most 256 commands on the device
and the deployment alike (`EMBEDDED_INVALID_ARGUMENT` past that); a text window whose minimal
diff needs more than `DIFF_HUNKS` hunks is one hunk. A mutation that throws authors nothing and
spends no counter.

The group is carried with the replayed mutation as an effect `{ op: "merge", updateHash }` keyed by
its field. The deployment admits it only as exactly the group the handler writes from the cut the
device provably held:

| Law       | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Base      | The replay's reads of a field its effect carries answer the field at the carried group's causal context — the cut its context names, which admission proves its author held (a root digests its leaves): the root the field published at the newest commit whose groups the context all holds, with the context's groups placed after that commit applied on top (`Arena.cut`). A context the field can no longer reach, because it names a group below the collection floor, so neither a kept root nor the kept log stands at its cut, is stale: those reads answer the field as it stands. Every other read, plain fields included, answers the deployment's state.                                                                                                                                              |
| Exactness | For a group whose context is not stale, the deployment diffs the value the handler writes against that base and compiles it, anchors and retractions read from the same cut; the carried group's operations must be the compiled ones byte for byte, in order, however many groups raced it. Nothing is taken as carried except the group's identity, counter and context: moves and marks compile from the plan like every other operation, so a device cannot carry a group its handler would not write. A stale group, and only one whose context reaches below the collection floor, is judged by the admission laws alone and merges as any group does: its collaborative content is not proven to be what its handler writes (`tests/server/cut.ts`, `tests/server/surface.ts`, `tests/server/exactness.ts`). |
| Refusal   | A carried group that is not the compiled one is `EMBEDDED_MERGE_EFFECT` once the commit's witnesses hold; a field the handler writes that no effect carries and the deployment cannot seed is `EMBEDDED_MERGE_EFFECT`. A carried group whose field the run does not write is not admitted: the run wins, the settlement acknowledges every other effect and not it, and the device keeps it `Rejected` with its bytes and lists its row's after-image as a `rejected` revision (`tests/server/settlement.ts`, `crates/remote/tests/driver/loss.rs`).                                                                                                                                                                                                                                                                |
| Merge     | A group from an older cut is never re-authored against the deployment's newer state: it merges with every concurrent group the deployment holds outside its context, so a blind `patch` carrying a whole string overwrites nothing it did not see. A collaborative field never conflicts and never rebases.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Hosted    | A mutation no device ran (internal, scheduled, cron, `ctx.runMutation`) writes with the same `patch`; its base is the field as its transaction reads it, the group is `protocol.writer`'s next under the field's hosted writer, and `protocol.edit` authors the compiled diff in the mutation's own transaction; a document or rich text is diffed, authored, applied and read back for its row's copy by `protocol.write` in one call, which reads each arena page once. A replay never authors as it.                                                                                                                                                                                                                                                                                                             |

The rest of the hosted job laws hold unchanged:

| Law         | Guarantee                                                                                                                                                            |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Identity    | A job authors as its field's hosted writer; it cannot name, and no device can claim, that actor (`actorMismatch`).                                                   |
| Idempotency | A hosted mutation's idempotency is the mutation's own: Convex runs a scheduled mutation once.                                                                        |
| Atomicity   | The group and the mutation's row writes commit or roll back together.                                                                                                |
| Counter     | A refused or rolled-back authoring spends no counter.                                                                                                                |
| Concurrency | Two jobs authoring one field serialize under OCC; a group derived from a stale snapshot is refused `duplicateIdentity` at placement, never forks the writer's chain. |
| Convergence | A job's group merges with concurrent device groups exactly as a device's would.                                                                                      |

A write's cost is linear in the value, never quadratic: the handler holds and writes the whole
value, as Convex rewrites the whole row, so the prefix and suffix scan is `O(|base| + |value|)`
comparisons, the window's diff `O(window × min(D, DIFF_HUNKS))`, and the engine work (locates,
operations, bytes) is bounded by the scalars, members or keys that changed times a logarithmic
factor. A keystroke in a large text is therefore one scan and one hunk; a counted gate asserts it
at 1× and 10× the text (`tests/unit/diff.ts`). A replay whose group's context covers everything the
field holds (the common case) reads its base from the projection at that cost; one racing
concurrent groups reads the root its author's cut stands on, found by walking back the groups
placed since that cut, with the groups its context holds past that root applied, and one whose
context reaches below the collection floor is judged by its admission alone. No read or write
folds the field's history (`tests/server/history.ts`, counted at 1x and 10x).

Authorization is ordinary code in the application's query and mutation handlers: a query returns
the fields it may, and every write is the application's own mutation, which checks access again.
The component's admission is the one judge of what a group contains; the hosted mutation alone
holds the application schema, so a set member outside the declared member validator is refused
there as `memberSchemaMismatch`, and the device store refuses it the same way.

### Conflicts

There is no conflict inspection surface. A read of a collaborative field returns its merged value
and nothing else: no listing of a slot's contributions, no `basis`, no resolution that names one,
and no listing of inert operations. An application that wants to show or settle a conflict keeps
the facts it needs in its own rows. These engine laws decide the merged value:

- A `contribution` is one retained assignment to a slot (a cell, or one map key). The slot renders
  its highest-priority live contribution; a contribution its author saw is replaced, never
  rendered again. Provenance is a contribution's `groupId`, and a rejected group's contributions
  never render.
- A retraction covers every contribution to its slot that its author saw and had not seen covered
  (the groups its context names and its own group's earlier operations, since a group applies in
  order), whether or not that contribution rendered, so a container published and retracted in
  one group is never live, and the slot reads the same under every delivery order.
- A placement slot is one element or node. A tree placement the cycle law refused, a move of an
  element or node no insert introduces, and a sequence placement whose anchor left the field
  hold no place; an element or node renders at its winning placement, and a retraction of it (or
  of a tree ancestor) takes every placement out.
- A text mark covers the scalars it names; per scalar and key, the highest-priority mark renders.
- An operation the field holds but cannot render (an `InertReason`) renders nothing. Inertness is
  not a settlement and never blocks fold, read, or recovery.

### Identity and lifecycle laws

Causal identities and container references are opaque, copy-owned, and scoped to one field,
checked at runtime as well as by brand; one from another field, container, or kind rejects.

- Ownership: a dynamic container is created and published exactly once, in its creating group and
  field; otherwise it is refused at authoring and on ingest (`ownerNotUnique`,
  `referenceKindMismatch`).
- Retirement: a container whose publishing slot is replaced or retracted goes dormant. An edit its
  author saw replaced is refused; a concurrent one is inert (`targetNotLive`) and renders again if
  its owner is republished.
- Dangling: an operation whose target was retracted is inert (`structuralIdentityNotLive`,
  `unknownReference`); a retracted element still anchors its neighbours.
- Identity: concurrent moves converge on one winner; a tree cycle is broken as `treeCycle`.
- Tree cycle: authoring refuses a move whose cycle the author can see; a cycle that arrives
  concurrently or forged renders by the cycle law (`treeCycle`).
- Lineage: a field's lineage key is the provisional key of the insertion that created its row
  offline, else its final key. Every pull discloses it, and a replica scopes every token it mints
  to it. A token minted under a superseded key is `scopeMismatch`; there are no aliases. A field
  neither this replica's insert nor a pull has disclosed is `EMBEDDED_LINEAGE_PENDING`: nothing
  authors, commits, hydrates, or restores into it, and no group names the unscoped key.
- Row lineage: an id inside a collaborative value (a `v.id` its validator declares, in a cell, a
  list, a set, a nested object, or a tree node's `children`) is written into the group's bytes as
  the row's lineage id: the id the replica that inserted the row offline minted for it, else its
  hosted id. Bytes never change after authoring. The replay carries each insert's minted id, the
  deployment records it beside the hosted row it inserts, and every pull discloses it, so a
  pulling replica adopts it as the row's local id. Each side renders a collaborative value through
  its own ids: the deployment maps lineage ids to hosted ids before a handler reads them, and
  compiles the hosted ids a handler writes back to lineage ids before it authors or verifies a
  group, so a replay's compile and the device's bytes agree; a device renders a hosted lineage id
  as the id a pull gives that row, and authors it back as the hosted id. A lineage id no replay has
  inserted yet stays as it is in what the deployment renders, and is never refused: a device's
  replays run in order, so the replay that inserts a row it names always runs first
  (`tests/runtime/lineage.ts`).
- Field scope: a group belongs to one field, named by its lineage, and an actor writes one field.
  Every group frame names its field's canonical lineage key. A token from another
  field is `scopeMismatch`, a forged one `unknownIdentity` or `unknownGroup`, and every ingest path
  refuses a frame whose lineage key is not its field's canonical key as `foreignField`, including a
  group delivered to the wrong field before its own.
- Identity partition: a device keeps one partition per authenticated user and one signed out,
  each a replica of its own (its `replicaId`, rows, id mappings and copy of every field). Signing
  in, switching user or signing out moves the device to that user's partition and leaves the
  others as they were. A field's writers and actor bindings belong to the partition that holds
  the copy: each partition authors a field under its own actor and binds every actor it ingests
  to its own copy, so a group authored in any partition pulls into every partition that reads its
  field, and every partition converges with the deployment. Resetting a partition drops its
  bindings with its rows (`crates/storage/tests/field/reference.rs`
  `every_identity_partition_keeps_replicating_every_field`).
- Partition switch: a mid-session `client.auth.set` or `clear` that moves the store to another
  partition leaves the client as an open on that partition would. Every watch and page re-reads
  that partition's rows, and nothing of the partition it left (rows, results, merge previews) is
  served. Replication restarts there: a replication session authenticates with the one token
  provider it started under, so an auth change starts a new session, and a session that moved the
  partition is replaced by one started on it (its replica, pulls and pushes). A write the left
  partition holds unpushed stays with it and lands once, under the identity it was made under.
  An application holding state across the move (an open document) drops it when the move is
  accepted, as it would on open (`packages/embedded/tests/remote/identity.ts`). In the browser
  the worker's session takes its tokens from the page: each `set` and `clear` installs a new
  token provider, a session is bound to the provider of its first token, and the page refuses it
  any later provider's, so it never authenticates past an identity change and restarts under the
  new provider instead (`packages/embedded/tests/unit/tabs.ts`, "a worker session pushes as the
  identity it was started for").
- Row deletion: deleting a row detaches its fields; nothing renders or pulls them, and a group that
  reaches one is `targetNotLive`. A revision that can restore the row holds its values.
  Values in other rows that name it are application data and never cascade.
- References: a device has one id system. Every id a device's query or mutation sees or stores
  is the device's id for that row or file. A hosted row lands with each id its table's validator
  types `v.id` (nested in objects, arrays, records and unions, `_storage` ids alike) rewritten to
  the local id of the row or file it names, so an index, search filter or page over a reference
  matches by local id. An id whose row or file the device does not hold yet lands as a stable
  alias, recorded as that hosted id's mapping, and the row adopts it when it arrives. A push names
  hosted ids: a replay's arguments, after-images and merge read witnesses are bound at dispatch,
  each local id mapped to its hosted id.
  Localizing a row costs the references it holds, never the size of a table. A row the device wrote stays held by its write until it settles, and then until every held page has answered after the deployment committed it (an answer at the same time is no proof it was read after), and from then only while a held query lists it, so a row another device deletes before any of this device's pages lists it still leaves. A device's delete
  never erases the hosted id its row maps to: a settlement that maps the row while the deleting
  mutation runs is kept, so a later replay naming the row still binds to it
  (`tests/runtime/mapping.ts`).
- Bounds: an inline field's projection holds at most 1024 fields per object, 8192 items per
  array, and 1 MiB of JSON (`fits`, measured alike in both languages); an update that would cross
  one is `limitExceeded` and lands nothing, on the deployment and in a device's local write alike.
  A projection that crosses one anyway (a device's pending groups merged with pulled ones, or a
  hosted field whose slot rows a restore ended) reads and stages as
  `limitExceeded`, never as an untyped error. A row is one Convex document and
  holds the same bounds whole (its fields, every inline projection among them, by the same
  `fits`): a device write or a hosted replicated mutation whose row would cross one is
  `limitExceeded` and writes nothing, instead of failing untyped at the deployment's commit.
  One text insertion holds at most 65,536 scalars, and one retraction or mark covers at most
  65,536 (each scalar addressed by a 16-bit offset); authoring and admission refuse more as
  `limitExceeded` on both sides, and nothing splits the write: the application does.
- Widths: an operation identity is its group's 24 bytes and a 16-bit ordinal (26 bytes), and a
  scalar identity that and a 16-bit offset (28 bytes); every identity token carries them whole. A
  list item's or tree node's `_id` is its creating operation's 26 bytes, base64url without
  padding: opaque, naming no actor, and written back only as it was read.

### Admission laws

A verdict is a function of a group's bytes and its causal past, never of delivery order or of the
path it arrives by; every ingest path in both languages gives it the same code.

- Identity: a refusal claims no identity. A refused frame leaves nothing held under its group id,
  so a later frame with that id is judged on its own bytes.
- Witness: a frame carries its context as a witness, never as the whole clock: a base (nothing, or
  one group, which stands for everything that group saw and the group itself) and the actors past
  it, each through a counter, strictly ascending and never below the base. It is not part of the
  group's identity, and heights are derived, never carried. A witness names at most `MAX_CHANGES`
  (1024) actors past its base, so a frame naming more is `limitExceeded` on every path. That is a
  limit, not a fault to retry: a writer whose context holds more concurrent heads past every base
  it can name (its own previous group, or the group placed highest) cannot author until a group
  that saw them lands, and its edit is refused `limitExceeded` on a device and in a hosted edit
  alike (`crates/merge/tests/closure/size.rs`, `tests/server/writers.ts`).
- Precedence: a witness naming a frame later in the same update is `dependencyCycle`; else one
  naming the group itself or a later group of its actor is `selfDependency`, whatever else it
  names; else a gap in the actor's counters is `actorChain`.
- Context: a root must digest the context its witness resolves to under its field's lineage. A group whose witness names a group not yet placed is withheld; once
  every one is placed, its context resolves or the group is `contextMismatch`. A path that trusts
  a checkpoint's placement still checks each root against its witness; hydration replays only
  frames the store verified when it first held them and hashes nothing.
- Empty: an update carries at least one frame; empty bytes are `truncated` on every path.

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
  run after it commits would, as Convex's `TransactionTextSnapshot` does. A watch of a search
  re-runs on every write to its table.
- Cost: a search reads the postings of the terms it scores (the prefix scan stops at the first
  row of the 65th term), the head of each row they name, the index's totals and the rows it
  returns, never the table; a row's write costs its own terms (`crates/storage/tests/cost/search.rs`).
  The index keeps postings `[term][row] → frequency`, each row's terms `[row][term] → frequency`
  and its head (creation time, length, filter values), so a rewrite moves only the terms whose
  frequency changed.

- Collaborative text: a `searchIndex` may name a collaborative text (`e.text()`) as its search
  field; its filter fields stay plain. The device indexes the field's rendered text in the
  transaction that moves the field to a new version (an edit, a pull, a restore), keeping the
  row's creation time and filter values; a write of the row's plain fields moves those and keeps
  the text's terms. The deployment keeps every collaborative field's rendered value as a plain
  copy in the app row (a searched text's is `v.optional(v.string())` in the hosted schema, any
  other's `v.optional(v.any())`), written in the transaction that lands the group — a replayed
  device mutation, a hosted job's patch, or the row's insert — so Convex's own index covers a
  searched text, and a hosted read reads the field from the row it reads anyway. A device search and a hosted
  search over the same rendered titles agree (`packages/embedded/tests/browser/search.ts`, offline
  and online).
  An edit is indexed by what it changed: the text projection's update names the chunks it wrote
  or dropped between chunks it kept, and each such run's text before (from the superseded
  chunk pages) and after (from the engine), widened by the kept text on either side to the
  nearest character that is not alphanumeric, is tokenized; only the terms whose count moved, the
  row's length and the totals are written. So indexing an edit reads and writes keys bounded by
  the chunks it touched and the words it changed, never by the text's length or its terms
  (`crates/storage/tests/cost/search.rs`, counted at 1x and 10x); a text built whole, its first
  projection or a rebuild, is tokenized whole.

The same drawn rows and queries give the same rows in the same order on the device and on a
private backend (`packages/embedded/tests/remote/search.ts`). Where they can part, precisely:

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
reads is what it discloses. A query builds only the fields its handler reads of the rows it reads
(a property read, an `in` test, an enumeration of the row's keys, or the row returned), by one
rule on the device and the deployment (`Disclosure`, `src/schema/disclosure.ts`): a run that reads
a field it did not build runs again building every field the last run read, and the run that
misses none answers, its paginated read reused from the first run since Convex answers one per
function. A field no run reads is never built and replicates as a lazy manifest, so its edits never
re-run the query, and a list page's work does not grow with the fields it never reads
(`tests/server/disclosure.ts`, `tests/runtime/disclosure.ts`, and the parity property
`tests/unit/disclosure.ts`). Disclosure is the field's authorization: a device reads a field's
history only through a page whose run reads it, so a field the application's queries withhold
never reaches a device. A device loads every field its pages disclose as the rows land, and holds
a field no held page discloses only as its manifest, never as its empty value: a query or watch
reading it loads while connected, its own page disclosing the field, and answers once it lands;
offline it is refused `EMBEDDED_FIELD_PENDING`; and a mutation reading or writing it, a blind
`patch` included, is refused `EMBEDDED_FIELD_PENDING` with nothing committed, online or offline,
since no page authorizes its history and its group would stand on a state the device never held
(`tests/remote/reload.ts`, `crates/storage/tests/replication/membership.rs`). A mutation cannot run twice without discarding its effects, so it
builds every field of a row it reads (never of a row it only patches), and its merge read witnesses
name only the collaborative fields its handler read without writing.

### Read cost laws

A text read costs what it returns. A page, range, point, position or mark-slot read spends work
bounded by the scalars and runs it returns, the mark windows that cover or open inside it, and a
logarithmic index factor; a value read costs the visible text. Neither grows with the text's
length elsewhere, its hidden or retracted history, or marks elsewhere, on the device engine, the
device store (warm, or cold from a paged projection) and the deployment. Gates count work (engine
work counters and `testkit::Heap` allocations), never wall time, on Hegel-drawn documents at two
sizes a decade apart that differ only away from what is read. A mark's window is indexed by its
frozen boundary scalars in document order, which no later edit reorders, so no read rebuilds a
plan of every mark.

### Errors

Every error a caller can see is typed: an `EmbeddedError` with its `EmbeddedErrorCode` on the
device, and a `ConvexError` whose data carries the code on the deployment, which Convex forwards
where it redacts any other error. A caller branches on the code, never on a message. An append
the field refuses, at authoring or admission, is `EMBEDDED_INADMISSIBLE` with its `refusal` from
the one vocabulary both engines share (`ADMISSION_CODES`): the device's `EmbeddedError.refusal`
and the deployment's `data.refusal` name the same law for the same write
(`packages/embedded/tests/runtime/refusal.ts`); a plan no frame could spell (a forged or
misplaced identity, a visible tree cycle, an empty insertion, more than 256 commands) is the
caller's malformed input, `EMBEDDED_INVALID_ARGUMENT`. A token that names nothing in the field
it is spent in is that too, and carries its `refusal` from `TOKEN_CODES`
(`scopeMismatch`, `wrongIdentityKind`, `unknownIdentity`, `unknownGroup`), the
same on the device and the deployment (`crates/storage/tests/field/token.rs`,
`tests/server/token.ts`). A write the
deployment settled without applying rejects a same-id retry with its settlement code
(`EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE`,
`EMBEDDED_REPLAY_RECLAIMED`). `lib/error.ts` is the one place that constructs an `Error`; `tool check shape` refuses one
anywhere else in the package (`.ast-grep/rules/no-untyped-error.yml`). Beside the runtime,
storage, replication and settlement codes, three name who is at fault:

- `EMBEDDED_INVALID_ARGUMENT`: input a developer passed that the API does not accept — a missing
  document, an ID of another table, a system field written, a value its validator refuses, a
  malformed plan, a misused field receiver. Where Convex answers the same input with a documented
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
  the application resets it (`crates/storage/tests/store/reset.rs`
  `an_engine_store_refuses_a_path_holding_a_sql_database`, `tests/unit/storageerror.ts`, the
  browser lane's `tests/browser/runtime.ts` "devtools resets an incompatible local OPFS store and
  reopens it").
- `EMBEDDED_HOSTED_INDETERMINATE`: a hosted mutation or action returned no definitive result
  before the hosted timeout; the deployment may have committed it, so it is not retried blindly.
  A hosted query in the same case is `EMBEDDED_OFFLINE`, since a read changes nothing
  (`tests/runtime/client.ts` "a hosted write is EMBEDDED_HOSTED_INDETERMINATE and a hosted read
  EMBEDDED_OFFLINE").

### Settlement and durability

A settlement keeps three decisions apart: applied (a durable append); `EMBEDDED_INADMISSIBLE` with
its `refusal` (the field refused the append, in the one refusal vocabulary both languages share);
and `EMBEDDED_REJECTED` (the application's own decision). A rejected group is a `settled` event with
`outcome: "rejected"` on the `remote.tick` span, and moves its field's writer to a fresh actor. A
write's `Disposition` is its durable lifecycle: `absent`, `failed`, `queued`, `committed`, or
`rejected` with its `Rejection` code, which a same-id retry answers.
`docs/content/features/guarantees/+page.md` is the normative matrix.

Plain fields are plain Convex. A device runs a mutation optimistically on what it holds, and its
replay re-runs the same handler on what the deployment holds; that run is the truth, so for plain
fields the later sync wins unless the handler reads and decides. No plain read is witnessed: a
replay that reads a range the device never fully held runs over the deployment's whole range. A
replay the application's handler throws on is `EMBEDDED_REJECTED`; a later offline write whose
group descends from a group a refused write authored is `EMBEDDED_INADMISSIBLE` `contextMismatch`,
since admission runs before the handler and the refused group is never placed
(`tests/remote/divergence.ts`). An applied settlement answers
every row the device's run wrote, and every row the deployment's run wrote that the device holds,
as the deployment left it, and the device writes each over its optimistic write in the
settlement's transaction, unless a later local write still stands on the row; a page that
reaches the device while a write of a row is queued updates the row's base and leaves the
optimistic row in place, as a Convex optimistic update stays until its mutation settles
(`tests/server/loss.ts`, `tests/remote/plain.ts`, `crates/remote/tests/driver/loss.rs`,
`crates/storage/tests/replication/mutation.rs`). The run wins on inserts too: within each table
the device's inserts take the run's in order, except that when the run made more rows of a table
than the device inserted, a device insert takes the first unused run row holding every value it
seeded, else the next in order (with equal counts, strict order); the settlement names each it took by the device's
ordinal, and the device binds those to their hosted ids and drops every row of its own the run did
not make in the settling transaction; a row the run made beyond them is the deployment's, seeded
by it as a hosted insert is, and reaches every device by sync (`tests/server/settlement.ts`,
`crates/remote/tests/driver/insert.rs`). Collaborative fields merge and
never conflict; a replay whose collaborative reads another replica's (or the deployment's) group
moved is `EMBEDDED_REBASE` and is sent again once the device holds what the deployment does, as
often as it is answered so; the replica's own groups past its read never move it, judged from each
actor's newest cursor at a cost bounded by the replica's own writers of the field, never by the log
(`tests/server/witness.ts`). Only a replay carrying a group the device holds rejected (one standing
on a group the deployment refused or reclaimed, which can never be placed) is retired on the device,
unsent, with the verdict the deployment gives it: `EMBEDDED_INADMISSIBLE` `contextMismatch`
(`crates/remote/tests/driver/settlement.rs`, `tests/remote/divergence.ts`).
Mutations resolve locally;
nothing waits on a verdict. When a write resolves, every subscribed watch it changed has already
answered at or after it, and no answer read before it follows, on every runner: in process, and
across a browser worker's leader and its followers (`tests/runtime/freshness.ts`). A write committed at any point before or during a remote's start, on
any leader the store passes to, is pushed exactly once after that start completes
(`tests/unit/tabs.ts`, "a hosted store pushes every write across leader handoffs").

A refused write is never lost, and it is recovered through revisions alone:

| Law      | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Archive  | A replay settled `EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE` or `EMBEDDED_REPLAY_RECLAIMED` keeps, on its device, one revision per row it wrote: the row's after-image, collaborative values included, as the device rendered it after the write.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| Origin   | The revision's origin is `rejected`.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Denial   | A refused write is never stored on the deployment, which would hold what it denied: its revision stays on its device alone, listed under the device's archive id.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| One id   | A replica holds one row per `revId`, whichever copy reached it first: a savepoint the device created and the deployment's copy of it its replay made are one revision.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Replicas | A revision the deployment holds replicates like any row: a page of the application's replicated query that reads a row's revisions (`revisions(table).list` or `get`) discloses each one it returns, and every revision the row gains, changes or loses re-runs that page. So every replica whose query reads the row's history pulls it, holds it offline and lists it under the one `revId`, and nothing is disclosed that the query would not return.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Restore  | `restore` of any revision is an ordinary replicated mutation: it marks the revision `active` where it is held, keeps the row as it stands as a `displaced` revision when the value differs (a version a retained revision already holds is that revision), so a restore is itself undoable, and writes its value over the row (or deletes it) with `ctx.db.patch`: every plain field the value leaves out is cleared, and each collaborative value is diffed against the field as it stands, so it lands as the field's one fresh group and keeps what merged since wherever the value does not touch it. A savepoint holds the row's values, collaborative ones as a read renders them, and restores the same way: it adds to the field's history, and a concurrent edit merges with it. A refused write's replay carries the revision, so the deployment replays a restore of a write it never held; an id the table types in the value names the restoring replica's row on the device and the hosted row on replay. The refused bytes are never offered again. |
| Empty    | A savepoint holds every field its row held, an empty or never-written collaborative field as its empty value, and its restore writes that back: such a field restores as empty on both sides.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |

Every collaborative group a refused write authored also stays held on its device as `Rejected`,
bytes and all.

`flush` fences local durability only. `close` is idempotent and terminal; a store's close
captures its target, the log's end when close is called, and refuses every later commit
`EMBEDDED_STORE_ENDED`. It fences every commit up to the target and runs its shutdown checkpoint
to the target, never past it, in bounded steps, and rejects rather than drops a failure. A failed
durable sync ends the store instance: that call answers `EMBEDDED_COMMIT_INDETERMINATE`, every
later call answers `EMBEDDED_STORE_ENDED`, and the owner reopens the same path. A panic inside a
store job ends it the same way, on every host: that call answers `EMBEDDED_INVARIANT` naming the
panic, and nothing waits on the dead job. The native artifacts unwind, so the Node addon's and the
mobile library's store thread catch it at the job boundary (`EmbeddedStore::job`) and serve on;
the browser module aborts, so the call traps and the worker's `WasmInstance` answers in its place,
never entering the module again, and settles every call still waiting on it
(`tests/runtime/panic.ts`, `crates/mobile/tests/bridge/panic.rs`, `tests/unit/trap.ts`,
`tests/browser/trap.ts`). A store instance ends only by an event: a
failed durable sync, a panic or trap, a thread of the browser module raising `error` or
`messageerror`, or its owner's close. Elapsed time never ends one: a store slow by any amount is
waited for, and one that stops with no event hangs, as a page's own infinite loop would; a socket
silent under a hosted lane is closed once and reconnected, a retry that changes no outcome
(`tests/unit/recovery.ts`, `tests/browser/runtime.ts` "waits for a silent store and fails
terminally on its trap").

Maintenance (folding the log, merging segments) is the engine's one state machine
(`lsm::Maintenance`), which keeps its debt (work commits paid for and not yet done) and extent (work
under way or called for) as counters, hands out at most one step at a time, and is counted, never
timed (`crates/lsm/tests/cost/maintenance.rs`, over the `Meter` and a `StepClock` queue). A commit
pays a share of fold and merge work in proportion to the bytes it appends, at a pace of twice the
store's levels (eight at least; twice that while the log is past its backlog or a fold waits on the
file bound), and no commit or step folds a whole log or runs a merge to its end: every job occupies
a bounded step of work units (bytes read and written, and each sync at its weight) that grows only
with the store's depth, and an author waits behind at most one step. A host learns of work through
`store.maintenance`: a commit's result carries the budget of one step to queue at the tail of its
store jobs (`maintenance.due` for a host whose commit returns only a sequence), a host whose queue
drained asks `maintenance.wake("idle")`, and a native host's store thread (the Node addon's and the
mobile library's) runs those idle steps itself between jobs, checking its queue after each. No host
paces maintenance by a timer: the browser's `Recovery` issues each step the machine asks for as one
store job behind those already queued, and one idle wake when a run of steps ends. A fold at the
file bound waits on the merges under way. The engine sizes that bound to the store's depth, four
segments and merge outputs per level, within what its files hold: the browser's OPFS pool keeps 48
sync access handles, enough for a store of ten levels, and WebKit refuses one past about 250
(`tests/browser/handles.ts` reports each browser's count). So at any depth the files stay within the
bound and the logs an open replays within three backlogs. Each appended byte is written about once
per level of the store; a merge orders its sources by a heap, a logarithm of them in comparisons per
entry; and it caches each block it writes over blocks reads were hitting, so a merge keeps the hot
set cached.

A power cut keeps each file's synced bytes plus any subset of its later writes. These hold for
every such cut after every file operation, reopened (`crates/storage/tests/durability/power.rs`,
whose drawn cuts include a kill and a synced-only cut; the browser lane's OPFS sweep,
`tests/browser/durability.ts`, certifies those and cuts that keep one file's unflushed writes and
lose the other's, over one workload set):

| Law       | Guarantee                                                                                                                                         |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| Fence     | A write is durable once `flush` or `close` returns, or once a migration's FULL cutover commit returns. A leader fence is not a durability point.  |
| Atomicity | Every image holds a prefix of committed transactions, each whole, and accepts, fences, and checkpoints later work.                                |
| Order     | A checkpoint syncs the WAL before its first database write, and the database before it restarts, truncates, or publishes the log as backfilled.   |
| Ownership | The statement that starts a checkpoint owns it: its reset, drop, interrupt, or failure drains the IO, then releases the guards; nothing else can. |

A browser leader's fence is visible to the origin's peers once written and need not survive a
power cut: only in-browser peers read it and a power cut ends every one of them, so its write
syncs nothing (`crates/storage/tests/durability/fence.rs`).

Field status (lifecycle, draft work, current error) is separate from connection status, one cell
read by `connection.get` and observed by `connection.subscribe`. A `ready` local state carries
`durable`: `false` only where the browser gives no durable storage and the store runs in memory,
which opens anyway, with no error; the `runtime.open` span names the check that failed and its
error. Node, mobile and an OPFS store report `true`. Diagnostics are spans published to
`trace.subscribe` when they open and close; connection state is never derived from one. A listener
observes a committed transition and cannot change it by throwing.

### Tabs

The tabs of one origin share one store: one dedicated worker leads it under a term (its fence and
id) and every other tab's worker follows. A `BroadcastChannel` frame reaches every open channel of
its name in every worker, listening or not, so the workers talk only over names that hold no more
than the frame needs (`Channel` in `src/browser/coordinator/protocol.ts`, part of the `browser`
contract): `control`, which every worker hears, carries only a term's `lead` and `resetting`;
`door`, which the leader alone hears, takes a worker's `seek` and `attach` on a handle closed in the
task that opened it; and each follower's pair (`worker:<id>`), one handle on each side, carries
everything else. A `MessagePort` cannot cross a `BroadcastChannel`, and a `SharedWorker` hub would
need a fallback where it is missing, so the pairs are named channels.

| Law      | Guarantee                                                                                                                                                                                                                                                                                                                                                                                            |
| -------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Failover | A failover is delivered linearly in the tabs and their watches, however long the successor takes to promote: one `lead` to each worker, then each follower's attach and replay over the door and its pair. No worker beacons: a follower sends one `attach` per term and waits for the next `lead` (`tests/unit/failover.ts`, "a follower attaches once per term however slowly its frames travel"). |
| Request  | A follower's request and its answer each reach exactly one worker; no other worker of the scope is handed either.                                                                                                                                                                                                                                                                                    |
| Watch    | A watch answer reaches each subscriber once and no worker without one.                                                                                                                                                                                                                                                                                                                               |
| Handoff  | Every request a page made settles once: under the term that answered it, replayed to the next when its replay is safe, else indeterminate. A leader opens one pair per follower and term, so no request is handed to it twice or dropped by a reopened pair.                                                                                                                                         |
| Term     | Every frame carries its term: a stale one is dropped, one fence under two leaders fails the scope, a leader that hears a higher term fails, and a reset's next fence rises above the deleted store's.                                                                                                                                                                                                |
| Build    | A frame of another coordination contract fails the scope closed. A worker that has heard no term a probe interval after it seeks asks once on `control`, where a leader of another build hears it.                                                                                                                                                                                                   |

The tabs model (`tests/testkit/browser/tabs.ts`) counts every frame sent, delivered and handled:
`tests/unit/failover.ts` gates a failover at 1x and 10x tabs and watches with a fast and a slow
promotion, `tests/unit/channels.ts` a follower's request at 1x and 10x tabs, a watch answer's
subscribers, and a handoff under drawn schedules.

### Pages

A paginated query reads as Convex's does, online and offline. A page watch's first complete answer
pins the page's end, as Convex's query journal does: a page not done at its `continueCursor`, a
done page at the end of the range, which then grows with every row written past its start. While
the device is connected, a paginated watch answers only from the deployment's copy of its page
(loading until it lands); while it is offline, it answers from the store, which is then the
device's whole truth. So a list read as `usePaginatedQuery` reads one, its pages in order up to the
first still loading (`LoadingMore`), is a gapless prefix of the deployment's order while
connected and of the store's while offline, and a connectivity flip moves it between the two,
never to a mixture (`tests/runtime/pages.ts`, "pages read up to the first loading one are the
deployment's prefix while connected and the store's while offline, across drawn arrivals and
flips"). An answer the store gave before the deployment's copy of the page reached the device is
not complete: a done one pins nothing, so a device that answers before its rows land never pins
its first page to the whole table. Every cursor an application
sees is a device cursor; the deployment's own cursors never leave row sync. A done page's
`continueCursor` is its provisional end, wherever the page first pins, never a key the device may
later contradict: a page chained from it starts at the end of the range until then and re-anchors
in place at the pin, so pages tile whatever order their loads and the first complete answer come
in (`tests/runtime/pages.ts`, "a page chained from a provisional end"). The device sends its
pin with the page's subscription, the deployment's page ends there too, and a pin that moves
reopens the page in place without a row leaving the store. A page member the device holds no id mapping for is a row to adopt, never
a desync: the device lands the row the page carries under a mapping again; no refusal is a resting state: a page the deployment refuses, or the store refuses even after one whole re-read, has its refusal reported once and is asked again, each wait twice the last up to 30 s, until it lands, never on every turn (`crates/remote/tests/driver/rows.rs`). A device keeps a row only while a query it holds lists it or its own write to it is pending: a row an applied settlement wrote that no held page lists leaves the device once every held page has answered at or after the settlement's deployment time (`crates/remote/tests/driver/rows.rs`, `crates/storage/tests/replication/membership.rs`). No run of a page's query asks for more
rows than the device asked for. A row in the store is replaced only by a version read at
a later snapshot: a page's rows carry the snapshot they were read at (the transition or mutation
response that answered them), never one the turn reached afterwards, so an older page staged after
a settlement never overwrites the settled row (`crates/remote/tests/driver/history.rs`,
`a_page_s_rows_carry_the_snapshot_they_were_read_at`).

A page answers from its rows alone. A replicated row keeps its sync state in the reserved field
`embeddedSync`, written by `Mirror` beside the rendered values in the transaction that lands a
group or inserts the row: the lineage id of a row a replica inserted offline, and each
collaborative field's lineage key and the commit of its newest group. A page's answer discloses
exactly that: each row's lineage, and each field's kind, lineage and newest commit
(`latestCursor`), as a lazy manifest for a field no run read. Opening a page reads its rows and
their page membership whatever their fields hold, the edits they had and the rows beneath them
(`tests/server/stored.ts`). A device that accepted a field through that commit holds every group
of it; the fields it is behind on are read together as soon as the page lands, in causal reads of
up to `WIRE_HISTORY_FIELDS` fields each from the cursor each accepted through, so a page of N
fields behind costs ceil(N / `WIRE_HISTORY_FIELDS`) history reads whatever its rows
(`crates/remote/tests/driver/history.rs`,
`a_page_s_history_costs_one_request_per_batch_of_fields_and_stays_capped`). A read names the page
holding its rows, which the deployment runs again as its watch does, and answers each field it
no longer holds for that reader `stale` (`tests/server/authorize.ts`); its fields share one read's
budget of effects, each paged past its cursor. A field the device never held, or one whose log
is collected below its cursor, installs the state image the answer offers instead
(`checkpointRead`, one field a read), so the device catches up and converges
(`a_device_behind_a_field_s_newest_commit_catches_up_and_converges`).

A device keeps each page it holds current by watching it: `embedded:pull`'s `watch` of the page is
a Convex query subscription, which Convex runs again at a snapshot whenever what it read changes,
and the device diffs each answer against the page's held members. `embedded:page` opens a page and
tiles one that no longer fits (`split`); it registers a watched page without holders, so no write
fans to it. The fan and the inbox keep only the pages a device holds without watching them.

| Law      | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| -------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Converge | Once writes stop, every watched page a device holds lists exactly its span's rows, each as the deployment holds it, whatever the writers and devices and however they interleave.                                                                                                                                                                                                                                                                                                                                                                                                 |
| Race     | A watch is a query: it reads at a snapshot and never loses an OCC race to a writer of what it reads.                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Fan      | A write costs the deployment nothing per device watching a page it reaches beyond Convex's own re-runs of those watches; the fan visits only unwatched pages' holders.                                                                                                                                                                                                                                                                                                                                                                                                            |
| Cost     | A watch's re-run costs what the page returns: its rows and their fields within a log factor, never the table beneath them.                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Catch-up | A page a device holds but does not watch (offline, reopened) is caught up by its watch once the device watches again, or by the inbox while it keeps holders.                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Held     | A query's pages leave the device only when the app drops it: a scope written this session names it and a later one does not. A page the store held at open stays held, its rows kept and caught up by the inbox, whatever partial scopes the app writes while it subscribes again, online or offline, so nothing it served leaves under a mutation that reads it. The cost: a query the app never subscribes to again keeps its rows until the partition is reset (`crates/remote/tests/driver/rows.rs`, `a_restored_page_leaves_only_once_its_query_is_dropped_in_the_session`). |
| Taken    | A device takes up a watch's answer only once the answer's merge history is staged or refused; an answer whose history read the socket lost is taken up again on a later turn.                                                                                                                                                                                                                                                                                                                                                                                                     |
| Rebase   | A watching replica's rebased replay is sent again only after a re-read, issued after the verdict, of each held page holding a row it witnessed has landed, never on a page write prepared before the verdict; a replay whose rows no held page holds is sent again at once.                                                                                                                                                                                                                                                                                                       |

### Files

Convex's file storage works on a device as on the deployment, offline included: `generateUploadUrl`
and an upload to it, `ctx.storage.store`, `get`, `getUrl`, `delete`, `getMetadata`, and
`ctx.db.system.get("_storage", id)` with Convex's `{ _id, _creationTime, sha256, size, contentType }`
(a base64 digest). `getUrl` answers `null` only for a file that does not exist; while the device
holds its bytes it answers a device-local URL (`blob:` where the platform has object URLs).

| Law       | Guarantee                                                                                                                                                                                                                                                                                                                                                                 |
| --------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Store     | A blob stored on a device answers its `Id<"_storage">` at once, online or offline. Its bytes, its metadata and its pending upload are one commit of the device store, so a crash keeps the file whole or not at all; `_creationTime` is the store clock, as a row's is.                                                                                                   |
| One id    | A file keeps the id its device minted (`_storage\|…`) there for its whole life, as a row keeps its local id; its upload maps it to the deployment's id, and nothing rewrites a row that names it. Every file read on the device answers the local id and the hosted id it maps to alike, as `ctx.db.get` does for rows, and the deployment only ever sees its own ids.    |
| Order     | A replay never runs ahead of the upload of a file it names: an envelope naming a file whose upload the device still holds waits for it, however many uploads are queued. One naming a file no upload will map settles `EMBEDDED_REJECTED` and is archived, as an unresolved row is.                                                                                       |
| Delete    | `ctx.storage.delete` applies when its mutation commits, and reads answer `null` at once. A file deleted while its upload is held is still uploaded, so replays queued before the delete reach it and the delete's own replay removes it on the deployment; its bytes leave the device once the upload maps it. Deleting a row that names a file does nothing to the file. |
| Integrity | An upload sends exactly the bytes the store recorded, checked by size and sha256 before it is sent; `store(blob, { sha256 })` refuses a blob whose base64 digest differs.                                                                                                                                                                                                 |
| Durable   | A transient upload failure releases the upload for a later turn; nothing is dropped.                                                                                                                                                                                                                                                                                      |

### Offline shell

An app built with embedded loads with no network once it has loaded once; there is no flag and
no API. Every bundler the unplugin adapter serves (Vite, Rollup, Rolldown, webpack, Rspack,
esbuild) emits `convex-embedded-sw.js` at the build's base, precaching every file the build
wrote but source maps (the HTML entry, the hashed JS and CSS, the workers and the WASM), and the
browser `ConvexEmbeddedClient` registers it with `updateViaCache: "none"`. Embedded owns the
origin's service worker. A dev server or watch build emits none, and its client unregisters one
an earlier build left, so nothing answers its modules but the dev server. Metro builds native
apps and has no service worker.

| Law     | Guarantee                                                                                                                                                                                                                     |
| ------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Serving | A precached file is answered from the cache. A navigation goes to the network and, when that fails, to the precached page at its URL or the HTML entry. Everything else, Convex traffic included, is the network's alone.     |
| Atomic  | The cache is named by the content of every file it holds; a new build installs its whole cache or none.                                                                                                                       |
| Update  | A new build's worker takes over as soon as its cache is installed and deletes the old one: a page already open keeps the code it loaded, and the next load runs the new build. No build waits for every tab to close.         |
| Cold    | Loaded once online, the app starts again in a fresh browser process with no network and no server, reads what its device holds, and a write made then reaches the deployment once it reconnects (`tests/browser/offline.ts`). |

### Retention and recovery

A field's latest checkpoint is never collected, and a superseded one is collectable. The log's
payloads below the cut of every state image a kept checkpoint names are collected, and a causal
read from below that floor is answered `stale`, while each group's fact rows (group, context and
clock nodes, about 710 bytes a group) are kept for admitting a stale author, and an actor's binding
to its field is kept apart from the log (`tests/server/log.ts`, counted at 1x and 10x). A `hold` names a field or one checkpoint for a `reason`
(`export`, `read`) until its `expiresAt`. `protocol.collect(fieldId, limit)` and
`protocol.orphans(cursor, limit)` each delete a bounded, resumable slice and never touch what an
unexpired hold names; collection is scheduled by the component, never left to a caller. A reader
whose checkpoint was collected is answered `stale`.

Every push applies the groups it places to the field's arena in its own transaction, once per
field however many groups the commit carries, and publishes the root it reaches as the field's
checkpoint: the checkpoint is always the field's whole state, nothing is left unapplied, and no
scheduled pass, slice or backlog stands between a push and what every read answers. A push reads and
writes the arena leaves its groups touch, never the whole field, and looks its keys up a directory
stride a round, each round in at most `RANGES` index ranges joined across the lightest gaps
(`tests/server/apply.ts`; every push of a 16k-entry field of each kind stays flat and under
Convex's limits, `tests/server/certify`). A field holding a fixed state writes bytes linear in its
history over all its pushes (`tests/server/growth.ts`, 1x and 10x); a sequence, text or tree field
keeps every ordering operation, so its arena grows with its history by the merge law and a push's
bytes plateau once each key it touches has a leaf of its own (`tests/server/plateau.ts`: within
twice between the slices before the history's midpoint and its end, at 2k groups in the server
lane and 8k in the cost lane). Pushes to one field already serialize on
the slot rows they write (a text field's bound row: 3, 21 and about 180 retries for 24, 48 and 96
pushes from 2, 4 and 8 writers, every one applied), and the arena's directory shares that
contention. The arena a checkpoint names is the field's state, and nothing else holds it: every push
applies its groups to it, and it is never rebuilt from history. The arena is persistent: a push
never rewrites a page, it writes a new version of each page it changes (since its commit) and
supersedes the one it read (until its commit), and records the root it reached against its commit
and the log it holds (`roots`), so every root a field keeps reads, through the versions live at its
commit, exactly as the arena stood then, with the same code at the cost of a live read and the
versions superseded since (`tests/server/snapshot.ts`, counted at 1x and 10x of the history
before it). Collection keeps the roots back to the newest one at or below the image floor, as the
log is kept, and deletes the versions superseded at or before the oldest root it keeps, which no
kept root reads, in the same bounded slices as the log. The field's clock (every actor's latest
group and its height) is a trie stored as every context is, in `clockNodes` pages: a page holds a
branch and the branches beneath it that split on the same four bits of actor, at most fifteen,
filed under that branch's hash and checked node by node, so a walk loads a page where it would load
a branch. A checkpoint keeps only the clock's summary, which the arena's causal page names, and a
push places each group as its actor's leaf by rewriting the pages on that actor's path, so the
clock it reads and writes grows with the field's writers by a log factor (`tests/server/clock.ts`,
at 96 and 960 writers). A walk loads what it opens a level of pages at a time, never a branch a
round: admission at the 1,024-change witness bound spends about 1.4 queries a change, and a device
push and a hosted edit there each fit a transaction with half of every limit to spare
(`tests/server/writers.ts`, on an applied antichain). Its pages are keyed by tree position (a prefix of the key's hash bits),
and a leaf splits while it holds more than `LEAF_ENTRIES` entries or `LEAF_BYTES` and merges into
its parent once that fits, so the tree's shape and root are a function of the indexed set alone.
Its directory is paged the same way: a node every `STRIDE` bits of position names the leaves and
child nodes within its span by digest and subtree totals, and the root is the top node's digest,
so no page grows with the tree and a slot read loads one node per stride and one leaf. A push
reads the nodes and leaves its changed keys reach in at most `RANGES` index ranges a round and
writes them by the ids it read. A page that does not digest to the name its node gives it is an
`EMBEDDED_INVARIANT` that stops the push, which writes nothing (`tests/server/apply.ts`).

The arena's values index covers all seven kinds, and at every fold cut it reads as `State`
materializes the history that cut folded: the same table, active containers only, whatever the
delivery order or fold cadence. It holds one entry per slot a group can change: a cell,
a map key, or a set member holds its live contributions (none a retraction or a later contribution
to the slot saw); a count its sum; a container create and every sequence, text and tree operation
its own entry, and a mark one in its text's scope (`["mark", text, mark]`) with its author's
context root and its window frozen as its author held the text. An entry keeps the operation's wire bytes and
height, and a read replays the entries through the one `State`, never a second fold. An
operation's bytes past `INLINE` hex characters are kept in pieces beside its entry
(`["bytes", operation, index]`), so an entry stays small however many contributions a slot holds
or however large one is, and a contribution its slot drops takes its pieces with it
(`tests/storage/pieces.ts`). An ordering operation naming an item its container's order does not
hold, which admitted history never carries, is an `EMBEDDED_INVARIANT` rather than a wrong index.

Beside it, every sequence and text container keeps its walk order (`Order`): its placements and
text runs in the order `State` walks them, in `order` pages that form a B-tree over rank. An item
whose identity hashes to level `k` starts a page at every level below `k`, so a page holds about
32 entries, neighbours in order share it, and the shape is a function of the item set alone. A
page is keyed by the hash of the item that starts it and names its parent; an interior page keeps
each child's digest, items, rendered items and lowest priority. The values entry of each
operation that places an item keeps the leaf it was placed in, its home, written once (and an
insert's, its element's winning placement once a move or retraction touches it). A split moves
the items past its start to the page it starts: each keeps its leaf in a spot entry scoped under
its home (`["s", container/home, item]`), and its page names its home beside it, so a split
writes the spots of the items it moves, which share the homes they were placed in, and never
reads or rewrites their own entries (`tests/server/hosted-cost.ts`, a move that splits a leaf at
1x and 10x the list). Each container's top page is an `o` entry, so the values root names the
order.

A text run keeps the text of its rendered scalars and, for each retracted offset, the
retractions that named it, and an insertion is cut into runs of at most `CHUNK` scalars at fixed
offsets, so a leaf holds a bounded share of the text. A mark's window (`Window`) is frozen when
the mark is folded, read off that order as `State` reads its run: a mark whose named run skips a
scalar its author held covers nothing, one naming no scalar its author held only what it names,
and any other what it names and, between its ends, every scalar whose insertion its author had
not seen; a fixed end holds its furthest named scalar and an expanding one stops beside the
scalar its author held next to it, so a later insertion there falls inside. Scalars never
reorder, so the window holds as the text changes. The order is also the marks' interval index:
a mark is held on each page or item its window holds whole whose parent it does not, an item
boundary cut at each end, so a rendered scalar's candidate marks are those held on its path and
a rich read reads the pages holding what renders and the marks over it, never marks or retracted
history elsewhere. An insertion carries the marks at its place: the anchors a window starts
beside or at, or ends through, record it, so a fold finds the windows its place moves and holds
them again from their anchors, at a cost of the marks there and a logarithmic factor
(`tests/storage/marks.ts`, counted at 1x and 10x of marks and of history elsewhere). A mark
freezes where it is placed in the order, after what precedes it there; when its context is every
group placed before it (it holds as many groups as were placed), its author held exactly what
renders, so its run and its neighbours are read by rank, never walked across a retracted
stretch. Only a mark authored beside concurrent work walks from its run to what its author held,
as the device engine's does. That
order is the
text's projection (`Projection`): a hosted edit reads the scalars it anchors after or before and a
hosted `locate` the scalar at an index from it, and a hosted value read reads the pages
holding what renders, with whatever groups a replay's cut adds applied on top in memory; neither
reads the field's history.

A key naming a slot of one scope (a JSON array of three or more whose first two are strings, as
`["map", container, key]` and `["set", container, member]`) takes its position's first `SCOPE`
(two strides of) bits from its scope's hash, so a container's keys and members share one subtree
that `Tree.scan` reads alone. A sequence item carries its element's value when its JSON fits
`INLINE` bytes: an insert its own, a move its element's while it renders it. The hosted value
read of every other root kind is the arena's `View`: the values index and order the checkpoint
names, with whatever groups a replay's cut adds applied in memory, walked from the root through what renders — a map or
set its scope, a cell or count its entry, a sequence or text the rendered items of its order —
so it costs what renders and a logarithmic factor. A tree keeps each operation in its
container's scope (`["tree", container, operation]`), and the view lays the tree out from that
scope alone by the cycle law `State` applies, so it costs the container's operations, never the
field's history. A field the arena cannot render is an `EMBEDDED_INVARIANT`, never a rebuild.

A replica that never held a field pulls its state image instead of its history. The image (`crates/merge/src/image.rs`,
`component/merge/image.ts`) is what the arena's values index holds at a checkpoint, grouped by the
group that wrote it at that group's height, each count's sum, and the clock: every actor's latest
group with its height and the context it stood on, those tries whole. It is written by
`protocol.image` off the push path, read off the checkpoint's arena and stored clock, and
named by its own blob, which never changes: a replica paging it reads one image or is answered
`stale`. Each push carries the newest image onto the checkpoint it writes, and a new one is due
once the history applied since is at least the image's size and `IMAGE_FLOOR_BYTES`, so writing
images costs the history once over and a cold pull reads the state and at most that much history
past it (`tests/storage/pull.ts`, counted at 1x and 10x). A replica standing on an image knows
each actor's latest group at its cut, and every group past it it placed; so a pulled effect carries
(`learned`, each effect self-contained) only the facts and contexts of groups its witnesses name
at or below the cut that their actor placed another after, which a stale author's witness names.
The device learns it before admitting the effect and keeps what it learned beside the stored
image, so a hydration learns it again. A device that holds the field
when a newer image arrives rebases: it installs the image and admits each held group past its cut,
having learned what that group's witness names from its own clock, at the cost of the image and
those groups, never the history it held. A checkpoint holds no history: it is the arena, the clock,
its cut in the log and how much log it has applied, beside the newest image. A field before its first
image is pulled as its log, which is kept whole until an image stands on it. A device reads a
field's history whole however long it grows: hydration reads its effects a bounded page at a
time, and a pulled checkpoint arrives in hash-verified chunks up to the size it declares, so
neither is refused for its length (`crates/storage/tests/field/history.rs`, counted at 1x and
10x; `crates/remote/tests/driver/merge.rs`).

A revision restore is a write, never a reinstated history: a revision holds values, a restore
patches them over the row, and the field's history keeps every group that ever landed. Nothing a
revision carries is admitted as a group of its own (`tests/runtime/savepoint.ts`,
`tests/remote/savepoint.ts`).

A replica restored from an older copy of its store can push below its reclaimed sequence; that push
is refused as `EMBEDDED_REPLAY_RECLAIMED`, and the replica settles those envelopes as rejected, takes
a fresh `replicaId`, and pushes the rest.

### Identities

`runnerId` routes a transient local browser or process. `replicaId` is a durable internal delivery
identity. `actorId` is a field's writer and owns its group counter. `convexClientHeader` is
only the `Convex-Client` header value. Applications never create, persist, or authorize with any of
them.

### Contracts

A contract identity guards one boundary between things built or deployed apart. `tool contract`
derives every identity from what a compiler, the encoder, or the declaration (`packages/embedded/src/contract/declaration.ts`, evaluated by Node) says, never from source text:
comments, formatting and body-only refactors never rotate one, and an edit to a signature or a
declaration cannot fail to. There is no hand-kept version number to forget.

| Contract  | Guards                                                                  | Digest of                                                                                                                                                                                                                                                                                                                                                                                |
| --------- | ----------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `wire`    | a device's artifact against a deployment (`EMBEDDED_PROTOCOL_MISMATCH`) | `WIRE_DECLARATION`'s transport surface (with the endpoints' validator digests) and its checkpoint and replay bounds; the sha256 of the frames the Rust encoder writes for the fixed drawn set (`crates/merge/examples/drawn.rs`, run at derivation time); rustdoc JSON of the `merge` crate's wire and frame items; the declarations `tsc` emits for the TypeScript frame and wire codec |
| `storage` | the package's JavaScript against its native or WASM artifact            | rustdoc JSON of `node` and `storage` (public item paths and signatures), and the declarations `tsc` emits for the binding's import closure                                                                                                                                                                                                                                               |
| `mobile`  | the Expo JavaScript against the mobile library                          | rustdoc JSON of `mobile` (private items too: the crate is the bridge), the Expo side's emitted declarations, and `MOBILE_DECLARATION`'s bridge `operations`                                                                                                                                                                                                                              |
| `browser` | tabs and workers of different bundles coordinating one store            | the emitted declarations of the coordinator protocol's import closure: its frames and its `Channel` layout                                                                                                                                                                                                                                                                               |

The rustdoc projection drops docs, spans, source order and rustdoc's numeric ids and names every
type by its canonical path; `cfg(test)` and `testkit` items are absent because rustdoc builds
without them. Declarations are emitted with comments removed. A generated identity that appears
in its own surface (a public constant, a literal type) is masked, so the derivation is a fixed
point. A unit test pins the declaration's validator digests to the exported Convex validators, and the
generated Rust dispatch and `MobileOperation` hold both sides of the mobile bridge to the declared
operations. A store's physical layout is not a contract: the store derives its layout identity at
runtime from the DDL it creates (`StoreContract`) and refuses a store written under another as
`incompatible`: `EMBEDDED_STORE_INCOMPATIBLE`, with the store preserved until the application resets
it. Writes the old store never sent cannot be offered across a layout change.

Do not add compatibility aliases, numeric identity forms, hand-maintained protocol versions, or
translation paths for retired layouts; an incompatible artifact or store is rebuilt.

## Shape

One design system holds in TypeScript and Rust. Data is a record; behaviour is a class. A shape
that only carries values is an `interface` (Rust: a `struct` with derives) and stays a frozen plain
object; anything with methods or state is a `class` (Rust: `impl` blocks). No method bags returned
from functions.

Python (`tools/`) follows the same rules: behaviour is a class, one receiver per file, with
noun.verb methods (`Budget.acquire`, `Jobserver.open`); data is a frozen dataclass; the only
factory is a `@classmethod open(...)` for construction that does I/O; a decoder is a
`@classmethod decode` returning the value or `None`; a module exposes its class, with no
module-level state or scattered free functions; and a command is a class whose `run` (or each
of its `verbs`), marked `Command.line`, is the typed signature Typer builds its command line and
Rich help from; a command's module loads only when it runs or help lists it.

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

Tests live in a crate's `tests/`, never in `src/`: no `*_tests.rs` or `tests.rs` under `src/`,
and no `#[cfg(test)] mod x;` or `mod tests;` pointing at a file. A small inline `#[cfg(test)] mod`
stays only for a pure private helper with no other seam. A test reaches internals only through the
crate's `testkit` feature: small read-only hooks behind `#[cfg(feature = "testkit")]` (work
counters, chunk state), absent from the contract like the rest of the testkit code. The layout
mirrors the source domains: one integration binary per domain, `tests/<domain>.rs`, declaring its
one-word modules as `#[path = "<domain>/<name>.rs"] mod <name>;`, with shared helpers under
`tests/support/`. Every folder and file below `tests/` is one lowercase word named for what it
tests, never for the tool that runs it (no `hegel_`, `_tests`, `test_`, underscores or hyphens);
TypeScript test files follow the same rule. Release cost gates live in each crate's `bench`
and `cost` binaries (`tool test rust --cost`), and process-exclusive gates in `bench` and `cost`.
`tool check shape` enforces this (`.ast-grep/rules/no-test-module-file.yml`,
`tools/src/tool/core/layout.py`, whose list of not-yet-moved paths, `tools/layout.json`, only shrinks and is read from the tree it checks).

No path is quadratic. Every read, write, sync, fold, admission and recovery path costs work
bounded by what it touches or returns times a logarithmic factor, never by the product of two
sizes (history × marks, table × lookups, keys × pages). Each such path carries a counted scaling
gate, a Hegel property over the scaling law (see Cost gates): drawn workload shapes, one dimension
multiplied tenfold (or sixteenfold), asserting the counted work grows no faster than that
dimension allows, on both engines where both implement it. A scaling gate varies every size the
path could multiply, including the distinct writers per field as well as the history. A new path
lands with its gate, and a quadratic path found in existing code is a bug fixed red-first, never a
slow test.

Each behaviour has one implementation. Applying a merge field's groups to its arena is the
component's (`Fields.apply`, in the push that places them); the device engine installs images and
replays tails, and never builds an arena. A second implementation standing beside the product one as a "reference" or
"oracle" is dead code: Hegel properties are the oracle, and a test asserts a law over drawn
inputs, parity between the engines on the same bytes, or the product path.

## Size

Every shipped artifact should be as small as it can be, and speed is never bought with size without
a measurement (brotli bytes beside the counted bench). One Rust source builds four artifacts: the
browser WASM, the Node addon, and the iOS and Android libraries. The browser WASM is the one users
download, so it sets the bar.

How Rust turns source into bytes decides the size; this is advice for writing it:

- The build. `[profile.release-wasm]` links the whole program at once (`lto = "fat"`) and
  optimizes for size (`opt-level = "z"`); `[profile.release-native]` is `release` with fat LTO for
  the Node addon and the mobile libraries. `tool build wasm` also rebuilds `std` size-optimized
  (`build-std`, `optimize_for_size`) and runs `wasm-opt -Oz`, leaving one-caller inlining to LLVM.
  A shipped artifact builds through `cargo rustc --lib --crate-type cdylib` (`staticlib` for iOS),
  never `cargo build`: beside the `rlib` crate type the crates' own tests link, cargo silently
  drops the profile's LTO. `tool build` reads the root rustc invocation back from cargo's `-v` log
  and fails unless the profile's opt-level, LTO, codegen-units, panic and strip (and for wasm,
  `build-std` with `optimize_for_size`) were applied, and fails if `wasm-opt` left the module
  unchanged. Those settings shrink each function but cannot merge copies or split a large one, so
  the code's shape decides what is left.
- Monomorphization. A generic function is compiled once per distinct type argument, and a closure
  is its own type, so a method taking `F: FnOnce` is copied at every call site. A generic function
  is a thin shell that converts its arguments and calls one non-generic body. Closures reach that
  body as `&mut dyn FnMut` or `&dyn Fn`. `dyn` is the default off a hot path; a hot path stays
  generic only where a counted bench shows it pays. This keeps the receiver shapes above, such as
  `store.transaction(|txn| ..)`, at one compiled body.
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

Size is measured, never gated: no test, validate step or landing fails on bytes, and no lane is
sent back to shrink. `tool size` breaks every artifact down (by crate, module and function, the
generic bodies copied many times, and what moved since main's last report), `tool land` prints the
browser module's move in its summary, and the TUI's Size screen drills into the report.
Optimization is deliberate work the report drives, never a limit a change must pass.
