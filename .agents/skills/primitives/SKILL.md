---
name: primitives
description: The map of Convex Embedded's core primitives -- the Txn guard and store views, process state as one enum with its waits and lifecycle inside it, keyspaces and their key layouts, Origin records, the frozen outbox, the one document commit, the field log, the held engine (Containers, Chars, the fold, Rank), the driver's held state, the session peer engine (frames, cells, waits, vector), the sequence engine in both ports, events and moved flags in Rust, Signal<T> in TypeScript, and the component's indexed tables -- each with what it is for, what one operation costs, its file, and a "use this for X, never build Y" line. Load before designing or writing any feature that keeps state, renders rows, syncs peers, or adds a keyspace, Origin kind, in-memory index, report, component table, flag or lifecycle, in crates/, packages/embedded/src, packages/swift or packages/kotlin, and before reviewing such a change.
---

# Primitives map

Rooms was built as a parallel system: 31 in-memory maps, a replayed blob log, a commit per
rendered row, and string-tuple keys. Three reviews and a scale run then found defects in that
parallel state, and cost regressions on paths that hold no room (the 12-07 rooms consolidation plan).
This page exists so the next feature starts from what is already here.

**The rule:** a new piece of state is a key in an existing primitive, or a variant of its owner's
state enum, unless you can name the job no primitive below does. If you can, write that reason on
the type. The same holds for behaviour: find the receiver that already does the job (`rg`,
`fallow dupes --near <path>`) and reuse or extend it; write new code only when nothing fits, and
name what you reused in the report. The per-edit hook reports a copy as you write it.

## Before you write state, answer these

1. **What reads it, and by what key?** That key is its keyspace key, in the same commit as the
   write that causes it. Never keep an in-memory map that you rebuild by replaying a log at open.
2. **When does it go?** Name the event that deletes it. If no event does, it grows with history,
   which is a bug (P7).
3. **Does a path that never uses the feature pay for it?** Check before the first read: no read,
   write or store job for a feature the device does not use.
4. **Is it already held elsewhere?** A value keeps one representation (P7). Read it from where it
   lives; never clone it into a second map.
5. **Is the key fixed-width?** Use ordinals from `Names` (`keyspace/names.rs`) and packed 16-byte
   row ids (`keyspace/key.rs`). Never use `(String, String, String)` keys and never join strings
   with `\u0000`.
6. **Is it a phase?** A flag, option, counter or sentinel that says which stage something is in
   is a variant of its owner's state enum (below; `docs/spec/principles.yaml`, Explicit).

## The primitives

### Store access: `Txn` and views

- **Files:** `crates/storage/src/store/txn.rs`; `store/views/mod.rs` (`receivers!`); `store/core.rs` (`atomic`).
- **For:** every read and write of the store, as `store.noun().verb()` under the operation lock.
  `atomic` is one BEGIN/COMMIT and joins an outer transaction; `unit` is a savepoint that also
  rolls back the held journal and the field folds.
- **Cost:** one lock and one job per view call. A view call per row in a loop is N commits.
- **Use this for:** one commit per event batch (a frame batch, an answer, a run).
- **Never build:** a per-row `store.x().y()` loop inside a turn, or a side queue on
  `EmbeddedStore` (`Guarded<Vec<…>>`) to carry results from the store to the driver. Return them.

### Process state: one enum, its waits inside it

- **Files:** `crates/remote/src/driver/session.rs` (`Link`, `Down`); `crates/remote/src/driver/ops.rs`
  (the one table of outstanding operations); `crates/kernel/src/client.rs` (`State`);
  `packages/embedded/src/storage/peer.ts` (`Peer`, the TypeScript shape).
- **For:** anything with a phase: a connection, a store handle, a join, a dial, a reset, a close.
- **Shape:** `docs/spec/principles.yaml`, Explicit: one sum type, each wait holding its id, changed
  only by its owner. Here that is a private field and one exhaustive match over state and input;
  an input whose id does not match the waiting variant is stale, dropped and counted; observers
  read it through `Signal<T>`.
- **Lifecycle:** `Open`, `Fenced { done }`, `Closed`, and `Ended { error }`. `Fenced` is a close
  under way: it fenced commits at its target and steps toward it (`docs/spec/storage/close.md`,
  Target, Steps). `Ended` is a failure, and keeps what close must still free. A second close awaits
  `done`; a failed close step stays `Fenced` or ends, never reaches `Closed`; the refusal is read
  off the state.
- **Cost:** one match per input. Leaving a state drops its wait: nothing to cancel or sweep.
- **Use this for:** every long-lived thing that can be in more than one phase.
- **Never build:** what Explicit forbids (`closed` beside a `Phase`, `ended` beside `Link::Ended`,
  `sentAt?` and `failure?` beside a status). `vp run shape` reports the shapes a pattern sees
  (the `explicit-*` rules in `.ast-grep/rules`). Durable phases are one tagged field in their keyspace record
  or component row.

### Keyspaces

- **Files:** `crates/storage/src/keyspace/table.rs` (the `Table` enum); each `keyspace/<name>.rs`
  documents its layout in its header.
- **For:** all durable state. Keys are ordered tuple fields: varint ordinals, packed ids, escaped
  text only for user strings.
- **Cost:** a point read or write is O(log) in the LSM. A range costs what it visits.
- **Use this for:** state keyed by what reads it, with a secondary index table (keys ending in the
  primary key, no value) when it is read two ways.
- **Never build:** an opaque append-only blob log replayed at open (the old `[Rooms][room][place]`),
  or a keyspace whose invariant is "present exactly while record X exists". Make it a field of X.

### Origin records

- **Files:** `keyspace/origin.rs`, `types/origin.rs`, `types/migration.rs` (kinds), `store/origin.rs`.
- **Key:** `[Origin][generation][identity][kind][record key]` (by mutation id or by row).
- **For:** per-push facts until settle (`PushEnvelope`, `PushReads`, `PushFrames`, `PushSwaps`).
  Also the landed copy of a row while anything local stands on it (`RemoteProjection`).
- **Cost:** 1 point write per kind per push, plus 1 read and 1 delete at settle.
- **Use this for:** a fact that one push or one row carries until its answer.
- **Never build:** an Origin kind written on every push for a feature most pushes do not use
  (`PushWritten` was 1→2 writes per keystroke), or a second per-row record beside
  `RemoteProjection`.

### The outbox (frozen)

- **Files:** `crates/storage/src/outbox.rs`, `docs/spec/storage/outbox.md`.
- **For:** unsent writes in a format frozen for good, and the commit's batch frame.
- **Cost:** one frame per commit.
- **Never build:** anything new in it. A new fact goes in an Origin record.

### The document commit (the one render path)

- **Files:** `store/documents.rs` (`Txn::commit`); `store/ledger.rs` (`write_commit`).
- **For:** every row a read sees, with its index entries, the watches it moves and its dirty
  heads. The document is the render cache, so read paths never merge.
- **Cost:** 1 document write plus the index entries whose key changed, per row, in the caller's
  commit.
- **Use this for:** rendering anything into rows, inside the commit of the event that moved it.
- **Never build:** a second document writer with its own commit per row (the old
  `overlay.rs::room_render`), or a read-time overlay (P2).

### The field log (collaborative rows by anyone)

- **Files:** `store/fields.rs` (`fields_commit`), `store/fields/placed.rs` (another writer's
  rows, waiting on their frontier), `keyspace/fields.rs`.
- **For:** the rows a collaborative field's writes author, own and foreign. A foreign row files as
  its writer's pending row once its frontier is held.
- **Cost:** for each field written, 1 meta read plus 3 writes (row, own, meta), and the replica
  read and write once a record. Placement costs what it files.
- **Use this for:** any collaborative write that arrives from a peer, a room member or the
  deployment.
- **Never build:** a mirror of which rows were offered or filed (`logged`, `offered`, `spent`).
  Ask the field.

### The held engine (held collaborative fields)

- **Files:** `crates/storage/src/held/` (`field.rs` `Field`; `mod.rs` `Chars`; `containers/`
  `Containers`, the fold, `Rank`; `readers.rs`, `records.rs`, `owners.rs`, `paged.rs`);
  `store/held.rs` (`held_with`); keys `FieldHeld`, `FieldHeldDocs`, `FieldHeldRecords`.
- **For:** the view is the head plus the pending records folded in rank order.
  - A record is own, a session member's (`MEMBER + slot`) or a room's (`ROOMED`, ranked by room
    order).
  - `lay` folds only the new record.
  - `refresh` re-folds the closure of what moved.
  - Rank is a pure function of the record, never stored.
- **Cost:**
  - an insert is O(log n) (counted tree);
  - a write is 1 head write plus 1 per changed doc and record;
  - a reader note is O(log R);
  - a record ranked below folded ones costs the records above it.
- **Use this for:** any held field write, whoever authored it. A new author kind is a new rank
  form, as the room's was (R10-R12).
- **Never build:** a per-cell list of foreign writes beside the engine, or a second fold.

### The driver's held state

- **Files:** `crates/remote/src/held.rs` (`Hold`), `crates/remote/src/driver/dispatch.rs`.
- **For:** which held fields need chunks, status or indexes read, and when a pending or room
  record leaves.
- **Cost:** must be O(what moved) per answer.
- **Use this for:** registering any record whose decision arrives with chunks
  (`Effect::Filed`, `placed`).
- **Never build:** a per-call walk over every record a field holds. `placing` and `forget_left`
  once walked `rooms.values()`; they now ask `rooms.telling()` and `rooms.leaving(...)`. Keep a
  count and a `ts`-ordered index.

### The session peer engine

- **Files:** `store/session.rs` (`session_place`, `session_value_place`,
  `session_vector`); `keyspace/session.rs` (layouts in its header, `session_frame_write`,
  `session_chained`); `crates/remote/src/link/mod.rs` (`Links`, `Link`, the coalescing
  `Queue`).
- **For:** peer frames and what they place. Frames are keyed
  `[SessionFrames][scope][author][draw][counter]` with flags, chain, signature and verdict
  signature. Cells are keyed by `(table, row, field)`; waits are keyed by the event that wakes
  them. The vector is the last key per author.
- **Cost:** one commit per batch; one seek per wait; a reopen replays nothing.
- **Use this for:** any frame-carrying sync (principal session, rooms, anything next), with the
  scope and the rank function as the only differences.
- **Never build:** a second frame store, in-memory frame maps rebuilt at open, or place numbers.

### Room order (rooms only, one implementation)

- **Files:** `crates/storage/src/store/room/order.rs` (`Room`); `crates/sequence/src/room.rs` and
  `packages/embedded/src/sequence/room/` (Header, Rank, Marks, `stand`).
- **For:** Ranked, Floored, Absorbed, Forked and Released over undecided room frames: standing write,
  record floor,
  convictions.
- **Cost:** O(log) per put/out. Resident state must be bounded by the undecided set.
- **Use this for:** deciding what stands at a room cell.
- **Never build:** a cell map, cell numbering or change log that outlives the writes in it.

### The sequence engine (both ports, change together)

- **Files:** `crates/sequence` (`chunk/` keys, mint, `chunk::rank::Rank`, `fold/`, `diff`,
  `codec`); `packages/embedded/src/sequence` (mirror). `--race gates --rows parity` holds them to one output.
- **For:** ordering chars and items by key, chunks by router, framed writes by `Rank` (principal,
  stamp, chain, room form, op).
- **Cost:** O(log s) per insert within a chunk of at most 4,096; mint is LogootSplit.
- **Use this for:** any new order: add a `Rank` form in both ports.
- **Never build:** a second order type with its own comparison in one port.

### Events, not polls

- **Rust:** an effect list plus moved flags or counters (`Links::effects`, `sealer.moves()`
  gating `Peers::seat`, `Room::changed`, the held `dirty` marks).
- **TypeScript:** `Signal<T>` (`packages/embedded/src/lib/signal.ts`): a write costs O(listeners).
- **For:** reporting and re-deriving only when an input moved it.
- **Use this for:** host reports, re-seats and re-dials, rebuilt on the event that moves them.
- **Never build:** a report rebuilt and compared every turn (the old peers report), or a
  "re-check everything" call each turn (`sealer.convicted(rooms.convicted())`).

### Component tables (Convex)

- **Files:** `packages/embedded/src/component/schema.ts`; `component/sequenced/` (the field log,
  replicas).
- **For:** deployment-side state, read through indexes whose fields are typed.
- **Cost:** one indexed read or write per access; Convex limits apply.
- **Use this for:** an index over typed fields (`["writer", "table", "rowId", "cell"]`).
- **Never build:** string keys joined with `"\u0000"` and split back, or a table whose rows mirror
  another table's.

## Review checklist for a stateful change

1. Every new map or keyspace names its reader's key, its deleting event, and why no primitive
   above holds it.
2. A device that never uses the feature does zero extra reads, writes or store jobs. Check this
   with the `core page keystroke` and `bounded` rows.
3. Each event is one commit; nothing renders per row in its own commit.
4. Resident memory is flat at 10x history with a fixed live set: add a counted row.
5. No string-tuple keys, no `\u0000` joins, no per-call walks over a whole collection, no
   per-turn rebuilds.
6. The reopen reads what is live, never the history.
7. Every long-lived thing names its state enum (`docs/spec/principles.yaml`, Explicit), and the
   shapes no rule sees are checked by reading: two maps or sets keyed alike that must agree (one
   keyed record), a value cached beside its source (a getter), a call valid only after another (a
   state or typestate), a check on one thread and a write on another.
8. Nothing repeats code that already exists: a copy is extracted into the receiver that owns the
   behaviour, never a second copy or a generic helper beside it.
