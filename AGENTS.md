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
| `rust-patterns`        | before writing or reviewing Rust in `crates/`: views and `Txn`, generic shells, errors, async, codec, memory; overrides `rust-best-practices`                                                                                                                                               |
| `cpp-coding-standards` | before writing or reviewing C++ or ObjC++: the C++ Core Guidelines (upstream, verbatim); `cpp-patterns` overrides it                                                                                                                                                                        |
| `cpp-patterns`         | before writing or reviewing C++ or ObjC++ in `packages/platforms/react-native/cpp`, `ios`, `android`: boundaries, FFI ownership; overrides `cpp-coding-standards`                                                                                                                           |
| `spike-method`         | before measuring, benchmarking or settling a design question, and for the decisions already closed                                                                                                                                                                                          |
| `lanes-and-landing`    | when starting, finishing or landing a lane, or resolving a jj conflict                                                                                                                                                                                                                      |
| `web-frontend`         | before writing or reviewing React in `demos/notes/web`                                                                                                                                                                                                                                      |
| `convex`, `convex-*`   | Convex itself; read `demos/notes/convex/_generated/ai/guidelines.md` first                                                                                                                                                                                                                  |

## How a task runs (owner, 2026-11-26: iterate as fast as possible)

1. Find what already does it: load `primitives` and search the area (`rg`, `fallow dupes --near
   <path>`, `fallow inspect --file <path>`), then reuse or extend that primitive or receiver.
   Write new code only when nothing fits. The per-edit hook reports a copy as you write it.
2. Read the code your task names and the spec rule it cites. A change that adds or changes a
   protocol message, a durable row, or a state or wait that two processes share is designed first,
   modelled second and coded last (owner, 2026-12-23): one page comparing designs by their states,
   messages, disclosure, cost and what they delete; then a Lean model that proves the properties
   and reproduces the failures it replaces (`spike-method`, Model in Lean first); then the change.
   A review finding that names a state the model lacks goes back to the model, never to a patch.
   Four rounds of review are the most one piece of work gets, counted across every renamed branch
   (owner, 2026-12-23): a fourth that finds a fault means the core design is wrong, so the work
   stops, its failing traces become the new design's cases, and no fifth patch is written.
   Anything else: write the change.
3. Compile once, at the end: `cargo fmt`, `vp fmt`, `cargo clippy -p <touched crate>
   --all-features`, `vp check`. A failing build is fixed and built once more.
4. Red first, green after: the oracle's seeds (`node packages/embedded/bench/run.ts --race oracle`).
   Beyond that, run only the exact rows your task names, each once before and once after, and at
   most your own domain's `--race gates --rows <group>`. A red row is reported, not chased.
5. Never run another race, a parity or fold sweep, `vp run checks`, `node tools/generate.ts`, a
   platform build, a simulator, a live run on cloud previews (the release audit's alone) or a deploy: the landing gate runs the checks and generate, and the
   integrator runs the scale gates and audits once on main (`lanes-and-landing`).
   A lane that changes a spec `machine` runs `node tools/spec/emit.ts` (the Lean it generates).
6. Report what changed, the primitive or receiver it reused (or why nothing fit), what ran and its
   numbers, and what was not measured.

A bare `cargo` build needs the C sources once: `node tools/build.ts sources`.

## Layout

- `packages/embedded` (npm `@estifanos-sh/convex-embedded`), `src/`: `client` (the client, the
  shell over the core's runs), `runtime` (the shim QuickJS runs), `storage` (binding to the Rust
  store), `worker` (the browser, Node and Bun worker runtime), `browser`, `node`, `bun`, `native`
  (React Native host), `bundler` (unplugin, Vite, Metro), `server` (replicated builders),
  `component` (the Convex component; `component/sequenced` the sequencer), `keyrings`, `sequence`
  (the engine's TypeScript port), `peer` (peer sessions), `local` (device-only function types),
  `schema`, `lib`, `contract`, `devtools`. `bench/` there: the bench and the compatibility gate.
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
- `bench/` (never shipped): `core`, `driver`, `gate`, `merge`, `peer`, `store` (one bench binary a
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

1. **Convex is the specification.** An application reads and writes plain Convex; queries,
   mutations, `ctx.db`, pagination, file storage and their errors behave as Convex's do; Convex
   here is its application API and semantics, not its SDK's transport internals, and it does not
   govern the durability of a write the device accepted (principle 5). Where the device must
   differ (offline) it differs in the one way its spec rule states, never by a mode or option.
   The application's arguments reach its handler as Convex serializes them; the system narrows only
   what a
   spec rule names. Every model of Convex or a host (the oracle's deployment, sockets and hosts) behaves as
   Convex's client and server and the platform do; a red its own model causes is the model's bug.
2. **One clean path.** One implementation and one rule per behaviour: no arbitrary number, no
   threshold that switches algorithms, no fallback, no second read path. Every change starts from
   the existing primitives: it reuses or extends the receiver that already does the job and writes
   new code only where none fits, since a copy is a second path. Every write, access and sealing
   invariant has one choke point that every verb passes through, never a per-verb recheck.
   A refusal, diagnostic, replay or cached answer never bypasses an obligation of the operation it
   stands for.
   A bound exists only where something outside imposes it (a Convex limit, or a named format or
   protocol bound the spec declares, never a heuristic or algorithm-switching threshold), and
   crossing it is a typed refusal
   (`EMBEDDED_INADMISSIBLE` `limitExceeded`) that writes nothing, but only for the application's own
   work, which includes what must commit atomically with its writes
   (`docs/spec/runtime/limits/transactions.yaml`, Overhead): the protocol's backlog never refuses an
   application call and is split into bounded steps. A document has one name in a device's storage,
   its lineage, under which it and its application index entries are filed; the deployment and the
   wire name it by its hosted id, translated at the one boundary that receives it. Storage keys a
   document by a hosted id other than its lineage only in the id mapping, the lineage pair, the
   indexes of protocol state that `docs/spec/storage/layout.md` spells with one and a reference to
   a row no mapping names yet, none of them a second name for it; frozen sealed data (principle 9)
   is read at that boundary. Code no product path reaches is deleted.
3. **Events, never elapsed time.** An outcome is decided by causal facts, counts or explicit
   state, and every wait ends when its event arrives: a reply, a socket's close or error, an
   `online`, `offline` or visibility change, a lock grant or release, a worker or port message, a
   store completion. A wait names the events that end it. In shipped code a wait for the absence of
   future activity (no pending writes, an empty queue) is a wait on time and is a bug: wait for the
   writes before it, by id; reading the backlog as it stands, to choose optional work, waits on
   nothing (`docs/spec/storage/maintenance.md`, Called). No timeouts, polls, probes, grace periods
   or zero-delay yields; Convex's own client (`BaseConvexClient`, `WebSocketManager`) is the
   reference for what a wait ends on. Reach
   is one state: the core's link to the deployment as its socket's last event left it. The host's
   network report is an event into it, and nothing reads the network beside it. Wait
   edges between lanes (pushes, pages, feeds, keyrings) form no cycle: no lane waits on an event
   only a lane blocked behind it can produce.
   A clock exists only where Convex's client or a protocol the spec names runs one, on its
   constants (`docs/spec/principles.yaml`, Events).
4. **Reads are deterministic.** A replicated query shows the handler's own run over the deployment's
   version and the device's pending writes (an automatic optimistic update) where that run is
   covered and the watch rules allow it, and otherwise the eligible deployment copy, its last answer
   kept until the next lands, online or offline, or loading (`undefined`)
   (`docs/spec/queries/watches.yaml`, Online, OwnWrites, Holds, Unreturned). A run is covered when
   the device can prove its store holds, known and current, every row, absence and range end it
   reads, returned or not; a read alone never holds a row, though another current disclosure of it
   does. Offline the store is the device's whole truth, so a row only dormant pages list counts as
   held; online it covers only a run that read a refused write's revision
   (`docs/spec/queries/watches.yaml`, Upgraded; `docs/spec/mutations/revisions.yaml`, Own). A
   device-local (`local.*`) function reads the store, and `ctx.vectorSearch` searches the rows the
   device holds (`docs/spec/search/vector.yaml`, Surface). Every unit written together (a
   transaction, a page, a peer frame, a settlement) is applied and seen whole, never row by row, and
   a list is the in-order prefix of loaded pages. A shown answer changes only when the version it
   was read at, or the pending writes it ran over, change, and every commit that changes them reruns
   it through the one commit path. A query's read of a field held only as a manifest is waited for
   online and refused `EMBEDDED_UNHELD` offline, and a mutation's is the deployment's
   (`docs/spec/fields/disclosure.yaml`, Unlanded). A device-authored or peer-placed image never satisfies a
   deployment settlement, release or authoritative-read barrier.
5. **No write is lost** (`docs/spec/principles.yaml`, NoLoss). A mutation the device accepted, laid
   in the outbox
   (`docs/spec/storage/outbox.md`, Parked) or committed
   (`docs/spec/storage/durability.md`, Commit), is, while the host keeps that storage and its key,
   applied exactly once, or refused with a typed code, which a caller still waiting on it hears or,
   with none waiting, its device keeps as a `rejected` revision
   (`docs/spec/mutations/revisions.yaml`,
   Called); never vanished, applied twice, silently
   partial, or retried forever.
   It outlives any end of the process once its frame is appended to the log, and a power cut only
   once a fence covering it has returned: until then a power cut or a failed sync may drop it. Three
   exceptions take even a fenced write (`docs/spec/storage/outbox.md`, Rot, Damaged, Frozen): a
   frame that rots; a kept item that does not read, and, where its length cannot be trusted, the
   rest of its run, even a newer valid row in it, while every item outside what is passed restores;
   and, only until the stable release (1.0), a store of another outbox format, emptied with its
   unsent writes, local rows and `rejected` revisions.
   This governs the durability of the writes the device accepted, where principle 1 governs the
   application's API and semantics: where Convex holds an accepted write only in its client, which
   resends it over a new socket and loses it when the client itself is lost, the write is kept past
   its client (`docs/spec/runtime/tabs.yaml`, Stranded). Every effect of a transaction, deferred
   ones included, lands by successful unit: a write or nested call adds its effects, deferred checks
   and their cancellations among them, only once it has returned, and one that fails before then
   adds none, though its caller catches the error; a refusal or rollback undoes only its own unit's
   delta and never drops deferred work queued before or beside it.
6. **Authorization is the application's code.** A mutation checks access again. An accepted call
   keeps its subject, arrival order and execution identity across every wait: which provider runs it
   may change, never its subject. The device guarantees this; Convex's client reauthenticates and
   resends an outstanding mutation over a new socket. Outside an `e.audience` room a query discloses
   exactly what its handler returns, and a deployment row needs a held query that disclosed it, the
   device's own rows and pending writes holding by their own rules (`docs/spec/sync/pages.yaml`,
   Release); inside one, membership bounds disclosure: a table naming it discloses to its verified
   members what membership admits, whatever its queries return (`docs/spec/fields/sealed.yaml`,
   Audience), and confidentiality fails closed: an audience without a verified keyless root is keyed.
   An id reveals nothing about its row, and none can be derived from another.
7. **Cost is what is required** (`docs/spec/principles.yaml`, Cost). Every path costs what its
   operation must read, write or return, times a logarithmic factor, never what its implementation
   happens to scan: a scan the result does not need is a bug, as a quadratic is. Work is counted
   from the first storage access to the answer, entries read and discarded included. A run reads
   each document at most once per version and read obligation, through its own transaction, so a
   redundant internal fetch of one version is a second read path (a snapshot read and the
   transactional read a push records for the same row are two obligations, not a repeat); no row
   enters a run any other way. A live value keeps one representation inside the system; a frozen
   persistence surface (principle 9) and a derived index projection (a vector index's `int8` codes)
   are not second representations.
8. **Typed and measured.** Every failure that originates in Embedded is a typed lexicon code. An
   application's error is kept for its caller and replay receipt as Convex answers it, save a
   `ConvexError` carrying an `EMBEDDED_*` code on a device, which fails as a plain `Error`
   (`docs/spec/errors/codes.yaml`, Forged); a log or trace gets only what
   `docs/spec/fields/sealed.yaml`, Quoted, allows. Untrusted or external input (arguments, peer
   frames, deployment answers) fails only its call, link or session, but bytes the store itself wrote
   that a tag, a structure check or its codec refuses, read whole, end the instance Corrupt, never a
   fallback or the call's failure alone (`docs/spec/storage/end.md`, Corrupt, Failed), save the
   outbox's kept items, which a read passes by (`docs/spec/storage/outbox.md`, Damaged); a store
   instance ends only on an event `docs/spec/storage/end.md` lists (Events, Failed). Problems are
   found by reading the paths, by cross-model review and by one seeded whole-system oracle
   (`node packages/embedded/bench/run.ts --race oracle`); a call's allowance is the union of what
   every act since it allows, never replaced by the latest; no example suite beside the oracle: a
   fault it cannot drive lands as one
   gate row naming its rule. The oracle's growth sweep is the quadratic gate: an operation whose
   counted work a unit grows more than twofold when one size axis grows tenfold, from at least 100
   and past every fixed format bound (a chunk or block) so that a step across a bound is no red and
   a constant base hides no quadratic, is red. Size is reported, never gated. The domain gates
   (`--race gates`) cover the faults the oracle cannot drive. A failure seen live lands first as a
   red row (an oracle tape or a domain gate) that its fix turns green.
9. **Nothing ships for compatibility before release.** A protocol or layout change rotates its
   contract and deletes the old path; no aliases or translation paths. Three surfaces are frozen
   from the stable release (1.0), and are then the only ones read across versions: the
   lane-negotiation envelopes (`docs/spec/sync/upgrade.yaml`, Envelope), the standing reads and
   handshake offers every version answers, an open record read by name; the outbox
   (`docs/spec/storage/outbox.md`, Frozen); and sealed data (`docs/spec/fields/sealed.yaml`,
   Frozen). The outbox is
   the writes a store has not sent, which the core replays after emptying a store it cannot read
   (`docs/spec/storage/end.md`, Corrupt), and the items it holds of each local-table row and
   `rejected` revision, carried by the commit that writes the row and moved to its kept files
   (`docs/spec/storage/outbox.md`, Kept), so that emptying restores them. Sealed data is the envelopes, wraps, sender records
   and keyring entries only members' devices can write. From 1.0 every later version reads each
   envelope, format and layout of the three. Before 1.0 a change to any of them rotates like any
   other contract: a
   store in an outbox format other than the current one empties at open, the outbox and its kept
   files included, and starts fresh with nothing replayed, so no older format has a reader and an
   unsent write is lost (one of principle 5's exceptions).
10. **No state is implicit** (`docs/spec/principles.yaml`, Explicit). A value whose fields make
    sense only in some combinations is one sum type (Rust enum, TypeScript discriminated union,
    Swift enum, Kotlin sealed type), each variant holding exactly the data valid in it. A process's
    phase, lifecycle and every wait are variants of its one state value, each wait holding the id of
    what ends it; no flag, option, counter, timestamp or sentinel (-1, 0, `""`, NaN, `MAX`) read as
    a stage stands beside it. Collections kept in step are one keyed record; state lives in its true
    scope and is a field of its owner, never a captured `let` or module state (a transaction's
    staged writes belong to the transaction and its savepoints, never a per-call shadow); a call
    valid only after another is a state or a typestate; a consumer requiring a prerequisite
    receives it from the state that holds it, never by reading an unset slot; a derived value is
    derived, never stored beside its source, save a derived index or cache, which belongs to its
    source version and is updated atomically with it or invalidated. Every other hold, cache or wait
    belongs to the state variant whose exit drops it; no transition leaves a hold of an ended phase
    alive. A count may saturate; an identity is minted once, and a call's subject is bound once, by
    its admission: what replays a call replays its ids, record, seed and subject, and no change of
    provider, partition, key or process rebinds them. Protocol state whose invariant spans a push, a
    reconnect or a restart is persisted in the store or re-derived from it on open, never held only
    in memory. A state changes only on its owner's thread, queue or actor. An invalid combination
    that can be written down is a bug whether or not any path reaches it.
11. **Usage decides a trade-off** (`docs/spec/principles.yaml`, Usage). Where the principles above
    leave a choice between costs, the design follows how the product actually uses the system: the
    calls Convex, the core, the store and the engine make of one another, in the order they make
    them. A cost moved onto a step every real use takes next is no saving (an open's segment tables
    deferred to the first read or commit, which loads them all), and a gate that counts it there
    is held to the real cost instead of passed by moving it.

## Lanes

- A lane is a jj workspace at `~/dev/.rifts/convex-embedded/w-<name>` started from `main`,
  described `rift: <name>`, finished with its bookmark `rift/<name>`. Agents never move `main`
  unless landing was the task. jj is the interface; raw `git` only where jj has none.
- A workspace others build on gets a fresh `jj new` before anything rewrites tracked files.
- Only the integration workspace deploys, and nothing is pushed unless asked.
- Temporary artifacts (hand-offs, notes, logs) never go in the tree: `.rifts/` or `/tmp`.

## Conventions

The per-edit hook (`tools/hooks/conventions.ts`) reports what is **enforced** on the file you just
saved: fix it, never work around it. The skills show each rule in real code.

- **Behaviour is a class, data is a record** (enforced). Construction is `new`; the one factory is
  `static open(...)` for I/O. One receiver per file, `noun.noun.verb`; builders are the only
  higher-order functions; a long-lived process is a class with a `state` union; one observable,
  `Signal<T>`; lifecycle is `open`/`close`; no module state or side tables.
- **Decoders, not predicates**: `X.decode(input)` returns the value or `undefined`; no `is*`,
  `normalize*`, `to*`, `from*`. **No casts**: no `any`, `!` or value `as`.
- **Reuse, never copy** (enforced): before writing a behaviour, find the component that already
  does it and reuse or extend it; the per-edit hook reports a copy, and the duplication gate
  (`vp run dupes`, in the checks) refuses a clone its baselines in `tools/dupes` do not hold.
- **Fewer, more general**: a change to the spec or `docs/engineering` leaves them fewer and more general,
  never longer for the same behaviour. Rules that are cases of one cause become the one rule that
  says why; examples, histories and numbers the code or another rule states are deleted; a rule
  the code no longer follows is deleted, not kept for history.
- **A spec rule states one behaviour a reader can falsify in one reading.** Reasons, residuals and
  proofs go to `lean/` or `docs/content`, and a rule naming several events or refusals is split at
  them.
- **Falsities die on sight**: a rule, comment, doc line or test expectation that is false is
  deleted or corrected in the change that finds it, never noted for later or left with a TODO.
- **Typed errors** (enforced): `lib/error.ts` alone constructs an `Error`.
- **Time** (enforced): through `lib/time.ts` or a host adapter; every Rust core call receives
  `value::Time`.
- **Hosts** (enforced): code React Native reaches avoids what Hermes lacks; the bench's stock iroh
  and tokio never reach shipped code.
- **Rust** (enforced by clippy): return errors, never panic; no `anyhow`; nothing printed on a
  success path; error construction `#[cold]`, `#[inline(never)]`, `#[optimize(size)]`; the
  replication driver holds no `async`, executor, channel, lock or thread. See `rust-patterns`.
- **One implementation**: the engine's two ports, `crates/sequence` and `src/sequence`, change
  together; no reference copies.
- **Docs** (enforced by `tools/citations.ts`): links and backticked repo paths name tracked files;
  a spec rule is cited by its id (`{@link Held}` in TypeScript, `docs/spec/sync/pages.yaml, Held`
  in Rust).
- **Lexicon**: verbs and receivers in `docs/engineering/lexicon.yaml`.
- **Dependencies**: a range in the pnpm catalog or `[workspace.dependencies]`; `vp`, `vp exec`,
  `vpx`, never `npx`. Shipped artifacts build only through `tools/build.ts`; never change
  `[profile.release]`.

Convex code: read `demos/notes/convex/_generated/ai/guidelines.md` first.

The notes demo is documentation: the example people copy to build a scalable Embedded app. It uses
idiomatic Convex and works within Convex's limits by design (every list paginated or provably
bounded, every write touching a constant number of rows), with no workaround for an Embedded bug;
a bug found there is fixed in Embedded.
Demo apps surface client errors directly, never catch `EMBEDDED_*` codes, and never re-subscribe on
reconnect to mask core behaviour.
