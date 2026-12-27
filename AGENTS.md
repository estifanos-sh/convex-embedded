# Code comments

Do not write narration comments. A comment that restates the next line or explains a diff is
noise. Write one only for a non-obvious constraint, invariant, reason for an unusual approach, or
reference to the relevant specification. Match the surrounding comment density.

# AGENTS.md - Convex Embedded

A local-first runtime for Convex applications: plain Convex queries, mutations, pagination and
file storage run on a device's own durable store (browser, Node, Bun, iOS, Android) and replicate
with a Convex deployment. What the code must do is [`docs/spec`](docs/spec/index.md), one
derivation graph: nine of the eleven principles are its roots (`from: []` in
`docs/spec/principles.yaml`; Explicit and Usage are corollaries), every spec rule derives from them (a `from: []` outside the principles is a gap to re-root or delete), and
some rules carry a `machine` that Lean checks. How code is written is `docs/engineering`, outside
the graph. Patterns and procedures are skills (`.agents/skills`, linked for
Claude Code under `.claude/skills`); load the ones your task touches:

| Skill                  | Load it                                                                                                                                                                                                                                                                                     |
| ---------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `primitives`           | before designing or writing anything in `crates/`, `packages/embedded/src`, `packages/swift` or `packages/kotlin` that keeps state or a phase, renders rows, syncs peers or adds a keyspace, Origin kind, index or table: which primitive to build on, its cost, never a parallel structure |
| `spec-map`             | before changing or reviewing behaviour in `packages/embedded/src` or `crates/`: which spec file governs which code                                                                                                                                                                          |
| `code-patterns`        | before writing or reviewing TypeScript in `packages/`, `tools/` or `demos/`: the Shape rules by example, and the review checklist                                                                                                                                                           |
| `rust-patterns`        | before writing or reviewing Rust in `crates/`: views and `Txn`, generic shells, errors, async, codec, memory                                                                                                                                                                                |
| `cpp-coding-standards` | before writing or reviewing C++ or ObjC++: the C++ Core Guidelines (upstream, verbatim); `cpp-patterns` overrides it                                                                                                                                                                        |
| `cpp-patterns`         | before writing or reviewing C++ or ObjC++ in `packages/platforms/react-native/cpp`, `ios`, `android`: boundaries, FFI ownership; overrides `cpp-coding-standards`                                                                                                                           |
| `spike-method`         | before measuring, benchmarking or settling a design question, and for the decisions already closed                                                                                                                                                                                          |
| `lanes-and-landing`    | when starting, finishing or landing a lane, or resolving a jj conflict                                                                                                                                                                                                                      |
| `web-frontend`         | before writing or reviewing React in `demos/notes/web`                                                                                                                                                                                                                                      |

Convex itself: read `node_modules/convex/AGENTS.md` and the docs in `node_modules/convex/docs/` first;
they match the installed version.

## How a task runs (owner, 2026-11-26: iterate as fast as possible)

1. Find what already does it: search the area (`rg`, `fallow dupes --near <path>`,
   `fallow inspect --file <path>`), then reuse or extend that primitive or receiver. Write new code
   only when nothing fits.
2. Read the code your task names and the spec rule it cites. A change that adds or changes a
   protocol message, a durable row, or a state or wait that two processes share is designed first,
   modelled second and coded last (owner, 2026-12-23): one page comparing designs by their states,
   messages, disclosure, cost and what they delete; then a Lean model that proves the properties
   and reproduces the failures it replaces (`spike-method`, Model in Lean first); then the change.
   A review finding that names a state the model lacks goes back to the model, never to a patch.
   Four rounds of review are the most one piece of work gets, counted across every renamed branch
   (owner, 2026-12-23): a fourth that finds a fault means the core design is wrong, so the work
   stops, its failing traces become the new design's cases, and no fifth patch is written.
   A commit counts its rounds in a `Review: <n>` trailer, and one that moves the wire or link
   identity or a record layout carries its Lean change or a line `Model: none, because …`.
   Anything else: write the change.
3. Compile once, at the end: `cargo fmt`, `vp fmt`, `cargo clippy -p <touched crate>
   --all-features`, `vp check`. A failing build is fixed and built once more. A check that passed is
   not run again on code that hasn't changed.
4. Red first, green after: the lane's own row, once before the change and once after. Beyond it, only
   the rows your task names, likewise, and at most your domain's `--race gates --rows <group>`. A red
   row is reported, not chased. The oracle's seeds and the gates run behind `main`.
5. Never run the oracle beyond the one case your task names, another race, a sweep,
   `vp run checks`, a platform build, a simulator, a live run on cloud previews (the release
   audit's alone) or a deploy. A change to a codec or a hash domain carries the files
   `node tools/generate.ts` writes for it; every other change runs no generator and leaves
   generated files out, `node tools/spec/emit.ts`'s Lean among them: the landing regenerates and
   checks (`lanes-and-landing`, Land).
6. Report what changed, what ran and its numbers, and what was not measured.

A bare `cargo` build needs the C sources once: `node tools/build.ts sources`.

## Layout

- `packages/embedded` (npm `@estifanos-sh/convex-embedded`), `src/`: `client` (the client, the
  shell over the core's runs), `runtime` (the shim QuickJS runs), `storage` (binding to the Rust
  store), `worker` (the browser, Node and Bun worker runtime), `browser`, `node`, `bun`, `native`
  (React Native host), `bundler` (unplugin, Vite, Metro), `server` (replicated builders),
  `component` (the Convex component; `component/sequenced` the sequencer), `keyrings`, `sequence`
  (what the component still runs of the engine in TypeScript), `peer` (peer sessions), `local` (device-only function types),
  `schema`, `lib`, `contract`, `devtools`. `bench/` there: the bench.
- `packages/platforms`: the platform packages, `darwin-arm64` and `linux-x64-gnu` (addon, pack
  compiler) and `react-native` (the React Native module; C++ in `cpp/`, `ios/`, `android/`).
- `crates/`: `value` (codec, `Value`), `lsm` (storage engine), `storage` (the store), `seal`
  (end-to-end sealing), `sequence` (the engine's Rust port), `remote` (replication driver),
  `endpoint` (peer endpoint, sans-I/O), `binding`, `node` (Node/Bun addon, browser module), `host`
  (native host loop and the iOS/Android library; C ABI and JNI are feature-gated modules), `kernel`
  (the core and its handlers), `icu`, `pack`, `runtime` (QuickJS-ng): the 14 product crates, listed
  in `docs/content/architecture/crates/index.md`. Their only bench feature is `counters`, which
  `tools/build.ts` refuses in a shipped build. `relay` is no product crate: the relay an operator runs, its own
  Cargo workspace.
- `bench/` (never shipped): `core`, `driver`, `merge`, `peer`, `store` (one bench binary a
  domain over `trace`) and `heap` (counting allocator). `tools/derive`: the contract derivations.
- `packages/kotlin`, `packages/swift`: the Android and iOS libraries over the core.
- `demos/notes`: one notes app (`convex/`, `local/`, `lib/`, `web/`, `native/`, `swift/`,
  `android/`). `lean/`: the executable models and proofs the trace races check against.
- `tools/`: `generate.ts`, `build.ts`, `sources.ts`, `backend.ts`, `citations.ts`, `contract/`,
  `hooks/`.
- `docs/content` (published), `docs/spec` (the specification, YAML rules by Convex concept),
  `docs/engineering` (`shape.yaml`, `size.yaml`, `lexicon.yaml`).
- A file headed `Generated by tools/generate.ts. Do not edit.`, and every `_generated/` and
  `_embedded/` directory, is generated: never hand-edit it.

## Principles

Every design question is decided by these, in order; the spec is their consequence. A question
one of them answers is decided, not asked: until the stable release a new public API shape or
protocol change is decided by them too, and only a new error code no existing one fits, a paid
service or credential, or shared infrastructure goes to the owner.

1. [Convex is the specification](docs/spec/principles.yaml): plain Convex behaves as Convex's does;
   offline differs only as a rule states. A model of Convex refuses what Convex refuses.
2. [One clean path](docs/spec/principles.yaml): one implementation per behaviour, with no fallback,
   arbitrary number or threshold. A size may decide what is kept, never what an answer means. A
   step's size may divide work, never change its result or refuse it. A shape two functions exchange
   is declared once, and both take that declaration.
3. [Events, never elapsed time](docs/spec/principles.yaml): every wait ends on an event it names; no
   timeout, poll or probe. A count decides only what it counts.
4. [Reads are deterministic](docs/spec/principles.yaml): a shown answer changes only with its version or the pending writes.
5. [No write is lost](docs/spec/principles.yaml): an accepted write is applied exactly once or refused with a typed code, save three named exceptions. A write carries the state its writer was shown and is applied against it.
6. [Authorization is the application's code](docs/spec/principles.yaml): outside an `e.audience` room, a sync answer carries no value that no answer of the reader's queries held.
7. [Cost is what is required](docs/spec/principles.yaml): a path costs what it must read, write or return; a quadratic is a bug.
8. [Typed and measured](docs/spec/principles.yaml): Embedded's failures are typed codes; size is reported, never gated. A new fault is one named case in the oracle, or in its domain's gate where the oracle cannot drive it, citing its rule.
9. [Nothing ships for compatibility before release](docs/spec/principles.yaml): a layout change deletes the old path.
10. [No state is implicit](docs/spec/principles.yaml): a value valid only in some combinations of its fields is one sum type.
11. [Usage decides a trade-off](docs/spec/principles.yaml): between costs, follow the calls the product actually makes.

The linked file holds each one's full text, in this order; read it before deciding by one.

## Lanes

- A small change goes straight to `main` after one check of what it touched: no branch, review or
  batch (`lanes-and-landing`, which says what is not small).
- A sweep is a lane: it works in its own orb from `main@origin`, pushes `rift/<name>` to `origin` and
  sends the coordinator the hash, and the coordinator lands it.
- Push only when asked, except a small change and your own `rift/` branch.
- jj is the interface; raw `git` only where jj has none.
- Commits carry no co-author trailers.
- Temporary artifacts (hand-offs, notes, logs) never go in the tree: `/tmp`.

## Conventions

What is marked **enforced** fails a check: fix it, never work around it. The per-edit hook
(`tools/hooks/conventions.ts`) reports the lint, shape, copy and format findings on each save. The
rest is **review**: only a reader checks it. The skills show each rule in real code.

- **Behaviour is a class, data is a record.** Enforced in `packages/embedded/src`: no exported
  object literal with methods and no returned one, no class of statics but `decode` and `encode`,
  no `createX`, `buildX`, `bindX` or `makeX` function, no `static of`, `make`, `init` or `create`,
  one exported class a file, no stage flag beside a `state`, no module `let` a function writes, no
  `let` a kept closure writes, no empty module `Map` or `Set`. Review: construction is `new` and the
  one factory `static open(...)` for I/O; `noun.noun.verb`; builders are the only higher-order
  functions; a long-lived process is a class with a `state` union; one observable, `Signal<T>`;
  lifecycle is `open`/`close`; no other module state or side tables.
- **States, not branches** (review; `docs/engineering/shape.yaml`, Machines): a transition is a pure
  function from state and input to the next state and an effect. A case that seems to need an `if`,
  a flag or a guard means the state type is wrong: change the type. A rebuild lands with fewer loops
  and fewer decision points than the code it replaces, and reports both counts; moving one into an
  iterator chain, a helper or another language removes nothing.
- **Clean boundaries** (review; `docs/engineering/shape.yaml`, Boundary): a subsystem owns its state
  alone, and the rest reach it only through its input and effect types.
- **Decoders, not predicates**: `X.decode(input)` returns the value or `undefined`; no `is*`,
  `normalize*`, `to*`, `from*`. **No casts**: no `any`, `!` or value `as`.
- **Reuse, never copy** (principle 2; enforced): the per-edit hook reports a copy, and `vp run dupes`
  refuses a clone its baselines in `tools/dupes` do not hold.
- **Fewer, more general**: a change to the spec or `docs/engineering` leaves them fewer and more general,
  never longer for the same behaviour. Merge rules with one cause; split a rule with two. Examples,
  histories and numbers the code or another rule states are deleted; a rule the code no longer
  follows is deleted, not kept for history.
- **A spec rule states one behaviour a reader can falsify in one reading.** Reasons, residuals and
  proofs go to `lean/` or `docs/content`.
- **Falsities die on sight**: a rule, comment, doc line or test expectation that is false is
  deleted or corrected in the change that finds it, never noted for later or left with a TODO.
- **Typed errors** (enforced): `lib/error.ts` alone constructs an `Error`.
- **Time**: through `lib/time.ts` or a host adapter, and every Rust core call receives
  `value::Time`. Enforced for `Date.now`, `performance.now`, `performance.timeOrigin`, `new Date()`
  and `SystemTime::now`; the rest is review.
- **Hosts**: code React Native reaches avoids what Hermes lacks (enforced for the
  change-array-by-copy methods, `Blob`'s `arrayBuffer` and `stream` and `Object.groupBy`; the rest
  is review); the
  bench's stock iroh and tokio never reach shipped code (enforced by `vp run engines`).
- **Rust** (enforced by clippy and `.ast-grep`): return errors, never panic; no `anyhow`; nothing
  printed on a success path; error construction `#[cold]`, `#[inline(never)]`, `#[optimize(size)]`;
  the replication driver holds no `async`, executor, channel, lock or thread. See `rust-patterns`.
- **One implementation**: the engine is `crates/sequence`, which the component runs as WebAssembly.
  What `src/sequence` still ports, the chunk core and the log's rows, changes with it until the
  module takes it over; no reference copies.
- **Docs** (enforced by `tools/citations.ts`): links and backticked repo paths name tracked files;
  a spec rule is cited by its id (`{@link Held}` in TypeScript, `docs/spec/sync/pages.yaml, Held`
  in Rust).
- **Lexicon** (review, save `-ing` names and `assert`): verbs and receivers in
  `docs/engineering/lexicon.yaml`.
- **Dependencies**: a range in the pnpm catalog or `[workspace.dependencies]`, a named catalog only
  where a platform pins a version apart; `vp`, `vp exec`, `vpx`, never `npx`. Shipped artifacts build
  only through `tools/build.ts`; never change `[profile.release]`.

The notes demo is documentation: the example people copy to build a scalable Embedded app. It uses
idiomatic Convex and works within Convex's limits by design (every list paginated or provably
bounded, every write touching a constant number of rows), with no workaround for an Embedded bug;
a bug found there is fixed in Embedded.
Demo apps surface client errors directly, never catch `EMBEDDED_*` codes, and never re-subscribe on
reconnect to mask core behaviour.
