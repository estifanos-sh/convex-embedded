---
name: spike-method
description: How Convex Embedded measures and decides -- spikes and probes over debate, in-process interleaved A/B runs, counted work (allocations, documents read, store work units, bytes) over wall time on a loaded machine, no predictions and no warnings imported from other projects, a proven pattern that measures slow needs a named mechanism or the verdict is inconclusive, Codex reviews the result, and spike code on the measured path must be production-shaped, a rule's semantics modelled in Lean first (never a Python prototype) -- plus the design decisions already closed (no wasm engine inside Convex, no example suites (one seeded whole-system oracle), no SQLite, no compatibility shims, no per-host or threshold-switched second path, no design input from other local-first databases). Use before benchmarking, profiling, comparing two implementations, claiming a speed, size or memory win, answering "should we use X", or reopening an architecture question.
---

# Spike method

A design question is settled by a spike, a probe or a throwaway measurement, not by a review
thread: at most two rounds of review before building the thing that answers it. The question is
always "what does this cost, counted", never "what do we expect".

## Model in Lean first

A question about what a rule does — merge and conflict order, registers and floors, ranks,
pagination cuts, tree folds, anything the spec states as a rule over inputs — is modelled in Lean
before any port changes, never prototyped in Python or another throwaway language (owner,
2026-11-25: "there's no reason to prototype in python, we should really be doing things in lean
first").

- The model is a tracked Lake project under `lean/` (`lean/Embedded/Register.lean` is the
  pattern): an executable definition of the rule, `decide`d counterexamples and laws on small
  cases, proofs where they pay, and an oracle executable (`lean/Main.lean`) that reads sequences
  and prints canonical JSON.
- Random and exhaustive exploration runs in the compiled oracle, not a script: it replayed 5,727
  orders in 0.46 s.
- The oracle becomes the parity check for both ports in `--race gates --rows parity`, so the model that settled
  the design is the one the code is held to. A Python simulator found nothing the Lean model did
  not, and its blind spots went unseen until a second model existed.
- Each model cites the spec rules it models (`fields/conflicts.yaml, Framed`), so a spec change
  names the proof it breaks.
- A protocol between the device and the deployment is modelled too: who owes what, what each answer
  settles, and what a lost answer, a reconnect, a sign-out, a rotation, a retirement or a second
  writer does to it. `lean/Embedded/Outcome.lean` is the pattern: one state union, one total step.
  Encode the designs that already failed and get their counterexamples before trusting a proof of
  the new one. Withheld asks were coded without a model and took more than ten versions, each review
  finding a state no rule named.
- Such a model counts work (owner, 2026-12-23: speed is the work done): each step returns, beside its
  next state, its crossings, the round trips a user waits on, documents read, index ranges,
  documents written, bytes and handler runs. Prove each operation's bound and that a drain of n is
  linear, and compare designs by these counts before any is built. The price of one crossing, range
  or document is measured; counts times prices predicts the latency, and a gap between that and the
  measured time is work the model does not count.
- Lean does not pay for how I/O is performed (the LSM, the store's blocks, the driver's sockets), or
  for wall time, allocation and memory: those are spikes in production-shaped Rust, measured as
  below.

## Measure

1. **In-process, interleaved A/B.** Put both variants in one process, on the same data, and
   alternate them (A, B, A, B, ...) for many rounds, so drift, thermal state and other work on the
   machine fall on both alike. Report the median of each and the ratio, with the round count and
   the spread. Two separate runs, minutes apart, are two different machines.
2. **Count work; do not time it on a loaded machine.** Other lanes build beside you. Where a
   counter exists, it is the evidence and wall time the footnote:
   - allocations, live and peak bytes: the counting allocator (`bench/heap`, a `--heap` build;
     `node tools/build.ts wasm --heap` or `native --heap`);
   - documents read and written, calls, conflicts, limits approached: the enterprise-scale run on
     a private local backend (`node packages/embedded/bench/run.ts --race gates --rows enterprise`),
     which reads the backend's own function logs;
   - store work: maintenance work units and bytes written per level (`crates/lsm`), engine ops and
     pages touched;
   - size: brotli bytes of the shipped artifact (`node tools/build.ts wasm`, `--names` to
     attribute them).
   A scaling claim is counted at N and 10N: linear work grows 10x, a quadratic 100x. The quadratic
   gate is the oracle's growth sweep (`--race oracle`, `packages/embedded/bench/oracle/growth.ts` and
   `bench/store/src/twin/growth.rs`), which grows each size axis tenfold alone under every
   operation the oracle drives; a known red is a row of
   `packages/embedded/bench/oracle/reds.json`, debt its owner's fix deletes and only the integrator
   adds. `--race gates` keeps the hand-made rows.
3. **Wall time only where it is the product's number**, through the bench, which runs each subject
   in a fresh process, repeats trials in a seeded order, and marks a run invalid when heavy work
   ran beside it (`packages/embedded/bench/SPEC.md`). A run it marks invalid is not evidence.
4. **Memory is a first-class cost.** Report resident and peak beside time for every change on a
   hot path; mobile kills on footprint, and WASM memory is never returned.

## Decide

- **No predictions.** "This should be faster", "this will allocate less", "LLVM will inline it"
  are hypotheses until measured. State the measurement, or say it was not measured.
- **No imported warnings.** A caution from another project, a blog or a library's README ("X is
  slow in the browser", "Y leaks") is not evidence here until it is reproduced on our code and our
  hosts.
- **A proven pattern that measures slow needs a mechanism.** If a pattern this codebase already
  proved (the run tree, the rope, the LSM's step budget) measures slow in your spike, the verdict is
  *inconclusive* until you name the mechanism (the counter that moved, the copy, the allocation,
  the extra pass). A number without a mechanism does not reverse a proven design.
- **Spike code on the measured path is production-shaped.** It follows the `code-patterns` or
  `rust-patterns` skill and the shipped profiles (built through `tools/build.ts`), or its
  numbers say nothing about the product. Scaffolding around it (drivers, data generators) may be
  rough; the measured code may not.
- **Codex reviews the result.** Hand the spike's code, raw numbers and conclusion to Codex (the
  `codex:rescue` agent or `codex exec`), and have it check the method against this page and the
  claims against the numbers before the verdict is acted on. One pass; it never blocks other work.
- **Bars.** The simplest design that performs; no more work per operation than what it replaces;
  speed never bought with size without a measurement; a quadratic is a bug, never a trade-off.

## Report

Write the spike's notes and scripts outside the tree (`~/dev/.rifts/` or `/tmp`). The report
states: the question; both variants and where they live; the machine and what else ran; rounds,
medians, ratio and spread; the counters and their values at N and 10N; the verdict (adopt,
reject, inconclusive) and its mechanism; what was not measured. Then delete the spike or turn it
into the product change; never land a spike beside the product path.

## Closed decisions

Do not reopen these without new evidence of the kind above and the owner's word.

- **No wasm engine inside Convex.** A Convex function loads its module on every call, so a WASM
  engine there pays its instantiation per call. The deployment runs the TypeScript port
  (`packages/embedded/src/sequence`); the device runs Rust. Two ports, held to one output by
  `--race gates --rows parity`.
- **One oracle, no example suites** (owner, 2026-11-29). Quality comes from reading the paths
  (audits, sweeps), cross-model review, the static gates, the bench's product checks, the
  two-engine parity races and the seeded whole-system oracle (`--race oracle`). Do not add a test
  runner, example tests, fixtures or snapshot files; a new failure class goes into the oracle. The
  one exception is the Lean model's oracle fixtures under `lean/fixtures/` (owner, 2026-11-25).
  Single-engine models keep their Lean theorems and have no trace parity.
- **No SQLite.** The store is our LSM engine (`crates/lsm`) under typed keyspaces on every host;
  the SQLite and Turso store paths were deleted.
- **No compatibility shims.** Nothing ships for compatibility before release: a protocol or layout
  change rotates its contract and deletes the old path; an incompatible store is refused and reset.
- **No per-host or threshold-switched second path.** One implementation per behaviour on every
  host; no algorithm chosen by a size threshold, no fallback, no "fast path" beside the real one.
  A bound exists only where Convex or an approved protocol law imposes it.
- **No design input from other local-first databases or sync engines.** Convex is the
  specification. No other database or merge engine is a design we borrow, an argument for ours, or
  a bench subject: the bench measures only our own layers (owner, 2026-11-25).
