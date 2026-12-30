# Bench specification

Version: `bench/7` (2026-12-25). A change to anything below that changes what a number means bumps
the version, and a report states the version it was measured under.

The bench holds the product to what only a count, a byte or a second port can fail: the
one seeded whole-system oracle (`docs/engineering/shape.yaml`, Gates), and the gates the oracle cannot catch (two-port parity, a
replaced pack, a run's own answer under a held write, tenfold growth). There are no example suites.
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
groups; the default is `parity`.

| Rows         | Holds                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| `parity`     | the merge engine's two ports line for line and its searches: the chunk core's lists, trees, keyed values and kinds, and the keyed register against its Lean oracle                                                                                                                                                                                                                                                                                                                                                                                           |
| `relaid`     | a sealed call laid before its account is read, its pack replaced by one that lacks the function (docs/spec/fields/sealed.yaml, Relaid): its argument stays a stand-in, and under the same pack it is laid again whole; an action in flight where an install replaces or drops its pack answers `EMBEDDED_COMMIT_INDETERMINATE`, and a mutation it waits on, or one waiting on its own, waits for the next pack (docs/spec/runtime/kernel.yaml, Awaited)                                                                                                      |
| `cleared`    | a signed-in device's watches of the deployment's copy and of a draft it alone holds, through its clear (docs/spec/sync/auth/partitions.yaml, Clear): each loads before it shows anything more; a mutation under a watch, answered by the deployment or refused as never shown, ends the same whichever read of the replication driver's store steps fails once (docs/spec/sync/remote.yaml, Turn); a write sealed under a sender record the device has just drawn settles once the deployment answered all it was asked (docs/spec/sync/keys.yaml, Withheld) |
| `files`      | a device's action or mutation deletes a file it stored, then returns or throws: its URL asked later and the watch of its document answer `null`, save where the mutation threw, which leaves the file (docs/spec/files/storage.yaml, Delete)                                                                                                                                                                                                                                                                                                                 |
| `outrun`     | a device's write of a held field whose chunks it has not landed, the field moved from the value it was born from (docs/spec/fields/log.yaml, Outrun): a value its handler made stands, its argument written back leaves what another wrote                                                                                                                                                                                                                                                                                                                   |
| `switching`  | a signed-in device asks actions and mutations while its provider reads a token (docs/spec/sync/auth/switch.yaml, Paused): each goes after the `Authenticate` that names the answer, in the order asked, one asked under a provider only once admitted, and none while the provider has failed to answer                                                                                                                                                                                                                                                      |
| `created`    | a signed-in device watches the notes demo's queries under the id its own mutation returned, the deployment answering that mutation late, refusing it or committing it unanswered (docs/spec/queries.yaml, Created): no watch is handed a failure or `null` while its write stands                                                                                                                                                                                                                                                                            |
| `unsent`     | a signed-in device of the bench application writes out of reach, ends and is launched again (docs/spec/patterns.yaml, Settled): a list watched again shows the write, after a close, a crash or a switch of account, and with an answer before its push, and a co-member's row that reached it by a room frame (docs/spec/sync/peers.yaml, Released); a count keeps the stored answer, and a list with nothing unsent runs as before                                                                                                                         |
| `unreturned` | a Node device's own run of a query that checks access by a row it never returns, under a write whose answer is held: its watch shows the write where another query holds that row, and the deployment's answer where none does (`unreturned.ts`)                                                                                                                                                                                                                                                                                                             |
| `streams`    | a write in each of 101 rooms two members share reaches the other over the two devices' own endpoints, the second device's rooms seated before the link or after it, a device names a room it is not in to no effect, a frame whose author the logs do not seat leaves the link standing where one that fails under a seated key refuses it, and a member a device removed offline gets no session there, their link ending at the ordered `Remove` (docs/spec/sync/peers.yaml, Room, Signed)                                                                 |
| `enterprise` | the notes demo at enterprise scale on a private local backend (`scale.ts`): each size axis at `N` and `10N`, each count a unit a `gate` line red where it grows more than twofold                                                                                                                                                                                                                                                                                                                                                                            |

`enterprise` restarts its backend after the deploy, and `shapes` is red where a window still reads a
component's modules from the database. A backend keeps a component's modules in memory only if the
component was there when its process started. By its source, a Convex deployment that installs
Embedded for the first time runs slower until Convex next restarts its process. No run has measured
that: the release audit, on cloud previews, can time a fresh install's first calls beside a later
deploy's.

The merge engine is `crates/sequence`; what `packages/embedded/src/sequence` still ports of it is
deleted as the component's calls move to the Rust verbs. The native build's profile training is
`pgo.ts`.

The bench application (`linear/convex`, `linear/local`) is what the core's rows and the deployment's
socket run; `tools/generate.ts` generates its `_embedded/`.
