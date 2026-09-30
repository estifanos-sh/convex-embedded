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
repeatable. Reach for the row below before writing a script or editing generated output.

| Job                                                         | Tool                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              | Command                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| ----------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Orchestration (everything that drives the other toolchains) | uv + Python (`tools/`, the `tool` command; ruff, ty)                                                                                                                                                                                                                                                                                                                                                                                                                                                              | `uv run tool --help` lists every command; each row below names its own. Rust owns the crates, TypeScript owns `packages/embedded/src`, its tests, the demos and the Convex functions, and `tool` owns what manages them: a script that drives cargo, copies artifacts, or runs lanes is a `tool` command, never a new TypeScript or shell script. Every CI workflow step and `package.json` script runs `uv run tool <command>`: a workflow keeps only setup actions and the `npm publish` and `npm dist-tag` registry writes, and a script exists only as a hook another program calls (`prepare`, `prepack`, the EAS build hooks), never to restate a `tool` command. Python style is ruff with every rule selected (`select = ["ALL"]` in `tools/pyproject.toml`); an ignore names the project policy it serves, and every other finding is fixed. Ruff also owns every convention it can express: banned escape hatches, each allowed only in its owner (`subprocess` in `core/shell.py`, `print` in `core/screen.py` through T201 (`Output` shows everything through it with rich: a header, a line per command that spins then turns ✓/✗ with its time, ⧗ for a wait on a lock or slot and who holds it, framed failure blocks and error panels, a closing line; plain text when stderr is not a TTY or `NO_COLOR` is set), `sys.exit` in `cli.py`, `os.path` nowhere, `tempfile` in `Workspace`, which keeps every log, report and lock in the checkout's own `target/tool` and every temporary directory under `$TMPDIR/convex-embedded/<checkout key>`), absolute imports, strict type-only imports, and pylint and mccabe limits pinned at the current worst function. ast-grep owns what ruff cannot express, such as no module-level function and file naming. `uv run tool check py` runs ruff format and check, ty, and the `tools/tests` suite                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Version control, isolated work, integration                 | jj, primary (colocated; the repo is a jj workspace)                                                                                                                                                                                                                                                                                                                                                                                                                                                               | `jj status`, `jj diff`, `jj log`; see "jj workflow" below. `uv run tool stack <lane-or-rev>... [--onto <rev>]` stacks the lanes linearly onto the local `main` by default (`trunk()` names the never-pushed remote), moving each named revision and only its ancestors the destination lacks; a lane name means its `rift/<lane>` bookmark, else its working copy when that is not empty, and is refused otherwise: a commit no other work builds on is rebased and keeps its change id, and one another commit or workspace builds on is copied (`jj duplicate`) with a warning naming the workspace, so nothing outside the stack is rewritten; a later stack of that lane finds the copies already in the destination (a version of the same change, a commit `jj evolog` shows was rewritten from it, or the same description with every line its patch changes outside the generated files, so an integration fixup or regenerated contracts keep the match), moves only the rest and abandons the originals still visible; a commit with the same title that is not a copy is warned about as a near match and stacked again; it then resolves it bottom-up, regenerating every generated-file conflict, and stops at the first hand-written conflict                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Lane workspace                                              | `tool lane` over jj                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | `uv run tool lane <name> [--base <rev>]` adds a jj workspace at `~/dev/.rifts/convex-embedded/w-<name>` (or `$CONVEX_EMBEDDED_LANES`), copies every `.env.local`, runs `pnpm install --offline`, builds `dist` through the cached `build:ts` task (about 2 s cold; `vp check` resolves the package through it, and the lane's tracked generated files already match), and names its change `rift: <name>`, so `validate --changed` passes on a fresh lane without `tool generate`; it records the commit it started on as the bookmark `base/<name>`, which jj carries through every rewrite of that commit and `tool stack` deletes once the lane lands                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Definition of done for a lane                               | `tool validate --changed`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         | `uv run tool validate --changed` runs the contract check, rustfmt, `vp check`, clippy (both feature sets, test targets included), the Rust tests the change affects, and the vitest lanes it can break side by side (the gates cached as in the full run), then cargo-mutants over the change once every one of them passed, and writes one report; a lane is done when it passes. `Vitest.affected` (`tools/src/tool/suite/vitest.py`) is the one table from changed paths to lanes (`unit`, `storage`, `runtime`, `server`, `surface`, `demo-unit`; any other package path selects every one), and a selected lane runs on the native build (`surface` on the WASM build too); the browser projects need a browser and `remote` a deployment, so only the full validate runs them                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Setup                                                       | `tool setup`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | `uv run tool setup` writes `.env.local`, installs the Playwright browsers and records the deployment URL; `--mobile` reports the iOS and Android toolchain; `--browsers <chromium\|webkit>...` installs only those browsers with their system dependencies, as a CI runner needs                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Format                                                      | oxfmt via vp; rustfmt; ruff                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | `vp fmt`; `cargo fmt`; `uv run ruff format tools`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Lint and type check                                         | vp (oxlint + tsgolint); TypeScript 7 (`tsc` is the Go compiler; there is no TypeScript 6); clippy; fallow                                                                                                                                                                                                                                                                                                                                                                                                         | `vp check`; `cargo clippy -p <crate> --tests`; `uv run tool check` runs every static gate, grouped by language: `contract`, `shape`, `ts` (`vp check`), `py` (ruff, ty, pytest), `dead` (fallow), `rust` (rustfmt, clippy); or name some: `uv run tool check dead rust`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    |
| Shape rules                                                 | ast-grep (`sgconfig.yml`, `.ast-grep/rules/`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | `vp run shape` fails on an exported object literal with methods (`no-namespace-object`) and on a module-level function under `tools/src/tool` other than `cli.py`'s `main` (`no-module-function`); `uv run tool check shape` runs it; `ast-grep run --rewrite` for mechanical rewrites                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| TS tests                                                    | vitest via vp, run by `tool test`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 | `uv run tool test <lane>`: a vitest project (`unit`, `demo-unit`, `storage`, `runtime`, `server`, `surface`, `cost`, `remote`, `demo`, `soak`, `gauntlet`, `wal-fence`), `browser`, `bun`, `smoke`, `stress`, `mobile <ios\|android>`, `expo` (the Expo demo's node tests over the built addon), or `rust` (below); no lane runs the default ones. `--built` runs the browser lane over `dist` as it is (a CI job's downloaded artifact), and `--require-deployment` fails before running when no deployment URL is configured, so a missing CI secret never passes as skipped hosted tests. A lane fails when its JSON report (kept at `target/tool/vitest/<project>.json`) is missing or shows a failure, a skip, or no test at all; its counts come from that report, never from a hand-kept number. A test run holds the checkout's built package shared (`target/tool/dist.lock`) and `tool generate`, `tool build` and `vp pack` hold it exclusively, so a rebuild waits for running lanes and never swaps `dist/` under one                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| Rust tests                                                  | cargo-nextest (`.config/nextest.toml`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | `uv run tool test rust` runs the workspace; `--changed` only the crates the working-copy change (`jj diff`) touches and their dependents; `--cost` the release-profile cost gates; every run is under a private TMPDIR and fails if it leaves an entry there; arguments after `--` go to nextest; `cargo nextest run --no-fail-fast -p <crate>` for one crate. Timing and cost gates run alone by config, so do not retry or serialize them by hand; never plain `cargo test` for suites (it stops at the first failing binary). Tests build on the optimized dev profile in `Cargo.toml` (about 5x faster runs); a test that fails only there is a race or a cost bug it exposed, never a reason to deoptimize                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Full validation                                             | `tool validate`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | `uv run tool validate [name]` runs every step (install, generate, gates, native, wasm, deploy, Rust, every lane, each browser project, smoke) as a dependency graph: a step starts once what it needs has passed, so independent steps run at once under the budget. A step whose inputs (the tracked files it depends on, fingerprinted with generated contract IDs masked) are unchanged since it last passed is a `hit` and does not run; `--no-cache` runs everything and still records verdicts. `--dev` is the development loop: one host build and the Node lanes, with the limits certifications at a tenth of their size; the WASM, size, deploy, hosted and browser steps run in the full validate before `main` moves. On a terminal it redraws one table of the graph (each step waiting, running with its current command and test count, or done) and ends with a summary table; it writes `report.json` and `summary.txt` from nextest JUnit and vitest JSON to `target/tool/validate/<name>`; `--no-deploy`, `--skip <step>...`, `--only <step>...`. Only the integration workspace runs the deploy step                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Machine budget                                              | `tool budget` (`tools/src/tool/core/budget.py`, `jobserver.py`, `lock.py`), shared by every `tool` process on the machine from any lane                                                                                                                                                                                                                                                                                                                                                                           | Builds draw from one machine-wide GNU make jobserver: a named FIFO (`--jobserver-auth=fifo:`, GNU make 4.4; cargo reads it since rust-lang/cargo#11767) under `~/.cache/convex-embedded/budget`, holding `tokens` (default: the core count). `tool` hands every cargo it runs `MAKEFLAGS="-j --jobserver-auth=fifo:<path>"` with `CARGO_MAKEFLAGS` and `CARGO_BUILD_JOBS` unset, because cargo honours an inherited jobserver only when `-j`/`build.jobs` is unset; cargo, rustc codegen (rustc book, "Jobserver"), build scripts and `cc` then share one pool, and `tool` holds a token for cargo's implicit one. A FIFO keeps its bytes only while open, so one detached owner (`python -m tool.core.jobserver`, an `flock` on `owner.lock`) holds it, refills it to `tokens` whenever no build holds `users.lock` (so tokens a killed build took come back), and exits after 10 idle minutes. Work that does not speak the jobserver takes a slot, an `flock` on `slot-<n>.lock` the kernel drops on exit or kill (default 3 slots of cores/3): nextest `--test-threads` (`NEXTEST_TEST_THREADS`), vitest `--maxWorkers`, cargo-mutants `--jobs` and fuzz. `tool mutants` takes `--jobs` slots (default half), and `tool validate` holds none itself. Each build holding a token names itself in `builds/<pid>-<n>.lock`, which its descendants inherit, so a wait for tokens names the builds that hold them. `Budget.exclusive` (a wall-clock measurement) holds every slot and waits for every token, never measuring on a partial drain: while no live build holds the missing tokens (a killed build took them) it hands back what it holds so the owner can refill, and after 20 minutes without them all it refuses and names the builds that kept them: each step that runs tests takes its own slot while it runs, so no lane stalls every other. Configure with `CONVEX_EMBEDDED_BUDGET_{SLOTS,CORES,TOKENS,DIR}` or `config.toml` (`slots`, `cores`, `tokens`) in the budget directory; `uv run` passes the environment through. Background QoS (`taskpolicy -b`, which confines work to the 12 efficiency cores behind `hw.perflevel1.physicalcpu`) is not applied: unmeasured                                                                                                                                                                              |
| Test strength                                               | cargo-mutants                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | `uv run tool mutants` scores the working-copy change (written to `target/change.diff`, which `tool test rust --changed` reads too): in a lane, the commits above its `base/<name>` bookmark, so unlanded work it started on is never scored as its own; without that bookmark, or once it is no longer below `@`, it says so and scores everything since the lane's fork with the integration checkout; `uv run tool mutants --file <file>` a module. Tests are assumed green (`tool validate --changed` runs them first), so the baseline is skipped and the timeout fixed at 120 s; up to `cores/3` mutants run in place, more across `cores/3` tree copies; an in-place pass holds the checkout's tree alone (`target/tool/tree.lock`), which every other `tool` command and `validate` step holds shared, so nothing reads a tree with a mutant in it (copies share it while they copy); each mutant is judged by its own crate's tests, survivors again by merge and storage together, and what survives both by their `cost` and `bench` binaries too: the nextest `mutants` profile leaves those binaries out, and `mutants-cost` runs them. Verdicts come from cargo-mutants' `mutants.out`, never its exit code alone (3 means a timeout, whether or not others were missed); each later pass judges exactly the previous pass's missed mutants, dropping a caller's `--re` and keeping its `--exclude-re`, and the run passes only when the last pass missed none. A timeout cannot be told from a mutant the tests caught by looping forever, so it counts as caught; the report lists every timeout so a slow test can be found. Every missed mutant gets a law-derived test or a documented exclusion. `uv run tool mutants --missed` re-scores only the mutants the last run in this checkout missed (read from `target/mutants.out`), named as the `--re` set through every pass; with no earlier run, or once one of them has left the change, it says so and scores the whole change. `tool validate --changed` keys its mutants step on the Rust sources and the change's diff, and records in its cache (`mutants.scoring.json`) what each run scored, what it missed, and the non-test sources and diff it scored; while only tests changed since a run that missed some, it re-scores just those, and any other source change scores the whole change |
| Generated code (contracts, component API, bindings)         | `tool generate`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | one step regenerates the contracts, runs Convex component codegen (against the package's local anonymous backend, one lane at a time, never the shared cloud deployment), and rebuilds `dist` through the cached `build:ts` task. Run it after any change to package source; never hand-edit `_generated/`, `src/contract/generated.ts`, or other generated files. `uv run tool contract` alone regenerates the contracts (see Contracts) and `uv run tool check contract` verifies                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Release packaging                                           | `tool release` over npm                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | `uv run tool release <step>`: `build-version`, `prepare`, `platforms`, `verify-platforms`, `pack-platforms`, `pack`, `verify`, `verify-tarball`, `qualify`, `published-readme`, and the workflow's own gates: `gate` (whether a run builds, its mode, ref and tag), `source` (the pinned commit), `digest`, `tag` (the release tag bound to the package digest), `preview` (the GitHub prerelease), `resolve`, `stage-platforms` and `stage` (verified directories for `npm publish`), each writing its step outputs; `publish.yml` runs them and keeps `npm publish` and `npm dist-tag` itself                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Native / wasm / mobile artifact                             | `tool build` over cargo, cargo-ndk and wasm-opt                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | `CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 uv run tool build native` locally (`--features testkit` for the equivalence hooks); `uv run tool build wasm` for the browser build (`--testkit` for the memory gates); `uv run tool build mobile <ios\|android\|verify>`; `uv run tool build all` is what `npm pack` ships. Cargo's incremental build is the cache; never delete `dist/` to force one. Never change `[profile.release]`: the shipped profiles inherit it and the cost gates build it; how a shipped artifact builds, and what `tool build` verifies, is under "Size"                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Hosted deploy (root / test fixture)                         | Convex CLI, run outside the sandbox                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | `vp exec convex dev --once` from the repo root, and from `packages/embedded/tests/fixture` for the remote lane                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| Demos                                                       | `tool demo`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | `uv run tool demo <dev\|build\|preview\|upload\|deploy>` for the browser demo, `uv run tool demo <dev\|ios\|android\|export> expo` for Expo, `uv run tool demo convex` for `convex dev` after a package build; both demos share one backend under `demos/app` (`convex/` functions, `local/` device-only functions), which the root `convex.json` names for the Convex CLI                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                 |
| Benchmarks                                                  | `tool bench`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | `uv run tool bench <suite>`: each suite (`run`, `causal`, `size`, `fold-cost`, `merge`, `engine`, `linear`) is a subcommand with its own flags (`uv run tool bench run --smoke --layer memory`, `uv run tool bench causal --rounds 1`, `uv run tool bench size --compare <report.json>`), which `tool bench <suite> -h` lists. `linear` shows a table per browser, each workload's fastest subject marked, and holds every budget slot and jobserver token while it measures (`Budget.exclusive`), so other lanes' tests, mutants and build jobs wait instead of skewing its wall-clock rows; it refuses rather than measure while a build keeps a token, and each browser's report records under `quiet` the tokens held as the measurement began and ended and any other heavy process it saw outside the budget (a cargo, rustc or test runner), which the run also prints                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Compile cache                                               | sccache via `~/.cargo/sccache-rift`                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | automatic: the wrapper strips the checkout path from cache keys, so a crate built in one rift is a hit in every other. Keep `CARGO_TARGET_DIR` unset or inside the checkout                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |
| Snapshot pins (Rust)                                        | insta                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                             | `cargo insta test -p <crate>` then `cargo insta review` (or `cargo insta accept` after reading the diff); never edit a `.snap` or an expected digest by hand                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Engine parity and merge laws (Hegel)                        | `tool laws`; `tool laws --long`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | histories are drawn as step lists, authored once in Rust by `merge::testkit::History` (`testkitMergeAuthor` from TypeScript), and read by both engines, which must agree on value, verdicts and refusal codes. The lane pass is derandomized; `--long` runs parallel workers on distinct seeds (`HEGEL_SOAK`, `HEGEL_SEED`, `HEGEL_CASES`, `HEGEL_DB`). A divergence is an engine bug, reported with its shrunk history; no fixture is added for it                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Fuzzing (codec and admission)                               | cargo-fuzz (`crates/fuzz/`)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       | `uv run tool fuzz [decode_group\|update_decode\|admission\|checkpoint_page\|cross_index\|device_restore\|all] [seconds]`; seeds are the fixed Hegel-drawn set of histories (`crates/merge/examples/drawn.rs`), generated at run time. A crash is a finding: fix it and pin the input as an explicit example in the law it breaks                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| Dependency versions                                         | the pnpm catalog (`pnpm-workspace.yaml`) and `[workspace.dependencies]` (root `Cargo.toml`)                                                                                                                                                                                                                                                                                                                                                                                                                       | every version is a range in one of those two tables; a `package.json` names `catalog:` and a crate `workspace = true` plus its features, never a version. Nothing is held: `uv run tool update [rust\|package\|demos\|tools]...` (every scope when none is named) moves each to its latest release, and what that breaks surfaces in the following `uv run tool validate`. `rust` owns the cargo dependencies, `Cargo.lock` and the dated nightly (its rustdoc JSON is what the contract IDs digest), and recreates rust-lld's libLLVM link for a new nightly; `package` owns every catalog entry a non-demo workspace declares, shared ones included, those manifests' ranges and patches, sets each `@vitest/*` to exactly what vite-plus pins so the lock never holds two, and installs the Playwright browsers when Playwright moved; `demos` owns the ranges only the demos declare and the Expo SDK set, which `expo install --fix` aligns and the update folds back into the catalog; `tools` owns the uv lock. `rust` and `package` then run `tool generate`, and `rust` records the third-party size baseline (see Size), naming each crate that moved                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            |
| Unused dependencies                                         | cargo-machete                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     | `cargo machete`; remove what it reports once the build and tests pass                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| Task caching                                                | Vite Task (`vp run`), not just/turbo/nx                                                                                                                                                                                                                                                                                                                                                                                                                                                                           | only the TypeScript build is a task (`build:ts` in `packages/embedded/vite.config.ts`); cargo's incremental build caches the Rust artifacts. `vp run --last-details` explains a miss; `vp cache clean` resets                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| Cost gates                                                  | work counters and allocation counts                                                                                                                                                                                                                                                                                                                                                                                                                                                                               | assert on counted work, not wall time; wall-time gates flake under load. No test asserts wall time: protocol timing is asserted in simulated time (fake timers, the tabs model, `StepClock`) or as counts and order, and a test's timeout is only a hang guard; `tool check shape` refuses a wall-time assertion (`.ast-grep/rules/no-wall-time-assert*.yml`), and any clock read in `tools/tests`, whose tests wait on the condition itself (a `select`, a join, a process exit)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                          |
| Memory gates                                                | `testkit::Heap` (`crates/testkit`), the one counting allocator: bytes, blocks, live and peak per thread and per process. Chosen over `dhat`, whose testing mode is one process-global profiler that backtraces every allocation, so parallel tests cannot each measure their own thread. Memory lints in `[workspace.lints.clippy]`. Leak gates in `crates/storage/tests/cost/memory.rs` (a reopened store, a repeated checkpoint) and in the browser on the `--testkit` WASM artifact, which exports `Heap.read` | `#[global_allocator] static HEAP: Heap = Heap::new();` then `HEAP.measure(\|\| ..)` in a Rust gate; `cargo clippy --workspace --all-targets --all-features`; `uv run tool build wasm --testkit` then `vp test run --config tests/vite.config.ts --project browser tests/browser/memory.ts` from `packages/embedded` (a store reopened in one instance and a watch opened and stopped must return live heap bytes to their baseline)                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |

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

A mutation edits a field with `ctx.db.field(table, id, field)`: the field's editor, typed by the
schema, whose verbs are the root kind's authoring verbs (`insert`, `retract` and `mark.assign` on
text; `add` on count; `add` and `retract` on set; `assign` and `retract` on a document's root map,
beside a noun per container kind that creates one and edits one it targets) and
`group.visibility.assign`, which shows or hides an earlier group of the field's writer. It is the
one write path: there is no client-side authoring, no staged transaction, and no update bytes an
application forwards. Every `ctx.db.field` of one field in one mutation answers the same editor.
A verb returns the identities it names, as `ctx.db.insert` returns an id: the group is fixed at the
editor's first verb, so an identity is final once returned, a later verb of the same mutation
targets or anchors on it, and the mutation may return it. The client's mutation result carries the
committed identity; offline it resolves at once, and the deployment's replay returns the same one.

Every write names stable positions only: `start`, `end`, or `before` / `after` a scalar, element or
placement. An index is never an argument to a write. An application that holds an index turns it
into a position with the field's read API: `locate` answers the scalar a text, or the element a
sequence, renders at an index, from the field as it stood before the mutation. `ctx.db.field` in a
query is that read API alone.

A mutation's edits to a field are one group: the device engine authors it under the field's writer
when the mutation commits, with the plan's bases and requirements judged there. It holds at most 256
commands on the device and the deployment alike (`EMBEDDED_INVALID_ARGUMENT` past that). A mutation that
throws authors nothing and spends no counter. A read of the row later in the same mutation sees
the edits made so far, as Convex reads a mutation's writes: the device previews the field with
the plan so far, and the deployment asks `protocol.preview` for it with a hosted job's plan or the
first operations of the carried group placed on it. A row the mutation itself inserts has no lineage yet, so its fields are edited by a later
mutation (`EMBEDDED_INVALID_ARGUMENT`). The group is carried with the replayed mutation as an effect
`{ op: "merge", updateHash }` in the order the mutation first took each editor; the deployment's
replay of the same handler consumes it for each edited field and admits its bytes as they are,
never authoring it again, so its identities and counters are the device's. It admits them only as
the group the handler's verbs author: each operation the deployment can compile from the plan is
the carried one byte for byte, in order, and the plan's requirements are the frame's in number;
what the device read from its own order (a container's end, the unit before another) and the
marks and moves it placed are taken as carried. Any other group is refused
`EMBEDDED_MERGE_EFFECT` once the commit's witnesses hold; a replay whose own reads moved settles
as the conflict or rebase they are, since the device's run of the handler authored it from what
the device held then. A replay whose handler
edits a field no carried effect answers is refused `EMBEDDED_MERGE_EFFECT`; an identity the plan
names outside the field and epoch it edits is `EMBEDDED_INVALID_ARGUMENT`. A `locate` records the
field as a read of the mutation, so a replay whose field moved since is `EMBEDDED_REBASE`.

A mutation no device ran (an internal or scheduled mutation, a cron, or an action through
`ctx.runMutation`) edits with the same `ctx.db.field`, and locates a text's scalars the same way (a sequence's
`locate` is answered on a device only). Its group is fixed by the component's `protocol.writer` (the field epoch's hosted writer
at its next counter); when the handler returns, `protocol.edit` authors each edited field's plan as
that group, reading its anchors from the field's order and tail, in the mutation's own transaction,
and places it through the same admission as a device's group. A mark, a move, a requirement, a
basis, an insertion before a tree node, and the end of a tree the plan did not create are
`EMBEDDED_UNSUPPORTED` there, as is an anchor while the field's order cannot answer it. A replayed
device mutation never authors as the hosted writer.

Authorization is ordinary code in the application's query and mutation handlers. A client opens a
field to read it with `client.doc({ query, args })` (`text`, `count`, and `set` alike): the query
checks access and returns the field's capability. Every edit is the application's own mutation,
which checks access again. The component's admission is the one judge of what a group contains;
the hosted mutation alone holds the application schema, so a set member outside the declared
member validator is refused there as `memberSchemaMismatch`, and the device store refuses it the
same way.

| Law         | Guarantee                                                                                                                                                            |
| ----------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Identity    | A job authors as its field epoch's hosted writer; it cannot name, and no device can claim, that actor (`actorMismatch`).                                             |
| Idempotency | A hosted mutation's idempotency is the mutation's own: Convex runs a scheduled mutation once.                                                                        |
| Atomicity   | The group and the mutation's row writes commit or roll back together.                                                                                                |
| Counter     | A refused or rolled-back authoring spends no counter.                                                                                                                |
| Concurrency | Two jobs authoring one field serialize under OCC; a group derived from a stale snapshot is refused `duplicateIdentity` at placement, never forks the writer's chain. |
| Convergence | A job's group merges with concurrent device groups exactly as a device's would.                                                                                      |

### Conflicts

A `contribution` is one retained assignment to a slot (a cell, or one map key). `operation.list`
pages a slot's contributions in the default projection's priority order, each with its own
`disposition`: `current` (rendered), `concurrent` (no live contribution's author saw it, and the
projection prefers another), `replaced` (a live contribution's author saw it), or `retracted`.
A retraction covers every contribution to its slot that its author saw and had not seen covered —
the groups its context names and its own group's earlier operations, since a group applies in
order — whether or not that contribution rendered, so a replaced one and one publishing a dormant
container are covered too; a container published and retracted in one group is never live, and
the slot reads the same under every delivery order.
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
(a discarded placement no live placement saw stays maximal). A placement slot's conflict always
holds the placement its element or node renders at, even when a refused placement saw it; every
placement of an element or node a retraction took out — its own, or for a node an ancestor's,
which takes the subtree with it — is `retracted`, and its conflict is empty. A text-mark slot is one scalar and one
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
- Tree cycle: authoring refuses a move whose cycle the author can see; a cycle that arrives
  concurrently or forged renders by the cycle law (`treeCycle`).
- Epoch: a restore re-keys content into a new epoch; a token or group from another epoch rejects
  (`foreignEpoch`), and a device behind installs the new checkpoint and settles as
  `EMBEDDED_REBASE`.
- Lineage: a field's lineage key is the provisional key of the insertion that created its row
  offline, else its final key. Every pull discloses it, and a replica scopes every token it mints
  to it. A token minted under a superseded key is `scopeMismatch`; there are no aliases. A field
  neither this replica's insert nor a pull has disclosed is `EMBEDDED_LINEAGE_PENDING`: nothing
  authors, commits, hydrates, or restores into it, and no group names the unscoped key.
- Field scope: a group belongs to one field and epoch, and an actor writes one field at one epoch.
  Every group frame names its field's canonical lineage key beside its epoch. A token from another
  field is `scopeMismatch`, a forged one `unknownIdentity` or `unknownGroup`, and every ingest path
  refuses a frame whose lineage key is not its field's canonical key as `foreignField`, including a
  group delivered to the wrong field before its own.
- Row deletion: deleting a row detaches its fields; their history is kept for the revisions that
  can restore the row, nothing renders or pulls it, and a group that reaches it is `targetNotLive`.
  Values in other rows that name it are application data and never cascade.
- Bounds: an inline field's projection holds at most 1024 fields per object, 8192 items per
  array, and 1 MiB of JSON (`fits`, measured alike in both languages); an update that would cross
  one is `limitExceeded` and lands nothing, on the deployment and in a device's local write alike.
  A projection that crosses one anyway (a device's pending groups merged with pulled ones, or a
  hosted field whose slot rows a restore or visibility group ended) reads and stages as
  `limitExceeded`, never as an untyped error. A paged field is never projected into
  its row, so it has no projection bound; its reads are paged. A row is one Convex document and
  holds the same bounds whole (its fields, every inline projection among them, by the same
  `fits`): a device write or a hosted replicated mutation whose row would cross one is
  `limitExceeded` and writes nothing, instead of failing untyped at the deployment's commit.

### Admission laws

A verdict is a function of a group's bytes and its causal past, never of delivery order or of the
path it arrives by; every ingest path in both languages gives it the same code.

- Identity: a refusal claims no identity. A refused frame leaves nothing held under its group id,
  so a later frame with that id is judged on its own bytes.
- Precedence: a context leaf naming a frame later in the same update is `dependencyCycle`; else a
  leaf naming the group itself or a later group of its actor is `selfDependency`, whatever else the
  context names; else a gap in the actor's counters is `actorChain`.
- Context: a root must digest the leaves its frame carries, at the frame's epoch. A group whose
  leaves name a group not yet placed is withheld; once every one is placed, its context resolves or
  the group is `contextMismatch`. A path that trusts a checkpoint's placement still checks each
  root against its leaves; hydration replays only frames the store verified when it first held
  them and hashes nothing.
- Empty: an update carries at least one frame; empty bytes are `truncated` on every path.
- Requirements: a requirement is judged against the field before its own group lands, so evidence
  the group itself contributes never holds; authoring refuses it as `requirementNotHeld`.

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
  the text's terms. The deployment keeps the rendered text as a plain copy in the app row (the
  field is `v.optional(v.string())` in the hosted schema), written in the transaction that lands
  the group — a replayed device mutation, a hosted `ctx.db.field` edit, or the row's insert — so
  Convex's own index covers it; a hosted read never sees the copy, and plain-read witnesses skip
  it as they skip every collaborative field. A device search and a hosted search over the same
  rendered titles agree (`packages/embedded/tests/browser/search.ts`, offline and online).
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
where it redacts any other error. A caller branches on the code, never on a message. A write the
deployment settled without applying rejects a same-id retry with its settlement code
(`EMBEDDED_CONFLICT`, `EMBEDDED_REJECTED`, `EMBEDDED_DIVERGENCE`, `EMBEDDED_INADMISSIBLE`,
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

Plain fields commit server-first by compare-and-swap. A replay re-runs on what the deployment holds
and applies only while every plain field it read or wrote still holds what its device read: a
point read witnesses the top-level fields the handler touched, a patch the fields it writes, and a
replace, a delete, or an enumeration of the row the whole row. A replay the application's handler
refuses there is `EMBEDDED_REJECTED`; otherwise one whose witnessed fields moved is
`EMBEDDED_CONFLICT`, and the first committed value stands. Collaborative fields merge and never
conflict. Mutations resolve locally; nothing waits on a verdict.

A refused write is never lost, and it is recovered through revisions alone:

| Law      | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                         |
| -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Archive  | A replay settled `EMBEDDED_CONFLICT`, `EMBEDDED_REJECTED`, `EMBEDDED_INADMISSIBLE` or `EMBEDDED_DIVERGENCE` keeps, on its device, one revision per row it wrote or whose field it edited: the row's after-image (none for a row whose fields alone it edited) and the bytes of every group it authored there.                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| Origin   | The revision's origin is `conflict` for a conflict and `rejected` for every other refusal.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| Conflict | A conflict is an authorized write that lost the race, so the deployment keeps it too, in the settlement's transaction, for every row its own run of the handler wrote, except a version the deployment's row already holds.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| Denial   | A write the application's handler, admission or a divergence refused is never stored on the deployment, which would hold what it denied: its revision stays on its device alone.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| One id   | The deployment names the revision it kept to the device, which lists its own copy under that `revId` in the transaction that settles the write; a revision the deployment never kept is listed under the device's archive id. A replica holds one row per `revId`, whichever copy reached it first.                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| Replicas | A revision the deployment holds replicates like any row: a page of the application's replicated query that reads a row's revisions (`revisions(table).list` or `get`) discloses each one it returns, with its groups' bytes, and every revision the row gains, changes or loses re-runs that page. So every replica whose query reads the row's history pulls it, holds it offline and lists it under the one `revId`, and nothing is disclosed that the query would not return.                                                                                                                                                                                                                                                                  |
| Restore  | `restore` of a `conflict` or `rejected` revision is an ordinary replicated mutation: it marks the revision `active` where it is held, writes its value over the row (or deletes it) through the ordinary write path, and authors each kept group's operations through `ctx.db.field` as the field's one fresh group, judged on the field as it stands. Its replay carries the revision and its groups, so the deployment replays a restore of a write it never held; an id the table types in the value names the restoring replica's row on the device and the hosted row on replay. The refused bytes are never offered again. A kept group of an epoch a restore has since replaced is refused `foreignEpoch` and the restore authors nothing. |
| Empty    | A savepoint restores exactly the fields it names; a field it names empty, or one the deployment never held, restores as empty on both sides, and an empty field has no checkpoint.                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                |

Every collaborative group a refused write authored also stays held on its device as `Rejected`,
bytes and all.

`flush` fences local durability only. `close` is idempotent and terminal; a store's close fences
every deferred commit and runs its shutdown checkpoint, and rejects rather than drops a failure. A
failed durable sync ends the store instance: that call answers `EMBEDDED_COMMIT_INDETERMINATE`,
every later call answers `EMBEDDED_STORE_ENDED`, and the owner reopens the same path.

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
read by `connection.get` and observed by `connection.subscribe`. Diagnostics are spans published to
`trace.subscribe` when they open and close; connection state is never derived from one. A listener
observes a committed transition and cannot change it by throwing.

### Pages

A paginated query reads as Convex's does, online and offline. A page watch's first complete answer
pins the page's end, as Convex's query journal does: a page not done at its `continueCursor`, a
done page at the end of the range, which then grows with every row written past its start. Every
answer is complete except a done answer given before the deployment's copy of the page reached the
device: it says only what the device holds so far, and pins nothing, so a device that answers
before its rows land never pins its first page to the whole table. Every cursor an application
sees is a device cursor; the deployment's own cursors never leave row sync. The device sends its
pin with the page's subscription, the deployment's page ends there too, and a pin that moves
reopens the page in place without a row leaving the store. No run of a page's query asks for more
rows than the device asked for.

### Retention and recovery

A field's current epoch — every effect and group row, and its latest checkpoint — is never
collected. A superseded checkpoint and every row of an earlier epoch are collectable, except while
a retained revision needs them. A `hold` names a field epoch or checkpoint for a `reason`
(`restore`, `export`, `read`) until its `expiresAt`. `protocol.collect(fieldId, limit)` and
`protocol.orphans(cursor, limit)` each delete a bounded, resumable slice and never touch what an
unexpired hold names; collection is scheduled by the component, never left to a caller. A reader
whose checkpoint was collected is answered `stale`.

A fold execution folds whole commits of a field's tail until it has spent `FOLD_OPERATIONS`
(operations plus frames), so at most that budget and one commit, and reschedules itself while more
remains: it reads and writes the arena leaves one slice touches, never the whole field. A push
schedules one when a group lands at a `FOLD_EVERY_HEIGHT` multiple or carries
`FOLD_OPERATIONS / FOLD_EVERY_HEIGHT` operations, so one writer's unfolded tail stays under the
budget. The arena a checkpoint names is
derived and never served: its pages are keyed by tree position (a prefix of the key's hash bits),
and a leaf splits while it holds more than `LEAF_ENTRIES` entries or `LEAF_BYTES` and merges into
its parent once that fits, so the tree's shape and root are a function of the indexed set alone.
Its directory is paged the same way: a node every `STRIDE` bits of position names the leaves and
child nodes within its span by digest and subtree totals, and the root is the top node's digest,
so no page grows with the tree and a slot read loads one node per stride and one leaf. A fold
reads the nodes and leaves its changed keys reach in at most `RANGES` index ranges a round and
writes them by the ids it read. A checkpoint without an arena (a restore's, or one whose arena held a finding) is rebuilt
by a resumable pass over its frames in slices of the same budget (`protocol.arenaBuild`, one
`builds` marker per field) and published onto the checkpoint it catches up with.

The arena's values index covers all seven kinds, and at every fold cut it reads as `State`
materializes the history that cut folded: the same table, active containers only, whatever the
delivery order, fold cadence, or rebuild. It holds one entry per slot a group can change: a cell,
a map key, or a set member holds its live contributions (none a retraction or a later contribution
to the slot saw); a count its sum; a container create and every sequence, text and tree operation
its own entry, a mark with its author's clock. An entry keeps the operation's wire bytes and
height, and a read replays the entries through the one `State`, never a second fold. A group the
index cannot keep (a visibility control, an entry past `ENTRY_BYTES`, or an ordering operation
naming an item its container's order does not hold) leaves the index absent for that build rather
than wrong.

Beside it, every sequence and text container keeps its walk order (`Order`): its placements and
text runs in the order `State` walks them, in `order` pages that form a B-tree over rank. An item
whose identity hashes to level `k` starts a page at every level below `k`, so a page holds about
32 entries, neighbours in order share it, and the shape is a function of the item set alone. A
page is keyed by the hash of the item that starts it and names its parent; an interior page keeps
each child's digest, items, rendered items and lowest priority. The values entry of each
operation that places an item keeps the leaf it sits in (and an insert's, its element's winning
placement once a move or retraction touches it), and each container's top page is an `o` entry,
so the values root names the order and a fold rewrites those entries in the leaves it touches
anyway. An element, sequence-range or text-range requirement is judged from the order, the
bounded tail and the update's earlier frames: it reads a values leaf per identity it locates and
one page per level, never the container's size or history. A field whose checkpoint is smaller
than a walk reads is judged by folding it.

A text run keeps the text of its rendered scalars, and an insertion is cut into runs of at most
`CHUNK` scalars at fixed offsets, so a leaf holds a bounded share of the text. That order is the
text's projection (`Projection`): a hosted edit reads the scalars it anchors after or before and a
hosted `locate` the scalar at an index from it, and a hosted value read reads the pages
holding what renders, each with the tail applied on top; neither folds the field. A group whose
order work (the scalars its retractions and marks name, the runs its insertions place) reaches
`FOLD_GROUP_OPERATIONS` schedules a fold and is folded even alone, so the tail a read applies
stays bounded by the fold cadence in that work too.

A key naming a slot of one scope (a JSON array of three or more whose first two are strings, as
`["map", container, key]` and `["set", container, member]`) takes its position's first `SCOPE`
(two strides of) bits from its scope's hash, so a container's keys and members share one subtree
that `Tree.scan` reads alone. A sequence item carries its element's value when its JSON fits
`INLINE` bytes: an insert its own, a move its element's while it renders it. The hosted value
read of every other root kind is the arena's `View`: the next fold's values index and order,
computed in memory over the unfolded tail, walked from the root through what renders — a map or
set its scope, a cell or count its entry, a sequence or text the rendered items of its order —
so it costs what renders and a logarithmic factor. A tree has no projection yet, and a field
whose root reaches one, or a reference whose create is not in its owner's group, folds.

A revision restore reinstates only a consistent cut of history its field admitted: every group of
the snapshot is byte-identical to one the field holds at the snapshot's one epoch, and every group
any of its contexts names is in the snapshot. A snapshot is carried by whoever created the
revision, so its bytes prove nothing alone. Otherwise the restore is refused and lands nothing:
groups of two epochs are `foreignEpoch`; a group the field never held there (never delivered, or
another field's or epoch's) `unadmitted`; a held identity with other bytes (a forged context)
`duplicateIdentity`; a missing predecessor `unknownDependency`. The component judges against the
groups it admitted, a device against those it holds (its checkpoint and every unrejected group),
so a device refuses as `unadmitted` what it has not pulled; both give any snapshot one verdict.

A replica restored from an older copy of its store can push below its reclaimed sequence; that push
is refused as `EMBEDDED_REPLAY_RECLAIMED`, and the replica settles those envelopes as rejected, takes
a fresh `replicaId`, and pushes the rest.

### Identities

`runnerId` routes a transient local browser or process. `replicaId` is a durable internal delivery
identity. `actorId` is a field epoch's writer and owns its group counter. `convexClientHeader` is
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
| `browser` | tabs and workers of different bundles coordinating one store            | the emitted declarations of the coordinator protocol's import closure                                                                                                                                                                                                                                                                                                                    |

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
binary (`tool test rust --cost`), and process-exclusive gates in `bench` and `cost`.
`tool check shape` enforces this (`.ast-grep/rules/no-test-module-file.yml`,
`tools/src/tool/core/layout.py`, whose `PENDING` list of not-yet-moved paths only shrinks).

No path is quadratic. Every read, write, sync, fold, admission and recovery path costs work
bounded by what it touches or returns times a logarithmic factor, never by the product of two
sizes (history × marks, table × lookups, keys × pages). Each such path carries a counted scaling
gate: the same drawn workload at 1× and 10× (or 16×), asserting the counted work grows no faster
than the input, on both engines where both implement it. A new path lands with its gate, and a
quadratic path found in existing code is a bug fixed red-first, never a slow test.

Each behaviour has one implementation. Folding a merge field's history into a checkpoint is the
component's (`Fields.fold`, run off the push path by `protocol.foldRead` / `foldWrite` in
`FOLD_OPERATIONS` slices); the device engine replays checkpoints and tails and
never folds. A second implementation standing beside the product one as a "reference" or
"oracle" is dead code: Hegel properties are the oracle, and a test asserts a law over drawn
inputs, parity between the engines on the same bytes, or the product path.

## Size

Every shipped artifact is as small as it can be, and speed is never bought with size without a
measurement (brotli bytes beside the counted bench). One Rust source builds four artifacts: the
browser WASM, the Node addon, and the iOS and Android libraries. The browser WASM is the one users
download, so it sets the bar.

How Rust turns source into bytes decides the size, so write for it:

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

The size gate holds this: `tool size wasm --check`, and the `size` step of `tool validate`. The
baseline, `tools/size.json`, records the bytes of each of our crates (the workspace members) and
every function of theirs over 16 KB, beside the third-party crates and std. The gate judges our
code: one of our crates that grows more than 2%, or a new function of ours over 16 KB, fails.
Third-party crates and std are judged only through the whole module's total, with the same 2%;
a total that shrinks always passes, and `tool update` records their new bytes itself, so an
upgrade never fails on an upstream crate's growth. A shrink lowers the baseline. An oversized
function is split, never waived. `twiggy` attributes a WASM build by function and crate, and
`cargo bloat` does the same for native.
