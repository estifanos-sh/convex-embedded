# Contracts

A contract identity guards one boundary between things built or deployed apart. `tools/generate.ts`
derives every identity from what a compiler, the encoder, or the declaration (`packages/embedded/src/contract/declaration.ts`, evaluated by Node) says, never from source text:
comments, formatting and body-only refactors never rotate one, and an edit to a signature or a
declaration cannot fail to. There is no hand-kept version number to forget.

| Contract  | Guards                                                                                    | Digest of                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| --------- | ----------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `wire`    | a device's artifact against a deployment (`EMBEDDED_PROTOCOL_MISMATCH`)                   | `WIRE_DECLARATION`'s transport surface (with the digest of each endpoint's exported validators, `tools/contract/validators.ts`), `LIMITS_DECLARATION` and `DIGEST_DECLARATION`; the sha256 of the records and entries the Rust codec writes for its fixed histories (`crates/bench/src/derive/frames.rs`, run at derivation time); rustdoc JSON of the `sequence` crate's record, entry and answer items and the `remote` crate's push, pull, page and upload shapes; the declarations `tsc` emits for the TypeScript codec (`src/sequence/op.ts`)                                                                                                                                                                                                                                                                                            |
| `storage` | the package's JavaScript against its native or WASM artifact                              | rustdoc JSON of `binding`, `kernel`, `node`, `storage` and `value` (public item paths and signatures), the declarations `tsc` emits for the binding's boundary (`src/storage/call.ts`, `native.ts`, `loop.ts`, `artifact.ts`), and `BINDING_DECLARATION`, `PUSH_DECLARATION`, `LIMITS_DECLARATION` and `DIGEST_DECLARATION`                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| `host`    | the React Native JavaScript and the Swift and Kotlin libraries against the host library   | rustdoc JSON of `host` with both ABIs (private items too: the crate is the bridge), the React Native side's emitted declarations (`specs/NativeConvexEmbedded.ts`, `src/native/runtime.ts`, `handle.ts`, `store.ts`, `loop.ts`), and `BINDING_DECLARATION`, `PUSH_DECLARATION`, `LIMITS_DECLARATION` and `DIGEST_DECLARATION`, as `storage` does                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `browser` | tabs and workers of different bundles coordinating one store                              | the emitted declarations of the coordinator protocol's boundary (`src/browser/coordinator/protocol.ts`, `src/worker/protocol.ts`, `src/worker/identity.ts`): its frames and its `Channel` layout                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |
| `runtime` | an application's bytecode pack against the engine that loads it (`EMBEDDED_DEFINITION`)   | rustdoc JSON of `runtime` (the handler port's engine half) and `pack` (the manifest's reader); the sha256 of the version and bytecode the vendored QuickJS-ng writes for a fixed program (`crates/bench/src/derive/bytecode.rs`, run at derivation time), since QuickJS reads bytecode unchecked; the declarations `tsc` emits for the shim's side (`src/runtime/engine.ts`, the natives and entry the engine and the shim agree on, and `src/runtime/context/port.ts`, the port's operations); and the bytes of a fixed signed manifest (the same derivation), so a change to the manifest's layout, its signature and key trailers among it, rotates this identity though no signature moves. A pack's manifest names the identity it was compiled under as its engine, the manifest format's version, and `Engine::open` refuses any other |
| `outbox`  | a store's unsent writes against every later version of the device (frozen, never rotates) | nothing: its format is version 3 below, outside every digest, and no derivation moves it                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |

The rustdoc projection drops docs, spans, source order and rustdoc's numeric ids and names every
type by its canonical path. Declarations are emitted with comments removed, and a side's boundary is only what its roots export and those declarations name, transitively (`tools/contract/reach.ts`): tsc emits every module a root imports, a body's imports too, and a module the boundary never names moves no identity. A generated identity that appears
in its own surface (a public constant, a literal type) is masked, so the derivation is a fixed
point. Every bound both languages enforce (Convex's document and transaction limits, the sequenced
protocol's) is declared once, in `LIMITS_DECLARATION` (`src/contract/limits.ts`), which the `wire`,
`storage` and `host` identities digest, and generated as `LIMITS` (`src/lib/limits.ts`) and
`value::Limits` (`crates/value/src/limits.rs`); neither language declares a copy. Every hash
is `H(domain, framed parts)` under a domain declared once, in `DIGEST_DECLARATION`
(`src/contract/digest.ts`), which the `wire`, `storage` and `host` identities digest, and
generated as `Domain` and `Keyed` in both languages (`src/lib/domain.ts`,
`crates/value/src/domain.rs`); a domain's constructor is private to its generated module in
TypeScript and to the `value` crate in Rust (`crates/value/src/digest.rs`), so no derivation
beyond them can name an unregistered one. Each language has one `Hasher` (`src/lib/digest.ts`,
`crates/value/src/digest.rs`): SHA-256 with `u32` big-endian length framing, HMAC-SHA256 for a
keyed domain, and one `Hex`.
`tools/generate.ts` derives each domain's digest over fixed parts (`crates/value/src/digests.txt`)
and fails unless both languages' `Hasher` reproduce it. The generated call table (`crates/binding/src/call.rs`, `src/storage/call.ts`) holds both sides of
every transport, the host's ABIs included, to `BINDING_DECLARATION`'s operations. A store's physical layout is not a contract: the store derives its layout identity at
runtime from the manifests of its keyspaces (each table's name and tag, the key and record
encodings, and the `wire` identity, "Reset") and the bytes its record codecs write (`StoreContract`): a
record of every kind, and of every enum variant, optional branch and bootstrap state a codec
writes differently, is written from fixed values by the product's own writers
(`storage::Samples`, `crates/storage/src/store/records.rs`; each enum's samples a chain through a
match over its variants, each bootstrap state key's values an enum, so a new one does not compile
unsampled). `tools/generate.ts` writes their bytes to `crates/storage/src/keyspace/records.txt`, which
`PINNED` digests at compile time, so a codec change moves the identity at the next generate and
`node tools/generate.ts --check` refuses a stale file. A store written under
another layout, or whose bytes hold no store, is emptied at open and opened afresh: its outbox
("The outbox") carries every write it had not sent across the change, and nothing else of it
survives.

The host's C header (`crates/host/include/convex_embedded_host.h`) is generated by cbindgen
from the Rust ABI. Effects and completions cross it in the binding encoding; the React Native
module's reader and writers for them (`packages/embedded/cpp/ConvexEmbeddedPerformed.hpp`) are
generated from the binding declaration's `performer`, the effects a native platform performs and
the inputs that complete them. Cargo writes
the header only to its build output; `tools/generate.ts` owns the
tracked copy, and `--check` refuses drift. Building a shipped artifact never rewrites that copy.
Each ABI is a feature of the `host` crate: an iOS build enables `abi-c`, an Android build
`abi-jni` (which takes `abi-c` with it), and the derivation enables `abi-jni` so JNI signatures are
compiled and digested on the build host too. Every platform hands the library the contracts it was
generated with before it opens a store (`cem_admit`, JNI's `Native.admit`, the TurboModule's
`admit`), and the library, not the platform, decides: a mismatch is refused `EMBEDDED_RUNTIME`
alike on every host.

Do not add compatibility aliases, numeric identity forms, hand-maintained protocol versions, or
translation paths for retired layouts; an incompatible artifact or store is rebuilt. The outbox
is the one exception (Principle 9 names it): each of its versions is read by every later version,
and a change to what it holds is a new version that every later version also reads.

## Reset

A rotation of the `wire` identity resets the deployment's state: nothing a component holds is
read across contracts. The component stamps the contract its state was written under (`contracts`,
one row, `component/stamp.ts`), and the store's layout identity names the `wire` identity too
(`Table::generation_manifest`), so a release's devices open their stores emptied, their outboxes
carrying every write they had not sent ("The outbox"). Precisely:

- Detection is an event. From a release whose stamp the component's state does not carry (it names
  another contract, or none), every call that reads or writes that state is refused as below, so no
  device of this contract reads the older one's state into its store and no write lands on state the
  reset then clears; a component holding none of that state is current under any stamp, and its
  first mutation stamps it (`Stamp.admit`). A refusal rolls its transaction back, so no refused call
  can begin the reset: the identity read (`embedded:pull` `identity`) answers `resetting` while the
  state is not current, `stalled` once the slice the stamp names has failed, been canceled or gone
  (`Reset.stalled`, whose read of that job is run again when the job's state moves), and a device
  sends `embedded:push` `reset` (`contracts.reset`: `Stamp.begin`, then `Reset.revive`) on each such
  answer, which begins the reset or schedules its slice again, and holds its identity read
  subscribed until that read answers otherwise, which is the reset's last slice moving the stamp
  (`crates/remote/src/driver/ops.rs`, `park`). Convex offers a component no hook at deploy, so no
  call sooner can begin it, and a deployment no device of the release reaches stays refused.
- The reset (`component/reset.ts`) is metered slices, each a mutation that deletes what its meter
  allows and schedules the next with `ctx.scheduler`, until no table it clears holds a row; a slice
  that stops inside a table leaves the rest for the next to find by the same read, so no cursor is
  kept. It clears, heads first, every table a contract shaped: the sequenced fields' heads, rendered
  values and starts, floors, sweeps, detached markers, what refused handles left owed, snapshot holds, pins, queue and its names,
  records, placements, log pages, versions, standing tracks, fold cursors and spaces, id index,
  retirement entries and pages; each writer's admission, receipts and ancestry; every replica's
  pages, members and redemptions; uploads; every pass's marker; and the joins. It keeps what no
  contract shapes: each row's lineage (`insertions`, `mints`, `minters`, and the lineage rows of
  `rendered`), the revisions, the deployment's secret, the row-sync epoch and the driver's row. Of
  the app's tables it writes only a searched text's copy, emptied through the `retire` handle the
  device's `reset` call made, which each slice hands the next ("Search", Handles), never one the
  state it clears names: a release that moves or removes the app's search functions still
  resets. A slice whose handle names no function (a deploy moved it after the call that scheduled
  the slice) fails refused `EMBEDDED_DEFINITION`, writing nothing, so the reset reads `stalled`
  and the device's next `reset` schedules a slice with its own handles; it never runs a slice
  again by itself. An app whose schema no longer searches a collaborative text hands none: the
  slices delete the marks and leave the versions in `embeddedSearch_<table>`, which no index the
  schema declares reads, the application's own rows to delete. The stamp names the slice scheduled (`job`),
  which is how a stalled reset is told apart.
- Until it ends, every component call that reads or writes that state (a hosted read or write, a
  page, a hold, a push, a feed or snapshot, an upload) is refused `EMBEDDED_PROTOCOL_MISMATCH` with
  `expected` naming this contract, writing nothing, so no read sees state partly cleared; a query so
  refused reads the stamp, so its next run is the reset's end. A device takes such a refusal of a
  query it holds (one expecting its own contract) as no answer: the query stays subscribed, its
  subscribers keep what they held, loading where they held nothing, and its next answer is the
  reset's end (`crates/remote/src/sync/client.rs`, `apply`); a page, push or other round trip of its
  own so refused is held, and sent again under a new request number once an identity read answers
  that no reset runs (`Operations::hold`). A hosted mutation an application called is answered the
  refusal, as Convex's client would be. Any such refusal arriving while no identity read is
  outstanding, its last answer having said no reset runs, is the event that the stamp moved: the
  device reads its identity again, once for that refusal and the others that arrive before the read
  answers (`Waiter::Stamp`), and the answer holds or sends what is held as above. That covers a
  reset begun after the device's identity read was answered, which it would otherwise never see,
  and a refusal Convex sent after the answer that the reset ended: a failed mutation's answer
  carries no timestamp and its worker sends it apart from the transitions
  (`crates/sync/src/worker.rs` in convex-backend, its `select_biased!`). The background passes
  (batches, floors, sweeps, detached and page passes) do nothing until it ends.
- Once it ends, the stamp is current, every collaborative field of every app row is its kind's empty
  value at seq 0 under the `fieldRef` its row's lineage names (no head stands, "Disclosure"), every
  plain column is as it was, and every revision is kept. A device reads that state from its emptied
  store's first pages; a write its outbox replays is a push like any other, and one that writes a
  collaborative field starts it from the value it writes ("Fields"): a record that read such a field
  at seq 0 reads its `B` as the kind's empty value, standing on no version (`Reads`, `stood`), as a
  field no head ever held does.

## The outbox

A replicated write is kept until the deployment answers it (Principle 5), and a store's layout
rotates freely, so the writes a store had not sent live outside the store, in a format frozen for
good (`crates/storage/src/outbox.rs`, the only reader and writer). Each is the plain Convex call
it was: the mutation's id, the identity partition it was written in, the function's path, its
arguments as Convex JSON, the device ids of the rows its run inserted, and the plain values its
run left in each row it wrote. No layout, engine, wire, pack or contract change can make it
unreadable.

Files. Two files beside the store's pool, the storage path with `-outbox-0` and `-outbox-1`
appended (in the same directory natively; in a browser two more OPFS files the worker opens with
the pool). A reset (`client.reset`, deleting the store)
deletes them with the store; an open that empties an unreadable store leaves them.

Format, version 3, the one this version writes and reads (versions 1 and 2, which held each
call's images whole, are not read: they were never released).
Integers are big-endian; a checksum is the low 32 bits of XXH64 with seed 0. A file is a 36-byte
header and then frames:

| Bytes | Header field                                                       |
| ----- | ------------------------------------------------------------------ |
| 0–7   | `CEOUTBOX`                                                         |
| 8     | the version, `0x03`                                                |
| 9–11  | zero                                                               |
| 12–19 | the file's epoch, `u64`                                            |
| 20–27 | the region's length in bytes, `u64`: the frames a compaction wrote |
| 28–31 | the region's checksum, `u32`                                       |
| 32–35 | the checksum of bytes 0–31, `u32`                                  |

A frame is its payload's length (`u32`, never 0), the payload's checksum (`u32`), and the payload:
one UTF-8 JSON object of exactly one of four kinds:

- `{"call":ID,"identity":KEY,"path":PATH,"args":ARGS,"inserts":[[TABLE,ID],...],"images":[...]}`:
  a write the store committed. `ARGS` is the arguments as Convex JSON (`convexToJson`), each
  argument the store already mapped to a hosted id written as that id; `inserts` the rows its run
  inserted, in order; `images` each row its run wrote, outside the component's tables, as
  `[TABLE,ID,CREATION,SET,UNSET]`, or `[TABLE,ID]` for a row it deleted. A written row's value
  (its plain fields as Convex JSON, without `_id` and `_creationTime`, and with no collaborative
  value: those live in the store's field records) is its base, the newest `base` frame before
  the call of the call's `KEY`, `TABLE` and `ID`, with each field `UNSET` (a list of field names)
  names removed and each field of `SET` (an object) set. Every id in them is named as `ARGS`
  names one.
- `{"base":[TABLE,ID,VALUE],"identity":KEY}`: a row's base, `VALUE` its plain fields as an image
  names them. The append that carries a call's image of a row whose partition holds no base for
  it writes the image whole as the row's base first, the image then setting and removing
  nothing, so a write costs what it changed against the base, never the row.
- `{"settled":[ID,...]}`: calls no replay may apply again, answered by the deployment, cancelled
  by a commit that failed, or dropped with their partition.
- `{"bound":[[FROM,TO],...]}`: renames of ids calls name, a row's device id to the hosted id its
  answered insert got, or a replayed call's recorded insert id to the id its replay minted. An id
  is read through every rename that chains from it.

Reading. The current file is the one of the higher epoch whose header checksum and region
checksum hold; a file whose header does not hold is not one. Its frames are read from the header
on, through the region, until the first whose length or checksum does not hold: a power cut's torn
tail. A call is live from its frame until a `settled` names it; a second frame for a call already
live is dead; a base is live while a live call stands on it. A version byte other than 3 in a
header that holds, or a frame that holds and is of another kind, refuses the open
`EMBEDDED_STORE_INCOMPATIBLE` and leaves every byte.

Cost. A commit appends its frames in one write: O(1) a call, never a rewrite of the file, and a
call holds what its write changed against each row's base, so k writes of one d-byte row hold
k·Δ + d. Once the dead bytes (settled calls, the bases no live call stands on, `settled` and
`bound` frames) weigh as much as the live ones, the next append compacts: the live calls, each
after the bases it stands on, renames applied, become the region of the other file under the next
epoch, written region first and header last. A compaction overwrites the file a power
cut falls back to, so when a call is live it runs only after a sync made the current file
durable; the file it leaves keeps everything until the next compaction. So the outbox holds at
most about twice its live calls, and each byte is copied a constant number of times.

Order. The frames a transaction stages are written just before its commit, a call's in the
commit that queues its push, a `settled` in the transaction that settles it, a `bound` with the
settlement that maps its rows; a rolled-back transaction writes none. Every fence of the store
(a flush, a close, a FULL commit) syncs the outbox before the log. So, after any power cut:

- Invariant: every push the store holds queued is live in the outbox, and a call live in the
  outbox that the store does not hold queued is one whose commit did not reach the store (its
  caller was answered a failure or nothing) or whose store was emptied.

Recovery. The outbox is read before the store. When the store cannot be read under this
version's layout, its pool is emptied and opened afresh, once. When the core has the
application's functions and the store is in a partition, it reconciles both ways: a queued push
the outbox lacks is appended, and each live call of the partition the store does not hold is
queued again in written order, through this version, as a push of no device run. Its arguments
and images are read through every rename; each row its call inserted gets an id this partition
mints, which a rename records and every later call reads, and each hosted row an image names is
named by the id this store gives it (the one a page that discloses it binds); its id paths come
from the function's current validator (none when the function is gone); its seed is its id, as
every push's is; its
after-images are its images, of the tables this version still replicates, which write no row and
which only a refusal reads. The deployment's run decides what it writes, as for a record of no
field (Head, "Fields"). A refusal settles it `rejected` with its typed code like any push, and
lists one `rejected` revision per image by the rule every refused write follows ("Settlement and
durability", Archive): its `mutationId` the call's, its value the plain values the call's run
left (a collaborative value its old store held is not carried), its `code` and `data` the
refusal's.
Offline after such an open, the device shows none of the replayed writes until the deployment
answers them, and a write sent before the change and answered after it may run twice, since the
deployment does not deduplicate by mutation id ("Admission laws").

Not carried: a local table, a device-only mutation, a revision only the device held, a file not
yet uploaded (an argument naming it is refused at replay), the files a call's run stored (its
replay's stores are Convex's own, so a file already uploaded is kept twice: "Files", Stored),
and the read state the store had.
