# Code comments

Do not write narration comments. A comment that restates the next line or explains a diff is
noise. Write one only for a non-obvious constraint, invariant, reason for an unusual approach, or
reference to the relevant specification. Match the surrounding comment density.

# AGENTS.md - Convex Embedded

A local-first runtime for Convex applications: plain Convex queries, mutations, pagination and
file storage run on a device's own durable store (browser, Node, Bun, iOS, Android) and replicate
with a Convex deployment. Only what the code cannot tell you lives here. What the code must do is
[`docs/spec`](docs/spec/index.md), and how it is written and built `docs/engineering`; patterns and
procedures are skills (`.agents/skills`, linked for Claude Code under `.claude/skills`), loaded
when relevant:

| Skill                  | Load it                                                                                                                                             |
| ---------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `embedded-laws`        | before changing or reviewing behaviour in `packages/embedded/src` or `crates/`: which spec file governs which code                                  |
| `code-patterns`        | before writing or reviewing TypeScript in `packages/`, `tools/` or `demos/`: the Shape rules by example, and the review checklist                   |
| `rust-patterns`        | before writing or reviewing Rust in `crates/`: views and `Txn`, generic shells, errors, async, codec, memory; overrides `rust-best-practices`       |
| `cpp-coding-standards` | before writing or reviewing C++ or ObjC++: the C++ Core Guidelines (upstream, verbatim); `cpp-patterns` overrides it                                |
| `cpp-patterns`         | before writing or reviewing C++ or ObjC++ in `packages/embedded/cpp`, `ios`, `android`: boundaries, FFI ownership; overrides `cpp-coding-standards` |
| `spike-method`         | before measuring, benchmarking or settling a design question, and for the decisions already closed                                                  |
| `lanes-and-landing`    | when starting, finishing or landing a lane, or resolving a jj conflict                                                                              |
| `web-frontend`         | before writing or reviewing React in `demos/notes/web`                                                                                              |
| `convex`, `convex-*`   | Convex itself; read `demos/notes/convex/_generated/ai/guidelines.md` first                                                                          |

A rule marked **enforced** fails a check below, and the per-edit hook
(`tools/hooks/conventions.ts`, wired in `.claude/settings.json` and `.codex/hooks.json`) reports
it on the file an agent just saved, with rustfmt drift, a narration comment, and a new cast. Fix
it; never work around the check.

## Layout

- `packages/embedded`: the one npm package, `@estifanos-sh/convex-embedded`. `src/client` is the
  client, the shell over the core's runs (`core-runner.ts`) and the watches; the functions
  themselves run in `crates/kernel/src/handlers`; `src/runtime` is the shim QuickJS runs, Convex's
  runtime (its globals, the handler port, the pack's chunks), which `crates/runtime` loads; `src/storage` is the binding
  to the Rust store; `src/worker` the worker runtime the browser, Node and Bun share (its leader,
  remote, protocol, and the page's port); `src/browser` the page's runner, OPFS, the WASM boot and
  the tabs coordinator (`coordinator/`); `src/node` and `src/bun` the worker thread's host and its
  main-thread client; `src/native` the React Native host, with its C++ TurboModule in `cpp/`, `ios/` and `android/`; `src/bundler` the unplugin, Vite and Metro
  adapters; `src/server` the replicated builders and the deployment's run of a record or page
  (`server/device` is what a device bundles); `src/component` the Convex component
  (`component/sequenced` the sequencer, `component/keyrings.ts` the keyrings members' devices append to); `src/keyrings` the generated `_embedded/keyrings` module's functions; `src/sequence` the engine's TypeScript port; `src/schema`,
  `src/lib`, `src/contract` (declarations the contracts digest), `src/devtools`. `bench/` holds
  the bench (`bench/SPEC.md`) and the compatibility gate (`bench/compat`). Package entrypoints
  are `src/*.ts`.
- `packages/kotlin`: the Android library (Gradle), the Convex Android SDK's API over the core
  through JNI (`crates/host/src/abi/jni/mod.rs`); `src/main/kotlin/dev/convex/embedded/wire` holds the
  generated wire types.
- `packages/swift`: the iOS library (SwiftPM), the Convex Swift SDK's API over the core through
  the C ABI (`crates/host/src/abi/c/mod.rs`), which `Sources/ConvexMobile/Core.swift` alone calls;
  `Sources/ConvexMobile/Wire` holds the generated wire types beside their hand-written `Codec.swift`.
- `crates/`: `value` (the binary codec and Convex `Value`), `lsm` (the storage engine), `storage`
  (the store: keyspaces, views, fields, search, query), `seal` (end-to-end sealing: device keys,
  keyrings and their signed logs, wraps, sender records, envelopes; the kernel holds its device
  seed and sealing stream, the rest wired into no shipped crate yet), `sequence` (the engine's Rust port),
  `remote` (the replication driver), `endpoint` (the iroh-compatible peer endpoint, sans-I/O: the
  native loop carries its relay over a byte stream, the browser module over the worker's WebSocket), `binding` (the generated call table), `node` (the Node and
  Bun addon and the browser module), `host` (the native host loop: the core's serial thread, its
  inbox and its one timer; and the library iOS and Android link, its C ABI (`abi-c`) and JNI
  (`abi-jni`) each a feature-gated module, `abi::c` and `abi::jni`), `kernel` (the core, its handlers), `icu`, `pack` and `runtime` (the QuickJS-ng runtime and its pack compiler; ICU4C and QuickJS-ng are not in the tree: their patches and licenses are, the sources are fetched), `heap` (the counting
  allocator, never shipped), `bench-*` (every Rust bench and gate, never shipped, one binary a
  domain over `bench-trace`: `bench-store`, `bench-driver`, `bench-core`, `bench-merge`,
  `bench-peer`, `bench-gate`; `bench` the browser benches' module), `derive` (the contract
  derivations `tools/generate.ts` digests). Crates are cut by interface, never by platform: an ABI is a feature-gated module
  of `host`, not a crate of its own.
- `demos/notes`: one notes app. `convex/` (its backend, which the root `convex.json` names),
  `local/` (device-only functions), `lib/`, `web/` (React and Vite), `native/` (React Native, an Expo app),
  `swift/` (SwiftUI over `packages/swift`), `android/` (Jetpack Compose over `packages/kotlin`).
- `tools/`: the multi-command programs, TypeScript run by `node` (`generate.ts`, `build.ts`, `sources.ts`,
  `backend.ts`, `citations.ts`, `contract/`, `hooks/`).
- `docs/content`: the published documentation (`docs.json` is its sidebar); `docs/spec`: the
  specification, tracked and unpublished, by the Convex concept an app author knows (one word per
  folder and file), its rules typed by `tools/spec` for TypeScript 7.1 (`principles.yaml`,
  `sync/`, `fields/`, `search/` and `files/` are YAML, each rule a key with its `rule`, what it follows
  `from` and the outside techniques it is built on, `source`; the rest still `##` Markdown);
  `docs/engineering`: the code's rules in the same YAML form (`shape.yaml`, `size.yaml`, `lexicon.yaml`).
- Generated, never hand-edited; `node tools/generate.ts` writes them all: every `_generated/`
  directory; in `packages/embedded/src`, `contract/generated.ts`, `lib/limits.ts`,
  `lib/domain.ts`, `lib/icu.ts`, `lib/sealed.ts`, `bundler/contract.ts` and `storage/call.ts`; `packages/kotlin/src/main/kotlin/dev/convex/embedded/wire/Wire.kt`,
  `Limits.kt` and `Contract.kt`; `packages/kotlin/src/main/kotlin/dev/convex/android/EmbeddedErrorCode.kt`; `packages/swift/Sources/ConvexMobile/Wire/Wire.swift`,
  `Limits.swift` and `Contract.swift`; `packages/swift/Sources/ConvexMobile/ErrorCode.swift`; `crates/value/src/limits.rs`,
  `crates/value/src/domain.rs`, `crates/value/src/digests.txt`, `crates/storage/src/types/push.rs`, `crates/seal/src/layout.rs`, `crates/binding/src/call.rs`, `packages/embedded/cpp/ConvexEmbeddedPerformed.hpp`,
  `packages/embedded/android/src/main/java/dev/convex/embedded/rn/Slot.kt` and
  `packages/embedded/ios/Slot.swift` (React Native's copies of the libraries' secret slots),
  `crates/storage/src/keyspace/records.txt`, `crates/host/include/convex_embedded_host.h`;
  each application's `_embedded/` (its contract, `local`, each module's builders, and its
  transports under `_embedded/transport/`) (`demos/notes/convex/_embedded/contract.ts`).

## Principles

Every design question is decided by these, in order; the spec is their consequence. A question
one of them answers is decided, not asked: only a new public API shape, a new error code no
existing one fits, a paid service or credential, or shared infrastructure goes to the owner.

1. **Convex is the specification.** An application reads and writes plain Convex; queries,
   mutations, `ctx.db`, pagination, file storage and their errors behave as Convex's do. Where the
   device must differ (offline) it differs in the one way its spec rule states, never by a mode or option.
2. **One clean path.** One implementation and one rule per behaviour: no arbitrary number, no
   threshold that switches algorithms, no fallback, no second read path. A bound exists only where
   something outside imposes it (a Convex limit, an approved protocol rule such as 256 commands a
   record), and crossing it is a typed refusal (`EMBEDDED_INADMISSIBLE` `limitExceeded`) that
   writes nothing. Code no product path reaches is deleted.
3. **Events, never elapsed time.** An outcome is decided by causal facts, counts or explicit
   state, and every wait ends when its event arrives: a reply, a socket's close or error, an
   `online`, `offline` or visibility change, a lock grant or release, a worker or port message, a
   store completion. No timeouts, polls, probes, grace periods or zero-delay yields; Convex's own
   client (`BaseConvexClient`, `WebSocketManager`) is the reference for what a wait ends on.
   Exactly three clocks remain, each Convex's own and on its constants: the reconnect backoff
   while the network is up and the deployment unreachable, a wake at the store's next deadline (a
   scheduled job's run time, or a finished job's expiry at Convex's retention), and the 60 s
   inactivity close of a silent socket.
4. **Reads are deterministic.** Online, an answer is the deployment's copy, loading (`undefined`)
   until it lands; offline, the store is the device's whole truth. A page appears whole, a list is
   the in-order prefix of loaded pages, and nothing renders a stand-in that later swaps. A field
   held only as a manifest is waited for online and refused `EMBEDDED_PENDING` offline.
5. **No write is lost.** A write is applied, or refused with a typed code and kept on its device
   as a `rejected` revision; never vanished, silently partial, or retried forever.
6. **Authorization is the application's code.** A query discloses exactly what its handler
   returns, a mutation checks access again, and the device holds only what a held query disclosed.
7. **Cost is what is touched.** Every path costs what it reads, writes or returns times a
   logarithmic factor; a quadratic is a bug. A value keeps one representation inside the system.
8. **Typed and measured.** Every visible failure is a typed lexicon code. Problems are found by
   reading the paths and by cross-model review; there are no test suites. Size is reported, never
   gated.
9. **Nothing ships for compatibility before release.** A protocol or layout change rotates its
   contract and deletes the old path; no aliases or translation paths. The two exceptions are the
   outbox (`docs/spec/storage/outbox.md`, Frozen): the writes a store has not sent, kept in a
   format frozen for good, which a later version that cannot read the store replays after emptying
   it; and sealed data (`docs/spec/fields/sealed.yaml`, Frozen): the envelopes, wraps, sender
   records and keyring entries only members' devices can write, in layouts frozen for good, which
   every later version reads.

## Commands

A task is a plain command. Only what is more than one command is a program, a TypeScript file run
by `node`: `tools/generate.ts`, `tools/build.ts`, `packages/embedded/bench/run.ts`,
`packages/embedded/bench/native/diagnose.ts`. Never add a wrapper around a command this table
names. `vp <name>` is a Vite+ built-in; `vp run <name>` a `package.json` script or a
`vite.config.ts` task.

| Task                                       | Command                                                                                                                                                                                                                                                                                                                                                                                                             |
| ------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Checks (definition of done; landing too)   | `vp run checks` (`vite.config.ts`: `vp check`, shape, dead, `generate.ts --check`, spec, `cargo fmt --check`, engines, clippy with and without `--all-features` and `node tools/build.ts clippy` (the browser module's crates for wasm32-wasip1), `cargo deny check bans`, `node tools/build.ts hosts`: the Swift and Kotlin libraries compile; lean: `lake build` in `lean/`, the register's proofs, none `sorry`) |
| Scale gates (engine, store or component)   | `node packages/embedded/bench/run.ts --race scale` (the quadratics gates and cost laws at N and 10N, about a minute)                                                                                                                                                                                                                                                                                                |
| Fetch the external C and C++ sources       | `node tools/build.ts sources` (a bare `cargo` needs it once per workspace; `vp run sources`)                                                                                                                                                                                                                                                                                                                        |
| Regenerate everything derived              | `node tools/generate.ts` after any package source change (`--check` fails on drift)                                                                                                                                                                                                                                                                                                                                 |
| Format                                     | `cargo fmt`; `vp fmt`                                                                                                                                                                                                                                                                                                                                                                                               |
| Lint and type check                        | `vp check` (oxfmt, oxlint, tsrs-lint, TypeScript 7.1 through tsrs); `cargo clippy -p <crate>`                                                                                                                                                                                                                                                                                                                       |
| Shape rules, docs links and samples        | `vp run shape` (`.ast-grep/rules`, then `tools/citations.ts`)                                                                                                                                                                                                                                                                                                                                                       |
| Dead code                                  | `vp run dead` (fallow)                                                                                                                                                                                                                                                                                                                                                                                              |
| TypeScript build                           | `vp run build:ts` in `packages/embedded` (cached; `vp run --last-details` explains a miss)                                                                                                                                                                                                                                                                                                                          |
| Browser module, Node addon, mobile         | `node tools/build.ts wasm` (`--names`, `--heap`); `node tools/build.ts native` (`--heap`); `node tools/build.ts mobile <ios\|android\|verify> [--prepare]`                                                                                                                                                                                                                                                          |
| What `npm pack` ships                      | `pnpm pack` in `packages/embedded` (its `prepack` builds every artifact)                                                                                                                                                                                                                                                                                                                                            |
| Bench                                      | `node packages/embedded/bench/run.ts --help`; races and product checks in `packages/embedded/bench/SPEC.md`, reports under `target/bench/`                                                                                                                                                                                                                                                                          |
| Merge trace race and engine parity         | `node packages/embedded/bench/run.ts --race merge`                                                                                                                                                                                                                                                                                                                                                                  |
| Product checks (private local backend)     | `node packages/embedded/bench/run.ts --race product --host node --venue backend --workloads converge,kinds,drain-text`                                                                                                                                                                                                                                                                                              |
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

## Lanes

jj is the interface: status, diffs, history, isolation, integration and undo. Raw `git` only where
jj has none; never integrate with merge scripts or file copies. Details: the `lanes-and-landing`
skill.

- A lane is a jj workspace at `~/dev/.rifts/convex-embedded/w-<name>`, started from `main` (never
  the integration checkout's `@`), described `rift: <name>`, finished with its bookmark
  `rift/<name>`. Agents never move `main` unless landing was the task.
- A lane edits code and compiles it once at the end: `cargo fmt`, `vp fmt`, `cargo clippy -p
  <touched crate> --all-features` and `vp check`. It runs only the exact rows its task names, each
  once before and once after, and at most its own domain's `--race trace --domain <d>`; never
  another race, a parity or fold sweep, `vp run checks`, generate or a platform build. A red row is
  reported, not chased; a failing build is fixed and built once more. The landing gate runs the
  checks and the integrator runs the scale gates once on main (owner, 2026-11-26).
- A workspace others build on gets a fresh `jj new` before anything rewrites tracked files.
- Only the integration workspace deploys to the shared dev deployment: a deploy rotates the wire
  contract under everything running against it. Nothing is pushed unless asked.
- Temporary artifacts (hand-offs, notes, patches, logs) never go in the tree: `.rifts/` or `/tmp`.

## Conventions

The skills show each in real code. In brief:

- **Behaviour is a class, data is a record** (enforced for exported object literals with methods:
  `no-namespace-object`). Construction is `new`; the one factory is `static open(...)` for
  construction that does I/O; no `createX`/`buildX`/`makeX`. One receiver per file;
  `noun.noun.verb` composition (`store.field.read`). Builders (`replicated.query(def)`) are the
  only higher-order functions. A long-lived process is a class with a `state` union. One
  observable, `Signal<T>`. Lifecycle is `open`/`close` and `Symbol.asyncDispose`. No module
  state, no side tables; one composition root.
- **Decoders, not predicates**: `X.decode(input)` returns the value or `undefined`; no `is*`,
  `normalize*`, `to*`, `from*`; derivable state is a getter.
- **No casts**: no `any`, non-null `!` or value `as` in TypeScript (not enforced: about 260
  index-narrowing casts are debt; the hook reports a file whose count rises).
- **Typed errors** (enforced: `no-untyped-error`): `lib/error.ts` alone constructs an `Error`;
  everything else throws an `EmbeddedError` subclass or a `ConvexError` with its code.
- **Time** (enforced: oxlint `no-restricted-properties`, clippy `disallowed-methods`): read time
  through `lib/time.ts` or a native host adapter. Every Rust core call receives `value::Time`;
  the storage clock reads that input, never an OS clock.
- **Hosts** (enforced: oxlint `no-restricted-properties`): code React Native reaches avoids what
  Hermes and React Native lack. The bench's stock iroh, `iroh-relay` and tokio never reach shipped
  code (enforced: the `engines` task, a `cargo tree` of the shipped crates). The bench compares
  against no other database or merge engine (owner, 2026-11-25).
- **Rust** (enforced by clippy, each warning failing through `build.warnings` in
  `.cargo/config.toml`: pedantic, perf, the memory and nursery waste lints, waivers with a
  `reason`): return errors, never panic (`unwrap_used`, `expect_used`, `panic`,
  `unreachable` and the rest of the family); no `anyhow` (`clippy.toml`); no output and no `Debug`
  on a success path (`print_stdout`, `print_stderr`, `dbg_macro`, `use_debug`); a shared pointer's
  clone names its type (`clone_on_ref_ptr`); every `unsafe` block says why it is sound
  (`undocumented_unsafe_blocks`). Error construction is `#[cold]` and `#[inline(never)]`, and a cold
  function is `#[optimize(size)]` (enforced: `cold-error-constructor` and `cold-optimize-size`,
  which the hook also runs). The replication driver and the crates it
  stands on hold no `async`, executor, channel, lock or thread, a wait being a state its input
  ends (enforced: `no-core-async`, `crates/remote/clippy.toml`, `deny.toml` through
  `cargo deny check bans`). Review holds what no lint sees: borrow rather than clone, generic
  shells over one body, the binary codec off the sync edge. See `rust-patterns`.
- **One implementation**: the engine has two ports, `crates/sequence` and `src/sequence`, held to
  one output by `--race merge`; a "reference" copy beside the product is dead code (enforced for
  TypeScript: `vp run dead`).
- **Docs** (enforced: `tools/citations.ts`): every link in `docs/` and the backticked repo paths
  in this file and our skills name a tracked file; a `<!-- sample: path -->` block is verbatim.
  A spec or engineering rule is cited by its id (enforced: `vp run spec`): `import type { Held }`
  from its file in `docs/spec` and `{@link Held}` in TypeScript, `docs/spec/sync/pages.yaml, Held`
  in a Rust comment; the citation stands in for a comment that would restate the rule. Anywhere
  else, `docs/spec/<path>.yaml, Rule` (inside the spec, `<path>.yaml, Rule`) must name a file and
  rules it holds, and a YAML rule's `from` must resolve without a cycle (enforced:
  `tools/citations.ts`, whose `--report` lists the axioms and the rules no code cites or check
  exercises).
- **Comments**: see the top; the hook reports narration it can recognise and new comments in a
  file that had none.
- **Lexicon**: verbs and receivers in `docs/engineering/lexicon.yaml`; a deliberate vocabulary change
  updates it in the same change.

<!-- convex-ai-start -->

This project uses [Convex](https://convex.dev) as its backend.

When working on Convex code, **always read
`demos/notes/convex/_generated/ai/guidelines.md` first** for important guidelines on
how to correctly use Convex APIs and patterns. The file contains rules that
override what you may have learned about Convex from training data.

Convex agent skills for common tasks can be installed by running
`vp exec convex ai-files install`.

<!-- convex-ai-end -->
