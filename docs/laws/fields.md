# Fields

`sequence` is the subsystem that replicates one collaborative field (`crates/sequence`,
`src/sequence`). A field has one typed root and container kinds `text` (with or without marks),
`list`, `tree`, `map` (`doc`), `set`, `count` and `cell`. A `record` is one replica's atomic write,
across every field one mutation writes; an `edit` is one change it authors at a container's
`path`, positional against the view it was authored on. An `entry` is one place in a field's log,
its `seq`, the ordinal of the commit that placed it: a record's entry takes its commit's ordinal,
and a drop takes none of its own but carries the ordinal of the commit it rides with, applied after
that commit's records, so a replica holding an ordinal holds every entry at it ("Retention and
recovery"); an `op` is one canonical change in it, positional at the canonical state before it and
carrying the ids it expects. A `writer` authors records; an `Id` (its writer and clock) names a
scalar or an item it minted. Text indexes count Unicode scalar values. None of these nouns is
application surface: there is no standalone field API.

A collaborative field is a plain value of its row. A query returns it as Convex returns any column,
and a mutation writes it with `ctx.db.insert`, `ctx.db.patch` or `ctx.db.replace`, as it writes any
column; there is no `ctx.db.field`, no verb, no position, no `locate`, and no `client.doc`. The
schema kind decides only how concurrent writes merge. The engine turns each write into the edits
its record carries by diffing the value the mutation wrote against the base, the field as the
mutation found it, per kind:

| Kind                | Value                                                                        | A write authors                                                                                                                                                                                                                                                                                                                                                                         |
| ------------------- | ---------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `text`              | a string                                                                     | a scalar diff: the common prefix and suffix are trimmed, and the window between is one hunk, a `Delete` of the base's scalars there and then an `Insert` of the value's, at the prefix's rank                                                                                                                                                                                           |
| `text` with marks   | `{ text, marks: { from, to, key, value }[] }`, `from`/`to` character offsets | the text diff, then per key each maximal run of characters whose written mark differs from what renders there after the text diff (the base's marks on the characters it keeps, none on those it inserts): a `Mark` of the written value, or of none, which retracts the key, over a framed range of those characters                                                                   |
| `count`             | a number                                                                     | a `Count` of the written value minus the base, an integer (`EMBEDDED_INVALID_ARGUMENT` otherwise); nothing when equal                                                                                                                                                                                                                                                                   |
| `set`               | an array of members                                                          | a `Remove` of each member the base held that the value drops, then an `Add` of each member the base lacks, members compared by Convex's index key (`crates/sequence/src/key.rs`, convex-backend `crates/value/src/sorting.rs`), in Convex's value order, which is the order a set renders in                                                                                            |
| `map`, `doc`        | an object                                                                    | per plain key: an `Assign` of each key whose value changed (compared by its one encoding, `Value::encode`), an `Unset` of each key the value drops; a plain value is replaced whole, and a key the schema declares a nested kind is diffed by that kind's law (a nested cell the value drops is cleared)                                                                                |
| `cell`              | any value                                                                    | a `Cell` of the written value when it differs from the base                                                                                                                                                                                                                                                                                                                             |
| `list` (`sequence`) | an array of plain objects                                                    | each item carries the engine's element identity under the reserved key `_id`, as a Convex document does: an item with no `_id` is placed after the item before it (the start when there is none), an `_id` the value drops is retracted, and a reorder moves only the items outside the longest run the base already orders (LIS, O(n log n)); an item's other keys are diffed as a map |
| `tree`              | an array of plain objects with `children`                                    | each node carries `_id` and nests its children under the reserved key `children`: the list law per sibling array, where a node whose parent changed is a move under its new parent, and a dropped `_id` retracts its subtree                                                                                                                                                            |

This diff law has two implementations, held to one output byte for byte: the device's, in Rust
(`crates/sequence/src/diff.rs`), which reads the field itself, a container at a time by path
(`Base`), and which the device's field store (`crates/storage/src/fields`) runs against the overlay
it holds when a mutation authors its record, and the deployment's, in TypeScript
(`packages/embedded/src/sequence/diff.ts`), which reads its `B` the same way (`Base`, which a text's
folded view and any other kind's v2 `Field` implement) and compiles the run of a device's record
against the same base (model A, below, `component/sequenced/compile.ts`). A change to either is a change to both, and `bench/run.ts --race merge`
holds the two ports to one output, line for line, over every kind's generated histories.

A list of plain values (`e.list(v.id("blocks"))`, a row order) is its own identity: a dropped
value is retracted, a new one inserted after the value before it, and only values outside the
longest run the base already orders move; a value held twice is told apart by its occurrence.
An `_id` is opaque (`crates/sequence/src/id.rs` `Id::text`): an application reads and writes it
back, never builds or parses it. An `_id` a list or tree value names that the base does not hold
is `EMBEDDED_INVALID_ARGUMENT`;
the engine assigns every `_id` when the mutation commits, and the next read of the row carries it.
A document declares its nested kinds in its projection validator (`e.doc(v.object({ blocks:
e.tree(v.object({ type: v.string(), content: e.text({ marks: true }) })) }))`): a key or item field
the schema types as a kind is that container, and every other value is plain.

Every kind above is written this way: `e.list`, `e.tree` and `e.cell` declare nested kinds inside
an `e.doc` projection only (declaring one outside a document is `EMBEDDED_DEFINITION`,
`src/schema/define.ts`), and `e.text` (with or without marks), `e.count` and `e.set` nest the same
way and are fields of their own too. A mark covers exactly the characters its writer marked: a
character any writer inserts beside it later stays unmarked unless its own writer marked it. A
rich text is read and written as `{ text, marks }`; its insert seeds its characters alone, so a
rich text's initial value carries no marks (`EMBEDDED_INVALID_ARGUMENT` otherwise).

There are no paged fields. A large document is normalized as Convex normalizes one: its blocks are
rows of their own table, each with its own rich text, its order is an `e.list(v.id("blocks"))` on
the parent row (and on each block for its children), and it is read with an ordinary paginated
query over the blocks. A record holds at most 256 commands, so one write creates a bounded number of
list items with nested containers; rows hold the rest.

The base `B` is the field as the mutation found it, read or not: a write with no read (a blind
`patch`) compiles against the same `B` as a read-then-write. On the device it is the overlay the
mutation runs on: canonical(S) with the replica's own pending records folded on in counter order,
kept as its pages while records are pending (`crates/storage/src/fields`, "Read cost"). On the
deployment a text's is `C_w(S) ⊕ fold(O)` (`component/sequenced/branch.ts`, `base.ts`): `C_w(S)` is the newest version at or below S
(`versions`) with the entries of the batch S falls inside through S, the writer's own placed as
they were placed and every other writer's applied, under the writer's own overrides; `O` is the
writer's records from the record's `since` that canonical(S) lacks, each folded once, in counter
order, at its own floor: a merged record as authored, a Head'ed one as the deployment wrote it (its
Head entry, queued or placed), a `none` or rejected one not at all, which is Convex's in-order
mutation semantics. Nothing recurses: no record is replayed at its own base. `B` stands at least on
the newest base of the records it folds (`component/sequenced/folds.ts`): a record stands on what
the one before it stood on, so a record whose run read a field at a seq past the one a later
record names (a field its device read without holding it, read at the head) raises the later
record's `B` to that seq, which folds only what it lacks. A base the floor has
passed (a record its device authored before its pin landed, or after its pin was released) stands
on the oldest version the field keeps, the floor's, and folds only what that version lacks. Any
other kind's is the same law on its v2 `Field` (`component/sequenced/composite.ts`, `kinds.ts`):
the newest version at or below S, read whole, with the log's entries through S stepped on (the
writer's own placed as they were placed, every other writer's applied) and `O` folded on at each
record's own floor. `B` is handed to the compile sealed by the deployment's secret, so the compile
stands on exactly what the handler read: a text's as its folded view, any other kind's as a frame
of the pages its folds changed over the version, which the compile opens, and as the value it
renders, which the handler reads. A mutation that
writes a field more than once authors one record of it, from the base to the last value written,
and a read of the row later in the same mutation returns the value written (Convex's
read-your-writes). A write that leaves the value equal to its base authors nothing. A field the device holds only as a manifest, which no held query discloses,
has no base on the device, so a write to it records nothing there: online the deployment runs the
call, offline it is refused `EMBEDDED_FIELD_PENDING` ("Disclosure"); the query that reads it is what
authorizes the device to hold it. A field a held query discloses whose
state has not landed yet is waited for while the deployment is reachable, the mutation running once
it lands, and refused `EMBEDDED_FIELD_PENDING` offline ("Disclosure"). A `replace` names every collaborative
field (`EMBEDDED_INVALID_ARGUMENT` otherwise, as Convex refuses a missing field), so no field is
dropped by a writer that never read it. A row's insert starts each field it names empty at seq 0
under the row's lineage, the value it seeds being that field's first write, placed in the
transaction that starts the field: a hosted insert's by `sequencer.write`, a device's by its push
(`Batch.start`), as a batch of its own would place it. So no committed write of a field stands
unplaced at seq 0, and a read of the row after its insert reads the value it seeded, as Convex's
read-your-writes holds; a write whose read found no head of its field starts it the same way. A record holds at most
256 commands on the device and the deployment alike, the writes of its nested `runMutation` calls
counted in it (`EMBEDDED_INADMISSIBLE` `limitExceeded` past that, which writes nothing). A mutation that throws on the device authors nothing.

A device's record carries its counter, its first clock and `since` (the oldest of its replica's
records unresolved when it was authored), and for each field it writes its `fieldRef`, the seq S
its edits stand on and its edits; the batch it is pushed in (`embedded:push`) runs its replicated
mutation once on the deployment, and the run decides it (model A, `component/sequenced/compile.ts`). Edits are
in resolved-identity form (`crates/sequence/src/v2/ops.rs`, `sequence/v2/ops.ts`), resolved on the
view they were authored on: an insert names its left origin and mints its ids, a list
or tree placement names its left origin by placement key and a move mints its new placement's key in
the same walk, and a delete, mark or retraction is a framed range, exactly the identities visible
in that view between its first and last, two ids however fragmented what lies between. An id names
one place on every state, so a record carries no view root, and the same bytes on another `B` are
the same write:

| Law     | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| ------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Base    | The run's reads of a collaborative field answer its `B` at the seq the device's run read it at: the record's for a field it writes, the push's for one it only read, and the head for one the device did not name. A text's `B` carries its frame, sealed with it (`component/sequenced/frame.ts`): the version it stands on, the fold space it read (its writer's fold cursor's, or none), its order's top, the order pages `B` changed or read from that space, and its overrides, own-authored-delete marks and aliases, which the compile opens, reading every other order page, the version's or the fold space's, by its exact key, and an id no frame page holds through `ids` at that version. Plain reads answer the deployment's state.                                                                                                                                                                                                                                                                                                                                                                                             |
| Merge   | When the run's compile of every field the record writes against that field's `B` (the write law, its changes resolved on `B` under the record's writer and clock) is the record's edits for that field byte for byte, and the run writes no field the record does not carry, the record's edits become canonical as authored: its field's sequencer places them on the record's writer's branch, merged with every other writer's entry since S. Ids never move between states, so the same bytes on another `B` are the same write, and a record that stood on a state the deployment does not hold (an own record Head'ed, a record its device dropped as doomed) resolves to other ids there and Heads. A keyed edit (an assignment, a set's member, a count's difference, a cell's value) means the same on any `B`, so key-addressed kinds merge across bases.                                                                                                                                                                                                                                                                           |
| Head    | Otherwise the run's writes stand: each field's compile, its ids minted at the push under the record's Head writer (`0x02 ‖ H(author, lp("head") ‖ lp(writer) ‖ u64be(counter))`) from clock 0 and never renamed, is placed on the record's writer's branch as that writer's own, as an entry the deployment names that carries `headOf` (the record's writer and counter); every field the record wrote gets one, empty where the run left it as `B` held it, and the device archives the version it showed as a `rejected` revision once the entry lands. A run that writes nothing a field does not already hold is `none`: its plain writes apply, and the device archives the same way.                                                                                                                                                                                                                                                                                                                                                                                                                                                   |
| Refusal | A handler that throws settles its record `rejected`, and a run that crosses a Convex limit or a record bound alone `EMBEDDED_INADMISSIBLE` `limitExceeded`: either writes nothing but the receipt, spends the record's counter, and the device archives its version. A record whose placement alone crosses a Convex limit at the head, or whose batch of one fails (the driver, "Retention"), is placed as a Head of its Head writer that writes nothing (`component/sequenced/place.ts`, `composite.ts`), never in part: its plain writes stand, and its device archives its version. That Head entry carries the failure (`Failure`, both engine ports): the batch's error as a push refuses a handler's throw, `EMBEDDED_REJECTED` with the `ConvexError` data it threw or none, or `EMBEDDED_INADMISSIBLE` `limitExceeded` for the placement past a limit, and for a refusal whose data the log page cannot hold, measured as the encoded row against Convex's document size, which is refused `limitExceeded` without the data, so no data keeps a record queued; the archived revision names it ("Settlement and durability", Origin). |
| Hosted  | A mutation no device ran (internal, scheduled, cron, a client's direct call) writes with the same `patch`: each field it writes is compiled against the head (`sequencer.hosted`), and authored as a record of that field's hosted writer (`0x02 ‖ H(author, lp("hosted") ‖ lp(field))`) that the field's sequencer places at the head in the mutation's own transaction (`sequencer.write`), so every query run after the mutation reads its write, as Convex's read-your-writes holds. A text's write compiles where it is placed, on the head itself (`Batch.compiled`), so its hosted read loads its rendered value and none of its order but, for a rich text, the order pages its marks' ends stand in. That placement writes no queue entry or record row and collects nothing below the floor, leaving the floor to the floor pass it schedules (`sequencer.floor`), so a hosted write reads and writes what moves the field's value (its head row and version, and another kind's rendered value) and its writer's admission row, and nothing a push or a pin writes. A device's record never authors as it.                         |

The hosted write laws:

| Law         | Guarantee                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| ----------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Identity    | A hosted write authors as its field's hosted writer, which no replica's writer derives.                                                                                                                                                                                                                                                                                                                                                                         |
| Idempotency | A hosted mutation's idempotency is the mutation's own: Convex runs a scheduled mutation once.                                                                                                                                                                                                                                                                                                                                                                   |
| Atomicity   | The record and the mutation's row writes commit or roll back together.                                                                                                                                                                                                                                                                                                                                                                                          |
| Counter     | A refused or rolled-back write spends no counter: the writer's counter and clock are its admission row's.                                                                                                                                                                                                                                                                                                                                                       |
| Concurrency | Two hosted writes of one field serialize on the writer's admission row, and a hosted write and a sequencer batch meet only on what both move: the field's value, as two Convex mutations writing one document do, under OCC. A run that writes a filter field of a row whose searched text has a head meets the batch on the head the same way: it reads the head for the version it writes ("Search", Hosted versions), and the batch's version reads the row. |
| Convergence | A hosted record is placed by its field's sequencer exactly as a device's merged record is.                                                                                                                                                                                                                                                                                                                                                                      |

A write's cost is linear in the value, never quadratic: the handler holds and writes the whole
value, as Convex rewrites the whole row, so the compile scans the base and the value, and the
engine work (ops, ids, bytes) is bounded by the scalars, members or keys that changed. A keystroke in
a large plain text is one scan and one hunk. A text's `B` reads immutable documents, never anything
a batch writes: one `versions` row; its view pages (and a rich text's mark view pages) whole, a
level at a time, since the handler reads the whole value; its order lazily (`Descent`), each
position a step, a fold or the compile resolves costing the order path to it, read by exact key or
through `ids` at the version, never the whole order; at most one log page; and `O`, the writer's
own records it authored the record on (those pending on its device then), from their `records`
rows by field, writer and counter, or the writer's fold cursor. A push reserves each record's reads
by that law before it runs it (`Tops.reserve`): the version's stored view pages, plus
`(commands + 1) × (h + LEVELS)`, `h` the order's height and `LEVELS` the `ids` levels. A call its
meter cut hands its fold on as the writer's fold cursor (`folds`, `sequencer.fold`): a root over
the pages the fold changed, in the writer's own space over the shared tree, so a drain folds each
record once, whatever the calls it is cut into. A field of any other kind is opened in part
(`Field.lazy`, `Reach`): its `B` is the newest version at or below S (`Kinds`), its directory's and
every container's view pages read a level of their trees at a time and its orders only where its
steps reach, the log past it stepped on (the writer's own entries placed as its own, every other
applied) and `O` folded on (`Composite.read`), handed to the compile as a frame of the pages it
changed and read and to the handler as the value it renders; a push reserves the version's pages
for it. Its pages pack its small containers into its directory's rows ("App tables
and the component"), so it costs about its stored bytes over the page budget in documents. A batch
names the replica's pending records once, and each record's `B` folds on only the batch-mates since
the record before it read the field.

Authorization is ordinary code in the application's query and mutation handlers: a query returns
the fields it may, and every write is the application's own mutation, which checks access again.
The run on the deployment is the one judge of what a record writes; the replicated mutation holds
the application schema, so a value its field cannot hold (a set member outside the declared member
validator, a text that is not a string) is `EMBEDDED_INVALID_ARGUMENT` there, as on the device.
