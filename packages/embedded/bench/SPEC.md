# Bench specification

Version: `bench/7` (2026-12-25). A change to anything below that changes what a number means bumps
the version, and a report states the version it was measured under.

The bench holds the product to what only a count, a byte or a second port can fail: principle 8's
one seeded whole-system oracle (`docs/engineering/shape.yaml`, Gates), and the gates the oracle cannot catch (two-port parity, frozen
formats, disk damage and wrong keys, crypto attacks, tenfold growth). There are no example suites.
`node packages/embedded/bench/run.ts --help` runs it (the `lanes-and-landing` skill, "Commands");
the code is `run.ts` and `runner/*`, each report lands under `target/bench`.

## `--race oracle`

`--n` histories from `--seed` (default 300 from 1), three processes each judged by its exit code:

- the deployment's growth sweep (`oracle/sweep.ts`, `oracle/growth.ts`): each size axis of one
  field grown tenfold alone, from at least 100, over one seeded history run through the
  deployment's real chunked field over a versioned in-memory store (`oracle/system.ts`, held to a
  plain-Convex model, `oracle/model.ts`); red where an operation's counted work a unit grows more
  than twofold and by at least two counts;
- the device's real held state over the same histories, its store crashed and reopened, held to the
  Lean token model (`bench-store twin`), with its growth sweep and its tail gate (an operation's
  most expensive round of counted work over four times its p50);
- the notes demo's room world drawn on two members' real cores over the deployment's own code in
  process (`bench-core scale oracle`, `oracle/socket.ts`), each failure class shrunk to its replay;
  one seed in four, after its history, resets its store (`docs/spec/sync/reset.md`), takes a few
  steps more and ends quiet, its history unchanged as their prefix.

`--side deployment` or `--side device` runs one half.

## `--race gates`

One table: every harness prints one `gate` line per gate, a measured gate's JSON naming the item,
the gate, what it counts, the two sizes it ran at, its count at each, its bound and whether it
holds, a verdict gate's the gate and whether it holds (`runner/scale.ts`). A red gate, or a harness
that broke or printed none, fails the bench. `--rows` picks the
groups; the default is `parity,store,crypto,costs`.

| Rows         | Holds                                                                                                                                                                                                                                            |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `parity`     | the merge engine's two ports line for line and its searches: the chunk core's lists, trees, keyed values and kinds, and the keyed register against its Lean oracle                                                                               |
| `store`      | the cipher, the LSM's answers after a failed write, deletions and a reopen, kept archives and dropped uploads, and the outbox                                                                                                                    |
| `crypto`     | the sealer's attacks, pack signatures and the frozen sealed layouts, read through both ports                                                                                                                                                     |
| `costs`      | the writes a sync, a sign-in and a failed store read must keep, rejoined calls, the Convex array limit a push's reads and inserts meet, a record past the document bound and a keyring's reap                                                    |
| `unreturned` | a Node device's own run of a query that checks access by a row it never returns, under a write whose answer is held: its watch shows the write where another query holds that row, and the deployment's answer where none does (`unreturned.ts`) |
| `enterprise` | the notes demo at enterprise scale on a private local backend (`scale.ts`): each size axis at `N` and `10N`, each count a unit a `gate` line red where it grows more than twofold                                                                |

`enterprise` restarts its backend after the deploy, and `shapes` is red where a window still reads a
component's modules from the database. A backend keeps a component's modules in memory only if the
component was there when its process started. By its source, a Convex deployment that installs
Embedded for the first time runs slower until Convex next restarts its process. No run has measured
that: the release audit, on cloud previews, can time a fresh install's first calls beside a later
deploy's.

The merge engine has two ports, `crates/sequence` and `packages/embedded/src/sequence`, held to one
output; the TypeScript half of every parity row is `walker.ts` (`walker/chunk*.ts`, `fold.ts`,
`named.ts`, `layouts.ts`). The native build's profile training is `pgo.ts`.

The bench application (`linear/convex`, `linear/local`) is what the core's rows and the deployment's
socket run; `tools/generate.ts` generates its `_embedded/`.
