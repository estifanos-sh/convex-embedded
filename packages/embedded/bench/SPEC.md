# Bench specification

Version: `bench/4` (2026-12-20). A change to anything below that changes what a number means bumps
the version, and a report states the version it was measured under.

The bench holds the product to what only a count, a byte or a second port can fail: principle 8's
one seeded whole-system oracle (`docs/engineering/shape.yaml`, Gates), and the gates the oracle cannot catch (two-port parity, frozen
formats, disk damage and wrong keys, crypto attacks, tenfold growth and cost sweeps, Convex limits,
real transport, panics across the FFI, V8 compatibility). There are no example suites.
`node packages/embedded/bench/run.ts --help` runs it (the `lanes-and-landing` skill, "Commands");
the code is `run.ts` and `runner/*`, each report lands under `target/bench`.

## `--race oracle`

`--n` histories from `--seed` (default 300 from 1), three processes each judged by its exit code:

- the deployment's growth sweep (`oracle/sweep.ts`, `oracle/growth.ts`): each size axis of one
  field grown tenfold alone, from at least 100, over one seeded history run through the
  deployment's real chunked field over a versioned in-memory store (`oracle/system.ts`, held to a
  plain-Convex model, `oracle/model.ts`); red where an operation's counted work a unit grows more
  than twofold and by at least two counts, unless `oracle/reds/` lists it at no worse growth;
- the device's real held state over the same histories, its store crashed and reopened, held to the
  Lean token model (`bench-store twin`), with its growth sweep and its tail gate (an operation's
  most expensive round of counted work over four times its p50);
- the notes demo's room world drawn on two members' real cores over the deployment's own code in
  process (`bench-core scale oracle`, `oracle/socket.ts`), each failure class shrunk to its replay;
  one seed in four, after its history, resets its store (`docs/spec/sync/reset.md`), takes a few
  steps more and ends quiet, its history unchanged as their prefix.

`--side deployment` or `--side device` runs one half. A class `oracle/reds/` lists is reported
and not failed; a listed row no longer red fails, so its owner's fix deletes it.
Each listed row is one file, `oracle/reds/<side>/<name>.json`, named for what identifies it, so a
new owner or cause keeps its name; a misnamed file fails to load, naming the name it should have
(`oracle/reds.ts`).

## `--race gates`

One table: every harness prints one `gate` line per gate, a measured gate's JSON naming the item,
the gate, what it counts, the two sizes it ran at, its count at each, its bound and whether it
holds, a verdict gate's the gate and whether it holds (`runner/scale.ts`). A red gate, a harness
that broke or printed none, a listed red measured green, and one its harness ran without measuring
fail the bench. `--rows` picks the
groups; the default is `parity,store,crypto,costs,peer`.

| Rows         | Holds                                                                                                                                                                                                                                                                                                                                                                                                                                             |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `parity`     | the merge engine's laws (`kinds scale`, `chunk laws`, `fold laws`), and its two ports line for line: the order-independent fold over its traces, the chunk core's searches, codec, lists, trees, keyed values and kinds, and the keyed register against its Lean oracle                                                                                                                                                                           |
| `store`      | the cipher, the index order, search, the LSM's tails, the memtable and the outbox at `N` and `10N`                                                                                                                                                                                                                                                                                                                                                |
| `crypto`     | sealing, the sealer's ops and attacks, pack signatures and the frozen sealed layouts, read through both ports                                                                                                                                                                                                                                                                                                                                     |
| `costs`      | the driver's limits, resident and counter gates, and the core's cost, memory and limit rows over the bench application's pack                                                                                                                                                                                                                                                                                                                     |
| `fast`       | the cheap cost rows of those alone                                                                                                                                                                                                                                                                                                                                                                                                                |
| `peer`       | the relay's buffer, hostile bytes and socket, and a room's overlay                                                                                                                                                                                                                                                                                                                                                                                |
| `host`       | a panic on the host loop's pass fails the store `EMBEDDED_INVARIANT`, later calls and its close answer it, and the store opens again (`panicked.ts`), and the device key's secret slot in each browser's store worker (`slot/`)                                                                                                                                                                                                                   |
| `nearby`     | a Chromium and a WebKit device linking by key through a local relay and a gated relay, and the browser module's allocations a relayed frame (`runner/nearby.ts`, `relayed/`)                                                                                                                                                                                                                                                                      |
| `browser`    | two Chromium devices and a WebKit device on the browser module typing into one note on a private local backend, through one going offline, a backend restart and the leader tab closed and crashed, each once it staged a keystroke still unanswered: every keystroke staged or resolved lands once, none twice, none refused, each end strands a staged keystroke, and every device ends on the deployment's text (`runner/typists.ts`, `tabs/`) |
| `staged`     | a signed-in Chromium device calls a mutation with a sealed argument while the deployment withholds its keys, its worker killed before it reads the call and after the outbox holds it: the argument's plaintext is never given to `localStorage` nor in the closed profile's files, and no account is named there after its sign-out (`runner/staged.ts`, `tabs/`)                                                                                |
| `carried`    | a signed-in Chromium page's plain mutation its worker dies before reading, so the page's stage alone holds it, its browser then closed: the profile opened again runs it once as its own account, by one tab or two, and never as another account, nor as the one its token source came to name (`runner/carried.ts`, `tabs/`)                                                                                                                    |
| `slow`       | the fold's gate at 2000 steps over 2, 3 and 10 writers (over 40 CPU-minutes) and the LSM's scale rows (over 8 minutes), at the sizes that fix their verdicts: the integrator's scale gates run them once on main                                                                                                                                                                                                                                  |
| `enterprise` | the notes demo at enterprise scale on a private local backend (`scale.ts`): each size axis at `N` and `10N`, each count a unit a `gate` line red where it grows more than twofold                                                                                                                                                                                                                                                                 |

`enterprise` restarts its backend after the deploy, and `shapes` is red where a window still reads a
component's modules from the database. A backend keeps a component's modules in memory only if the
component was there when its process started. By its source, a Convex deployment that installs
Embedded for the first time runs slower until Convex next restarts its process. No run has measured
that: the release audit, on cloud previews, can time a fresh install's first calls beside a later
deploy's.

The merge engine has two ports, `crates/sequence` and `packages/embedded/src/sequence`, held to one
output; the TypeScript half of every parity row is `walker.ts` (`walker/chunk*.ts`, `fold.ts`,
`named.ts`, `layouts.ts`). The QuickJS-ng runtime against Convex's V8 is `compat/`
(`node tools/build.ts runtime --gate`); the native build's profile training is `pgo.ts`.

The bench application (`linear/convex`, `linear/local`) is what the core's rows and the deployment's
socket run; `tools/generate.ts` generates its `_embedded/`.
