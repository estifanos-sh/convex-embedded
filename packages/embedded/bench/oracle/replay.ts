/**
 * The growth sweep's calls of the application's whole push path: each call is the application's
 * `embedded:push` (`server/push.ts`), whose `Call` prepares its records, runs them through the
 * module's real run (`Runs`, `Replays`, `Capture`, `Ledger`) over the {@link App}'s handlers and
 * logs, holds and answers them through the component's own functions, every one run by its
 * registered handler over a {@link Versions} store by the {@link Registry}; a settle is every job
 * the calls scheduled run until none is left. The device is the engine's TypeScript port
 * authoring each held write over its view of the field as the deployment holds it once settled.
 * {@link Replay.split} sends a call of records each inserting a block and placing it in a held
 * order, {@link Replay.labels} a `jot` then plain `label`s of its row, each counted by the
 * transport functions they cross (`Registry.crossings`) and held to plain Convex's rows.
 */
import { patchValueToJson } from "convex-js/value";
import { mutationGeneric } from "convex/server";
import { ConvexError, convexToJson, jsonToConvex, type Value } from "convex/values";

import { Addressed } from "../../src/component/chunked/addressed";
import { Field, PENDING, type Row as Opened } from "../../src/component/chunked/field";
import { Log } from "../../src/component/chunked/log";
import { ConvexReads } from "../../src/component/chunked/reads";
import { Amends } from "../../src/component/sequenced/amends";
import { Admissions } from "../../src/component/sequenced/admissions";
import type { Frame } from "../../src/component/viewed";
import { writerTie } from "../../src/component/chunked/records";
import { digest } from "../../src/component/chunked/version";
import { Meter } from "../../src/component/meter";
import { Field as LogField } from "../../src/component/sequenced/field";
import { Lineage } from "../../src/component/sequenced/lineage";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../../src/contract/wire";
import { Value as Values } from "../../src/client/value";
import { Hasher, Hex } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { hashValue } from "../../src/lib/hash";
import { EntropyStream, withEntropy } from "../../src/lib/entropy";
import { EmbeddedInvariantError, errorMessage } from "../../src/lib/error";
import { Limit } from "../../src/lib/limit";
import { LIMITS } from "../../src/lib/limits";
import { OWN, ROWS } from "./appending";
import { Minted } from "../../src/lib/minted";
import { TableNumber } from "../../src/lib/table";
import { Partition } from "../../src/lib/partition";
import { Prints } from "../../src/lib/prints";
import { record } from "../../src/lib/record";
import { Sip } from "../../src/lib/sip";
import { DocumentSize } from "../../src/lib/size";
import { Writer } from "../../src/sequence/writer";
import { Row as Logged, opMinted } from "../../src/sequence/fold/row";
import { Frontier } from "../../src/sequence/fold/frontier";
import { Fold } from "../../src/sequence/fold/field";
import { PENDING as UNSETTLED } from "../../src/sequence/fold/rows";
import { closedRow } from "../../src/component/sequenced/log";
import { arrayBuffer } from "../../src/component/sequenced/bytes";
import { commitTsPlaceholder } from "../../src/lib/commit";
import { Writer as Bytes } from "../../src/lib/writer";
import { type Anchor, type Op, writeBody, writeWrap } from "../../src/lib/sealed";
import { Random } from "./history";
import { type Append, Keyrings, SIGNED_ENTRY } from "../../src/component/keyring";
import { CLEARED } from "../../src/component/contract";
import { Author } from "../../src/sequence/chunk/author";
import { Tie } from "../../src/sequence/chunk/tie";
import type { Edited } from "../../src/sequence/chunk/fold";
import { type Op as Chunked, Row as Chunk } from "../../src/sequence/chunk/op";
import { ItemId } from "../../src/sequence/chunk/items";
import { emptyValue, type Kind } from "../../src/sequence/schema";
import {
  compareStrings,
  equalValues,
  valueField,
  valueItems,
  valueObject,
  valueText,
} from "../../src/sequence/values";
import { Push } from "../../src/component/chunked/push";
import { Seal } from "../../src/lib/seal";
import { fieldValue } from "../../src/schema/field";
import { Packed } from "../../src/server/packed";
import { Lineages } from "../../src/server/lineage";
import { Installation } from "../../src/server/installation";
import { ValueHasher } from "../../src/lib/hash";
import { nestedQueryCrossing } from "../../src/server/nest";
import { UnitRow } from "../../src/component/unitrow";
import { EMBEDDED, Embedded } from "../../src/schema/embedded";
import { Pairs } from "../../src/schema/pairs";
import { Paged } from "../../src/server/paged";
import { Transport } from "../../src/server/transport";
import { Rows } from "../../src/lib/rows";
import { Loads } from "../../src/component/loads";
import { Op as Asked } from "../../src/runtime/context/port";
import { Blob } from "../../src/runtime/globals/blobs/blob";
import { mutationTransportCrossing } from "../../src/server/batch";
import { Nested } from "../walker/nested";
import {
  App,
  EMPTY,
  FOLIO,
  OUTLINE,
  REFS,
  FORGED,
  HELD,
  HELDS,
  type Viewable,
  mirrored,
  GLOSSES,
  column,
  typed,
  TASKS,
  ending,
  optioned,
  Raiser,
  shifting,
  Ticks,
  unreadable,
  LONG,
  NOTE,
  TEXTS,
  PADDING,
  INSTALLATION,
  MASK,
} from "./app";
import { Validator } from "./validator";
import type { RoomClaim } from "../../src/component/room";
import { authSession } from "./auth";
import { placed, WALKED } from "./walked";
import { Called } from "./called";
import { Registry } from "./registry";
import { Reds } from "./reds";
import type { Json } from "../runner/json";
import { Allocations } from "./allocations";
import type { Applies } from "./applies";
import { type Ctx, type Doc, Versions } from "./store";
import { Costs } from "./costs";
import type { Failure } from "./system";

/** The tables whose rows the reaper drops by keyring, in its order, before it drops the keyring
 * itself (`src/component/reaper.ts`). */
const REAPED = [
  "entries",
  "standings",
  "seats",
  "wraps",
  "senders",
  "invites",
  "stagings",
  "accounts",
] as const;

const EPOCH = 1_700_000_000_000;
const REPLICA = "d1".repeat(16);
/** {@link Replay.parted}'s calls: the acts, the index ranges handed, and what a local Convex backend
 * answered and left, rows and then jobs. */
const PARTED: readonly (readonly [
  acts: readonly ("call" | "read" | "schedule" | "other" | "handle" | "mint" | "own")[],
  ranges: number,
  answered: string,
  rows: number,
  jobs: number,
])[] = [
  [["call"], 2, "done", 1, 0],
  [["call"], 1, "refused", 0, 0],
  [["call"], 0, "refused", 0, 0],
  [["schedule"], 1, "done", 0, 1],
  [["schedule"], 0, "refused", 0, 0],
  [["call", "call"], 2, "done done", 2, 0],
  [["call", "call"], 1, "refused refused", 0, 0],
  [["schedule", "schedule"], 1, "done done", 0, 2],
  [["schedule", "schedule"], 0, "refused refused", 0, 0],
  [["call", "schedule"], 2, "done done", 1, 1],
  [["call", "schedule"], 1, "refused refused", 0, 0],
  [["schedule", "call"], 2, "done done", 1, 1],
  [["schedule", "call"], 1, "done refused", 0, 1],
  [["schedule", "call"], 0, "refused refused", 0, 0],
  [["read"], 3, "done", 1, 0],
  [["read"], 2, "refused", 0, 0],
  [["call", "read"], 3, "done done", 2, 0],
  [["call", "read"], 2, "done refused", 1, 0],
  [["schedule", "read"], 3, "done done", 1, 1],
  [["schedule", "read"], 2, "done refused", 0, 1],
  [["handle"], 2, "done", 0, 1],
  [["handle"], 1, "refused", 0, 0],
  [["handle"], 0, "refused", 0, 0],
  [["handle", "handle"], 2, "done done", 0, 2],
  [["schedule", "other"], 1, "done done", 0, 2],
  [["other", "schedule"], 0, "refused refused", 0, 0],
  [["call", "other"], 2, "done done", 1, 1],
  [["handle", "other"], 2, "done done", 0, 2],
  [["schedule", "handle"], 2, "done done", 0, 2],
  [["schedule", "handle"], 1, "done refused", 0, 1],
  [["mint"], 2, "done", 0, 0],
  [["mint"], 1, "refused", 0, 0],
  [["mint"], 0, "refused", 0, 0],
  [["mint", "mint"], 2, "done done", 0, 0],
  [["mint", "schedule"], 2, "done done", 0, 1],
  [["schedule", "mint"], 2, "done done", 0, 1],
  [["schedule", "mint"], 1, "done refused", 0, 1],
  [["call", "mint"], 3, "done done", 1, 0],
  [["call", "mint"], 2, "done refused", 1, 0],
  [["mint", "call"], 3, "done done", 1, 0],
  [["mint", "call"], 2, "done refused", 0, 0],
  [["mint", "handle"], 3, "done done", 0, 1],
  [["mint", "handle"], 2, "done refused", 0, 0],
  [["own", "own"], 1, "done done", 0, 0],
  [["own"], 0, "refused", 0, 0],
];
/** {@link Replay.strayed}'s calls: the acts, each of a row held or gone, the index ranges handed, and
 * what a local plain Convex backend answered. */
const STRAYED: readonly (readonly [
  acts: readonly (readonly [verb: "get" | "insert" | "patch" | "replace", row?: "held" | "gone"])[],
  ranges: number,
  answered: string,
])[] = [
  [[["get", "gone"]], 0, "refused"],
  [[["patch", "held"]], 0, "refused"],
  [[["patch", "held"]], 1, "extra"],
  [[["patch", "gone"]], 0, "refused"],
  [[["patch", "gone"]], 1, "missing"],
  [[["replace", "held"]], 0, "refused"],
  [[["replace", "held"]], 1, "extra"],
  [[["replace", "gone"]], 0, "refused"],
  [[["replace", "gone"]], 1, "missing"],
  [
    [
      ["patch", "gone"],
      ["get", "gone"],
    ],
    0,
    "refused refused",
  ],
  [
    [
      ["patch", "gone"],
      ["get", "gone"],
    ],
    1,
    "missing done",
  ],
  [
    [
      ["patch", "held"],
      ["get", "held"],
    ],
    0,
    "refused refused",
  ],
  [
    [
      ["patch", "held"],
      ["get", "held"],
    ],
    1,
    "extra done",
  ],
  [
    [
      ["patch", "held"],
      ["get", "gone"],
    ],
    1,
    "extra refused",
  ],
  [
    [
      ["patch", "held"],
      ["get", "gone"],
    ],
    2,
    "extra done",
  ],
  [
    [
      ["replace", "held"],
      ["get", "held"],
    ],
    1,
    "extra done",
  ],
  [
    [
      ["get", "held"],
      ["patch", "held"],
    ],
    1,
    "done extra",
  ],
  [[["insert"]], 0, "extra"],
  [[["insert"], ["get", "held"]], 0, "extra refused"],
  [[["insert"], ["get", "held"]], 1, "extra done"],
];
const LISTED = Reds.load();

/** {@link Replay.spent}'s row in `reds/`, naming each spend whose transaction a first call's
 * module loads lose, leaving its context too little room. */
const SPENT_LOST = "ended spend lost";
/** {@link Replay.rewritten}'s row in `reds/`: two undeclared whole writes of one held text
 * merged where the later stands alone. */
const REWRITTEN = "ended rewritten merged";
/** {@link Replay.doubled}'s listed red: the record refused once prepared first. */
const DOUBLED = "argued one argument two fields";
/** {@link Replay.crossed}'s row in `reds/`: a refusal's crossing past its transaction's reads. */
const CROSSED = "nested refusal past a receipt";
/** {@link Replay.crossed}'s row in `reds/`: a call main merges, refused past its push's own read
 * of its writer's admission row. */
const NARROWED = "nested merge past a receipt";
/** {@link Replay.strewed}: the most index ranges a push spends beside its handler's on a record of
 * as many held texts as one holds, each a row's (docs/spec/fields/kinds.yaml, Commands): on `each`,
 * its row's patch, its control's read and, where it is started, its control's patch, and `once`, an
 * unstarted record's being its device's first, which stamps the state and files the replica. */
const STREWN = [
  { started: true, each: 3, once: 112 },
  { started: false, each: 2, once: 137 },
] as const;
/** What {@link Replay.strewn}'s push came to. */
interface Strewn {
  readonly failures: Failure[];
  readonly answered: string;
  readonly kept: number;
  readonly crossed: boolean;
  readonly next?: string;
}
/** How {@link Replay.strewn}'s record goes: as its device sends it, its run retiring that device, or
 * prepared before its run, its stale reads on a snapshot one version behind its transaction's. */
type Sort = "sent" | "retiring" | "prepared";
/** A record refused past a limit, as its answer names it. */
const LIMITED = "limitExceeded EMBEDDED_INADMISSIBLE limitExceeded";
/** {@link Replay.strewed}: fewer index ranges than a crossing's module loads as it starts, so no span
 * of reads whose crossing starts and loads past the limit falls between two of its steps. */
const LOADING = 16;
/** {@link Replay.strewed}'s row in `reds/`: a call that retires its own device, thrown for good. */
const RETIRES = "nested retirement of its own device";
const UNADMITTED = "a record its replica's admission row answers is not run";
/** {@link Replay.beside}: what two pushes of one device share whatever fields they write, and the
 * application's row, which each patches with what it rendered. */
const SHARED: ReadonlySet<string> = new Set([
  `/${App.TABLE}._id`,
  "admissions._id",
  "admissions.by_writer",
  "chunkNames.by_row",
]);
/** {@link Replay.strewn}'s rows one record starts, few enough that every limit holds it. */
const STARTING = 100;
/** {@link Replay.buried}'s row in `reds/`. */
export const BURIES = "a settle that buries a deleted text reads each device that typed in it";
export const NAMES = "a settle that buries a text whose devices each read the last";
/** When a device's first record is pushed beside a pass ({@link Replay.under}). */
export const TYPED = ["early", "before", "within", "after"] as const;
/** {@link Replay.under}'s row in `reds/`. */
export const OVERWRITES = "a first write under a floor deletes what others typed since";
/** {@link Replay.filled}'s row in `reds/`. */
export const FILLED = "a settle that adds a writer a full root cannot hold";
/** {@link Replay.itemized}'s row in `reds/`. */
export const ITEMIZES = "an edit of one item's text reads the text of every item";
/** {@link Replay.unowned}'s rows in `reds/`, by when the write comes that a plain write's ids stop. */
export const UNOWNED = {
  hosted: "a replicated write after a plain write's ids",
  reordered: "a replicated write after a plain write of a child before its parent",
  written: "a replicated write of ids its field does not hold",
  returned: "a replicated write of an item another write deleted",
  after: "a device's record after a plain write's ids",
  before: "a device's record a settle refuses beside a plain write's ids",
  wedged: "a row a plain write's ids wedged",
  late: "a call the deployment runs, made before a reset and sent after it",
} as const;
type Unowned = keyof typeof UNOWNED;
/** An item of what a value must leave: its text, the held item whose `_id` it keeps or none, and
 * the place in `gives` of the node it stands under. */
type Given = readonly [text: string, kept?: number | undefined, under?: number | undefined];
/** {@link LEFT}'s value no `_id` or parent of which is in doubt, only its order, a row of its own. */
const CHILD_FIRST = "a child written before its parent";
/** {@link Replay.unowned}: a value written over a list or a tree's two items, `a` then `b`, and the
 * items docs/spec/fields/kinds.yaml, Opaque leaves of it, in the order a read gives them. */
const LEFT: readonly {
  readonly name: string;
  readonly field: string;
  readonly value: (held: readonly Value[]) => Value[];
  readonly gives: readonly Given[];
}[] = [REFS, TASKS, OUTLINE].flatMap((field) => {
  const A: Given = ["a", 0];
  const B: Given = ["b", 1];
  const at = (held: readonly Value[], index: number): Value => held[index] ?? null;
  const under = (item: Value, parent: Value) => ({
    ...record(item),
    parent: valueField(parent, "_id") ?? null,
  });
  return [
    {
      name: "an item more",
      field,
      value: (held) => [...held, { t: "c" }],
      gives: [A, B, ["c"]],
    },
    {
      name: "an item copied with its _id",
      field,
      value: (held) => [...held, at(held, 0)],
      gives: [A, B, ["a"]],
    },
    {
      name: "an item copied before its place",
      field,
      value: (held) => [at(held, 1), ...held],
      gives: [B, A, ["b"]],
    },
    {
      name: "an unknown _id",
      field,
      value: (held) => [...held, { _id: "none", t: "c" }],
      gives: [A, B, ["c"]],
    },
    {
      name: "an unknown _id twice",
      field,
      value: (held) => [{ _id: "none", t: "c" }, ...held, { _id: "none", t: "d" }],
      gives: [["c"], A, B, ["d"]],
    },
    ...(field === OUTLINE
      ? [
          {
            name: CHILD_FIRST,
            field,
            value: (held: readonly Value[]) => [under({ t: "c" }, at(held, 0)), ...held],
            gives: [A, ["c", undefined, 0], B] as const,
          },
          {
            name: "a parent naming no node",
            field,
            value: (held: readonly Value[]) => [...held, { t: "c", parent: "none" }],
            gives: [A, B, ["c"]] as const,
          },
          {
            name: "a node its own parent",
            field,
            value: (held: readonly Value[]) => held.map((item) => under(item, item)),
            gives: [A, B] as const,
          },
          {
            name: "two nodes each the other's parent",
            field,
            value: (held: readonly Value[]) =>
              held.map((item, index) => under(item, at(held, 1 - index))),
            gives: [A, ["b", 1, 0]] as const,
          },
          {
            name: "a node under a cycle, written first",
            field,
            value: (held: readonly Value[]) => [
              under({ t: "c" }, at(held, 0)),
              under(at(held, 1), at(held, 0)),
              under(at(held, 0), at(held, 1)),
            ],
            gives: [B, ["a", 0, 0], ["c", undefined, 1]] as const,
          },
          {
            name: "a child of a node copied with its _id",
            field,
            value: (held: readonly Value[]) => [
              ...held,
              at(held, 0),
              under({ t: "c" }, at(held, 0)),
            ],
            gives: [A, ["c", undefined, 0], B, ["a"]] as const,
          },
          {
            name: "a child of a node of an unknown _id",
            field,
            value: (held: readonly Value[]) => [
              ...held,
              { _id: "none", t: "c" },
              { t: "d", parent: "none" },
            ],
            gives: [A, B, ["c"], ["d", undefined, 2]] as const,
          },
        ]
      : []),
  ];
});
/** {@link Replay.jumbled}: when the plain write comes to a device's push, or before a replicated one. */
export const JUMBLED = ["before", "after", "hosted"] as const;
export type Jumbled = (typeof JUMBLED)[number];
/** {@link Replay.overlong}'s row in `reds/`. */
export const UNCODED = "a write a settle refused names no code";
/** {@link Replay.overlong}: the items its list starts at. */
export const LENGTHY = LIMITS.arrayItems - 92;
/** The items one record places there, a command each (docs/spec/fields/log.yaml, Bounded). */
const LAID = 250;
/** {@link Replay.argued}'s row in `reds/`: a mutation handed arguments that are no object. */
const ARGUED = "argued mutation no object";
/** Arguments a query declaring none never named. */
const ECHOED = { extra: "x", n: 1 };
/** The writer the replica's held rows go under. */
/** {@link Replay.buried}: a text whose deletion starts a pass. */
const BURIED = 20_000;
const WRITER = Hex.encode(Writer.replica(REPLICA).bytes);
/** The `pair` shape's text once a hosted write grew it, and what the other device's record adds
 * over it: together past a document's 1 MiB, each alone within it. */
const GROWN = 600_000;
/** docs/spec/storage/outbox.md, Twice: the `bytesWritten` a `heavy` leaves its kept value, and how
 * far its value falls short of it or passes it. */
const ROOM = 1_048_576;
const MARGIN = 4096;
/** {@link Replay.stepped}'s plain inserts: ten rows of 900 KiB. */
const STEPPED = 10 * 900 * 1024;
/** The ids {@link Replay.stepped}'s record mints, past the rows its inserts take. */
const STEPPED_ROWS = 32;
/** docs/spec/queries/pagination.yaml, Asked: the rows an `ended` open's page spans. */
const ENDED = 6;
/** The notes of {@link Replay.plain}, each near Convex's document limit, so that a reset mints
 * their items again in more than one step. */
const PLAIN = 24;
/** The most job runs one settle takes before it is no settle. */
const JOBS = 400;
/** {@link Replay.hosted}'s keystrokes. */
const HOSTED = 4;
/** {@link Replay.retired}: a seeded re-key map's bytes, the maps one setup write inserts, the bytes
 * the maps are set to outweigh the field by, the characters each edit appends, the edits it takes
 * before giving up on a map, and the edits after it that drain the maps' excess. */
const MAPPED = 32;
const SEEDED = 5000;
const OVER = 1024;
const APPENDED = 200;
const RETIRED = 200;
const DRAINED = 20;
/** {@link Replay.across}: the characters the device's append reads, one chunk short of a re-key,
 * and the incarnation its padding map takes, past every one the text's folds mint. */
const ACROSS = 3900;
const PADDED = 1_000_000_000;
const UNNUMBERED = PADDED + 1;
/** {@link Replay.across}: what lies below the incarnation the append is keyed on once its map is
 * deleted: nothing, a live chunk, or a kept map. */
export type Past = "none" | "live" | "kept";
/** {@link Replay.widened}: the forwarded calls kept, whose values pass what one collection step
 * reads, the characters each answers, and those of every id past the first's one. */
const FORWARDED = 12;
const ANSWERED = 1_000_000;
const NAMED = 300;
/** {@link Replay.crowded}: the pushes that each write every text. */
const CROWDED = 4;
/** {@link Replay.trailing}: the re-key maps kept, more than any push there may retire, and the ids its
 * record mints, past the rows its inserts take. */
const TRAILING = 12;
/** The minted rows a `paired` run names, each a pair its row's patch keeps. */
const PAIRED = 1000;
export type Trailed =
  | "held"
  | "unheld"
  | "beside"
  | "before"
  | "over"
  | "nested"
  | "hosted"
  | "logged"
  | "same"
  | "later"
  | "paired"
  | "kept";
/** What an `over` or `nested` run writes over the short text its record holds. */
const OVERWRITTEN = "seedy";
const TRAILING_ROWS = 32;
/** The inserts of each record {@link Replay.minting} pushes. */
const MINTING = 20;
/** The records a `roomed` push carries, the most ranges its first leaves them, room for each, and
 * the most a second leaves its own call. */
const WAITING = 4;
const ROOMED = 320;
const EMPTIED = 80;
/** The records each push of {@link Replay.passed} carries, the sequences it runs both ways, the
 * steps a scripted record draws from and the most records a sequence holds. */
const PASSED = [1, 8, 100] as const;
/** The rows, each edited by a record of its own that nests a query and inserts, one push of
 * {@link Replay.passed} files; and those whose records only edit, the last more than one pass
 * files. */
const STOOD = [10, 100] as const;
const SPREAD = [100, 1_400] as const;
/** The rows, each holding a label of so many characters, a push edits behind records that write. */
const LADEN = { rows: 25, label: 400_000 } as const;
const SEQUENCES = 400;
const STEPS = [
  "mark",
  "same",
  "add",
  "copy",
  "append",
  "name",
  "find",
  "ask",
  "insert",
  "call",
  "refused",
  "owe",
  "skip",
  "cancel",
  "keep",
  "caught",
  "drop",
] as const;
const STRODE = 6;
/** Sequences run before the drawn ones: a record that patches a row to what it holds, then one that
 * writes and is refused, or that ends the pass before itself having written. */
const UNCHANGING: readonly (readonly (readonly (typeof STEPS)[number][])[])[] = [
  [["same"], ["insert", "refused"]],
  [["same"], ["insert", "keep"]],
  [["same"], ["insert", "ask", "keep"]],
  [["same"], ["find", "keep"]],
];
/** What each record {@link Replay.passed} pushes as another account does, one for each kind of thing a
 * run leaves behind: its patches, inserts, jobs, files and revisions, and a call it catches; and
 * `wide` ones, three of which fill a push the pass of all three is too long for, so a second runs. A `gone`
 * record types into a row deleted since. */
const FOREIGN: readonly {
  readonly steps: readonly string[];
  readonly typing: boolean;
  readonly prepared: boolean;
  readonly wide?: true;
  readonly gone?: true;
}[] = [
  { steps: ["mark"], typing: false, prepared: false },
  { steps: ["insert", "mark"], typing: false, prepared: false },
  { steps: ["schedule"], typing: false, prepared: false },
  { steps: ["cancel"], typing: false, prepared: false },
  { steps: ["file"], typing: false, prepared: false },
  { steps: ["call"], typing: false, prepared: false },
  { steps: ["tried", "insert"], typing: false, prepared: false },
  { steps: ["keep"], typing: false, prepared: false },
  { steps: ["caught", "insert"], typing: false, prepared: false },
  { steps: ["insert"], typing: true, prepared: false },
  { steps: ["insert"], typing: true, prepared: true },
  { steps: ["skip", "insert"], typing: false, prepared: false, wide: true },
  { steps: ["mark"], typing: true, prepared: false, gone: true },
];
/** The rows one `fill` call of {@link Replay.absorbed} inserts. */
const ABSORBED = 500;

type Row = Record<string, Value>;
/** A keyring call a record carries (docs/spec/sync/keys.yaml, Borne). */
type Carried = Partial<Omit<Append, "principal" | "unlineaged">>;
/** A `JSON.stringify` replacer spelling an int64 as Convex's JSON does not, for a log line. */
const int64s = (_: string, each: unknown): unknown =>
  typeof each === "bigint" ? `${each}n` : each;
/** A row a record of the call inserted: its local id, whether its insert throws, and what the
 * record wrote of it. */
interface Born {
  readonly local: string;
  readonly fails: boolean;
  readonly values: Readonly<Record<string, Value>>;
}

/** One record as the device built it. */
interface Sent {
  readonly name:
    | "insert"
    | "born"
    | "edit"
    | "write"
    | "nested"
    | "peek"
    | "glance"
    | "remove"
    | "grow"
    | "large"
    | "type"
    | "note"
    | "split"
    | "join"
    | "link"
    | "relink"
    | "skim"
    | "put"
    | "blind"
    | "parent"
    | "rank"
    | "child"
    | "mirror"
    | "twin"
    | "jot"
    | "mend"
    | "capped"
    | "strict"
    | "doubled"
    | "barred"
    | "denied"
    | "memoing"
    | "filing"
    | "weighty"
    | "span"
    | "twain"
    | "press"
    | "beside"
    | "trim"
    | "pin"
    | "lay"
    | "block"
    | "tag"
    | "drained"
    | "sessioned"
    | "label"
    | "relabel"
    | "forge"
    | "forgeNested"
    | "opened"
    | "echo"
    | "restore"
    | "keep"
    | "heavy"
    | "fill"
    | "tally"
    | "lodge"
    | "enveloped"
    | "thenned"
    | "told"
    | "retally"
    | "recount"
    | "drew"
    | "drewLate"
    | "staled"
    | "deferring"
    | "strewing"
    | "relayed"
    | "oversending";
  readonly args: Record<string, Value>;
  readonly counter: number;
  readonly key: string;
  /** Drawn to throw: answered `rejected`. */
  readonly fails: boolean;
  readonly local?: string;
  readonly held: HeldSent[];
  /** Its writes of fields the sequenced log holds (`w`, fields/log.yaml, Faithful). */
  readonly logged?: readonly LoggedSent[];
  /** The ids it mints past its inserts' (`m`): a written text's characters. */
  readonly minted?: number;
  /** Its clock (`k`) where it is not its counter: past every id its device minted before. */
  readonly clock?: number;
  /** What plain Convex's run of it does to the model's rows. */
  readonly apply: (rows: Map<string, Row>) => void;
  /** Its answer is its shape's to judge: recorded, never failed on. */
  readonly asked?: true;
  /** The foreign room records' cells it claims (`z`, sync/peers.yaml, Superseded). */
  readonly claims?: readonly RoomClaim[];
  /** The files its run stored, by the hosted id each upload bound (`f`). */
  readonly files?: readonly { ordinal: number; storageId: string; frame: Frame }[];
  /** Sent again prepared first, once answered `stale` (`v`, fields/log.yaml, Hold). */
  readonly prepared?: true;
}

interface LoggedSent {
  readonly table: string;
  readonly rowId: string;
  readonly field: string;
  readonly row: ArrayBuffer;
  /** docs/spec/fields/log.yaml, Second */
  readonly delta?: ArrayBuffer;
  readonly argument?: string;
  /** docs/spec/fields/disclosure.yaml, Capability: what its field's open granted. */
  readonly cap?: string;
  readonly upTo?: bigint;
}

interface HeldSent {
  readonly table: string;
  readonly rowId: string;
  readonly name: string;
  readonly field: string;
  readonly counter: number;
  readonly rows: { address: string[]; row: ArrayBuffer }[];
  readonly argument?: string;
  readonly pair: Record<string, unknown>;
  /** docs/spec/fields/log.yaml, Removed */
  readonly emptied?: true;
}

/** A field as the device holds it while it builds a call: its view, and the index its ops go
 * under. */
interface Viewed {
  readonly table: string;
  readonly field: Field;
  readonly own: number;
  readonly stored: boolean;
  readonly seed: Value;
  readonly ref: string;
  readonly rowId: string;
  readonly writer: string;
}

/** The capabilities a read's answer handed for a row's fields. */
type Granted = { readonly cap: string; readonly upTo: bigint };
type Capped = ReadonlyMap<string, Granted>;

/** The ways {@link Replay.barred}'s writer pushes: over a body another replica wrote or an outside
 * write seeded again, ops naming another author, a record he says was answered `stale`, or
 * one the application answers without writing it. */
type Barred = "stale" | "outside" | "forged" | "claimed" | "quiet" | "unread";

/** The claimed calls of `tallied`'s check. */
type Claimed = "tally" | "thenned" | "told" | "retally" | "recount" | "staled";

class Stop {
  constructor(readonly failure: Failure) {}
}

/** A viewed field's value on a row holding no key for it. */
const EMPTIES = new Map<string, Value>(Object.entries(EMPTY));
const RICHES: ReadonlySet<Viewable> = new Set(["gloss", ...GLOSSES]);
const blank = (field: Viewable): Value =>
  EMPTIES.get(field) ?? (RICHES.has(field) ? mirrored("") : field === TASKS ? [] : "");
const buffer = (bytes: Uint8Array): ArrayBuffer => new Uint8Array(bytes).buffer;
const queried = (ctx: Ctx): ConvexReads => Reflect.construct(ConvexReads, [ctx]);
const message = (error: unknown): string =>
  error instanceof Error ? `${error.name}: ${error.message}` : JSON.stringify(error);

/** `value` as it must read back: each rich text painted, each tree outlined, every `_id` aside,
 * keys in order. */
const shown = (kind: string, value: Value | undefined): string => {
  const strip = (held: Value | undefined): Value | undefined => {
    if (Array.isArray(held)) return held.map((item) => strip(item) ?? null);
    const fields = valueObject(held);
    if (fields === undefined) return held;
    const out: Record<string, Value> = {};
    for (const key of Object.keys(fields).sort()) {
      const each = key === "_id" ? undefined : strip(fields[key]);
      if (each !== undefined) out[key] = each;
    }
    return out;
  };
  if (kind === "rich") return JSON.stringify(strip(painted(value)));
  if (kind === "tree") return JSON.stringify(strip(Nested.outline(value)));
  if (kind === "object") {
    const fields = valueObject(value) ?? {};
    return JSON.stringify(
      strip({ ...fields, ...(fields.title === "" ? { title: undefined } : {}) }),
    );
  }
  return JSON.stringify(strip(value));
};

/** A rich text's marks painted per char, the latest over an earlier, as maximal runs. */
const painted = (value: Value | undefined): Value => {
  const text = valueText(valueField(value, "text"));
  const chars = text.length;
  const keyed = new Map<string, (Value | undefined)[]>();
  for (const mark of valueItems(valueField(value, "marks"))) {
    const key = valueText(valueField(mark, "key"));
    let held = keyed.get(key);
    if (held === undefined) keyed.set(key, (held = Array.from({ length: chars }, () => undefined)));
    const to = Math.min(Number(valueField(mark, "to")), chars);
    for (let at = Number(valueField(mark, "from")); at < to; at++)
      held[at] = valueField(mark, "value") ?? null;
  }
  const marks: Value[] = [];
  for (const [key, held] of [...keyed].sort(([a], [b]) => compareStrings(a, b))) {
    let at = 0;
    while (at < chars) {
      const mark = held[at];
      let end = at + 1;
      while (end < chars && equalValues(held[end], mark)) end += 1;
      if (mark !== undefined) marks.push({ from: at, key, to: end, value: mark });
      at = end;
    }
  }
  return { marks, text };
};

/** What the `split` shape left ({@link Replay.split}): each record's held verdicts and the first
 * block's order. */
export interface Split {
  readonly failure?: Failure;
  readonly verdicts: readonly string[];
  readonly order: Value;
  /** The bytes the device's push and its settle wrote, by table. */
  readonly written: ReadonlyMap<string, number>;
  /** What crossed each function call of the device's pushes, by name. */
  readonly crossed: ReadonlyMap<string, { calls: number; args: number; result: number }>;
}

/** What {@link Replay.jotted} counts. */
export type Jotted = "admission" | "ranges";

/** Others' writes of the note `key`, begun, and what ends them. */
type Others = (replay: Replay, key: string) => Promise<() => Promise<unknown>>;

/** What a device is answered past a text or a mark taken away: documents, and none of it. */
const UNTOLD = "started, untold";

export class Replay {
  readonly #app = new App();
  readonly #store = new Versions(
    () => undefined,
    new Map([
      [App.TABLE, App.NUMBER],
      [App.BLOCKS, App.BLOCKS_NUMBER],
      [App.PARENTS, App.PARENTS_NUMBER],
      [App.ROOMS, App.ROOMS_NUMBER],
      [App.SEATS, App.SEATS_NUMBER],
      [App.TALLIES, App.TALLIES_NUMBER],
    ]),
    this.#app.indexes,
    new Map(),
    (owner) => Validator.tables(App.SCHEMA, owner),
  );
  readonly #registry = new Registry(this.#store);
  /** The rows plain Convex's run of every applied record leaves, by key. */
  readonly #model = new Map<string, Row>();
  /** Each row's hosted id, as its insert's answer named it, by key. */
  readonly #ids = new Map<string, string>();
  /** The held fields of each row the device holds an applied record of that no fold folded yet,
   * which a settle folds: `Field::pending` in `crates/storage`. */
  readonly #unfolded = new Map<string, Set<string>>();
  readonly #offs = { next: 0 };
  readonly #outcomes: Record<string, number> = {};
  /** The reds a check recorded and ran on past. */
  readonly #reds: Failure[] = [];
  /** The records plain Convex's run applied, by counter. */
  readonly #applied = new Set<number>();
  readonly #origins = new Map<number, string>();
  /** Each answered record's held verdicts, by counter: none where every one applied. */
  readonly #verdicts = new Map<number, string[]>();
  /** The `forge` or `drewLate` record's answered error. */
  #forge: Value | undefined;
  /** The `opened` record's answered error. */
  #opened: Value | undefined;
  #doubled: Value | undefined;
  #barred: Value | undefined;
  /** Each answered record's outcome, code and refusal, by counter. */
  readonly #answers = new Map<number, string>();
  /** The last counter the device spent: a replica's first record is its push 0. */
  #counter = -1;
  #acked = -1;
  #keys = 0;
  /** Whether every job a call scheduled ran since the last call. */
  #settled = true;
  #step = 0;
  /** The epoch the device's store replicates, which its pushes name: none until a reset's
   * (docs/spec/sync/reset.md, Pushed). */
  #epoch: string | undefined;
  readonly #log: string[] = [];
  readonly #costs = new Costs(this.#store);

  constructor(private readonly seed: number) {
    this.#app.register(this.#registry);
  }

  /** {@link Costs}: the operations committed since the last look judged, `records` the push's
   * where the last is one. */
  #cost(records?: readonly Sent[]): void {
    for (const op of this.#registry.costs()) {
      const push = op.name === App.PUSH;
      for (const line of this.#costs.judge(
        op,
        this.#step,
        push,
        push ? (records?.length ?? 0) : op.units,
      ))
        this.#say(`cost: ${line}`);
    }
    for (const line of this.#costs.conflicts(this.#step)) this.#say(`cost: ${line}`);
  }

  #say(line: string): void {
    this.#log.push(`  [${this.#step}] ${line}`);
  }

  #fail(check: Failure["check"], text: string): never {
    throw new Stop({ step: this.#step, check, message: text });
  }

  /** A red that leaves the rest of its check to run, so each later verdict is judged too. */
  #red(check: Failure["check"], text: string): void {
    this.#reds.push({ step: this.#step, check, message: text });
  }

  /**
   * An editor's Enter (`demos/notes/convex/blocks.ts`, `split`) over the whole push path: a block
   * whose order a hosted run's two splits filled, settled, then `splits` records, one a call
   * (docs/spec/sync/push.yaml, Batch), the first inserting a block after the order's first and
   * each later one after the block the record
   * before it inserted, each placing it in the held `order` as the device's view renders that, by
   * the id the device minted for it (docs/spec/fields/lineage.yaml, Held). Plain Convex's handler
   * places the id its insert returned, the same row, so every record applies, none answered
   * replaced (docs/spec/fields/lineage.yaml, Respelled), and the order holds the new blocks by
   * their hosted ids where the device placed them. `filled` more hosted splits fill the order
   * between its two first blocks; where `named`, each record names the block it goes after by id, the
   * one the record before it inserted, as `papers:insert` does, so each runs alone. What crossed
   * each function call of the device's pushes is counted, and the records `applies` counts their
   * chunk fields applying.
   */
  async split(splits: number, filled = 0, named = false, applies?: Applies): Promise<Split> {
    return await this.#quiet(async () => {
      const key = this.#key();
      const order = (): Value =>
        Registry.value(
          this.#store.docs(this.#store.scoped(App.BLOCKS)).find((each) => each.key === key)
            ?.order ?? null,
        );
      const hosted = (named: string): string => {
        const doc = this.#store
          .docs(this.#store.scoped(App.BLOCKS))
          .find((each) => each.key === named);
        if (doc === undefined) this.#fail("threw", `no block ${named}`);
        return String(doc._id);
      };
      const verdicts: string[] = [];
      const written = new Map<string, number>();
      const crossed = new Map<string, { calls: number; args: number; result: number }>();
      try {
        await this.#guard(async () => {
          await this.#registry.mutation("notes:block", { key });
          const rowId = hosted(key);
          this.#ids.set(key, rowId);
          const first = this.#key();
          const middle = Array.from({ length: filled }, () => this.#key());
          const last = this.#key();
          for (const each of [first, ...middle, last])
            await this.#registry.mutation("notes:split", { key: each, into: key });
          for (const each of [first, ...middle, last]) this.#ids.set(each, hosted(each));
          await this.#settle();
          const viewed = await this.#block(rowId);
          const sent: Sent[] = [];
          const placed: string[] = [];
          let after = first;
          let anchor = hosted(first);
          for (let at = 0; at < splits; at += 1) {
            this.#counter += 1;
            const local = this.#local(App.BLOCKS);
            const next = this.#key();
            placed.push(next);
            const value = [...valueItems(await viewed.field.render())];
            value.splice(value.indexOf(anchor) + 1, 0, local);
            const held = [await this.#held(viewed, "order", value, this.#counter, true)];
            sent.push(
              this.#sent(
                "split",
                named
                  ? { key: next, into: key, after, placed: anchor }
                  : { key: next, into: key, after },
                this.#counter,
                next,
                false,
                held,
                local,
                () => {},
              ),
            );
            after = next;
            anchor = local;
          }
          const before = new Map(this.#store.written);
          let left = sent;
          this.#registry.crossings = crossed;
          applies?.open();
          try {
            for (let pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8) this.#fail("threw", "the device's splits never answered");
              const { answered, unstarted } = await this.#push(left);
              left = await this.#rekey(left.slice(answered), unstarted);
            }
          } finally {
            applies?.close();
            this.#registry.crossings = undefined;
          }
          await this.#settle();
          for (const [table, bytes] of this.#store.written)
            if (bytes !== (before.get(table) ?? 0))
              written.set(table, bytes - (before.get(table) ?? 0));
          for (const record of sent) {
            const each = this.#verdicts.get(record.counter) ?? [];
            verdicts.push(...record.held.map((_, at) => each[at] ?? "applied"));
          }
          this.#say(
            `${splits} split(s) of ${key}: ${verdicts.join(" ")}; order ${JSON.stringify(order())}`,
          );
          if (verdicts.some((verdict) => verdict !== "applied"))
            this.#fail(
              "refused",
              `${splits} split(s) naming the rows they insert: ${verdicts.join(" ")}, plain Convex applies each`,
            );
          const want = [first, ...placed, ...middle, last].map(
            (each) => this.#ids.get(each) ?? each,
          );
          const render = await this.#store.read(this.#store.now, async (ctx) => {
            const field = await Field.open(
              queried(ctx),
              Lineage.ref(App.BLOCKS, rowId, "order"),
              this.#app.order,
              this.#blockRow(rowId, "order"),
            );
            return field === undefined ? undefined : await field.render();
          });
          for (const [what, held] of [
            ["row", order()],
            ["field", render ?? order()],
          ] as const)
            if (!equalValues(held, want))
              this.#fail(
                "lost",
                `the block's order ${what} holds ${JSON.stringify(held)}, plain Convex ${JSON.stringify(want)}`,
              );
        });
        return { verdicts, order: order(), written, crossed };
      } catch (error) {
        if (error instanceof Stop)
          return { failure: error.failure, verdicts, order: order(), written, crossed };
        throw error;
      }
    });
  }

  /** The block `rowId`'s `name` as its row holds it. */
  #blockRow(rowId: string, name: "order" | "cells"): Opened {
    const doc = this.#store
      .docs(this.#store.scoped(App.BLOCKS))
      .find((each) => String(each._id) === rowId);
    return { kind: "value", value: Registry.value(doc?.[name] ?? []) };
  }

  /** The device's view of the block `rowId`'s `name`: settled, the field as the deployment holds
   * it, else seeded from its row. */
  async #block(rowId: string, name: "order" | "cells" = "order"): Promise<Viewed> {
    const kind = name === "order" ? this.#app.order : this.#app.cells;
    const ref = Lineage.ref(App.BLOCKS, rowId, name);
    const doc = this.#store
      .docs(this.#store.scoped(App.BLOCKS))
      .find((each) => String(each._id) === rowId);
    const seed = Registry.value(doc?.[name] ?? []);
    return await this.#store.read(this.#store.now, async (ctx) => {
      const reads = queried(ctx);
      const stored = await Field.open(reads, ref, kind, { kind: "value", value: seed });
      const opened =
        stored ??
        Field.seeded(
          reads,
          Field.first({ field: ref, table: App.BLOCKS, rowId, name }, kind, seed),
          kind,
          seed,
        );
      await opened.adopted(seed);
      await opened.lay();
      await opened.all();
      const own = (await reads.name(ref, WRITER))?.index ?? PENDING;
      return {
        table: App.BLOCKS,
        field: opened,
        own,
        stored: stored !== undefined,
        seed,
        ref,
        rowId,
        writer: WRITER,
      };
    });
  }

  /**
   * docs/spec/fields/log.yaml, Hold: a `jot` setting a row's held `body`, which defers its fold,
   * then `n` `label`s of the same row, one record a call, each a plain write that fits beside it, as
   * plain Convex applies them all. `applies` counts the records the chunk fields apply and
   * `crossed` every function call the pushes made, by name.
   */
  async labels(
    n: number,
    applies?: Applies,
  ): Promise<{
    failure?: Failure;
    crossed: ReadonlyMap<string, { calls: number; args: number; result: number }>;
  }> {
    return await this.#quiet(async () => {
      const crossed = new Map<string, { calls: number; args: number; result: number }>();
      try {
        await this.#guard(async () => {
          const { key, id, viewed } = await this.#grown();
          const value = `${viewed}${"b".repeat(1_000)}`;
          const viewing = await this.#view(key, "body", new Map(), new Map());
          this.#counter += 1;
          const sent: Sent[] = [
            this.#sent(
              "jot",
              { id, body: value },
              this.#counter,
              key,
              false,
              [{ ...(await this.#held(viewing, "body", value, this.#counter)), argument: "body" }],
              undefined,
              () => undefined,
            ),
          ];
          for (let at = 0; at < n; at += 1)
            sent.push(this.#labeling("label", key, id, `label ${at}`));
          this.#registry.crossings = crossed;
          applies?.open();
          try {
            for (let left = sent, pushes = 0; left.length > 0; pushes += 1) {
              if (pushes >= 8 + n) this.#fail("threw", `the ${n} labels never answered`);
              left = left.slice((await this.#push(left)).answered);
            }
          } finally {
            applies?.close();
            this.#registry.crossings = undefined;
          }
          const modeled = this.#model.get(key);
          if (modeled !== undefined) this.#model.set(key, { ...modeled, body: value });
          await this.#settle();
          const refused = sent.filter(
            ({ counter }) =>
              !["merge", "head", "none"].includes(
                (this.#answers.get(counter) ?? "none").split(" ")[0] ?? "",
              ),
          );
          const label = valueText(Registry.value(this.#row(key).label ?? ""));
          const body = valueText(Registry.value(this.#row(key).body ?? ""));
          this.#say(
            `jot then ${n} labels: ${refused.length} refused, label ${JSON.stringify(label)}, body ${body.length} characters`,
          );
          if (refused.length > 0 || label !== `label ${n - 1}` || body !== value)
            this.#fail(
              "refused",
              `jot then ${n} labels: ${refused.map(({ name, counter }) => `${name} #${counter} ${this.#answers.get(counter) ?? ""}`).join(", ")}; label ${JSON.stringify(label)}, body ${body.length} characters, plain Convex applies each`,
            );
        });
        return { crossed };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, crossed };
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Hold; docs/spec/principles.yaml, Cost: `n` pure `jot`s of `held`
   * texts of one row, each pushed and settled, then one more naming the first of them or all: the
   * dead index entries its push walked in its writer's admission, and the ranges it began. */
  async jotted(
    n: number,
    held: number,
    naming: "one" | "all",
  ): Promise<{ failure?: Failure; walked: Record<Jotted, number> }> {
    const walked = { admission: 0, ranges: 0 };
    const texts = ["body", NOTE, ...TEXTS].slice(0, held);
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const key = this.#key();
          const local = this.#local();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const id = this.#ids.get(key);
          if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
          this.#store.tombs = new Map();
          for (let at = 0; at < n; at += 1) {
            await this.#push([await this.#jot(key, texts, "x")]);
            await this.#settle();
          }
          const { deadIn, counted } = this.#store;
          const dead = deadIn.get("admissions") ?? 0;
          const began = counted.ranges;
          await this.#push([await this.#jot(key, naming === "one" ? ["body"] : texts, "x")]);
          walked.admission = (deadIn.get("admissions") ?? 0) - dead;
          walked.ranges = counted.ranges - began;
          await this.#settle();
          for (const text of naming === "one" ? ["body"] : texts) {
            const value = valueText(Registry.value(this.#row(key)[text] ?? ""));
            if (!value.endsWith("x".repeat(n + 1)))
              this.#fail(
                "lost",
                `${n + 1} jots of x left ${text} ending ${JSON.stringify(value.slice(-8))}, plain Convex appends each`,
              );
          }
        });
        return { walked };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, walked };
        throw error;
      }
    });
  }

  /** A row whose logged `field` stands `empty`, an open having granted its capability. */
  async #disclosed(
    field = REFS,
    empty: Value = [],
  ): Promise<{
    key: string;
    id: string;
    kind: Kind;
    granted: { cap: string; upTo: bigint };
  }> {
    const key = this.#key();
    this.#counter += 1;
    await this.#push([
      this.#sent("insert", { key }, this.#counter, key, false, [], this.#local(), (rows) => {
        rows.set(key, { ...EMPTY, key });
      }),
    ]);
    await this.#settle();
    const id = this.#ids.get(key);
    if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
    const kind = this.#app.installation.kinds.get(App.TABLE)?.get(field);
    if (kind === undefined) this.#fail("threw", `the app declares no ${field} kind`);
    this.#counter += 1;
    await this.#push([
      this.#sent(
        "lay",
        { id, field, value: empty },
        this.#counter,
        key,
        false,
        [],
        undefined,
        (rows) => {
          const held = rows.get(key);
          if (held !== undefined) rows.set(key, { ...held, [field]: empty });
        },
      ),
    ]);
    await this.#settle();
    const page = await this.#landed(`${Transport.READS}/notes:listed`, {
      [Transport.READ]: { kind: "open" },
      [Transport.ARGS]: { paginationOpts: { numItems: 1, cursor: null }, fail: false },
    });
    const pageUpTo = valueField(page, "upTo");
    const change = valueItems(valueField(page, "changes") ?? []).find(
      (each) => valueField(each, "rowId") === id,
    );
    const capped = valueItems(valueField(change ?? null, "caps") ?? []).find(
      (each) => valueText(valueField(each, "field")) === field,
    );
    if (capped === undefined || typeof pageUpTo !== "bigint")
      this.#fail(
        "read",
        `the page disclosed no ${field} capability: ${valueItems(
          valueField(change ?? null, "caps") ?? [],
        )
          .map((each) => valueText(valueField(each, "field")))
          .join(",")}`,
      );
    const held = fieldValue(valueField(change ?? null, "fields"), field) ?? null;
    const handed = {
      cap: Seal.held(valueText(valueField(capped, "tag")), held),
      upTo: pageUpTo,
    };
    const opened = Registry.value(
      await this.#registry.mutation(App.PUSH, {
        request: {
          kind: "open",
          contract: CURRENT_WIRE_CONTRACT_ID,
          epoch: this.#epoch ?? null,
          fields: [
            {
              table: App.TABLE,
              rowId: id,
              field,
              digest: hashValue(Domain.PLAIN, held),
              ...handed,
            },
          ],
        },
      }),
    );
    const [granted] = valueItems(valueField(opened, "fields") ?? []);
    const cap = valueField(granted ?? null, "cap");
    const upTo = valueField(granted ?? null, "upTo");
    if (typeof cap !== "string" || typeof upTo !== "bigint")
      this.#fail(
        "threw",
        `the open of ${field} granted ${JSON.stringify(opened, int64s).slice(0, 400)}, held ${JSON.stringify(held)}`,
      );
    await this.#settle();
    return { key, id, kind, granted: { cap, upTo } };
  }

  /** docs/spec/fields/log.yaml, Settled, Flipped: a logged list of {@link LENGTHY} items, the row's
   * or one its item holds, which two devices each add `added` to, neither seeing the other's, and a
   * third then drops the first item of: the devices whose record the settles refused, whether each
   * refusal names its code, the items the row shows, and its link. */
  async overlong(
    added: number,
    nested: boolean,
  ): Promise<{ failure?: Failure; refused: string; coded: boolean; items: number; link: string }> {
    return await this.#quiet(async () => {
      const out = { refused: "", coded: true, items: 0, link: "" };
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed();
          const fold = new Fold(kind, Fold.TOP);
          const listed = (value: Value | undefined): readonly Value[] => {
            const items = valueItems(value ?? []);
            return nested ? valueItems(valueField(items[0], "tags") ?? []) : items;
          };
          const extended = (from: Fold, count: number, dropped = 0): Value => {
            const [first] = valueItems(from.value(undefined) ?? []);
            const items = [
              ...listed(from.value(undefined)),
              ...Array.from({ length: count }, () => (nested ? "" : { t: "" })),
            ].slice(dropped);
            return nested ? [{ t: "", ...valueObject(first), tags: items }] : items;
          };
          let clock = 0;
          for (let at = 0; at < LENGTHY; at += LAID) {
            const items = extended(fold, Math.min(LAID, LENGTHY - at));
            const [sent, next] = this.#lay(key, id, fold, items, clock, granted);
            clock = next;
            await this.#push([sent]);
            fold.settle(Writer.replica(REPLICA), sent.counter + 1, 1 + at);
          }
          await this.#registry.drain(JOBS);
          const base = fold.encode();
          const devices = ["e1", "e2", "e3"].map((each) => each.repeat(16));
          for (const [at, replica] of devices.entries()) {
            const from = Fold.decode(kind, Fold.TOP, base);
            const written = at < 2 ? extended(from, added) : extended(from, 0, 1);
            const [sent] = this.#lay(key, id, from, written, 0, granted, replica);
            await this.#push([sent], replica);
            if (at === 0) continue;
            const { failed } = await this.#registry.drain(JOBS);
            if (failed.length > 0) this.#fail("threw", `a settle failed: ${failed.join("; ")}`);
          }
          const row = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key);
          out.items = listed(Registry.value(row?.refs)).length;
          const control = this.#store.docs("rowControls").find((doc) => doc.rowId === id);
          const link = Registry.value(control?.link);
          out.link =
            `${valueText(valueField(link, "kind"))} ${valueText(valueField(link, "message"))}`.trim();
          const writers = devices.map((each) => Writer.replica(each).hex);
          const refusals = this.#store.docs("amends");
          out.refused = refusals.map(({ writer }) => writers.indexOf(String(writer)) + 1).join();
          out.coded = refusals.every(({ code }) => code === "EMBEDDED_INADMISSIBLE");
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/principles.yaml, OnePath, Cost: `records` records each add `added` members to a set
   * a row's logged {@link FOLIO} holds, and none settles until the last is pushed: how each push was
   * answered, the index ranges it read, and the members the row then shows. */
  async unsettled(
    records: number,
    added: number,
  ): Promise<{ failure?: Failure; answers: string[]; ranges: number[]; shows: number }> {
    return await this.#quiet(async () => {
      const out = { answers: new Array<string>(), ranges: new Array<number>(), shows: 0 };
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed(FOLIO, { text: "", parts: [] });
          const fold = new Fold(kind, Fold.TOP);
          const names: string[] = [];
          let clock = 0;
          for (let at = 0; at < records; at += 1) {
            for (let member = 0; member < added; member += 1) names.push(`${at}.${member}`);
            const written = { text: "", parts: [], names };
            const [sent, next] = this.#lay(key, id, fold, written, clock, granted, REPLICA, FOLIO);
            clock = next;
            await this.#push([{ ...sent, asked: true }]);
            out.ranges.push(this.#store.queried.length);
            out.answers.push(this.#answers.get(sent.counter) ?? "none");
          }
          await this.#registry.drain(JOBS);
          const row = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key);
          out.shows = valueItems(valueField(Registry.value(row?.folio), "names")).length;
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Stamped: a device adds a member to a set a row's logged
   * {@link FOLIO} holds, on a snapshot taken before another added and removed it, and commits once
   * both settled: the members the row then shows, and whether the add's stamp stands below the
   * last folded write's commit. */
  async overtaken(): Promise<{ failure?: Failure; names: string[]; late: boolean }> {
    return await this.#quiet(async () => {
      const out = { names: new Array<string>(), late: false };
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed(FOLIO, { text: "", parts: [] });
          const fold = new Fold(kind, Fold.TOP);
          const written = (names: string[]): Value => ({ text: "", parts: [], names });
          let clock = 0;
          const write = async (names: string[]): Promise<void> => {
            const [sent, next] = this.#lay(
              key,
              id,
              fold,
              written(names),
              clock,
              granted,
              REPLICA,
              FOLIO,
            );
            clock = next;
            await this.#push([sent]);
            await this.#registry.drain(JOBS);
            fold.settle(Writer.replica(REPLICA), sent.counter + 1, this.#store.now);
          };
          await write(["kept"]);
          const from = Fold.decode(kind, Fold.TOP, fold.encode());
          const at = this.#store.now;
          await write(["kept", "taken"]);
          await write(["kept"]);
          const other = "e2".repeat(16);
          const [sent] = this.#lay(
            key,
            id,
            from,
            written(["kept", "taken"]),
            0,
            granted,
            other,
            FOLIO,
          );
          await this.#push([sent], other, at);
          const { hex } = Writer.replica(other);
          const root = this.#store.docs("fieldRoots").find(({ upTo }) => upTo !== undefined);
          const row = this.#store.docs("fieldLog").find(({ writer }) => writer === hex);
          if (row === undefined || !(row.row instanceof ArrayBuffer))
            this.#fail("threw", "the late add logged no row");
          const upTo = valueField(Registry.value(root?.upTo), "ts");
          out.late =
            typeof upTo === "bigint" &&
            BigInt(Logged.decode(new Uint8Array(row.row)).stamp) < upTo / 1000n;
          await this.#registry.drain(JOBS);
          const shown = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key);
          out.names = valueItems(valueField(Registry.value(shown?.folio), "names")).map(valueText);
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Adopted, Keyed: a plain mutation leaves `names` in the set a row's
   * logged {@link FOLIO} holds, in order, out of it or holding a member twice, before or after a device's
   * push or before a replicated mutation, whose write drops `b` and adds a member before, among and
   * after the rest. Then a second push, no plain write before it: the members the row shows after
   * each, and the rows the second one's settle logged for the deployment, which finds none to adopt. */
  async jumbled(
    names: readonly string[],
    way: Jumbled,
  ): Promise<{ failure?: Failure; first: string[]; second: string[]; adopted: number }> {
    return await this.#quiet(async () => {
      const out = { first: new Array<string>(), second: new Array<string>(), adopted: 0 };
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed(FOLIO, { text: "", parts: [] });
          const folio = (held: readonly string[]) => ({ text: "", parts: [], names: [...held] });
          const shown = (): string[] =>
            valueItems(
              valueField(
                Registry.value(
                  this.#store.docs(this.#store.scoped(App.TABLE)).find((doc) => doc._id === id)
                    ?.folio,
                ),
                "names",
              ),
            ).map(valueText);
          const settle = async (): Promise<void> => {
            const { failed } = await this.#registry.drain(JOBS);
            if (failed.length > 0) this.#fail("threw", `a settle failed: ${failed.join("; ")}`);
          };
          const fold = new Fold(kind, Fold.TOP);
          let clock = 0;
          const push = async (held: readonly string[]): Promise<void> => {
            const [sent, next] = this.#lay(
              key,
              id,
              fold,
              folio(held),
              clock,
              granted,
              REPLICA,
              FOLIO,
            );
            clock = next;
            await this.#push([sent]);
          };
          const outside = async (): Promise<void> => {
            await this.#store.write(async (ctx) => {
              await ctx.app.patch(App.TABLE, id, { folio: folio(names) });
            });
          };
          const { hex } = Writer.deployment();
          const adopted = () => this.#store.docs("fieldLog").filter(({ writer }) => writer === hex);
          await push(["b", "d"]);
          await settle();
          const written = ["a", "c", "d", "z"];
          if (way === "after") await push(written);
          await outside();
          if (way === "before") await push(written);
          if (way === "hosted")
            await this.#registry.mutation("notes:lay", {
              id,
              field: FOLIO,
              value: folio([...names.filter((name) => name !== "b"), "z", "a", "c"]),
            });
          await settle();
          out.first = shown();
          const before = new Set(adopted().map(({ _id }) => _id));
          await push(way === "hosted" ? ["b", "d", "y"] : [...written, "y"]);
          await settle();
          out.second = shown();
          out.adopted = adopted().filter(({ _id }) => !before.has(_id)).length;
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Slice, Settled, Wedged: `n` records of a row's logged `refs` pushed
   * and none settled, the first placing `n` items and each later one typing in its own, then folded where a fold taking more than `most` of them fails with no count
   * of what it took, and so does each that takes the record at `poison`: the settles run, and the
   * records refused, by their place. */
  async narrowed(
    n: number,
    most: number,
    poison?: number,
  ): Promise<{ failure?: Failure; settles: number; refused: number[] }> {
    const folds = Object.getOwnPropertyDescriptor(LogField.prototype, "fold");
    if (folds === undefined)
      throw new EmbeddedInvariantError("oracle: a logged field folds nowhere");
    return await this.#quiet(async () => {
      try {
        const out = { settles: 0, refused: new Array<number>() };
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed();
          const fold = new Fold(kind, Fold.TOP);
          const counters: number[] = [];
          let clock = 0;
          for (let at = 0; at < n; at += 1) {
            const items =
              at === 0
                ? Array.from({ length: n }, () => ({ t: "" }))
                : valueItems(fold.value(undefined)).map((item, place) =>
                    place === at ? { ...record(item), t: `r${at}` } : item,
                  );
            const [sent, next] = this.#lay(key, id, fold, items, clock, granted);
            clock = next;
            counters.push(sent.counter + 1);
            await this.#push([sent]);
          }
          const named = poison === undefined ? undefined : counters[poison];
          LogField.prototype.fold = async function (db, slice, seeds) {
            const taken = slice.filter(({ refused }) => !refused);
            if (taken.length > most || taken.some(({ row }) => row.counter === named))
              throw new ConvexError({
                code: "EMBEDDED_INADMISSIBLE",
                message: "a fold past its limits",
              });
            return await Reflect.apply(folds.value, this, [db, slice, seeds]);
          };
          this.#registry.ran.clear();
          const { failed } = await this.#registry.drain(JOBS);
          if (failed.length > 0) this.#fail("threw", `a settle failed: ${failed.join("; ")}`);
          for (const [name, runs] of this.#registry.ran)
            if (name.endsWith("_settle:run")) out.settles += runs;
          const control = this.#store.docs("rowControls").find((doc) => doc.rowId === id);
          const link = Registry.value(control?.link);
          if (valueField(link, "kind") === "wedged")
            this.#fail("threw", `the row wedged: ${valueText(valueField(link, "message"))}`);
          for (const doc of this.#store.docs("fieldLog"))
            if (doc.rowId === id && doc.verdict === "refused")
              out.refused.push(counters.indexOf(Number(doc.counter)));
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, settles: 0, refused: [] };
        throw error;
      } finally {
        Object.defineProperty(LogField.prototype, "fold", folds);
      }
    });
  }

  /** docs/spec/fields/log.yaml, Dead: `devices` devices each type once in the text of a row's logged
   * {@link FOLIO}, all from the state its insert left, and the device that placed the text deletes it, so
   * the settle that folds the deletion buries what it deleted. Then that device types again. Where
   * `knowing`, each types having read every device before it, and so does the one that deletes. Answers
   * the most index ranges a settle read, what the row's link is and the text it holds. */
  async buried(
    devices: number,
    knowing = false,
  ): Promise<{ failure?: Failure; ranges: number; link: string; text: string }> {
    return await this.#quiet(async () => {
      const out = { ranges: 0, link: "", text: "" };
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed(FOLIO, { text: "", parts: [] });
          const settled = async (): Promise<void> => {
            const { failed } = await this.#registry.drain(JOBS);
            if (failed.length > 0) this.#fail("threw", `a settle failed: ${failed.join("; ")}`);
          };
          let fold = new Fold(kind, Fold.TOP);
          const text = (value: Value | undefined): string =>
            valueText(valueField(value ?? null, "text"));
          const lay = (
            from: Fold,
            written: string,
            clock: number,
            replica = REPLICA,
          ): [Sent, number] =>
            this.#lay(key, id, from, { text: written, parts: [] }, clock, granted, replica, FOLIO);
          const linked = (): string => {
            const control = this.#store.docs("rowControls").find((doc) => doc.rowId === id);
            const link = Registry.value(control?.link);
            return `${valueText(valueField(link, "kind"))} ${valueText(valueField(link, "message"))}`.trim();
          };
          const [placed, placing] = lay(fold, "a".repeat(BURIED), 0);
          await this.#push([placed]);
          await settled();
          fold.settle(Writer.replica(REPLICA), placed.counter + 1, 1);
          let base = fold.encode();
          for (let at = 0; at < devices; at += 1) {
            const replica = `e${at.toString(16).padStart(31, "0")}`;
            const theirs = Fold.decode(kind, Fold.TOP, base);
            const [sent] = lay(theirs, `${text(theirs.value(undefined))}b`, 0, replica);
            await this.#push([sent], replica);
            if (knowing) {
              theirs.settle(Writer.replica(replica), 1, at + 2);
              base = theirs.encode();
            }
            if (at % 100 === 99) await settled();
          }
          await settled();
          if (knowing) fold = Fold.decode(kind, Fold.TOP, base);
          const [emptied, next] = lay(fold, "", placing);
          await this.#push([emptied]);
          this.#registry.jobRanges = 0;
          await settled();
          out.ranges = this.#registry.jobRanges;
          out.link = linked();
          const [after] = lay(fold, "c", next);
          await this.#push([after]);
          await settled();
          const row = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key);
          out.text = text(Registry.value(row?.folio));
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Root, Dead: a device that never wrote a {@link FOLIO} types into the
   * middle of its text, not having seen the deletion of all of it that a pass buries: its push commits
   * before the deletion settles, before the pass's step, while the step runs, or after it, once the
   * device that deleted typed a "c" more. Answers what the row's link is and the text it holds. */
  async under(
    pushed: (typeof TYPED)[number],
  ): Promise<{ failure?: Failure; link: string; text: string }> {
    return await this.#quiet(async () => {
      const out = { link: "", text: "" };
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed(FOLIO, { text: "", parts: [] });
          const settled = async (): Promise<void> => {
            const { failed } = await this.#registry.drain(JOBS);
            if (failed.length > 0) this.#fail("threw", `a settle failed: ${failed.join("; ")}`);
          };
          const step = async (at?: number): Promise<void> => {
            const failed = await this.#registry.step(at);
            if (failed !== undefined) this.#fail("threw", `a settle failed: ${failed}`);
          };
          const floored = (): boolean =>
            this.#store
              .docs("fieldRoots")
              .some(({ floor }) => floor instanceof ArrayBuffer && floor.byteLength > 0);
          const fold = new Fold(kind, Fold.TOP);
          const lay = (from: Fold, text: string, clock: number, replica = REPLICA) =>
            this.#lay(key, id, from, { text, parts: [] }, clock, granted, replica, FOLIO);
          const [placed, next] = lay(fold, "a".repeat(BURIED), 0);
          await this.#push([placed]);
          await settled();
          fold.settle(Writer.replica(REPLICA), placed.counter + 1, 1);
          const theirs = Fold.decode(kind, Fold.TOP, fold.encode());
          const other = "e".repeat(32);
          const half = "a".repeat(BURIED / 2);
          const type = async (): Promise<void> => {
            const [sent] = lay(theirs, `${half}b${half}`, 0, other);
            await this.#push([sent], other);
          };
          const [emptied, then] = lay(fold, "", next);
          await this.#push([emptied]);
          if (pushed === "early") await type();
          await step();
          if (floored() || !this.#registry.pending)
            this.#fail("threw", "the settle of the deletion left its pass no step");
          if (pushed === "before") await type();
          const at = this.#store.now;
          if (pushed === "within") await type();
          await step(at);
          if (floored() !== (pushed !== "early"))
            this.#fail("threw", "the pass's step raised a floor it was to leave, or none");
          if (pushed === "after") {
            fold.settle(Writer.replica(REPLICA), emptied.counter + 1, 2);
            await this.#push([lay(fold, "c", then)[0]]);
            await settled();
            await type();
          }
          await settled();
          const control = this.#store.docs("rowControls").find((doc) => doc.rowId === id);
          const link = Registry.value(control?.link);
          out.link =
            `${valueText(valueField(link, "kind"))} ${valueText(valueField(link, "message"))}`.trim();
          const row = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key);
          out.text = valueText(valueField(Registry.value(row?.folio) ?? null, "text"));
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/principles.yaml, NoLoss: {@link under} of a `body` held as chunks, the device's push
   * landing before the deletion of the text it typed into, or after that settled and the device that
   * deleted typed a "c" more. Answers the text the row holds. */
  async overtyped(pushed: "early" | "after"): Promise<{ failure?: Failure; text: string }> {
    return await this.#quiet(async () => {
      const out = { text: "" };
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const { key, id } = await this.#inserted();
          const settled = async (): Promise<void> => {
            const { failed } = await this.#registry.drain(JOBS);
            if (failed.length > 0) this.#fail("threw", `a settle failed: ${failed.join("; ")}`);
          };
          const write = async (viewed: Viewed, body: string, counter: number): Promise<Sent> =>
            this.#sent(
              "jot",
              { id, body },
              counter,
              key,
              false,
              [{ ...(await this.#held(viewed, "body", body, counter)), argument: "body" }],
              undefined,
              () => undefined,
            );
          const mine = async (body: string, from?: Viewed): Promise<void> => {
            this.#counter += 1;
            const viewed = from ?? (await this.#view(key, "body", new Map(), new Map()));
            const sent = await write(viewed, body, this.#counter);
            await this.#push([from === undefined ? sent : { ...sent, prepared: true }]);
            await settled();
          };
          await mine("a".repeat(BURIED));
          const copy = await this.#view(key, "body", new Map(), new Map());
          const other = "e".repeat(32);
          const half = "a".repeat(BURIED / 2);
          const viewed = await this.#view(key, "body", new Map(), new Map(), other);
          const late = await write(viewed, `${half}b${half}`, 0);
          const type = async (): Promise<void> => {
            await this.#push([{ ...late, prepared: true }], other);
            await settled();
          };
          if (pushed === "early") await type();
          await mine("", copy);
          if (pushed === "after") {
            await mine("c");
            await type();
          }
          out.text = valueText(this.#rowValue(key, "body"));
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Settled, Wedged: a row's logged {@link FOLIO} whose root holds all but
   * `room` of a document's bytes, as its writers' counters fill it, takes a first record of another
   * device, then one more of the device that placed its text: what the row's link is, the text it holds
   * and the counters of the other device's records a settle refused. */
  async filled(
    room: number,
  ): Promise<{ failure?: Failure; link: string; text: string; refused: string }> {
    return await this.#quiet(async () => {
      const out = { link: "", text: "", refused: "" };
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed(FOLIO, { text: "", parts: [] });
          const fold = new Fold(kind, Fold.TOP);
          const text = (value: Value | undefined): string =>
            valueText(valueField(value ?? null, "text"));
          const type = async (from: Fold, typed: string, clock: number, replica = REPLICA) => {
            const written = { text: `${text(from.value(undefined))}${typed}`, parts: [] };
            const [sent, next] = this.#lay(key, id, from, written, clock, granted, replica, FOLIO);
            await this.#push([sent], replica);
            const { failed } = await this.#registry.drain(JOBS);
            if (failed.length > 0) this.#fail("threw", `a settle failed: ${failed.join("; ")}`);
            return { counter: sent.counter + 1, next };
          };
          const first = await type(fold, "a", 0);
          fold.settle(Writer.replica(REPLICA), first.counter, 1);
          const [root] = this.#store.docs("fieldRoots");
          if (root === undefined) throw new EmbeddedInvariantError("oracle: a field with no root");
          await this.#store.write(async (ctx) => {
            const slot = (length: number) => ({ counts: [{ slot: "x".repeat(length), sum: "0" }] });
            const held = DocumentSize.measure(
              { ...root, ...slot(0), _id: undefined },
              LIMITS.longestId,
            );
            await ctx.db.patch(
              "fieldRoots",
              String(root._id),
              slot(LIMITS.documentBytes - room - held),
            );
          });
          const theirs = "e".repeat(32);
          await type(Fold.decode(kind, Fold.TOP, fold.encode()), "b", 0, theirs);
          await type(fold, "c", first.next);
          const control = this.#store.docs("rowControls").find((doc) => doc.rowId === id);
          const link = Registry.value(control?.link);
          out.link =
            `${valueText(valueField(link, "kind"))} ${valueText(valueField(link, "message"))}`.trim();
          const { hex } = Writer.replica(theirs);
          out.refused = this.#store
            .docs("amends")
            .flatMap(({ writer, counter }) => (writer === hex ? [String(counter)] : []))
            .join();
          const row = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key);
          out.text = text(Registry.value(row?.folio));
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/sync/peers.yaml, Indexed; docs/spec/principles.yaml, Cost: `devices` devices each type
   * a character somewhere in one chunk-held text, then another device writes `(text, typed)` over it.
   * Answers the writers' names its push read, the index ranges in all, and what the text then holds. */
  async typed(
    devices: number,
    write: (text: string, typed: string) => string,
  ): Promise<{ failure?: Failure; names: number; ranges: number; text: string; want: string }> {
    return await this.#quiet(async () => {
      const out = { names: 0, ranges: 0, text: "", want: "" };
      try {
        await this.#guard(async () => {
          const { key } = await this.#inserted();
          const body = (): string => valueText(Registry.value(this.#row(key).body ?? ""));
          await this.#wrote(key, "body", "a".repeat(BURIED), "e1");
          for (let at = 0; at < devices; at += 1) {
            const text = body();
            const place = (at * 7_919) % text.length;
            await this.#wrote(
              key,
              "body",
              `${text.slice(0, place)}b${text.slice(place)}`,
              `e${at.toString(16).padStart(31, "0")}`,
            );
          }
          out.want = write(body(), "b");
          const ranged = await this.#wrote(key, "body", out.want, "e2");
          out.ranges = Object.values(ranged).reduce((sum, each) => sum + each, 0);
          out.names = ranged["chunkNames"] ?? 0;
          out.text = body();
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }

  /** docs/spec/principles.yaml, Cost: a device types in one of `items` items' texts, its tree held in
   * chunks: the index ranges its push read. */
  async itemized(items: number): Promise<{ failure?: Failure; ranges: number }> {
    return await this.#quiet(async () => {
      const out = { ranges: 0 };
      try {
        await this.#guard(async () => {
          const { key } = await this.#inserted();
          const rows = Array.from({ length: items }, (_, at) => ({ t: `item ${at}` }));
          await this.#wrote(key, TASKS, rows, "e1");
          const typed = valueItems(this.#rowValue(key, TASKS)).map((item, at) =>
            at === 0 ? { ...record(item), t: "typed" } : item,
          );
          const ranged = await this.#wrote(key, TASKS, typed, "e2");
          out.ranges = Object.values(ranged).reduce((sum, each) => sum + each, 0);
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { ...out, failure: error.failure };
        throw error;
      }
    });
  }
  /** docs/spec/fields/log.yaml, Adopted; docs/spec/fields/kinds.yaml, Diff: a plain mutation leaves
   * a list or a tree as {@link LEFT} says, each value one its validator takes. A replicated mutation
   * then writes back what it read and an item more; a device's record pushed before it, unsettled,
   * or after it, folds beside it; and a row such a value wedged before a deploy takes the next
   * write. A replicated mutation writes such a value itself, and one writes back an item another
   * write deleted. A tree a plain mutation listed child first keeps every node through the next
   * replicated write (docs/spec/fields/log.yaml, Spliced). Answers what each {@link UNOWNED} got
   * wrong. A call made before a reset is told it moved, and writes nothing until it is sent again
   * (docs/spec/sync/reset.md, Pushed). */
  async unowned(): Promise<{ failures: Failure[]; wrong: Map<Unowned, string[]> }> {
    const failures: Failure[] = [];
    const wrong = new Map<Unowned, string[]>();
    for (const { name, field, value, gives } of LEFT)
      for (const way of field === REFS
        ? (["hosted", "written", "returned", "before", "after", "wedged", "late"] as const)
        : field === OUTLINE && name === CHILD_FIRST
          ? (["hosted", "written", "before", "after"] as const)
          : (["hosted", "written", "returned", "late"] as const)) {
        if ((way === "returned" || way === "late") && name !== "an item more") continue;
        const said = await new Replay(this.seed).#unowned(field, value, gives, way, name);
        if (said.failure !== undefined) failures.push(said.failure);
        const row = way === "hosted" && name === CHILD_FIRST ? "reordered" : way;
        if (said.wrong !== undefined)
          wrong.set(row, [...(wrong.get(row) ?? []), `${name} in ${field}: ${said.wrong}`]);
      }
    return { failures, wrong };
  }

  async #unowned(
    field: string,
    value: (held: readonly Value[]) => Value[],
    gives: readonly Given[],
    way: Unowned,
    name: string,
  ): Promise<{ failure?: Failure; wrong?: string }> {
    return await this.#quiet(async () => {
      let wrong: string | undefined;
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed(
            field === OUTLINE ? OUTLINE : REFS,
          );
          const items = () =>
            valueItems(
              Registry.value(
                this.#store.docs(this.#store.scoped(App.TABLE)).find((doc) => doc._id === id)?.[
                  field
                ],
              ),
            );
          const outside = async (): Promise<void> => {
            await this.#store.write(async (ctx) => {
              await ctx.app.patch(App.TABLE, id, { [field]: value(items()) });
            });
          };
          const lay = async (written: Value): Promise<void> => {
            await this.#registry
              .mutation("notes:lay", { id, field, value: written })
              .catch((error: unknown) => {
                wrong = `a replicated write threw ${errorMessage(error)}`;
              });
            await this.#registry.drain(JOBS);
          };
          const two = [{ t: "a" }, { t: "b" }];
          const typed = (text: unknown) => items().some((item) => valueField(item, "t") === text);
          const left = (held: readonly Value[], given: readonly Given[]): void => {
            const now = items();
            const ids = now.map((item) => valueField(item, "_id"));
            const kept = held.map((item) => valueField(item, "_id"));
            const stands = given.every(([text, own, under], at) => {
              const id = ids[at];
              const parent = valueField(now[at] ?? null, "parent");
              return (
                valueField(now[at] ?? null, "t") === text &&
                typeof id === "string" &&
                ids.indexOf(id) === at &&
                (own === undefined ? id !== "none" && !kept.includes(id) : id === kept[own]) &&
                parent === (under === undefined ? undefined : ids[under])
              );
            });
            if (wrong === undefined && (!stands || now.length !== given.length))
              wrong = `the row holds ${JSON.stringify(now)}`;
          };
          if (way === "hosted" || way === "written" || way === "returned" || way === "late")
            await lay(two);
          else {
            const fold = new Fold(kind, Fold.TOP);
            const [first, clock] = this.#lay(key, id, fold, two, 0, granted, REPLICA, field);
            await this.#push([first]);
            await this.#registry.drain(JOBS);
            // `a` stands at another place in the value than in the field's rendering of it.
            const typing = name === CHILD_FIRST ? 0 : 1;
            const edited = valueItems(fold.value(undefined)).map((item, at) =>
              at === typing ? { ...record(item), t: "typed" } : item,
            );
            const [second] = this.#lay(key, id, fold, edited, clock, granted, REPLICA, field);
            if (way === "after") await outside();
            await this.#push([{ ...second, asked: true as const }]);
            if (way !== "after") await outside();
            if (way === "wedged")
              await this.#store.write(async (ctx) => {
                const control = this.#store.docs("rowControls").find((doc) => doc.rowId === id);
                if (control === undefined) return this.#fail("threw", "the row holds no control");
                const link = { kind: "wedged", code: "EMBEDDED_INVARIANT", message: "" } as const;
                await ctx.db.patch("rowControls", control._id, {
                  link: { ...link, digest: "an older deploy" },
                });
              });
            else await this.#registry.drain(JOBS);
            const answered = this.#answers.get(second.counter) ?? "nothing";
            if (answered !== "merge") wrong = `the device's record was answered ${answered}`;
            else if (way !== "wedged" && !typed("typed"))
              wrong = "the device's record is not in the row";
            else if (name === CHILD_FIRST) {
              const [kept = null, child = null, last = null] = items();
              const texts = items().map((item) => valueField(item, "t") ?? null);
              if (
                !equalValues(texts, ["typed", "c", "b"]) ||
                valueField(child, "parent") !== valueField(kept, "_id") ||
                valueField(last, "parent") !== undefined
              )
                wrong = `the row holds ${JSON.stringify(items())}`;
            }
          }
          if (way === "written") {
            const held = items();
            await lay(value(held));
            left(held, gives);
            if (name === CHILD_FIRST) {
              // The same tree in the order it was written, no node of it moved.
              const [a = null, c = null, b = null] = items();
              await lay([c, a, b]);
              left(held, gives);
              await lay([{ t: "front" }, c, a, b]);
              left(held, [["front"], ["a", 0], ["c", undefined, 1], ["b", 1]]);
            }
          }
          if (way === "returned") {
            const held = items();
            await lay(held.slice(0, 1));
            await lay([...held]);
            left(held, [["a", 0], ["b"]]);
          }
          if (way === "late") wrong ??= await this.#late(id, field, items, lay);
          if (way === "hosted" || way === "wedged") {
            const before = items();
            if (way === "hosted") await outside();
            const held = items();
            await lay([...held, { t: "more" }]);
            if (wrong === undefined && (items().length !== held.length + 1 || !typed("more")))
              wrong = `the row holds ${items().length} items, not ${held.length + 1}`;
            if (way === "hosted") left(before, [...gives, ["more"]]);
            if (way === "hosted" && wrong === undefined) {
              await lay([{ t: "front" }, ...items()]);
              const moved = gives.map(([text, own, under]): Given => [
                text,
                own,
                under === undefined ? under : under + 1,
              ]);
              left(before, [["front"], ...moved, ["more"]]);
            }
          }
          const link = Registry.value(
            this.#store.docs("rowControls").find((doc) => doc.rowId === id)?.link,
          );
          if (valueField(link, "kind") === "wedged")
            wrong = `${wrong ?? "every record landed"}, and the row stands wedged: ${valueText(valueField(link, "message"))}`;
        });
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure };
        throw error;
      }
      return wrong === undefined ? {} : { wrong };
    });
  }

  /** docs/spec/sync/reset.md, Pushed: a call the deployment runs, spelling the items a list held
   * before a reset, sent as the reset runs and after it, its store not emptied yet. Each is told it
   * moved and leaves the row as it stood, another write's item with it; sent again, crossed, it
   * writes nothing. One that ran before the reset is answered as it ran, and one made after it is
   * taken. Answers what went wrong. */
  async #late(
    id: string,
    field: string,
    items: () => readonly Value[],
    lay: (written: Value) => Promise<void>,
  ): Promise<string | undefined> {
    const forward = async (
      mutationId: string,
      value: Value,
      epoch: string | null,
      crossed: boolean,
    ): Promise<Value> => {
      const request = {
        kind: "forward",
        epoch,
        replicaId: REPLICA,
        mutationId: `${field}-${mutationId}`,
        partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        contract: CURRENT_WIRE_CONTRACT_ID,
        crossed,
        functionName: "notes:lay",
        args: { id, field, value },
      };
      const answer = Registry.value(await this.#registry.mutation(App.PUSH, { request }));
      await this.#registry.drain(JOBS);
      return answer;
    };
    const epoch = (): string => {
      const [stamp] = this.#store.docs("contracts");
      return valueText(valueField(Registry.value(stamp?.status ?? null), "epoch"));
    };
    const reset = { request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID } };
    await this.#registry.mutation(App.PUSH, reset);
    await this.#registry.drain(JOBS);
    const before = epoch();
    const ran = await forward("ran", [...items(), { t: "ran" }], before, false);
    const made = [...items(), { t: "late" }];
    await this.#store.write(async (ctx) => {
      const [stamp] = this.#store.docs("contracts");
      if (stamp === undefined) return this.#fail("threw", "the reset left no stamp");
      await ctx.db.patch("contracts", stamp._id, { wire: "another contract" });
    });
    const wrong: string[] = [];
    const resets = async (): Promise<boolean> => {
      const request = { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] };
      const read = await this.#registry.query("embedded:pull", { request });
      return valueField(Registry.value(read), "reset") !== undefined;
    };
    const standing = async (
      what: string,
      sent: () => Promise<Value>,
      { moved, reads }: { moved: boolean; reads: boolean },
    ) => {
      if ((await resets()) !== reads)
        wrong.push(`as ${what} was sent the identity read said ${reads ? "no" : "a"} reset runs`);
      const stood = items().map((item) => valueField(item, "t") ?? null);
      const answer = await sent().catch((error: unknown) => errorMessage(error));
      const told = JSON.stringify(answer, int64s).slice(0, 160);
      if (moved && !equalValues(answer, { moved: true })) wrong.push(`${what} answered ${told}`);
      const now = items().map((item) => valueField(item, "t") ?? null);
      if (!equalValues(now, stood))
        wrong.push(`${what} left ${JSON.stringify(now)} of ${JSON.stringify(stood)}`);
    };
    const late = async () => await forward("late", made, before, false);
    await standing("one sent before the reset began", late, { moved: true, reads: true });
    if (epoch() !== before) wrong.push("a call told it moved began the reset");
    await this.#registry.mutation(App.PUSH, reset);
    await standing("one sent as the reset ran", late, { moved: true, reads: true });
    await this.#registry.drain(JOBS);
    await lay([...items(), { t: "other" }]);
    await standing("one sent after the reset", late, { moved: true, reads: false });
    const told = await forward("ran", [], before, false);
    if (!equalValues(told, ran))
      wrong.push(`one that ran before the reset is answered ${JSON.stringify(told, int64s)}`);
    const again = async () => await forward("late", made, epoch(), true);
    await standing("one sent again, crossed,", again, { moved: false, reads: false });
    const held = items();
    const next = await forward("next", [...held, { t: "next" }], epoch(), false);
    if (!equalValues(next, { value: null }) || items().length !== held.length + 1)
      wrong.push(`one made after the reset is answered ${JSON.stringify(next, int64s)}`);
    return wrong.length === 0 ? undefined : wrong.join("; ");
  }

  /** docs/spec/fields/log.yaml, Listed: `n` lays of one row's logged `refs`, each pushed and
   * settled, then one more: the dead index entries that last settle walked in the field's seed
   * marks, and the marks it left ({@link Versions.tombs}). */
  async respaced(n: number): Promise<{ failure?: Failure; walked: number; marks: number }> {
    let walked = 0;
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key, id, kind, granted } = await this.#disclosed();
          const fold = new Fold(kind, Fold.TOP);
          this.#store.tombs = new Map();
          let clock = 0;
          for (let at = 0; at <= n; at += 1) {
            const before = this.#store.deadIn.get("fieldSeeded") ?? 0;
            const [sent, next] = this.#lay(key, id, fold, [{ t: `r${at}` }], clock, granted);
            clock = next;
            await this.#push([sent]);
            await this.#settle();
            walked = (this.#store.deadIn.get("fieldSeeded") ?? 0) - before;
          }
        });
        return { walked, marks: this.#store.count("fieldSeeded") };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, walked, marks: 0 };
        throw error;
      }
    });
  }

  /** docs/spec/fields/hosted.yaml, Write; docs/spec/storage/component/tables.md, Crossed;
   * principles.Cost: `pages:editTitle`'s shape, a run no device made patching two collaborative
   * texts of one row by its id, each a keystroke past the last, over a stamped store. Each edit
   * past the first crosses into the component once and reads each document it writes at most
   * twice, its own read and the one Convex's rewrite of it makes, as plain Convex's `editTitle`
   * reads its row, and nothing it does not write but the stamp (docs/spec/sync/reset.md, Hosted)
   * and its author's name in each text it writes (docs/spec/sync/peers.yaml, Indexed). */
  async hosted(): Promise<{ failure?: Failure; counted: string[] }> {
    return await this.#quiet(async () => {
      const counted: string[] = [];
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          await this.#registry.drain(JOBS);
          const key = this.#key();
          await this.#registry.mutation("notes:insert", { key });
          await this.#registry.drain(JOBS);
          const id = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key)?._id;
          if (id === undefined) return this.#fail("threw", "the hosted insert left no row");
          let title = "Untitled";
          for (let at = 0; at < HOSTED; at += 1) {
            title = `${title}${at}`;
            this.#registry.costs();
            await this.#registry.mutation("notes:jot", { id, body: title, t1: title });
            const [op, ...more] = this.#registry.costs();
            await this.#registry.drain(JOBS);
            if (op === undefined || more.length > 0)
              return this.#fail("threw", `edit ${at} committed ${1 + more.length} operations`);
            const { read, rows = {} } = op.tabled;
            const listed = (counts: Record<string, number>): string =>
              Object.entries(counts)
                .map(([table, docs]) => `${table} ${docs}`)
                .join(", ");
            counted.push(
              `edit ${at}: crossed ${op.crossed.join(", ")}; read ${listed(read)}; wrote ${listed(rows)}`,
            );
            if (at === 0) continue;
            if (op.crossed.length > 1)
              this.#fail("crossed", `edit ${at} crossed ${op.crossed.join(", ")}`);
            const over = Object.entries(read).flatMap(([table, docs]) => {
              const named = table === "chunkNames" ? (rows["chunkHeads"] ?? 0) : 0;
              const allowed = table === "contracts" ? 1 : 2 * (rows[table] ?? 0) + named;
              return docs > allowed ? [`${table} ${docs} of ${allowed}`] : [];
            });
            if (over.length > 0)
              this.#fail("crossed", `edit ${at} read past what it writes: ${over.join(", ")}`);
          }
          const tallies = await this.#store.write(async (ctx) => {
            const ids: string[] = [];
            for (let at = 0; at < HOSTED; at += 1) {
              const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
              ids.push(await ctx.app.insert(App.TALLIES, { room, n: 0 }));
              await ctx.db.insert("keyrings", {
                root: `keyless-${at}`,
                table: App.ROOMS,
                row: room,
                head: `keyless-${at}`,
                length: 1,
                generations: 0,
                removals: 0,
                status: { kind: "keyless" },
              });
            }
            return ids;
          });
          this.#registry.costs();
          await this.#registry.mutation("notes:planted", { tallies });
          const [op] = this.#registry.costs();
          const contracts = op?.tabled.read["contracts"] ?? 0;
          counted.push(
            `nested roots ${tallies.length}: crossed ${op?.crossed.join(", ")}; read contracts ${contracts}`,
          );
          if (contracts > 1)
            this.#fail(
              "crossed",
              `a nested run rooting ${tallies.length} rooms read the contract ${contracts} times, past once`,
            );
          const unrooted = await this.#store.write(async (ctx) => {
            const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
            return await ctx.app.insert(App.TALLIES, { room, n: 0 });
          });
          const thrown = await this.#registry
            .mutation("notes:planted", { tallies: [unrooted], thrown: true })
            .then(
              () => undefined,
              (error: unknown) =>
                error instanceof ConvexError ? record(error.data)?.code : String(error),
            );
          if (thrown !== "EMBEDDED_INVALID_ARGUMENT")
            this.#fail(
              "refused",
              `a run thrown after its nested call wrote plain in an unrooted room answered ${String(thrown)}, not EMBEDDED_INVALID_ARGUMENT`,
            );
          const misgot = await this.#store.write(async (ctx) => {
            const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
            return await ctx.app.insert(App.TALLIES, { room, n: 0 });
          });
          const same = await this.#registry.mutation("notes:misgot", { tally: misgot }).then(
            (answer: unknown) => String(answer),
            (error: unknown) => String(error).slice(0, 200),
          );
          if (same !== "true")
            this.#fail(
              "refused",
              `a patch whose field getter threw handed its catch another error: ${same}`,
            );
          const unawaited = await this.#store.write(async (ctx) => {
            const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
            return await ctx.app.insert(App.TALLIES, { room, n: 0 });
          });
          const ordered = await this.#registry
            .mutation("notes:unawaited", { tally: unawaited })
            .then(
              (answer: unknown) => JSON.stringify(answer),
              (error: unknown) => String(error).slice(0, 200),
            );
          if (ordered !== '[2,"rejected"]')
            this.#fail(
              "refused",
              `patches a run did not await, one of a row it deleted, read back ${ordered}, not [2,"rejected"]`,
            );
          const cleared = await this.#store.write(async (ctx) => {
            const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
            return await ctx.app.insert(App.TALLIES, { room, n: 0 });
          });
          const replanted = await this.#registry
            .mutation("notes:replanted", { tallies: [cleared] })
            .then(
              () => undefined,
              (error: unknown) =>
                error instanceof ConvexError ? JSON.stringify(error.data) : String(error),
            );
          if (replanted !== undefined)
            this.#fail(
              "refused",
              `a run whose nested call cleared the plain memo it wrote in an unrooted room was refused: ${replanted}`,
            );
          const phantom = await this.#registry.mutation("notes:phantom", {}).then(
            () => undefined,
            (error: unknown) =>
              error instanceof ConvexError ? JSON.stringify(error.data) : String(error),
          );
          if (phantom !== undefined)
            this.#fail(
              "refused",
              `a run that caught a failed replace naming a keyless room it inserted, then deleted the room, was refused: ${phantom}`,
            );
          const misnamed = await this.#store.write(async (ctx) => {
            const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
            return await ctx.app.insert(App.TALLIES, { room, n: 0 });
          });
          for (const [kind, expected] of [
            ["long", "limitExceeded"],
            ["dollar", "EMBEDDED_INVALID_ARGUMENT"],
            ["ascii", "EMBEDDED_INVALID_ARGUMENT"],
          ] as const) {
            const answered = await this.#registry
              .mutation("notes:misnamed", { tally: misnamed, kind })
              .then(
                () => "applied",
                (error: unknown) => {
                  const data = error instanceof ConvexError ? record(error.data) : undefined;
                  return String(data?.["refusal"] ?? data?.["code"] ?? error);
                },
              );
            if (answered !== expected)
              this.#fail(
                "refused",
                `a patch naming a ${kind} field answered ${answered.slice(0, 200)}, not ${expected}`,
              );
          }
          for (const nested of [false, true]) {
            const caught = await this.#store.write(async (ctx) => {
              const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
              return await ctx.app.insert(App.TALLIES, { room, n: 0 });
            });
            const recaught = await this.#registry
              .mutation("notes:recaught", { tally: caught, nested })
              .then(
                () => undefined,
                (error: unknown) =>
                  error instanceof ConvexError ? record(error.data)?.code : String(error),
              );
            if (recaught !== "EMBEDDED_INVALID_ARGUMENT")
              this.#fail(
                "refused",
                `a run that wrote plain in an unrooted room, then caught a failed replace of it${nested ? " in a nested call" : ""}, answered ${String(recaught)}, not EMBEDDED_INVALID_ARGUMENT`,
              );
          }
          const awaited = await this.#store.write(async (ctx) => {
            const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
            return await ctx.app.insert(App.TALLIES, { room, n: 0 });
          });
          const rehoused = await this.#registry.mutation("notes:rehoused", { tally: awaited }).then(
            () => undefined,
            (error: unknown) =>
              error instanceof ConvexError ? JSON.stringify(error.data) : String(error),
          );
          if (rehoused !== undefined)
            this.#fail(
              "refused",
              `a run that wrote plain in an unrooted room, then moved the row to a keyless room it inserted, was refused: ${rehoused}`,
            );
          for (const [how, expected] of [
            ["insert", "EMBEDDED_INVALID_ARGUMENT"],
            ["replace", "EMBEDDED_INVALID_ARGUMENT"],
            ["optional", "removed"],
          ] as const) {
            const misheld = await this.#registry
              .mutation("notes:misheld", { how })
              .catch((error: unknown) => String(error));
            if (misheld !== expected)
              this.#fail(
                "refused",
                `${how} of a row without a text named as an inherited method answered ${String(misheld)}, not ${expected}`,
              );
          }
          for (const how of ["patch", "replace"]) {
            const key = this.#key();
            await this.#registry.mutation("notes:insert", { key });
            await this.#registry.drain(JOBS);
            const refused = await this.#registry.mutation("notes:relapsed", {
              id: this.#row(key)._id,
              how,
            });
            await this.#registry.drain(JOBS);
            const row = this.#row(key);
            const body = valueText(Registry.value(row["body"] ?? ""));
            if (refused !== true || body !== "good" || row["n"] !== 1)
              this.#fail(
                "lost",
                `a run that wrote a text and a count, then caught Convex refusing a ${how} of both, left ${JSON.stringify(body)} and ${String(row["n"])}, refused ${String(refused)}`,
              );
          }
          for (const [kind, n, expected] of [
            ["private", -41, "EMBEDDED_INVALID_ARGUMENT"],
            ["shared", -42, "taken"],
          ] as const) {
            const implanted = await this.#registry.mutation("notes:implanted", { kind, n });
            const left = this.#store
              .docs(this.#store.scoped(App.TALLIES))
              .filter((doc) => doc.n === n).length;
            if (implanted !== expected || left !== (expected === "taken" ? 1 : 0))
              this.#fail(
                "refused",
                `an insert of a plain memo in a ${kind} room its run inserted, its refusal caught, answered ${String(implanted)} and left ${left} rows, not ${expected}`,
              );
          }
        });
        return { counted };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, counted };
        throw error;
      }
    });
  }

  /** docs/spec/fields/merge.yaml, Floor; docs/spec/principles.yaml, Cost: a hosted text of `chars`
   * characters keeping `n` re-key maps of {@link MAPPED} bytes each below every map its folds
   * write, then hosted edits each appending {@link APPENDED} characters until one's fold writes a
   * map, the kept maps' running total set before each to {@link OVER} bytes past the field's
   * stored bytes where the `n` maps leave room, else to theirs: that fold's map documents read and
   * deleted, whether the edit applied, the edits after it until the maps no longer outweigh the
   * field ({@link DRAINED} at most), and whether each of them lowered the maps' running total. */
  async retired(
    n: number,
    chars: number,
  ): Promise<{
    failure?: Failure;
    read: number;
    deleted: number;
    refused: boolean;
    drained: number | undefined;
    shrinking: boolean;
  }> {
    const out = {
      read: 0,
      deleted: 0,
      refused: false,
      drained: undefined as number | undefined,
      shrinking: false,
    };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          await this.#registry.drain(JOBS);
          const key = this.#key();
          await this.#registry.mutation("notes:insert", { key });
          await this.#registry.drain(JOBS);
          const id = this.#store
            .docs(this.#store.scoped(App.TABLE))
            .find((doc) => doc.key === key)?._id;
          if (typeof id !== "string") return this.#fail("threw", "the hosted insert left no row");
          const field = Lineage.ref(App.TABLE, id, "body");
          const letters = "abcdefghijklmnopqrstuvwxyz";
          let body = Array.from({ length: chars }, (_, at) => letters[at % 26]).join("");
          await this.#registry.mutation("notes:jot", { id, body });
          await this.#registry.drain(JOBS);
          const control = () => {
            const doc = this.#store.docs("chunkHeads").find((each) => each.field === field);
            const mapped = record(doc?.mapped);
            if (doc === undefined || typeof doc.weight !== "number")
              return this.#fail("threw", `the hosted text ${field} has no control`);
            return {
              id: doc._id,
              weight: doc.weight,
              mapped: typeof mapped?.weight === "number" ? mapped.weight : 0,
              least: typeof mapped?.least === "number" ? mapped.least : 0,
              collected: typeof mapped?.collected === "number" ? mapped.collected : undefined,
            };
          };
          const seeded = () =>
            this.#store
              .docs("chunkMaps")
              .filter((doc) => doc.field === field && typeof doc.inc === "number" && doc.inc < 0);
          const map = (inc: number, bytes: number) => ({
            field,
            inc,
            version: 1,
            map: new Uint8Array(bytes).buffer,
          });
          for (let from = 0; from < n; from += SEEDED)
            await this.#store.write(async (ctx) => {
              for (let at = from; at < Math.min(n, from + SEEDED); at += 1)
                await ctx.db.insert("chunkMaps", map(-2 - at, MAPPED));
            });
          const before = control();
          await this.#store.write(async (ctx) => {
            await ctx.db.patch("chunkHeads", before.id, {
              mapped: {
                weight: before.mapped + n * MAPPED,
                least: Math.min(before.least, -1 - n),
                ...(before.collected === undefined ? {} : { collected: before.collected }),
              },
            });
          });
          const pad = async () => {
            const now = control();
            const padded = seeded().find((doc) => doc.inc === -1);
            const old = padded?.map instanceof ArrayBuffer ? padded.map.byteLength : 0;
            const size = Math.max(0, now.weight + OVER - (now.mapped - old));
            await this.#store.write(async (ctx) => {
              if (padded !== undefined) await ctx.db.delete("chunkMaps", padded._id);
              if (size > 0) await ctx.db.insert("chunkMaps", map(-1, size));
              await ctx.db.patch("chunkHeads", now.id, {
                mapped: {
                  weight: now.mapped - old + size,
                  least: now.least,
                  ...(now.collected === undefined ? {} : { collected: now.collected }),
                },
              });
            });
          };
          const edit = async (): Promise<{ wrote: boolean; refused: boolean; read: number }> => {
            const held = this.#store.count("chunkMaps") - seeded().length;
            body = `${body}${letters.repeat(Math.ceil(APPENDED / 26)).slice(0, APPENDED)}`;
            this.#registry.costs();
            const refused = await this.#registry.mutation("notes:jot", { id, body }).then(
              () => false,
              () => true,
            );
            const [op] = this.#registry.costs();
            await this.#registry.drain(JOBS);
            const wrote = this.#store.count("chunkMaps") - seeded().length > held;
            return { wrote, refused, read: op?.tabled.read["chunkMaps"] ?? 0 };
          };
          for (let attempt = 0; ; attempt += 1) {
            if (attempt === RETIRED)
              return this.#fail("threw", `${RETIRED} appends of ${APPENDED} wrote no map`);
            await pad();
            const kept = seeded().length;
            const ran = await edit();
            if (ran.refused) {
              out.refused = true;
              return;
            }
            if (!ran.wrote) continue;
            out.read = ran.read;
            out.deleted = kept - seeded().length;
            break;
          }
          out.shrinking = true;
          for (let after = 0; after < DRAINED; after += 1) {
            const now = control();
            if (now.mapped <= now.weight) {
              out.drained = after;
              break;
            }
            const ran = await edit();
            if (ran.refused) {
              out.refused = true;
              return;
            }
            if (control().mapped >= now.mapped) out.shrinking = false;
          }
          const value = valueText(Registry.value(this.#row(key).body ?? ""));
          if (value !== body)
            this.#fail(
              "lost",
              `${field} holds ${value.length} characters after its edits, plain Convex holds ${body.length}`,
            );
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** docs/spec/fields/merge.yaml, Floor; docs/spec/runtime/limits/transactions.yaml, Ranged:
   * {@link CROWDED} pushes, each folding its record in its own transaction, for it writes a plain
   * column too, and each appending a character to `texts` held texts of one row, the last of which keeps re-key maps {@link OVER} bytes past its stored bytes: the maps' bytes past the
   * field's after each push, before any job runs. */
  async crowded(texts: number): Promise<{ failure?: Failure; excess: number[] }> {
    const excess: number[] = [];
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const named = ["body", NOTE, ...TEXTS].slice(0, texts);
          const { key, id } = await this.#inserted();
          await this.#push([await this.#jot(key, named, "seed")]);
          await this.#settle();
          const field = Lineage.ref(App.TABLE, id, named.at(-1) ?? "body");
          await this.#outweigh(field, 2);
          for (let at = 0; at < CROWDED; at += 1) {
            await this.#push([await this.#jot(key, named, "x", `label ${at}`)]);
            const now = this.#control(field);
            excess.push(now.mapped - now.weight);
            await this.#settle();
          }
        });
        return { excess };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, excess };
        throw error;
      }
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Ranged: a run writing a text of {@link GROWN}
   * characters, then a short one of the same row whose {@link TRAILING} re-key maps outweigh it,
   * leaving `room` bytes to write: the maps its fold read and retired, and the bytes the commit wrote. The
   * run is a push that holds both texts (`held`), one that holds neither (`unheld`), one that
   * holds the first alone, then a short one, and writes another row's label of {@link GROWN}
   * characters (`beside`), one that holds both, the short one first (`before`), one that holds both
   * and writes the short one again, a value its record does not hold, itself (`over`) or in a
   * nested call (`nested`), the application's
   * own call (`hosted`), or its own call writing a list too: another row's logged one as long
   * (`logged`), half as long beside the short text (`same`), another row's held one as long
   * (`later`), or another row's naming {@link PAIRED} rows devices minted (`paired`).
   * In `kept` both texts are short and outweighed and hold no kept fold, and the second, its maps
   * written at the version this fold takes, retires none and keeps its first. */
  async trailing(
    room: number,
    run: Trailed,
  ): Promise<{
    failure?: Failure;
    read: number;
    retired: number;
    written: number;
  }> {
    const out = { read: 0, retired: 0, written: 0 };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key, id } =
            run === "beside" || run === "kept" ? await this.#inserted() : await this.#grown();
          await this.#push([await this.#jot(key, ["body", NOTE], "seed")]);
          await this.#settle();
          const body = Lineage.ref(App.TABLE, id, "body");
          const field = run === "kept" ? body : Lineage.ref(App.TABLE, id, NOTE);
          const maps = () =>
            this.#store.docs("chunkMaps").filter((doc) => doc.field === field).length;
          await this.#outweigh(field, TRAILING);
          if (run === "kept") {
            const note = Lineage.ref(App.TABLE, id, NOTE);
            await this.#outweigh(note, 1, this.#control(note).version + 1);
            for (const each of [field, note]) await this.#unkept(each);
          }
          const before = maps();
          const beside = ["beside", "logged", "later", "paired"].includes(run)
            ? await this.#inserted()
            : undefined;
          const refs = run === "paired" ? await this.#paired(PAIRED) : undefined;
          const jot = await this.#jot(
            key,
            run === "same" ? [NOTE] : run === "before" ? [NOTE, "body"] : ["body", NOTE],
            "x",
          );
          const args = {
            ...jot.args,
            key: this.#key(),
            room,
            value: 0,
            ...(beside === undefined ? {} : { beside: beside.id }),
            ...(run === "beside" ? { label: "l".repeat(GROWN) } : {}),
            ...(run === "logged" ? { blocks: [{ t: "b".repeat(GROWN) }] } : {}),
            ...(run === "later" ? { items: [{ k: "i".repeat(GROWN) }] } : {}),
            ...(refs === undefined ? {} : { refs: refs.map((ref) => ({ t: "", ref })) }),
            ...(run === "over" || run === "nested"
              ? { over: { note: OVERWRITTEN, nested: run === "nested" } }
              : {}),
            ...(run === "same" ? { beside: id, blocks: [{ t: "b".repeat(GROWN / 2) }] } : {}),
          };
          const holds = ["held", "before", "over", "nested"].includes(run);
          const pushed = holds || run === "unheld" || run === "beside";
          if (!pushed) await this.#registry.mutation("notes:heavy", args);
          else
            await this.#push([
              {
                ...jot,
                name: "heavy",
                args,
                minted: TRAILING_ROWS,
                held: jot.held.filter(({ name }) => holds || (run === "beside" && name !== NOTE)),
                ...(run === "held" || run === "before" ? {} : { apply: () => {} }),
              },
            ]);
          if (run === "over" || run === "nested") {
            const note = valueText(Registry.value(this.#row(key)[NOTE] ?? ""));
            if (note !== OVERWRITTEN)
              this.#fail("lost", `${field} holds ${note}, plain Convex holds ${OVERWRITTEN}`);
          }
          const kept = this.#store
            .docs("chunkMaps")
            .flatMap((doc) =>
              doc.field === field && doc.map instanceof ArrayBuffer ? [doc.map.byteLength] : [],
            )
            .reduce((sum, bytes) => sum + bytes, 0);
          if (this.#control(field).mapped !== kept)
            this.#fail(
              "invariant",
              `${field} counts ${this.#control(field).mapped} B of maps and keeps ${kept} B`,
            );
          out.retired = before - maps();
          out.read = this.#store.tabled.read["chunkMaps"] ?? 0;
          out.written = this.#store.spent?.bytesWritten ?? 0;
          if (run === "kept") {
            const note = Lineage.ref(App.TABLE, id, NOTE);
            const head = this.#store.docs("chunkHeads").find((doc) => doc.field === note);
            if (head?.folds === undefined)
              this.#fail("threw", "the text folded beside kept no fold");
          }
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** `n` blocks filed under lineages a device minted, so a row naming one keeps its pair. */
  async #paired(n: number): Promise<string[]> {
    return await this.#store.write(async (ctx) => {
      const ids: string[] = [];
      for (let ordinal = 0; ordinal < n; ordinal += 1) {
        const lineage = Replay.#minted(App.BLOCKS, REPLICA, ordinal, 1);
        const rowId = await ctx.app.insert(App.BLOCKS, {
          key: this.#key(),
          order: [],
          [EMBEDDED]: Embedded.decode({}).filed(lineage, Pairs.NONE).value,
        });
        await ctx.db.insert("insertions", {
          table: App.BLOCKS,
          rowId,
          owner: "",
          counter: 0,
          ordinal,
          lineage,
        });
        ids.push(rowId);
      }
      return ids;
    });
  }

  /** docs/spec/mutations/admission.yaml, Slot, Retired; docs/spec/storage/outbox.md, Twice: a push
   * refused with `data` characters, whose acknowledgement covers {@link FORWARDED} forwarded calls'
   * kept values, the first's id one character and every later one's {@link NAMED}: the bytes its
   * settle left the admission row, the most the row took while the pass it started ran to its end,
   * the forwarded receipts and the collection left, and whether the refusal's resend is answered
   * from its receipt. */
  async widened(data: number): Promise<{
    failure?: Failure;
    fitted: number;
    most: number;
    left: number;
    collection: string;
    resent: string;
  }> {
    const out = { fitted: 0, most: 0, left: 0, collection: "", resent: "" };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key } = await this.#inserted();
          for (let at = 0; at < FORWARDED; at += 1)
            await this.#registry.mutation(App.PUSH, {
              request: {
                kind: "forward",
                epoch: this.#epoch ?? null,
                replicaId: REPLICA,
                mutationId:
                  at === 0 ? "a" : `${"b".repeat(NAMED - 2)}${String(at).padStart(2, "0")}`,
                partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
                contract: CURRENT_WIRE_CONTRACT_ID,
                crossed: false,
                functionName: "notes:heavy",
                args: { key, room: LIMITS.bytesWritten, value: ANSWERED },
              },
            });
          // docs/spec/storage/outbox.md, Twice: the calls' receipts go once a record after them is
          // acknowledged, which the next push does.
          await this.#denied(key, 1);
          const before = this.#acked;
          const denied = await this.#denied(key, data);
          out.fitted = this.#admission().bytes;
          out.most = out.fitted;
          while (this.#registry.pending) {
            const failed = await this.#registry.step();
            if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
            out.most = Math.max(out.most, this.#admission().bytes);
          }
          out.left = this.#store.docs("receipts").filter((doc) => "forwarded" in doc).length;
          out.collection = String(this.#admission().row.collection);
          this.#acked = before;
          this.#answers.delete(denied.counter);
          await this.#push([denied]);
          out.resent = this.#answers.get(denied.counter) ?? "none";
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** docs/spec/storage/outbox.md, Twice: two calls forwarded under ids of `bytes` characters, each
   * inserting a row, then a record after them, a push acknowledging it and the pass that starts run to
   * its end: what each call answered, the rows and receipts they wrote, the most bytes the admission
   * row took and the calls' receipts left. */
  async forwarded(bytes: number): Promise<{
    failure?: Failure;
    answers: string[];
    wrote: number;
    most: number;
    left: number;
  }> {
    const out = { answers: new Array<string>(), wrote: 0, most: 0, left: 0 };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key } = await this.#inserted();
          const count = () =>
            this.#store.count("receipts") + this.#store.count(this.#store.scoped(App.PARENTS));
          const before = count();
          for (const each of ["a", "b"])
            out.answers.push(
              await this.#registry
                .mutation(App.PUSH, {
                  request: {
                    kind: "forward",
                    epoch: this.#epoch ?? null,
                    replicaId: REPLICA,
                    mutationId: each.repeat(bytes),
                    partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
                    contract: CURRENT_WIRE_CONTRACT_ID,
                    crossed: false,
                    functionName: "notes:heavy",
                    args: { key, room: LIMITS.bytesWritten - MARGIN, value: 1 },
                  },
                })
                .then(
                  () => "answered",
                  (error: unknown) => {
                    const data = error instanceof ConvexError ? record(error.data) : undefined;
                    return data === undefined
                      ? `untyped ${message(error)}`
                      : `${String(data.code)} ${String(data.refusal ?? data.message)}`;
                  },
                ),
            );
          out.wrote = count() - before;
          for (let at = 0; at < 2; at += 1) await this.#denied(key, 1);
          out.most = this.#admission().bytes;
          while (this.#registry.pending) {
            const failed = await this.#registry.step();
            if (failed !== undefined) this.#fail("threw", `a scheduled job failed: ${failed}`);
            out.most = Math.max(out.most, this.#admission().bytes);
          }
          out.left = this.#store.docs("receipts").filter((doc) => "forwarded" in doc).length;
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** docs/spec/fields/merge.yaml, Floor: a device keys an append on its text's last chunk, hosted
   * edits grow the text until a fold re-keys that chunk, and the kept maps are set to outweigh the
   * field so the folds after it delete them, the re-key's map with them. A follow from the version
   * just before the first fold that deletes a map is answered the field's chunks, never that fold's
   * records: started, with every chunk that fold changed and a floor past every map it deleted;
   * and the device's append, keyed on the retired incarnation, is refused `embeddedRekey`, and keyed
   * again lands once, past the text it read and before what the hosted edits appended. An append
   * past a `live` chunk is keyed on a second chunk instead, so the first stays live below the
   * retired one and holds the map floor under it; past a `kept` map, hosted edits then grow that
   * first chunk until a fold re-keys it, so a kept map lies below the deleted one. The same append
   * naming an incarnation the field never numbered is no re-key's, and is not refused as one. */
  async across(past: Past): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          await this.#registry.drain(JOBS);
          const key = this.#key();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], this.#local(), (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          const id = this.#ids.get(key);
          if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
          const field = Lineage.ref(App.TABLE, id, "body");
          const read = "r".repeat(ACROSS);
          await this.#push([await this.#jot(key, ["body"], read)]);
          await this.#settle();
          let late = await this.#jot(key, ["body"], "late");
          const control = () => {
            const doc = this.#store.docs("chunkHeads").find((each) => each.field === field);
            const mapped = record(doc?.mapped);
            const version = record(doc?.version);
            if (
              doc === undefined ||
              typeof doc.weight !== "number" ||
              typeof version?.counter !== "number" ||
              typeof version.nonce !== "string"
            )
              return this.#fail("threw", `the text ${field} has no control`);
            return {
              id: doc._id,
              weight: doc.weight,
              version: { counter: version.counter, nonce: version.nonce },
              mapped: typeof mapped?.weight === "number" ? mapped.weight : 0,
              least: typeof mapped?.least === "number" ? mapped.least : undefined,
              collected: typeof mapped?.collected === "number" ? mapped.collected : undefined,
            };
          };
          const maps = () =>
            this.#store
              .docs("chunkMaps")
              .filter((doc) => doc.field === field && doc.address === undefined);
          let body = read;
          const hosted = async (more: string) => {
            body = `${body}${more}`;
            await this.#registry.mutation("notes:jot", { id, body });
            await this.#registry.drain(JOBS);
          };
          for (let at = 0; maps().length === 0; at += 1) {
            if (at === RETIRED) return this.#fail("threw", `${RETIRED} appends wrote no map`);
            await hosted("h".repeat(APPENDED));
          }
          let keyed = read;
          if (past !== "none") {
            this.#counter -= 1;
            keyed = body;
            late = await this.#jot(key, ["body"], "late");
            for (let at = 0; maps().length === 1; at += 1) {
              if (at === RETIRED) return this.#fail("threw", `${RETIRED} appends wrote no map`);
              await hosted("h".repeat(APPENDED));
            }
          }
          const retired = maps().flatMap((doc) => (typeof doc.inc === "number" ? [doc.inc] : []));
          const before = control();
          const real = maps().reduce(
            (sum, doc) => sum + (doc.map instanceof ArrayBuffer ? doc.map.byteLength : 0),
            0,
          );
          const pad = before.weight + OVER - real;
          await this.#store.write(async (ctx) => {
            await ctx.db.insert("chunkMaps", {
              field,
              inc: PADDED,
              version: 1,
              map: new Uint8Array(pad).buffer,
            });
            await ctx.db.patch("chunkHeads", before.id, {
              mapped: {
                weight: before.mapped + pad,
                ...(before.least === undefined ? {} : { least: before.least }),
                ...(before.collected === undefined ? {} : { collected: before.collected }),
              },
            });
          });
          const bodies = () =>
            new Map(
              this.#store
                .docs("chunkBodies")
                .filter((doc) => doc.field === field && doc.address === undefined)
                .flatMap((doc): [number, string][] =>
                  typeof doc.inc === "number"
                    ? [
                        [
                          doc.inc,
                          doc.chunk instanceof ArrayBuffer
                            ? Hex.encode(new Uint8Array(doc.chunk))
                            : "",
                        ],
                      ]
                    : [],
                ),
            );
          const kept = bodies();
          await hosted("a");
          const changed = [...bodies()]
            .filter(([inc, bytes]) => kept.get(inc) !== bytes)
            .map(([inc]) => inc);
          const after = control();
          if (
            after.collected === undefined ||
            maps().some((doc) => typeof doc.inc === "number" && retired.includes(doc.inc))
          )
            this.#fail(
              "lost",
              `the fold past a padded floor left the re-key's maps ${JSON.stringify(retired)} kept, collected ${String(after.collected)}`,
            );
          const page = await this.#landed(`${Transport.READS}/notes:listed`, {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: { paginationOpts: { numItems: 1, cursor: null }, fail: false },
          });
          const upTo = valueField(page, "upTo");
          const [change] = valueItems(valueField(page, "changes") ?? []).filter(
            (row) => valueField(row, "rowId") === id,
          );
          const [held] = valueItems(valueField(change ?? null, "caps") ?? []).filter(
            (cap) => valueField(cap, "field") === "body",
          );
          const handed = fieldValue(valueField(change ?? null, "fields"), "body");
          if (held === undefined || handed === undefined || typeof upTo !== "bigint")
            return this.#fail("read", "the page disclosed no capability for body");
          const cap = Seal.held(valueText(valueField(held, "tag")), handed);
          const answer = Registry.value(
            await this.#registry.query("embedded:pull", {
              request: {
                kind: "follow",
                writer: WRITER,
                rows: [
                  {
                    table: App.TABLE,
                    rowId: id,
                    fields: [{ name: "body", field, version: before.version, cap, upTo }],
                  },
                ],
              },
            }),
          );
          const [row] = valueItems(valueField(answer, "follow"));
          const [followed] = valueItems(row ?? null);
          const shipped = valueItems(valueField(followed ?? null, "chunks") ?? []).map((chunk) =>
            Number(valueField(chunk, "inc")),
          );
          const floor = valueField(followed ?? null, "retired");
          if (
            valueField(followed ?? null, "kind") !== "started" ||
            valueField(followed ?? null, "folds") !== undefined ||
            changed.length === 0 ||
            changed.some((inc) => !shipped.includes(inc)) ||
            typeof floor !== "number" ||
            (past === "none" && retired.some((inc) => inc >= floor)) ||
            shipped.some((inc) => inc < floor)
          )
            this.#fail(
              "read",
              `a follow from the version before the fold that deleted maps ${JSON.stringify(retired)} answered ${JSON.stringify(followed ?? null, int64s).slice(0, 300)}, not started with the chunks ${JSON.stringify(changed)} it changed and a floor past the deleted maps`,
            );
          for (let at = 0; control().mapped > control().weight; at += 1) {
            if (at === DRAINED)
              return this.#fail("threw", `${DRAINED} edits left maps outweighing`);
            await hosted("a");
          }
          let front = "";
          if (past === "kept") {
            const deleted = Math.max(...retired);
            const lower = () =>
              maps().some((doc) => typeof doc.inc === "number" && doc.inc < deleted);
            for (let at = 0; !lower(); at += 1) {
              if (at === RETIRED)
                return this.#fail("threw", `${RETIRED} edits kept no map below ${deleted}`);
              front = `${front}${"f".repeat(APPENDED)}`;
              body = `${"f".repeat(APPENDED)}${body}`;
              await hosted("");
            }
          }
          const want = `${front}${keyed}late${body.slice(front.length + keyed.length)}`;
          const answered = async (sent: Sent) =>
            await this.#push([sent]).then(
              () => undefined,
              (error: unknown) => message(error),
            );
          const unnumbered = await answered(this.#renumbered(late, UNNUMBERED));
          if (unnumbered === undefined || unnumbered.includes(Transport.REKEY))
            this.#fail(
              "refused",
              `the append naming an incarnation the field never numbered answered ${unnumbered ?? "applied"}, not refused as unread`,
            );
          const refused = await answered(late);
          if (refused === undefined || !refused.includes(Transport.REKEY))
            this.#fail(
              "refused",
              `the append keyed on a retired incarnation answered ${refused ?? "applied"}, not refused ${Transport.REKEY}`,
            );
          {
            const viewed = await this.#view(key, "body", new Map(), new Map());
            await this.#push([
              {
                ...late,
                args: { ...late.args, body: want },
                held: [
                  { ...(await this.#held(viewed, "body", want, late.counter)), argument: "body" },
                ],
              },
            ]);
          }
          await this.#registry.drain(JOBS);
          const value = valueText(Registry.value(this.#row(key).body ?? ""));
          if (value !== want)
            this.#fail(
              "lost",
              `an append keyed on the retired incarnation left ${value.length} characters ending ${JSON.stringify(value.slice(-12))}, want ${want.length} with "late" after the ${read.length} it read`,
            );
          const modeled = this.#model.get(key);
          if (modeled !== undefined) this.#model.set(key, { ...modeled, body: value });
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/mutations/replay.yaml, Owned: the values a hosted merge copies a row it reads, at
   * each of `sizes` rows, its handler reading each row's `_id` and `n` and patching `n`. */
  async absorbed(
    sizes: readonly number[],
  ): Promise<{ failure?: Failure; counted: { rows: number; clones: number }[] }> {
    return await this.#quiet(async () => {
      const counted: { rows: number; clones: number }[] = [];
      const clone = Reflect.get(Values, "clone");
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          await this.#registry.drain(JOBS);
          const isolated = this.#key();
          await this.#registry.mutation("notes:fill", { key: isolated, count: 1 });
          await this.#registry.mutation("notes:isolated", { key: isolated });
          await this.#registry.drain(JOBS);
          for (const rows of sizes) {
            const key = this.#key();
            for (let at = 0; at < rows; at += ABSORBED)
              await this.#registry.mutation("notes:fill", {
                key,
                count: Math.min(ABSORBED, rows - at),
              });
            await this.#registry.drain(JOBS);
            let clones = 0;
            Reflect.set(Values, "clone", (value: unknown): unknown => {
              clones += 1;
              return Reflect.apply(clone, Values, [value]);
            });
            try {
              await this.#registry.mutation("notes:absorb", { key });
            } finally {
              Reflect.set(Values, "clone", clone);
            }
            await this.#registry.drain(JOBS);
            counted.push({ rows, clones });
          }
        });
        return { counted };
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, counted };
        throw error;
      }
    });
  }

  /** docs/spec/principles.yaml, Cost: the bytes `notes:absorb` and plain Convex's same walk
   * (`plain:absorb`) allocate, each over `rows` rows of its own, at each of `sizes`. */
  async allocated(
    sizes: readonly number[],
  ): Promise<{ rows: number; merged: number; plain: number }[]> {
    return await this.#quiet(async () => {
      const counted: { rows: number; merged: number; plain: number }[] = [];
      const allocations = await Allocations.open();
      try {
        await this.#registry.mutation(App.PUSH, {
          request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
        });
        await this.#registry.drain(JOBS);
        for (const rows of sizes) {
          const [merged, plain] = [this.#key(), this.#key()];
          for (const key of [merged, plain])
            for (let at = 0; at < rows; at += ABSORBED)
              await this.#registry.mutation("notes:fill", {
                key,
                count: Math.min(ABSORBED, rows - at),
              });
          await this.#registry.drain(JOBS);
          counted.push({
            rows,
            merged: await allocations.counted(
              async () => await this.#registry.mutation("notes:absorb", { key: merged }),
            ),
            plain: await allocations.counted(
              async () => await this.#registry.mutation(`${App.PLAIN}:absorb`, { key: plain }),
            ),
          });
          await this.#registry.drain(JOBS);
        }
      } finally {
        allocations.close();
      }
      return counted;
    });
  }

  /** docs/spec/sync/pages.yaml, Unreturned; docs/spec/principles.yaml, Cost: a hosted page of
   * `rows` notes read through `notes:listed`, which returns them, and `notes:summed`, which reads
   * them and returns none: the capability digests and refs each read derives, a read. */
  async derived(
    rows: number,
  ): Promise<{ query: string; returned: number; digests: number; refs: number }[]> {
    return await this.#quiet(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const key = this.#key();
      for (let at = 0; at < rows; at += ABSORBED)
        await this.#registry.mutation("notes:fill", { key, count: Math.min(ABSORBED, rows - at) });
      await this.#registry.drain(JOBS);
      // oxlint-disable-next-line typescript/unbound-method -- restored below
      const digest = ValueHasher.prototype.digest;
      // oxlint-disable-next-line typescript/unbound-method -- restored below
      const refs = Installation.prototype.refs;
      const counted: { query: string; returned: number; digests: number; refs: number }[] = [];
      for (const query of ["listed", "summed"]) {
        let [digests, walked] = [0, 0];
        ValueHasher.prototype.digest = function (this: ValueHasher, value: unknown) {
          digests += 1;
          return Reflect.apply(digest, this, [value]);
        };
        Installation.prototype.refs = function (this: Installation, ...args) {
          walked += 1;
          return Reflect.apply(refs, this, args);
        };
        let page: Value;
        try {
          page = await this.#landed(`${Transport.READS}/notes:${query}`, {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: {
              paginationOpts: { numItems: rows, cursor: null },
              ...(query === "listed" ? { fail: false } : {}),
            },
          });
        } finally {
          ValueHasher.prototype.digest = digest;
          Installation.prototype.refs = refs;
        }
        const returned = valueItems(valueField(page, "changes") ?? []).length;
        counted.push({ query, returned, digests, refs: walked });
      }
      return counted;
    });
  }

  /** docs/spec/sync/pages.yaml, Unreturned; docs/spec/fields/lineage.yaml, Inline: a row its
   * handler returns with a key added in place is returned with its stored row's fields,
   * capabilities and refs, and one whose field it changed in place is withheld, for the run's
   * capture is its own copy; a block split into is the control the capabilities are held to, and a
   * parent naming a device-minted parent by its pairs the one its refs are. */
  async sent(): Promise<string[]> {
    return await this.#quiet(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const failed: string[] = [];
      const changed = async (query: string, args: Record<string, unknown>) => {
        const page = await this.#landed(`${Transport.READS}/notes:${query}`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: args,
        });
        const changes = valueItems(valueField(page, "changes") ?? []);
        const [change = null] = changes;
        return {
          said: JSON.stringify(
            convexToJson({
              fields: valueField(change, "fields") ?? null,
              caps: valueField(change, "caps") ?? null,
              refs: valueField(change, "refs") ?? null,
            }),
          ),
          changes: changes.length,
          caps: valueItems(valueField(change, "caps") ?? []).length,
          refs: valueField(change, "refs"),
        };
      };
      const held = async (
        query: string,
        args: Record<string, unknown>,
        what: string,
      ): Promise<{ said: string; caps: number; refs: Value | undefined }> => {
        const stored = await changed(query, { ...args, mutate: "none" });
        const keyed = await changed(query, { ...args, mutate: "key" });
        const fielded = await changed(query, { ...args, mutate: "field" });
        if (stored.changes !== 1)
          failed.push(`notes:${query} answered ${stored.changes} changes of ${what}, not 1`);
        if (keyed.said !== stored.said)
          failed.push(
            `notes:${query} adding a key to ${what} in place answered ${keyed.said}, not the stored row's ${stored.said}`,
          );
        if (fielded.changes !== 0)
          failed.push(
            `notes:${query} changing a field of ${what} in place answered ${fielded.said}, not the row withheld`,
          );
        return stored;
      };
      const block = this.#key();
      await this.#registry.mutation("notes:block", { key: block });
      for (const child of [this.#key(), this.#key()])
        await this.#registry.mutation("notes:split", { key: child, into: block });
      await this.#registry.drain(JOBS);
      const ordered = await held("ordered", { key: block }, "its block");
      if (ordered.caps === 0) failed.push("notes:ordered answered its block no capability");
      await this.#registry.mutation("notes:split", { key: this.#key(), into: block });
      await this.#registry.drain(JOBS);
      if ((await changed("ordered", { key: block, mutate: "none" })).said === ordered.said)
        failed.push("notes:ordered answered a block split into as before it was");
      this.#counter += 1;
      const minted = Replay.#minted(App.PARENTS, "e5".repeat(16), this.#counter);
      const split = Minted.split(minted);
      const child = await this.#store.write(async (ctx) => {
        const parent = await ctx.app.insert(App.PARENTS, {
          key: this.#key(),
          n: 0,
          [EMBEDDED]: { lineage: minted },
        });
        await ctx.db.insert("mints", {
          table: App.PARENTS,
          prefix: minted.slice(0, split + 17),
          last: Number.parseInt(minted.slice(split + 17, split + 33), 16),
          ids: [parent],
        });
        return await ctx.app.insert(App.PARENTS, {
          key: this.#key(),
          n: 1,
          up: parent,
          trail: [parent],
          [EMBEDDED]: {
            pairs: Pairs.encode([{ table: App.PARENTS, id: parent, lineage: minted }]).bytes,
          },
        });
      });
      const { refs } = await held("upped", { id: child }, "a row naming a device-minted parent");
      if (!(refs instanceof ArrayBuffer) || refs.byteLength === 0)
        failed.push("notes:upped answered a row naming a device-minted parent no refs");
      return failed;
    });
  }

  /** docs/spec/fields/disclosure.yaml, Capability; principles.Cost: the texts a hosted read of a
   * page of `rows` notes absorbs into its capability seals past the ones each answered row needs,
   * its table and id and each tag's name and digest. */
  async identified(rows: number): Promise<{ rows: number; capped: number; extra: number }> {
    return await this.#quiet(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const key = this.#key();
      for (let at = 0; at < rows; at += ABSORBED)
        await this.#registry.mutation("notes:fill", { key, count: Math.min(ABSORBED, rows - at) });
      await this.#registry.drain(JOBS);
      // oxlint-disable-next-line typescript/unbound-method -- restored below
      const text = Hasher.prototype.text;
      let texts = 0;
      Hasher.prototype.text = function (this: Hasher, part: string) {
        if (new Error().stack?.includes("/src/lib/seal.ts") === true) texts += 1;
        return Reflect.apply(text, this, [part]);
      };
      let page: Value;
      try {
        page = await this.#landed(`${Transport.READS}/notes:listed`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { paginationOpts: { numItems: rows, cursor: null }, fail: false },
        });
      } finally {
        Hasher.prototype.text = text;
      }
      let [capped, needed] = [0, 0];
      for (const change of valueItems(valueField(page, "changes") ?? [])) {
        const caps = valueItems(valueField(change, "caps") ?? []).length;
        if (caps === 0) continue;
        capped += 1;
        needed += 2 + 2 * caps;
      }
      return { rows, capped, extra: texts - needed };
    });
  }

  /** docs/spec/fields/disclosure.yaml, Returned; docs/spec/runtime/kernel.yaml, Bounded: what a
   * hosted read of `rows` notes answers for each shape its handler returns them in, beside what
   * Convex's own walk makes of the same shape over plain rows, a value it refuses redacted. */
  async walked(
    rows: number,
  ): Promise<{ shape: string; text: string; got: string; want: string }[]> {
    return await this.#quiet(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const key = this.#key();
      await this.#registry.mutation("notes:fill", { key, count: rows });
      await this.#registry.drain(JOBS);
      const read = async (shape: string): Promise<Record<string, unknown>> => {
        const answer = await this.#landed(`${Transport.READS}/notes:walked`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { key, shape },
        });
        return record(answer) ?? {};
      };
      const spelled = (value: unknown): string => JSON.stringify(Values.convexJson(value));
      const plain = placed(await read("list"));
      const answered = [];
      for (const [shape, made] of Object.entries(WALKED)) {
        const answer = await read(shape);
        const result = made(Array.isArray(plain) ? structuredClone(plain) : []);
        let want: string;
        try {
          const value = Values.convex(convexToJson(result as Value));
          const crossed = Limit.crossed(value);
          want =
            crossed === undefined
              ? spelled(value)
              : `refused: ${Limit.returned("notes:walked", crossed)}`;
        } catch {
          want = "refused: Server Error";
        }
        const { refused } = answer;
        answered.push({
          shape,
          text: spelled({ ...answer, upTo: null }),
          got: typeof refused === "string" ? `refused: ${refused}` : spelled(placed(answer)),
          want,
        });
      }
      return answered;
    });
  }

  /** docs/spec/sync/peers.yaml, Housed; principles.Cost: a hosted read of `rows` tallies of one
   * room: the times it decodes a row's stored units and encodes units, the rows it answers with
   * units, and those whose units are not the bytes their row stores. */
  async unitised(
    rows: number,
  ): Promise<{ rows: number; decoded: number; encoded: number; held: number; other: number }> {
    return await this.#quiet(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const room = await this.#registry.mutation("notes:seated", { count: rows });
      await this.#registry.drain(JOBS);
      const units = Object.getOwnPropertyDescriptor(Embedded.prototype, "units");
      // oxlint-disable-next-line typescript/unbound-method -- called on its row below
      const read = units?.get;
      if (units === undefined || read === undefined) throw new TypeError("Embedded.units is gone");
      const encode = Embedded.encode;
      let [decoded, encoded] = [0, 0];
      Object.defineProperty(Embedded.prototype, "units", {
        ...units,
        get(this: Embedded) {
          if (this.held !== undefined) decoded += 1;
          return Reflect.apply(read, this, []);
        },
      });
      Embedded.encode = (held) => {
        encoded += 1;
        return encode(held);
      };
      let page: Value;
      try {
        page = await this.#landed(`${Transport.READS}/notes:housed`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { room },
        });
      } finally {
        Object.defineProperty(Embedded.prototype, "units", units);
        Embedded.encode = encode;
      }
      const stored = await this.#store.read(this.#store.now, async (ctx) => {
        const kept = new Map<string, string>();
        for (const tally of await ctx.app.query(App.TALLIES).collect()) {
          const { held } = Embedded.decode(tally);
          if (held !== undefined) kept.set(String(tally._id), Hex.encode(new Uint8Array(held)));
        }
        return kept;
      });
      let [held, other] = [0, 0];
      for (const change of valueItems(valueField(page, "changes") ?? [])) {
        const bytes = valueField(change, "units");
        if (bytes instanceof ArrayBuffer) held += 1;
        const want = stored.get(valueText(valueField(change, "rowId")));
        const got = bytes instanceof ArrayBuffer ? Hex.encode(new Uint8Array(bytes)) : undefined;
        if (got !== want) other += 1;
      }
      return { rows, decoded, encoded, held, other };
    });
  }

  /** docs/spec/principles.yaml, Cost: a hosted run patching only the plain `n` of each of `size`
   * roomed tallies its run did not insert: the refs and room checks it runs, a row; and `moved`,
   * the moves between rooms named by a minted lineage and by their own ids that such a patch of a
   * tally a plain write moved leaves placed elsewhere than its new room. */
  async checked(sizes: readonly number[]): Promise<{
    counted: { rows: number; checks: number }[];
    moved: string[];
    resolved: { rows: number; touched: boolean; calls: number; walks: number }[];
    restated: { rows: number; calls: number; walks: number };
    orphaned: string[];
    shared: string | undefined;
  }> {
    return await this.#quiet(async () => {
      const counted: { rows: number; checks: number }[] = [];
      const refs: unknown = Reflect.get(Lineages.prototype, "refs");
      const room: unknown = Reflect.get(Installation.prototype, "room");
      if (typeof refs !== "function" || typeof room !== "function")
        throw new TypeError("Lineages.refs or Installation.room is gone");
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      for (const rows of sizes) {
        const seated = await this.#registry.mutation("notes:seated", { count: rows });
        await this.#registry.drain(JOBS);
        let checks = 0;
        Reflect.set(Lineages.prototype, "refs", function (this: Lineages, ...args: unknown[]) {
          checks += 1;
          return Reflect.apply(refs, this, args);
        });
        Reflect.set(
          Installation.prototype,
          "room",
          function (this: Installation, ...args: unknown[]) {
            checks += 1;
            return Reflect.apply(room, this, args);
          },
        );
        try {
          await this.#registry.mutation("notes:bumped", { room: seated });
        } finally {
          Reflect.set(Lineages.prototype, "refs", refs);
          Reflect.set(Installation.prototype, "room", room);
        }
        await this.#registry.drain(JOBS);
        counted.push({ rows, checks });
      }
      const resolved: { rows: number; touched: boolean; calls: number; walks: number }[] = [];
      const lineage: unknown = Reflect.get(Lineages.prototype, "lineage");
      if (typeof lineage !== "function") throw new TypeError("Lineages.lineage is gone");
      for (const [rows, touched] of [
        ...sizes.map((each) => [each, false] as const),
        [sizes[0] ?? 1, true] as const,
      ]) {
        const away = await this.#registry.mutation("notes:seated", { count: rows });
        const target = await this.#registry.mutation("notes:seated", { count: 0 });
        await this.#registry.drain(JOBS);
        let calls = 0;
        let walks = 0;
        Reflect.set(Lineages.prototype, "lineage", function (this: Lineages, ...args: unknown[]) {
          calls += 1;
          return Reflect.apply(lineage, this, args);
        });
        Reflect.set(Lineages.prototype, "refs", function (this: Lineages, ...args: unknown[]) {
          walks += 1;
          return Reflect.apply(refs, this, args);
        });
        try {
          await this.#registry.mutation("notes:repointed", { from: away, into: target, touched });
        } finally {
          Reflect.set(Lineages.prototype, "lineage", lineage);
          Reflect.set(Lineages.prototype, "refs", refs);
        }
        await this.#registry.drain(JOBS);
        resolved.push({ rows, touched, calls, walks });
      }
      const rooms: unknown[] = [];
      for (let at = 0; at < (sizes[0] ?? 1); at += 1)
        rooms.push(await this.#registry.mutation("notes:seated", { count: 1 }));
      await this.#registry.drain(JOBS);
      const restated = { rows: rooms.length, calls: 0, walks: 0 };
      Reflect.set(Lineages.prototype, "lineage", function (this: Lineages, ...args: unknown[]) {
        restated.calls += 1;
        return Reflect.apply(lineage, this, args);
      });
      Reflect.set(Lineages.prototype, "refs", function (this: Lineages, ...args: unknown[]) {
        restated.walks += 1;
        return Reflect.apply(refs, this, args);
      });
      try {
        await this.#registry.mutation("notes:restated", { rooms });
      } finally {
        Reflect.set(Lineages.prototype, "lineage", lineage);
        Reflect.set(Lineages.prototype, "refs", refs);
      }
      await this.#registry.drain(JOBS);
      const made = async (table: string, fields: Record<string, unknown>) => {
        this.#counter += 1;
        const lineage = Replay.#minted(table, "e4".repeat(16), this.#counter);
        const split = Minted.split(lineage);
        const id = await this.#store.write(async (ctx) => {
          const rowId = await ctx.app.insert(table, { ...fields, [EMBEDDED]: { lineage } });
          await ctx.db.insert("mints", {
            table,
            prefix: lineage.slice(0, split + 17),
            last: Number.parseInt(lineage.slice(split + 17, split + 33), 16),
            ids: [rowId],
          });
          return rowId;
        });
        return { id, lineage };
      };
      const housed = async (minted: boolean) => {
        if (minted) return await made("rooms", { kind: "shared" });
        const id = await this.#registry.mutation("notes:seated", { count: 0 });
        await this.#registry.drain(JOBS);
        if (typeof id !== "string") throw new TypeError("notes:seated returned no room");
        return { id, lineage: id };
      };
      const moved: string[] = [];
      for (const [left, entered, besides] of [
        [false, false, false],
        [true, false, false],
        [false, true, false],
        [true, true, false],
        [true, true, true],
      ] as const) {
        const seat = await this.#registry.mutation("notes:seated", { count: 1 });
        await this.#registry.drain(JOBS);
        const from = await housed(left);
        const into = await housed(entered);
        await this.#registry.mutation("notes:repointed", {
          from: seat,
          into: from.id,
          touched: false,
        });
        await this.#registry.drain(JOBS);
        const tally = await this.#store.read(this.#store.now, async (ctx) =>
          (await ctx.app.query(App.TALLIES).collect()).find((row) => row["room"] === from.id),
        );
        if (tally === undefined) throw new TypeError("notes:repointed moved no tally");
        const stored = Embedded.decode(tally);
        const held = stored.filed(
          stored.lineage,
          Pairs.encode([...stored.pairs, { table: "rooms", ...into }]),
        );
        await this.#store.write(
          async (ctx) =>
            await ctx.app.patch(App.TALLIES, tally._id, {
              room: into.id,
              ...(besides ? { beside: into.id, [EMBEDDED]: held.value } : {}),
            }),
        );
        const ranked = async () => {
          const page = await this.#landed(`${Transport.READS}/notes:housed`, {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: { room: into.id },
          });
          const [change = null, ...more] = valueItems(valueField(page, "changes") ?? []);
          if (change === null || more.length > 0)
            throw new TypeError("notes:housed answered other than the tally moved");
          return valueField(change, "units") !== undefined;
        };
        const how = `from a room named by ${left ? "a minted lineage" : "its id"} to one named by ${entered ? "a minted lineage" : "its id"}${besides ? ", which another of its fields names" : ""}`;
        if (await ranked()) moved.push(`${how}: its page ranks it in its old room`);
        await this.#registry.mutation("notes:bumped", { room: into.id });
        await this.#registry.drain(JOBS);
        if (!(await ranked())) moved.push(`${how}: a page after its next write ranks it in none`);
        const placed = await this.#store.read(
          this.#store.now,
          async (ctx) => await ctx.app.get(App.TALLIES, tally._id),
        );
        const kept = new Uint8Array(Embedded.decode(placed).room ?? new ArrayBuffer(0));
        const under = (room: string) => {
          const want = new Uint8Array(UnitRow.room(room));
          return kept.length === want.length && kept.every((byte, at) => byte === want[at]);
        };
        if (!under(into.lineage))
          moved.push(
            `${how}: placed in ${under(from.lineage) ? "its old room" : under(into.id) ? "its new room's hosted id" : "neither"}`,
          );
      }
      const orphaned: string[] = [];
      for (const [nested, adopts] of [
        [false, false],
        [true, false],
        [false, true],
      ] as const) {
        const key = this.#key();
        const { id: parent, lineage: minted } = await made(App.PARENTS, { key, n: 0 });
        await this.#registry.mutation("notes:orphaned", {
          parent,
          key,
          nested,
          adopts,
        });
        await this.#registry.drain(JOBS);
        const [before, after] = await this.#store.read(this.#store.now, async (ctx) => {
          const rows = (await ctx.app.query(App.PARENTS).collect()).filter(
            (row) => row["key"] === key,
          );
          const at = async (n: number) => {
            const row = rows.find((each) => each["n"] === n);
            return row === undefined
              ? undefined
              : {
                  up: row["up"],
                  named: Embedded.decode(await ctx.app.get(App.PARENTS, row._id)).paired(parent),
                };
          };
          return [await at(1), await at(2)];
        });
        const how = `${nested ? "a nested call" : "its run"} deleted its parent, and ${adopts ? "a nested call" : "it"} wrote`;
        if (before?.up !== parent || before.named !== minted)
          orphaned.push(
            `the row named before ${how} holds up ${String(before?.up)} paired ${String(before?.named)}, not ${parent} by its minted lineage ${minted}`,
          );
        if (after?.up !== parent || after.named !== undefined)
          orphaned.push(
            `the row named after ${how} holds up ${String(after?.up)} paired ${String(after?.named)}, not ${parent} as written`,
          );
      }
      for (const [field, moves] of [
        ["beside", true],
        ["beside", false],
        ["alias", false],
      ] as const) {
        const { id: parent, lineage: minted } = await made(App.PARENTS, { key: this.#key(), n: 0 });
        const held = await this.#store.write(async (ctx) => {
          const row = {
            key: this.#key(),
            n: 1,
            up: parent,
            [EMBEDDED]: {
              pairs: Pairs.encode([{ table: App.PARENTS, id: parent, lineage: minted }]).bytes,
            },
          };
          if (field === "beside") await ctx.app.delete(App.PARENTS, parent);
          return await ctx.app.insert(App.PARENTS, row);
        });
        await this.#registry.mutation("notes:besided", { id: held, parent, field, moves });
        await this.#registry.drain(JOBS);
        const paired = Embedded.decode(
          await this.#store.read(
            this.#store.now,
            async (ctx) => await ctx.app.get(App.PARENTS, held),
          ),
        ).paired(parent);
        if (field === "alias" && paired !== minted)
          orphaned.push(
            `a row naming its parent, then the same text in a field typed another table or a string, holds it paired ${String(paired)}, not by its minted lineage ${minted}`,
          );
        if (field === "beside" && paired !== undefined)
          orphaned.push(
            `a row naming its deleted parent in another field${moves ? ", no longer in the first," : " too"} holds it paired ${paired}, not as written`,
          );
      }
      const beside = this.#key();
      const { id: named, lineage: minted } = await made(App.PARENTS, { key: this.#key(), n: 0 });
      const holder = await this.#store.write(
        async (ctx) =>
          await ctx.app.insert(App.PARENTS, { key: beside, n: 1, up: named, alias: named }),
      );
      await this.#registry.mutation("notes:besided", {
        id: holder,
        parent: named,
        field: "beside",
        moves: false,
      });
      await this.#registry.drain(JOBS);
      const answered = await this.#landed(`${Transport.READS}/notes:kindred`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { key: beside },
      });
      const spelt = valueField(
        valueItems(valueField(answered, "changes") ?? [])[0] ?? null,
        "refs",
      );
      const pairs = [...Pairs.decode(spelt)];
      const shared = equalValues(
        pairs.map((pair) => ({ ...pair })),
        [{ table: App.PARENTS, id: named, lineage: minted }],
      )
        ? undefined
        : `a row a plain write filed under a parent, in one field typed its table and one typed another or a string, then a call named that parent in a third, answers the pairs ${JSON.stringify(pairs)}, not its parent's alone, as a parent named ${minted}`;
      return { counted, moved, resolved, restated, orphaned, shared };
    });
  }

  /** docs/spec/errors/codes.yaml, Forged: a `forge` record, whose handler throws a `ConvexError`
   * whose data names Embedded's limit refusal or a control signal of its own, each of
   * {@link FORGED}, and a `forgeNested` record, which throws it from a nested call of `forge`, each
   * answered `rejected` `EMBEDDED_REJECTED` with that data whole, as Convex keeps an application's
   * error's data, and each forwarded, whose refusal is filed with it whole; and docs/spec/fields/sealed.yaml, Opened: an
   * `opened` record carrying no sealed after-image for the `ctx.open` result its run writes,
   * answered `rejected` `EMBEDDED_REJECTED` carrying `EMBEDDED_UNHELD`, writing nothing. */
  async forged(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const wrong: string[] = [];
          for (const [signal, thrown] of FORGED.entries())
            for (const name of ["forge", "forgeNested"] as const) {
              const told = `${name} of ${JSON.stringify(thrown)}`;
              this.#counter += 1;
              const sent = this.#sent(
                name,
                { signal },
                this.#counter,
                this.#key(),
                true,
                [],
                undefined,
                () => undefined,
              );
              this.#forge = undefined;
              await this.#push([sent]).catch((error: unknown) => {
                if (error instanceof Stop) throw error;
                this.#counter -= 1;
                wrong.push(`a pushed ${told} left the push thrown and unfiled`);
              });
              const code = valueText(valueField(this.#forge ?? null, "code"));
              const refusal = valueText(valueField(this.#forge ?? null, "refusal"));
              const data = valueField(this.#forge ?? null, "data");
              if (
                this.#forge !== undefined &&
                (code !== "EMBEDDED_REJECTED" || refusal !== "" || !equalValues(data, thrown))
              )
                wrong.push(
                  `a pushed ${told} answered ${code} ${refusal} carrying ${JSON.stringify(data ?? null)}`,
                );
              const forwarded = await this.#registry
                .mutation(App.PUSH, {
                  request: {
                    kind: "forward",
                    epoch: this.#epoch ?? null,
                    replicaId: REPLICA,
                    mutationId: `forged-${name}-${signal}`,
                    partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
                    contract: CURRENT_WIRE_CONTRACT_ID,
                    crossed: false,
                    functionName: `notes:${name}`,
                    args: { signal },
                  },
                })
                .then(
                  (answer) => {
                    const answered = Registry.value(answer);
                    const filed = valueField(valueField(answered, "refused") ?? null, "data");
                    return filed !== undefined && equalValues(filed, thrown)
                      ? undefined
                      : `was answered ${JSON.stringify(answered)}`;
                  },
                  (error: unknown) => `threw ${message(error)}`,
                );
              if (forwarded !== undefined) wrong.push(`a forwarded ${told} ${forwarded}`);
            }
          if (wrong.length > 0) this.#fail("refused", wrong.join("; "));
          for (const nested of [false, true]) {
            this.#counter += 1;
            const key = this.#key();
            await this.#push([
              this.#sent(
                "opened",
                { key, nested },
                this.#counter,
                key,
                true,
                [],
                this.#local(),
                () => undefined,
              ),
            ]);
            const opened = valueText(valueField(this.#opened ?? null, "code"));
            const cause = valueText(
              valueField(valueField(this.#opened ?? null, "data") ?? null, "code"),
            );
            if (opened !== "EMBEDDED_REJECTED" || cause !== "EMBEDDED_UNHELD")
              this.#fail(
                "refused",
                `opened${nested ? " nested" : ""} answered ${opened} carrying ${cause}, not the EMBEDDED_UNHELD of a ctx.open result no device sealed`,
              );
          }
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/sync/keys.yaml, Borne, Hosted; docs/spec/sync/reset.md, Kept: a member's root
   * naming a plain row by its hosted id is refused, the same root by the row's lineage admitted,
   * and a lookup of the hosted id answers the lineage its keyring seats the member under; a head
   * another contract left under its `Named`'s hosted id is served only once a reset filed it again
   * under its root's lineage, past a reaped head whose log the reaper already took. */
  async rooted(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const principal = "oracle|alice";
          this.#registry.identity = {
            tokenIdentifier: principal,
            subject: "alice",
            issuer: "oracle",
          };
          const reset = { request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID } };
          await this.#registry.mutation(App.PUSH, reset);
          await this.#registry.drain(JOBS);
          const pair = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
          if (!("privateKey" in pair)) return this.#fail("threw", "no Ed25519 key pair");
          const signer = new Uint8Array(await crypto.subtle.exportKey("raw", pair.publicKey));
          const sign = async (
            op: Op,
            anchor?: Anchor,
            prev: Uint8Array = new Uint8Array(32),
          ): Promise<ArrayBuffer> => {
            const out = new Bytes();
            writeBody(out, { suite: 2, prev, signer, op, anchor });
            const body = out.finish();
            const message = new Uint8Array(SIGNED_ENTRY.length + body.length);
            message.set(SIGNED_ENTRY);
            message.set(body, SIGNED_ENTRY.length);
            const signature = await crypto.subtle.sign("Ed25519", pair.privateKey, message);
            const entry = new Uint8Array(body.length + signature.byteLength);
            entry.set(body);
            entry.set(new Uint8Array(signature), body.length);
            return entry.buffer;
          };
          const append = async (
            op: Op | readonly Op[],
            anchor?: Anchor,
          ): Promise<{ root?: string; code?: unknown; message?: unknown; data?: string }> =>
            await this.#registry
              .mutation(App.APPEND, {
                entries: await Promise.all(
                  (Array.isArray(op) ? op : [op]).map(async (each) => await sign(each, anchor)),
                ),
                wraps: [],
                senders: [],
              })
              .then(
                (head) => ({ root: valueText(valueField(Registry.value(head), "root")) }),
                (error: unknown) => {
                  const data = record(error instanceof ConvexError ? error.data : undefined);
                  return {
                    code: data?.code,
                    message: data?.message,
                    data: JSON.stringify(error instanceof ConvexError ? error.data : String(error)),
                  };
                },
              );
          const account = await append({
            op: "root",
            name: { kind: "account", user: principal },
            member: { kind: "device", key: signer },
          });
          if (account.root === undefined)
            return this.#fail("refused", `the account root was refused ${String(account.code)}`);
          const key = Hex.decode(account.root);
          if (key === undefined) return this.#fail("threw", `account root ${account.root}`);
          const member = { kind: "account" as const, key };
          const anchor = { length: 1, tip: key };
          const lineage = Minted.text(App.PARENTS, new Uint8Array(16).fill(7));
          const hosted = await this.#store.write(
            async (ctx) =>
              await ctx.app.insert(App.PARENTS, {
                key: "rooted",
                n: 0,
                embedded: { lineage },
              }),
          );
          const row = (named: string, table: string = App.PARENTS): Op => ({
            op: "root",
            name: { kind: "row", table, row: named, keyed: true },
            member,
          });
          const aliased = await append(row(hosted), anchor);
          if (aliased.code !== "EMBEDDED_INVALID_ARGUMENT")
            this.#fail(
              "refused",
              `a root naming plain row ${lineage} by its hosted id ${hosted} answered ${aliased.root ?? `${String(aliased.code)}: ${String(aliased.message)}`}`,
            );
          // docs/spec/fields/sealed.yaml, Looked: no caller tells a row filed under another alias
          // from no row at all.
          const missing = await this.#store.write(async (ctx) => {
            const gone = await ctx.app.insert(App.PARENTS, { key: "gone", n: 0 });
            await ctx.app.delete(App.PARENTS, gone);
            return gone;
          });
          const keyless = (named: string, table: string = App.PARENTS, by = member): Op => ({
            op: "root",
            name: { kind: "row", table, row: named, keyed: false },
            member: by,
          });
          // Rows the deployment's own code made are filed under their hosted ids, so a root by one names
          // a row: one no keyring roots, and one a keyring does.
          const [made, held, keyring] = await this.#store.write(async (ctx) => {
            const made = await ctx.app.insert(App.PARENTS, { key: "made", n: 0 });
            const held = await ctx.app.insert(App.PARENTS, { key: "held", n: 0 });
            const keyring = await ctx.db.insert("keyrings", {
              root: "8".repeat(64),
              table: App.PARENTS,
              row: held,
              head: "8".repeat(64),
              length: 1,
              generations: 0,
              removals: 0,
              status: { kind: "keyed", key: "8".repeat(64) },
            });
            return [made, held, keyring] as const;
          });
          for (const [caller, identity] of [
            ["its owner", this.#registry.identity],
            [
              "another account",
              { tokenIdentifier: "oracle|bob", subject: "bob", issuer: "oracle" },
            ],
            ["a signed-out caller", null],
          ] as const) {
            this.#registry.identity = identity;
            const [absent, alias] = [
              await append(row(missing), anchor),
              await append(row(hosted), anchor),
            ];
            if (absent.root !== undefined || absent.data !== alias.data)
              this.#fail(
                "refused",
                `${caller}'s root naming no row answered ${absent.root ?? absent.data}, one naming a row by its hosted id ${alias.root ?? alias.data}`,
              );
            for (const [kind, named] of [
              ["an unrooted", made],
              ["a rooted", held],
            ] as const) {
              const direct = await append(row(named), anchor);
              if (direct.root !== undefined || direct.data !== absent.data)
                this.#fail(
                  "refused",
                  `${caller}'s root naming ${kind} row by its hosted id, which files it, answered ${direct.root ?? direct.data}, one naming no row ${absent.data}`,
                );
            }
            // A keyless root no push carries tells no caller whether its name is a lineage.
            for (const named of [missing, hosted, lineage, made, held]) {
              const direct = await append(keyless(named), anchor);
              if (direct.root !== undefined || direct.data !== alias.data)
                this.#fail(
                  "refused",
                  `${caller}'s direct keyless root naming ${named} answered ${direct.root ?? direct.data}, a keyed alias ${alias.data}`,
                );
            }
          }
          await this.#store.write(async (ctx) => await ctx.db.delete(keyring));
          this.#registry.identity = {
            tokenIdentifier: principal,
            subject: "alice",
            issuer: "oracle",
          };
          // A record's receipt answers its resend, whose roots go only where every one names a
          // lineage, and only once the receipt of that very record, committed, answers it: a
          // hosted id of no row and an alias alike, a self-named row's taken; another record's
          // receipt, a refused one and a membership the record did not insert take none.
          const keyrooted = (table: string, named: string): boolean =>
            this.#store.docs("keyrings").some((doc) => doc.table === table && doc.row === named);
          const send = async (
            record: {
              c: number;
              k?: number;
              n: string;
              a: Record<string, Value>;
              s?: string;
              i?: string;
              inserts?: readonly Record<string, Value>[];
              replayed?: true;
            },
            roots?: readonly (Op | Carried)[],
            by = { principal, replica: "e2".repeat(16), anchor },
          ): Promise<string> =>
            await this.#registry
              .mutation(App.PUSH, {
                request: {
                  kind: "push",
                  contract: CURRENT_WIRE_CONTRACT_ID,
                  replicaId: by.replica,
                  ...(roots === undefined
                    ? { partition: Partition.encode(by.principal) }
                    : { acked: 0 }),
                  ...(record.replayed === undefined ? {} : { replayed: record.replayed }),
                  records: [
                    {
                      n: `notes:${record.n}`,
                      a: record.a,
                      c: record.c,
                      k: record.k ?? record.c,
                      s: record.s ?? "0".repeat(32),
                      t: EPOCH + record.c,
                      ...printed(record.s ?? "0".repeat(32), record.inserts ?? []),
                      ...(record.i === undefined
                        ? {}
                        : { i: record.i, m: record.i.split(",").length }),
                      ...(roots === undefined
                        ? {}
                        : {
                            g: await Promise.all(
                              roots.map(async (op) =>
                                "op" in op
                                  ? { entries: [await sign(op, by.anchor)], wraps: [], senders: [] }
                                  : { entries: [], wraps: [], senders: [], ...op },
                              ),
                            ),
                          }),
                    },
                  ],
                },
              })
              .then(
                (answer) => JSON.stringify(valueField(Registry.value(answer), "answers"), int64s),
                (error: unknown) => `threw ${message(error)}`,
              );
          // docs/spec/sync/push.yaml, Answered: the device prints each row its run inserts by its
          // place among the record's inserts, as the run leaves it, before its id binds.
          const printed = (
            seed: string,
            rows: readonly Record<string, Value>[],
          ): { p?: ArrayBuffer } => {
            if (rows.length === 0) return {};
            const [prints, sip] = [new Prints(), new Sip(Domain.PRINT_KEY, seed)];
            const out = new Uint8Array(rows.length * 8);
            rows.forEach((row, place) =>
              out.set(prints.wrote(sip, place, row, [], new Map()), place * 8),
            );
            return { p: out.buffer };
          };
          const resent = { c: 0, n: "parent", a: { key: "resent" } };
          const first = await send(resent);
          const [gone, aliasing] = [
            await send(resent, [row(missing)]),
            await send(resent, [row(hosted)]),
          ];
          if (gone !== aliasing)
            this.#fail(
              "refused",
              `a resend whose root names no row answered ${gone}, one naming a row by its hosted id ${aliasing} (first ${first})`,
            );
          const [plain, other] = await this.#store.write(async (ctx) => [
            await ctx.app.insert(App.PARENTS, { key: "plain", n: 0 }),
            await ctx.app.insert(App.PARENTS, { key: "other", n: 0 }),
          ]);
          await send({ c: 1, n: "forge", a: { signal: 0 } });
          for (const [what, record] of [
            ["another record's", { ...resent, a: { key: "other" } }],
            ["a taken counter's", { ...resent, s: "1".repeat(32) }],
            ["a refused record's", { c: 1, n: "forge", a: { signal: 0 } }],
          ] as const) {
            const answered = await send(record, [row(other)]);
            if (keyrooted(App.PARENTS, other))
              return this.#fail("refused", `${what} receipt rooted ${other}: ${answered}`);
          }
          // A call beside no root it carries names its keyring to no effect, filed or not.
          const [filedCall, unfiledCall] = [
            await send(resent, [{ root: account.root }]),
            await send(resent, [{ root: "c".repeat(64) }]),
          ];
          if (filedCall !== unfiledCall)
            this.#fail(
              "refused",
              `a resend's call naming filed keyring ${account.root} answered ${filedCall}, one naming none ${unfiledCall}`,
            );
          // A keyed root rides only with the record that inserted its row, first sent or resent;
          // a root no push carries, of a row no root names, is refused as an alias is.
          const taken = await send(resent, [row(plain)]);
          if (keyrooted(App.PARENTS, plain))
            this.#fail(
              "refused",
              `a resend whose record did not insert self-named row ${plain} rooted it: ${taken}`,
            );
          const parented = (low: number, table: string = App.PARENTS): string =>
            Replay.#minted(table, "e2".repeat(16), low);
          const stray = parented(5);
          const straying = { c: 2, n: "parent", a: { key: "stray" }, i: stray };
          await send(straying);
          const strayed = await send(straying, [row(plain)]);
          if (keyrooted(App.PARENTS, plain))
            this.#fail(
              "refused",
              `a record inserting ${stray} rooted ${plain}, which it did not insert: ${strayed}`,
            );
          const direct = await append(row(plain), anchor);
          if (direct.root !== undefined || direct.data !== aliased.data)
            this.#fail(
              "refused",
              `a root of unrooted keyed row ${plain} no push carries answered ${direct.root ?? direct.data}, an alias ${aliased.data}`,
            );
          const born = parented(6);
          const bearing = await send({ c: 3, n: "parent", a: { key: "born" }, i: born }, [
            row(born),
          ]);
          if (!keyrooted(App.PARENTS, born))
            this.#fail("refused", `a record inserting ${born} did not root it: ${bearing}`);
          // docs/spec/sync/keys.yaml, Borne, Paged: a resend carries its root's own call alone; one
          // carrying the root's `Add`s or its `Key` beside it roots nothing, and the root's pages
          // and `Key` land after it as the device's own calls.
          const crowded = parented(7);
          const crowding = { c: 4, n: "parent", a: { key: "crowded" }, i: crowded };
          await send(crowding);
          const members = [
            key,
            ...Array.from({ length: 1023 }, (_, at) =>
              new Uint8Array(32)
                .fill(0xa5)
                .fill(at >> 8, 0, 1)
                .fill(at & 0xff, 1, 2),
            ),
          ];
          const generation = new Uint8Array(16).fill(0x4b);
          const chained: ArrayBuffer[] = [];
          let prev: Uint8Array = new Uint8Array(32);
          for (const op of [
            {
              op: "root",
              name: { kind: "row", table: App.PARENTS, row: crowded, keyed: true },
              member,
            },
            ...members.slice(1).map((each): Op => ({
              op: "add",
              member: { kind: "account", key: each },
              via: [],
            })),
            {
              op: "key",
              id: generation,
              recipient: { suite: 2, key: new Uint8Array(1216) },
              members: new Uint8Array(32),
            },
          ] satisfies Op[]) {
            const bytes = await sign(op, anchor, prev);
            chained.push(bytes);
            prev = Hex.decode(Keyrings.entry(bytes).digest) ?? prev;
          }
          const wrapped = new Bytes();
          writeWrap(wrapped, { suite: 2, enc: new Uint8Array(32), sealed: new Uint8Array(48) });
          const sealed = wrapped.finish().slice().buffer;
          const keyEntry = chained.pop();
          const [rootEntry] = chained;
          if (keyEntry === undefined || rootEntry === undefined)
            return this.#fail("threw", "no paged root");
          const wraps = members.map((each) => ({
            key: Hex.encode(generation),
            kind: "account" as const,
            member: Hex.encode(each),
            recipient: new Uint8Array(32).buffer,
            bytes: sealed,
            filed: true as const,
          }));
          const stage = { key: Hex.encode(generation), device: Hex.encode(signer), entries: [] };
          const root = Keyrings.entry(rootEntry).digest;
          const besides = await send(crowding, [
            { entries: chained },
            { root, entries: [keyEntry], wraps, stage },
          ]);
          if (keyrooted(App.PARENTS, crowded))
            this.#fail(
              "refused",
              `a resend carrying the root of ${crowded} beside its \`Add\`s and its \`Key\` rooted it: ${besides}`,
            );
          const alone = await send(crowding, [{ entries: [rootEntry] }]);
          // crates/kernel/src/sealer/keys/owed.rs, `cut` and `paged`: the device's page sizes.
          const adds = chained.slice(1);
          const keyed = wraps.length - Math.min(wraps.length, ROWS.key - 1);
          const calls: Record<string, unknown>[] = [];
          for (let at = 0; at < adds.length; at += ROWS.add)
            calls.push({ root, entries: adds.slice(at, at + ROWS.add), wraps: [], senders: [] });
          for (let at = 0; at < keyed; at += ROWS.wrap)
            calls.push({
              root,
              entries: [],
              wraps: wraps.slice(at, Math.min(keyed, at + ROWS.wrap)),
              senders: [],
              stage,
            });
          calls.push({ root, entries: [keyEntry], wraps: wraps.slice(keyed), senders: [], stage });
          if (calls.length !== 4)
            this.#fail("threw", `the device cuts ${crowded}'s trailing calls into ${calls.length}`);
          const trailed: string[] = [];
          for (const call of calls)
            trailed.push(
              await this.#registry.mutation(App.APPEND, call).then(
                () => "appended",
                (error: unknown) => `threw ${message(error)}`,
              ),
            );
          const filedPaged = this.#store
            .docs("keyrings")
            .find((doc) => doc.table === App.PARENTS && doc.row === crowded);
          if (filedPaged?.length !== 1025 || record(filedPaged.status)?.kind !== "keyed")
            this.#fail(
              "refused",
              `a resend carrying the root of ${crowded} alone, its 1,023 \`Add\`s and its \`Key\` trailing it, filed ${JSON.stringify(filedPaged?.length ?? null)} entries, ${JSON.stringify(filedPaged?.status ?? null)}: ${alone}; ${trailed.join(", ")}`,
            );
          const joined = parented(3, App.SEATS);
          const room = await this.#store.write(
            async (ctx) => await ctx.app.insert(App.ROOMS, { kind: "shared" }),
          );
          const seat = {
            c: 5,
            n: "seat",
            a: { room, user: principal },
            i: joined,
            inserts: [{ room, user: principal }],
          };
          await send(seat);
          // docs/spec/sync/keys.yaml, Borne; docs/spec/mutations/admission.yaml, Claim: a resend of
          // one seed is the record whatever arguments go beside it, and what it roots is judged by
          // the receipt's inserts over the committed rows alone.
          const [shared, elsewhere, secret] = await this.#store.write(async (ctx) => [
            await ctx.app.insert(App.ROOMS, { kind: "shared" }),
            await ctx.app.insert(App.ROOMS, { kind: "shared" }),
            await ctx.app.insert(App.ROOMS, { kind: "private" }),
          ]);
          const resender = { principal, replica: "e3".repeat(16), anchor };
          const seatOf = (c: number, room: string, low: number) => ({
            c,
            n: "seat",
            a: { room, user: principal },
            i: Replay.#minted(App.SEATS, resender.replica, low),
            inserts: [{ room, user: principal }],
          });
          const [opened, closed] = [seatOf(0, shared, 0), seatOf(1, secret, 1)];
          for (const each of [opened, closed]) await send(each, undefined, resender);
          const swapped = { room: elsewhere, user: principal };
          const strange = await send(
            { ...opened, a: swapped, i: Replay.#minted(App.SEATS, resender.replica, 9) },
            [keyless(elsewhere, App.ROOMS)],
            resender,
          );
          if (keyrooted(App.ROOMS, elsewhere))
            return this.#fail(
              "refused",
              `a resend whose arguments seat its caller in ${elsewhere}, which its receipt's run did not, rooted it: ${strange}`,
            );
          const unkeyed = await send(
            { ...closed, a: swapped },
            [keyless(secret, App.ROOMS)],
            resender,
          );
          if (keyrooted(App.ROOMS, secret))
            return this.#fail(
              "refused",
              `a resend with other arguments rooted ${secret}, whose committed row states it keyed, keyless: ${unkeyed}`,
            );
          const changed = await send(
            { ...opened, a: swapped },
            [keyless(shared, App.ROOMS)],
            resender,
          );
          if (!keyrooted(App.ROOMS, shared))
            this.#fail(
              "refused",
              `a resend with other arguments did not root ${shared}, which its receipt's run seated its caller in: ${changed}`,
            );
          const forged = await send({ ...resent, i: joined, replayed: true }, [
            keyless(room, App.ROOMS),
          ]);
          if (keyrooted(App.ROOMS, room))
            return this.#fail(
              "refused",
              `a resend claiming membership ${joined}, which another record inserted, rooted ${room}: ${forged}`,
            );
          const reseated = await send(seat, [keyless(room, App.ROOMS)]);
          if (!keyrooted(App.ROOMS, room))
            this.#fail(
              "refused",
              `a resend of the record that seated its caller in ${room} did not root it: ${reseated}`,
            );
          // A keyed root of a row the record did not insert rides with the record that inserted
          // the caller's membership of it, as a keyless one does.
          const kept = await this.#store.write(
            async (ctx) => await ctx.app.insert(App.ROOMS, { kind: "private" }),
          );
          const membership = parented(4, App.SEATS);
          const keptSeat = await send(
            {
              c: 6,
              n: "seat",
              a: { room: kept, user: principal },
              i: membership,
              inserts: [{ room: kept, user: principal }],
            },
            [row(kept, App.ROOMS)],
          );
          if (!keyrooted(App.ROOMS, kept))
            this.#fail(
              "refused",
              `a record seating its caller in keyed ${kept} did not root it: ${keptSeat}`,
            );
          // docs/spec/storage/ids.md, Behind: a minted id no replay inserted names no row, one
          // spelled with the very bytes of a row's hosted id too, so no write takes it for that
          // row's lineage and no root names the row by it.
          const number = TableNumber.decode(kept);
          const bytes = Array.from({ length: 4096 }, (_, low) => {
            const bits = new Uint8Array(16);
            new DataView(bits.buffer).setUint32(12, low);
            return bits;
          }).find((bits) => number !== undefined && TableNumber.encode(number, bits) === kept);
          if (bytes === undefined) return this.#fail("threw", `no bytes spell ${kept}`);
          const copied = Minted.text(App.ROOMS, bytes);
          const copying = (c: number, low: number) => ({
            c,
            n: "seat",
            a: { room: copied, user: principal },
            i: parented(low, App.SEATS),
            inserts: [{ room: copied, user: principal }],
          });
          const copyAnswer = await send(copying(7, 5));
          const copy = this.#store
            .docs(this.#store.rooted(App.SEATS))
            .find((doc) => record(doc.embedded)?.lineage === parented(5, App.SEATS));
          const rootAnswer = await send(copying(8, 6), [row(copied, App.ROOMS)]);
          const second = keyrooted(App.ROOMS, copied);
          if (copy === undefined || copy.room === kept || second)
            this.#fail(
              "refused",
              `minted ${copied}, which no replay inserted, seated its caller as ${JSON.stringify(copy ?? null)} (${copyAnswer}) and ${second ? "rooted" : "did not root"} a second keyring, room ${kept} being another row: ${rootAnswer}`,
            );
          // docs/spec/fields/sealed.yaml, Rooted
          const memos = await this.#store.write(async (ctx) => {
            const ids: string[] = [];
            for (let at = 0; at < HOSTED; at += 1) {
              const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
              ids.push(await ctx.app.insert(App.TALLIES, { room, n: 0 }));
              await ctx.db.insert("keyrings", {
                root: `memo-${at}`,
                table: App.ROOMS,
                row: room,
                head: `memo-${at}`,
                length: 1,
                generations: 0,
                removals: 0,
                status: { kind: "keyless" },
              });
            }
            return ids;
          });
          const pushed = async (c: number, tallies: string[]) => {
            this.#registry.costs();
            const answered = await send({ c, n: "memoed", a: { tallies } });
            const ops = this.#registry.costs();
            return {
              answered,
              rooted: ops.flatMap(({ crossed }) => crossed).filter((name) => name === "rows:rooted")
                .length,
              contracts: ops.reduce((sum, op) => sum + (op.tabled.read["contracts"] ?? 0), 0),
            };
          };
          const bare = await pushed(8, []);
          const memoed = await pushed(9, memos);
          if (memoed.rooted > 1 || memoed.contracts > bare.contracts)
            this.#fail(
              "crossed",
              `a replay writing plain in ${memos.length} uncarried keyless rooms crossed rows:rooted ${memoed.rooted} times and read the contract ${memoed.contracts} times, its push alone ${bare.contracts}: ${memoed.answered}`,
            );
          await this.#store.write(async (ctx) => {
            for (const doc of this.#store.docs("keyrings"))
              if (typeof doc.root === "string" && doc.root.startsWith("memo-"))
                await ctx.db.delete("keyrings", doc._id);
          });
          // docs/spec/runtime/limits/transactions.yaml, Replay: the record's run holds back each
          // root it carries, so at every room it applies rooted or settles refused, never losing
          // its transaction to the roots' appends after it, each reading its account log's entry
          // at an anchor older than the log (docs/spec/sync/keys.yaml, Anchored).
          const advanced = await this.#registry
            .mutation(App.APPEND, {
              root: account.root,
              entries: [
                await sign(
                  {
                    op: "add",
                    member: { kind: "device", key: new Uint8Array(32).fill(9) },
                    via: [],
                  },
                  undefined,
                  key,
                ),
              ],
              wraps: [],
              senders: [],
            })
            .then(
              () => "appended",
              (error: unknown) => `threw ${message(error)}`,
            );
          const logged = this.#store.docs("keyrings").find((doc) => doc.root === account.root);
          if (logged?.length !== 2)
            return this.#fail(
              "threw",
              `alice's account log holds ${JSON.stringify(logged?.length ?? null)} entries after an \`Add\`: ${advanced}`,
            );
          const roots = 4;
          const widest = 2 * LIMITS.callIndexRanges + 32 + 2 * roots * OWN.root;
          for (let room = widest; room >= 0; room -= 1) {
            const spent = Array.from({ length: roots }, (_, at) =>
              parented(16 + roots * (widest - room) + at),
            );
            const answered = await send(
              {
                c: 10 + widest - room,
                k: 10 + roots * (widest - room),
                n: "parent",
                a: { key: `held-${room}`, room, count: roots },
                i: spent.join(","),
              },
              spent.map((each) => row(each)),
            );
            if (answered.startsWith("threw") || this.#store.lost !== undefined) {
              this.#fail(
                "refused",
                `a record carrying the roots of ${roots} rows at room ${room} lost its transaction: ${(this.#store.lost ?? answered).slice(0, 300)}`,
              );
              break;
            }
            const filed = spent.filter((each) =>
              this.#store
                .docs(this.#store.scoped(App.PARENTS))
                .some((doc) => record(doc.embedded)?.lineage === each),
            );
            const keyed = spent.filter((each) => keyrooted(App.PARENTS, each));
            if (filed.length !== keyed.length || (filed.length !== 0 && filed.length !== roots))
              this.#fail(
                "refused",
                `a record carrying the roots of ${roots} rows at room ${room} filed ${filed.length} and rooted ${keyed.length}: ${answered}`,
              );
            if (room === widest && filed.length !== roots)
              this.#fail(
                "refused",
                `a record carrying ${roots} roots at the widest room refused: ${answered}`,
              );
          }
          const rooted = {
            root: this.#store
              .docs("keyrings")
              .find((doc) => doc.table === App.PARENTS && doc.row === born)?.root,
          };
          const bornHosted = this.#store
            .docs(this.#store.scoped(App.PARENTS))
            .find((doc) => record(doc.embedded)?.lineage === born)?._id;
          if (typeof rooted.root !== "string" || typeof bornHosted !== "string")
            return this.#fail("threw", `no keyring or row of ${born}`);
          const staged = this.#store.docs("keyrings").find((doc) => doc.root === rooted.root);
          if (staged === undefined) return this.#fail("threw", `no head of ${rooted.root}`);
          await this.#store.write(
            async (ctx) =>
              await ctx.db.patch("keyrings", staged._id, { status: { kind: "keyless" } }),
          );
          const looked = Registry.value(
            await this.#registry.query("embedded:pull", {
              request: { kind: "lookup", rows: [{ table: App.PARENTS, rowId: bornHosted }] },
            }),
          );
          const [seated] = valueItems(valueField(looked, "looked"));
          if (seated !== born)
            this.#fail(
              "refused",
              `a lookup of row ${bornHosted}, whose keyring seats its caller under ${born}, answered ${JSON.stringify(seated ?? null)}`,
            );
          // A root stating it succeeds a root of its row, the newest, an older one, or one of
          // another row, tells a caller its row's keyring seats nothing of which.
          const stale = "b".repeat(64);
          await this.#store.write(
            async (ctx) =>
              await ctx.db.insert("keyrings", {
                root: stale,
                table: App.PARENTS,
                row: born,
                members: 1,
                head: stale,
                length: 1,
                generations: 0,
                removals: 0,
                status: { kind: "reaped" },
              }),
          );
          const bob = "oracle|bob";
          this.#registry.identity = { tokenIdentifier: bob, subject: "bob", issuer: "oracle" };
          const bobs = await append({
            op: "root",
            name: { kind: "account", user: bob },
            member: { kind: "device", key: signer },
          });
          const own = bobs.root === undefined ? undefined : Hex.decode(bobs.root);
          if (own === undefined) return this.#fail("refused", `bob's account root ${bobs.data}`);
          const theirs = {
            member: { kind: "account" as const, key: own },
            anchor: { length: 1, tip: own },
          };
          const unseated = await append(
            {
              op: "root",
              name: { kind: "row", table: App.PARENTS, row: hosted, keyed: true },
              member: theirs.member,
            },
            theirs.anchor,
          );
          const others = this.#store
            .docs("keyrings")
            .flatMap((doc) =>
              doc.row === plain && typeof doc.root === "string" ? [doc.root] : [],
            );
          for (const succeeded of [rooted.root, stale, ...others]) {
            const at = Hex.decode(succeeded) ?? new Uint8Array(32);
            const answered = await append(
              [
                {
                  op: "root",
                  name: { kind: "row", table: App.PARENTS, row: born, keyed: true },
                  member: theirs.member,
                },
                { op: "succeeds", root: at, length: 1, tip: at, successions: 1, generations: 0 },
              ],
              theirs.anchor,
            );
            if (answered.root !== undefined || answered.data !== unseated.data)
              this.#fail(
                "refused",
                `a non-member's root of ${born} succeeding ${succeeded} answered ${answered.root ?? answered.data}, an unauthorized root ${unseated.data}`,
              );
          }
          this.#registry.identity = {
            tokenIdentifier: principal,
            subject: "alice",
            issuer: "oracle",
          };
          // docs/spec/fields/sealed.yaml, Looked: Bob, shown a room the device made before them,
          // counts to the next two, the first rooted keyless.
          const hers = { principal, replica: "a5".repeat(16), anchor };
          const denned = (low: number): string => Replay.#minted(App.ROOMS, hers.replica, low);
          const [vault, unrooted, unused] = [denned(0), denned(1), denned(2)];
          const inserts = [{ kind: "shared" }];
          const dens = [
            await send({ c: 0, n: "den", a: {}, i: vault, inserts }, undefined, hers),
            await send({ c: 1, n: "den", a: {}, i: unrooted, inserts }, undefined, hers),
          ];
          await this.#store.write(
            async (ctx) =>
              await ctx.db.insert("keyrings", {
                root: "7".repeat(64),
                table: App.ROOMS,
                row: vault,
                head: "7".repeat(64),
                length: 1,
                generations: 0,
                removals: 0,
                status: { kind: "keyless" },
              }),
          );
          this.#registry.identity = { tokenIdentifier: bob, subject: "bob", issuer: "oracle" };
          // Each of his calls goes under a writer of its own, so none answers for one before it.
          let writers = 0xb0;
          const his = () => ({
            principal: bob,
            replica: (writers++).toString(16).repeat(16),
            anchor: theirs.anchor,
          });
          const addressed = async (named: string) =>
            (
              await send({ c: 0, n: "addressed", a: { room: named, memo: 5 } }, undefined, his())
            ).replaceAll(named, "ROOM");
          const seating = async (named: string) => {
            const by = his();
            const answered = await send(
              {
                c: 0,
                n: "seat",
                a: { room: named, user: bob },
                i: Replay.#minted(App.SEATS, by.replica, 0),
                inserts: [{ room: named, user: bob }],
              },
              [keyless(named, App.ROOMS, theirs.member)],
              by,
            );
            return `${keyrooted(App.ROOMS, named) ? "rooted" : "unrooted"}: ${answered.replaceAll(named, "ROOM")}`;
          };
          this.#alike(
            "guessed sealed argument",
            `bob's sealed argument, no string, naming keyless room ${vault} (${dens.join("; ")})`,
            [await addressed(vault), await addressed(unused)],
          );
          this.#alike(
            "guessed borne root",
            `bob's record seating him in room ${unrooted} and carrying its keyless root`,
            [await seating(unrooted), await seating(unused)],
          );
          await this.#store.write(async (ctx) => {
            for (const doc of this.#store.docs("keyrings"))
              if (doc.row === vault || doc.row === unrooted)
                await ctx.db.delete("keyrings", doc._id);
          });
          this.#registry.identity = {
            tokenIdentifier: principal,
            subject: "alice",
            issuer: "oracle",
          };
          const moved = Minted.text(App.PARENTS, new Uint8Array(16).fill(8));
          const named = "k57moved0000000000000000000000000";
          const entry = await sign(
            {
              op: "root",
              name: { kind: "row", table: App.PARENTS, row: moved, keyed: false },
              member,
            },
            anchor,
          );
          await this.#store.write(async (ctx) => {
            const keyring = await ctx.db.insert("keyrings", {
              root: "9".repeat(64),
              table: App.PARENTS,
              row: named,
              members: 1,
              head: "9".repeat(64),
              length: 1,
              generations: 0,
              removals: 0,
              status: { kind: "keyless" },
            });
            await ctx.db.insert("entries", {
              keyring,
              at: 0,
              bytes: entry,
              generations: 0,
              removals: 0,
            });
            await ctx.db.insert("keyrings", {
              root: "a".repeat(64),
              table: App.PARENTS,
              row: named,
              members: 0,
              head: "a".repeat(64),
              length: 1,
              generations: 0,
              removals: 0,
              status: { kind: "reaped" },
            });
            const stamp = await ctx.db.query("contracts").first();
            if (stamp !== null) await ctx.db.patch(stamp._id, { wire: "another contract" });
          });
          const served = await this.#registry
            .query("keyrings:find", { principal, name: { table: App.PARENTS, row: moved } })
            .then(
              (found) => JSON.stringify(found),
              () => undefined,
            );
          if (served !== undefined)
            this.#fail(
              "refused",
              `a keyring another contract filed was served ${served} before a reset filed it again`,
            );
          await this.#registry.mutation(App.PUSH, reset);
          const { failed } = await this.#registry.drain(JOBS);
          if (failed.length > 0)
            this.#fail("threw", `the reset's slices failed: ${failed.join("; ")}`);
          const filed = this.#store.docs("keyrings").find((doc) => doc.root === "9".repeat(64));
          if (filed?.row !== moved || filed.hosted !== named)
            this.#fail(
              "refused",
              `the reset left the moved head under ${String(filed?.row)}, hosted ${String(filed?.hosted)}`,
            );
          // docs/spec/sync/reset.md, Current: an append is the first write an emptied store
          // takes, whether another contract's stamp or none is left on it.
          for (const left of ["another contract's stamp", "no stamp"]) {
            // The keyrings go as the reaper takes them, every row it drops by keyring with them.
            await this.#store.write(async (ctx) => {
              for (const table of [...CLEARED, "keyrings", ...REAPED])
                for (const doc of await ctx.db.query(table).collect())
                  await ctx.db.delete(table, doc._id);
              const stamp = await ctx.db.query("contracts").first();
              if (stamp === null) return;
              if (left === "no stamp") await ctx.db.delete("contracts", stamp._id);
              else await ctx.db.patch("contracts", stamp._id, { wire: "another contract" });
            });
            const first = await append({
              op: "root",
              name: { kind: "account", user: principal },
              member: { kind: "device", key: signer },
            });
            const found = await this.#registry
              .query("keyrings:find", { principal, user: principal })
              .then(
                (roots) => JSON.stringify(roots),
                (error: unknown) =>
                  JSON.stringify(error instanceof ConvexError ? error.data : String(error)),
              );
            const [stamp] = this.#store.docs("contracts");
            if (
              first.root === undefined ||
              !found.includes(first.root) ||
              stamp?.wire !== CURRENT_WIRE_CONTRACT_ID
            )
              this.#fail(
                "refused",
                `an emptied store holding ${left} answered its first append ${first.root ?? first.data}, then found ${found}, stamped ${JSON.stringify(stamp?.wire ?? null)}`,
              );
          }
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/storage/outbox.md, Twice: the refusal a forward was answered, or none. */
  static #refusal(
    this: void,
    answer: Value,
  ): { readonly message: unknown; readonly data: unknown } | undefined {
    const refused = record(record(answer)?.refused);
    return refused === undefined ? undefined : { message: refused.message, data: refused.data };
  }

  /** docs/spec/storage/outbox.md, Twice: a forwarded `heavy` whose writes leave {@link ROOM} of
   * `bytesWritten`, answering a value whose kept parts fit it, answered with its receipt kept, and
   * one whose parts pass it, refused `EMBEDDED_INADMISSIBLE` `limitExceeded` with no row written,
   * though its writes alone fit, its refusal filed where it was answered and thrown where not. */
  async kept(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          for (const [key, value, fits] of [
            ["under", ROOM - MARGIN, true],
            ["over", ROOM + MARGIN, false],
          ] as const) {
            const request = {
              kind: "forward",
              epoch: this.#epoch ?? null,
              replicaId: REPLICA,
              mutationId: key,
              partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
              contract: CURRENT_WIRE_CONTRACT_ID,
              crossed: false,
              functionName: "notes:heavy",
              args: { key, room: ROOM, value },
            };
            const answered = await this.#registry.mutation(App.PUSH, { request }).then(
              (answer) => ({ answer: Registry.value(answer) }),
              (error: unknown) => ({ error: error instanceof ConvexError ? error.data : error }),
            );
            const told = Replay.#refusal("answer" in answered ? answered.answer : null);
            const rows = this.#store
              .docs(this.#store.scoped(App.PARENTS))
              .filter((doc) => doc.key === key).length;
            const receipts = this.#store
              .docs("receipts")
              .filter((doc) => doc.forwarded === key).length;
            const text = JSON.stringify(answered, int64s).slice(0, 300);
            if (fits) {
              const answer = "answer" in answered ? answered.answer : null;
              if (valueText(valueField(answer, "value")).length !== value || receipts === 0)
                this.#fail("refused", `heavy ${key} answered ${text}, ${receipts} receipts kept`);
            } else {
              const data = record("error" in answered ? answered.error : told?.data);
              if (data?.code !== "EMBEDDED_INADMISSIBLE" || data.refusal !== "limitExceeded")
                this.#fail("refused", `heavy ${key} answered ${text}, not limitExceeded`);
              if (rows > 0 || receipts !== (told === undefined ? 0 : 1))
                this.#fail(
                  "refused",
                  `heavy ${key} refused, ${rows} rows and ${receipts} receipts written`,
                );
            }
          }
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Prepared: a pushed `heavy` whose plain inserts write
   * {@link STEPPED} bytes, more than half the step's return limit and within `bytesWritten`,
   * applied with every row written, as plain Convex's run of it is. */
  async stepped(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const key = this.#key();
          const room = LIMITS.bytesWritten - STEPPED;
          this.#counter += 1;
          const ids = Array.from({ length: STEPPED_ROWS }, (_, at) =>
            Replay.#minted(App.PARENTS, REPLICA, this.#counter, at),
          );
          await this.#push([
            {
              ...this.#sent(
                "heavy",
                { key, room, value: 0 },
                this.#counter,
                key,
                false,
                [],
                ids.join(","),
                () => {},
              ),
              minted: ids.length,
            },
          ]);
          const plain = `${key}-plain`;
          await this.#registry.mutation("notes:heavy", { key: plain, room, value: 0 });
          const pins = (of: string): number[] =>
            this.#store
              .docs(this.#store.scoped(App.PARENTS))
              .filter((doc) => doc.key === of)
              .map((doc) => valueText(Registry.value(doc.pin ?? null)).length);
          const [pushed, control] = [pins(key), pins(plain)];
          const bytes = (each: number[]) => each.reduce((sum, pin) => sum + pin, 0);
          if (pushed.length !== control.length || Math.abs(bytes(pushed) - bytes(control)) > MARGIN)
            this.#fail(
              "refused",
              `heavy ${key} wrote ${pushed.length} rows of ${bytes(pushed)} bytes, plain Convex's run ${control.length} of ${bytes(control)}`,
            );
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/fields/lineage.yaml, Filed: a record's claimed inserts read one `mints` range a
   * run of consecutive counters under one table and prefix (`lean/Embedded/Mints.lean`,
   * `runs_exact`; `lean/Embedded/Insert.lean`, `one_candidate`), and none past its writer's mark
   * (docs/spec/mutations/admission.yaml, Marked), so a writer's first record of 20 inserts at
   * consecutive counters reads one, its next of 20 a counter apart reads none, and one claiming a
   * filed id at the end of its run is refused. */
  /** docs/spec/fields/lineage.yaml, Filed: a record of 33 inserts at consecutive counters files two
   * blocks, of 32 ids and of one, and a later record naming the id at either edge of the split, or
   * the first block's first, writes the row its insert took (`lean/Embedded/Insert.lean`, `blocks_file`). */
  async #edges(): Promise<void> {
    const key = this.#key();
    this.#counter += 1;
    const clock = 5 * MINTING * MINTING;
    const ids = Array.from({ length: 33 }, (_, at) =>
      Replay.#minted(App.TABLE, REPLICA, clock + at),
    );
    await this.#push([
      {
        ...this.#sent(
          "fill",
          { key, count: 33 },
          this.#counter,
          key,
          false,
          [],
          ids.join(","),
          () => {},
        ),
        clock,
        minted: 33,
      },
    ]);
    const blocks = this.#store.tabled.written["mints"] ?? 0;
    if (blocks !== 2)
      this.#fail("touched", `a record of 33 inserts wrote ${blocks} mints blocks, not 2`);
    for (const at of [0, 31, 32]) {
      this.#counter += 1;
      await this.#push([
        {
          ...this.#sent(
            "label",
            { id: ids[at] ?? "", label: `edge${at}` },
            this.#counter,
            this.#key(),
            false,
            [],
            undefined,
            () => {},
          ),
          clock: clock + ids.length,
        },
      ]);
    }
    const rows = this.#store
      .docs(this.#store.scoped(App.TABLE))
      .filter((each) => each.key === key)
      .sort((a, b) => Number(a._creationTime) - Number(b._creationTime));
    const labels = rows.map((each) => each.label ?? "");
    if (
      labels[0] !== "edge0" ||
      labels[31] !== "edge31" ||
      labels[32] !== "edge32" ||
      labels.filter(Boolean).length !== 3
    )
      this.#fail(
        "touched",
        `the ids at the edges of a 33-insert split labelled ${JSON.stringify(labels)}`,
      );
  }

  async minting(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          for (const [apart, read, expected] of [
            [1, 1, 1],
            [2, 0, MINTING],
          ] as const) {
            const key = this.#key();
            this.#counter += 1;
            const clock = apart * MINTING * MINTING;
            const ids = Array.from({ length: MINTING }, (_, at) =>
              Replay.#minted(App.TABLE, REPLICA, clock + at * apart),
            );
            await this.#push([
              {
                ...this.#sent(
                  "fill",
                  { key, count: MINTING },
                  this.#counter,
                  key,
                  false,
                  [],
                  ids.join(","),
                  () => {},
                ),
                clock,
                minted: (MINTING - 1) * apart + 1,
              },
            ]);
            const ranges = this.#store.tabled.ranged["mints"] ?? 0;
            const blocks = this.#store.tabled.written["mints"] ?? 0;
            if (ranges !== read || blocks !== expected)
              this.#fail(
                "touched",
                `a record of ${MINTING} inserts ${apart} counter(s) apart read ${ranges} mints ranges and wrote ${blocks} blocks, not ${read} and ${expected}`,
              );
          }
          await this.#edges();
          this.#counter += 1;
          const key = this.#key();
          const clock = 3 * MINTING * MINTING;
          const ids = [MINTING * MINTING - 1, MINTING * MINTING].map((low) =>
            Replay.#minted(App.TABLE, REPLICA, low),
          );
          const refused = await this.#push([
            {
              ...this.#sent(
                "fill",
                { key, count: ids.length },
                this.#counter,
                key,
                false,
                [],
                ids.join(","),
                () => {},
              ),
              clock,
              minted: ids.length,
            },
          ]).then(
            () => undefined,
            (error: unknown) =>
              error instanceof ConvexError ? record(error.data)?.code : String(error),
          );
          if (refused !== "EMBEDDED_INVALID_ARGUMENT")
            this.#fail(
              "refused",
              `a record claiming a filed id at the end of its run answered ${String(refused)}, not EMBEDDED_INVALID_ARGUMENT`,
            );
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/mutations/admission.yaml, Marked: what each skipped read would have found is found.
   * `reads`: the `mints` and `amends` ranges the second insert of a writer reads, its first
   * acknowledged. Then a minted id filed by a writer's first push, by another writer of its root,
   * by one a second move away, or beside a lower counter of another table, claimed again by the
   * writer that minted it, is refused; and the amend of a record a writer's first push logged goes
   * once `acked` covers it, across a reset too. Each red names its case. */
  async marked(): Promise<{ failed: string[]; reads: { mints: number; amends: number } }> {
    return await this.#quiet(async () => {
      const failed: string[] = [];
      let epoch: string | undefined;
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      const pushed = async (
        replicaId: string,
        counter: number,
        sent: {
          readonly name?: string;
          readonly args?: Record<string, Value>;
          readonly ids?: readonly string[];
          readonly root?: string;
          readonly acked?: number;
          readonly moved?: { readonly from: number; readonly succeeds: string };
        },
      ): Promise<string> => {
        const answer = await this.#registry
          .mutation(App.PUSH, {
            request: {
              kind: "push",
              contract: CURRENT_WIRE_CONTRACT_ID,
              replicaId,
              replicaRoot: sent.root ?? replicaId,
              partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
              ...(sent.acked === undefined ? {} : { acked: sent.acked }),
              ...(epoch === undefined ? {} : { epoch }),
              ...sent.moved,
              records: [
                {
                  n: `notes:${sent.name ?? "insert"}`,
                  a: sent.args ?? { key: this.#key() },
                  c: counter,
                  k: counter * MINTING * MINTING,
                  s: "0".repeat(32),
                  t: EPOCH + counter,
                  p: new ArrayBuffer(8),
                  ...(sent.ids === undefined ? {} : { i: sent.ids.join(","), m: MINTING }),
                },
              ],
            },
          })
          .then(
            (value) => valueItems(valueField(Registry.value(value), "answers"))[0] ?? null,
            (error: unknown) => {
              if (!(error instanceof ConvexError)) throw error;
              return { outcome: "rejected", error: error.data } satisfies Value;
            },
          );
        return ["outcome", "code"]
          .map((name) =>
            valueText(
              valueField(name === "code" ? (valueField(answer, "error") ?? null) : answer, name),
            ),
          )
          .join(" ")
          .trim();
      };
      const applied = async (what: string, answer: Promise<string>): Promise<void> => {
        const said = await answer;
        if (!/^(?:merge|head|none)$/u.test(said)) failed.push(`${what} answered ${said}`);
      };
      const again = async (what: string, replica: string, counter: number, id: string) => {
        const said = await pushed(replica, counter, { ids: [id] });
        if (!said.startsWith("rejected"))
          failed.push(`${what}, claimed again by the writer that minted it, answered ${said}`);
      };
      const hex = (replica: string): string => Hex.encode(Writer.replica(replica).bytes);
      const id = (replica: string, low: number, table: string = App.TABLE): string =>
        Replay.#minted(table, replica, low);
      const [plain, first, left, moved, far, wide, taker] = [
        "a1",
        "a2",
        "a3",
        "a4",
        "a5",
        "a6",
        "a7",
      ].map((each) => each.repeat(16));

      await applied("a first insert", pushed(plain, 0, { ids: [id(plain, 1)] }));
      await applied("a second insert", pushed(plain, 1, { ids: [id(plain, 401)], acked: 0 }));
      const reads = {
        mints: this.#store.tabled.ranged["mints"] ?? 0,
        amends: this.#store.tabled.ranged["amends"] ?? 0,
      };

      await applied("a writer's first push", pushed(first, 0, { ids: [id(first, 7)] }));
      await again("an id a writer's first push filed", first, 1, id(first, 7));

      await applied("a writer's insert", pushed(left, 0, { ids: [id(left, 1)] }));
      await applied(
        "a moved record",
        pushed(moved, 0, {
          root: left,
          ids: [id(left, 9)],
          moved: { from: 0, succeeds: hex(left) },
        }),
      );
      await again("an id a record moved off a writer filed", left, 1, id(left, 9));
      await applied(
        "a record moved twice",
        pushed(far, 0, {
          root: left,
          ids: [id(left, 11)],
          moved: { from: 0, succeeds: hex(moved) },
        }),
      );
      await again("an id a record moved twice filed", left, 2, id(left, 11));

      await applied("a writer's insert", pushed(wide, 0, { ids: [id(wide, 1)] }));
      await applied(
        "a moved record of two tables",
        pushed(taker, 0, {
          root: wide,
          name: "coupled",
          ids: [id(wide, 40), id(wide, 20, App.PARENTS)],
          moved: { from: 0, succeeds: hex(wide) },
        }),
      );
      await again("an id a moved record filed beside a lower one", wide, 1, id(wide, 40));

      const key = this.#key();
      await this.#registry.mutation("notes:insert", { key });
      await this.#registry.drain(JOBS);
      const rowId = this.#row(key)._id;
      for (const [at, reset] of [false, true].entries()) {
        const replica = `b${at + 1}`.repeat(16);
        const writer = hex(replica);
        await applied(
          "a first push of a list",
          pushed(replica, 0, {
            name: "lay",
            args: { id: rowId, field: REFS, value: [{ t: `r${at}` }] },
          }),
        );
        if (!this.#store.docs("fieldLog").some((logged) => logged.writer === writer))
          failed.push("a first push of a list logged no row");
        await this.#store.write(async (ctx) => {
          const amends: Amends = Reflect.construct(Amends, [ctx.db]);
          await amends.file({ writer, counter: 0, kind: "flipped", code: "EMBEDDED_REJECTED" });
        });
        if (reset) {
          await this.#store.write(async (ctx) => {
            const stamp = await ctx.db.query("contracts").first();
            if (stamp !== null)
              await ctx.db.patch("contracts", stamp._id, { wire: "another contract" });
          });
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          await this.#registry.drain(JOBS);
          const [stamp] = this.#store.docs("contracts");
          const begun = valueField(Registry.value(stamp?.status ?? null), "epoch");
          if (typeof begun !== "string") throw new TypeError("a reset began no epoch");
          epoch = begun;
        }
        await applied("a push acknowledging it", pushed(replica, 1, { acked: 0 }));
        const kept = this.#store.docs("amends").filter((amend) => amend.writer === writer).length;
        if (kept > 0)
          failed.push(
            `an amend of a writer's first push${reset ? ", a reset between," : ""} stood once acked covered it`,
          );
      }
      await again("an id filed before a reset", first, 2, id(first, 7));
      return { failed, reads };
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Started, Line: a push of several records whose
   * first, a `spend`, leaves the rest each count of index ranges from {@link ROOMED} to none, and a
   * push whose second drains its own call to each count from {@link EMPTIED} to none: every push
   * answers, files its records in counter order from its first, never its transaction lost
   * ({@link Versions.lost}), refuses `limitExceeded` only a record it started with, and what it left
   * the next files. `filed`: the most and the fewest a first push filed of its {@link WAITING}. */
  async roomed(): Promise<{ failed: string[]; filed: { most: number; fewest: number } }> {
    return await this.#quiet(async () => {
      const failed: string[] = [];
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      let writers = 0;
      const sent = async (
        what: string,
        waiting: readonly { readonly name: string; readonly args: Record<string, Value> }[],
      ): Promise<number> => {
        writers += 1;
        const replicaId = writers.toString(16).padStart(8, "0").repeat(4);
        let next = 0;
        let first: number | undefined;
        while (next < waiting.length) {
          const from = next;
          const said = await this.#registry
            .mutation(App.PUSH, {
              request: {
                kind: "push",
                contract: CURRENT_WIRE_CONTRACT_ID,
                replicaId,
                partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
                ...(from === 0 ? {} : { acked: from - 1 }),
                records: waiting.slice(from).map(({ name, args }, at) => ({
                  n: `notes:${name}`,
                  a: args,
                  c: from + at,
                  k: from + at,
                  s: "0".repeat(32),
                  t: EPOCH + from + at,
                  p: new ArrayBuffer(8),
                })),
              },
            })
            .then(
              (value) => valueItems(valueField(Registry.value(value), "answers")),
              (error: unknown) => (error instanceof Error ? error.message : String(error)),
            );
          if (typeof said === "string") {
            failed.push(
              `${what}: a push of ${waiting.length - from} records failed whole (${this.#store.lost ?? said.slice(0, 160)})`,
            );
            return first ?? 0;
          }
          if (said.length === 0) {
            failed.push(`${what}: a push answered no record`);
            return first ?? 0;
          }
          for (const [at, answer] of said.entries()) {
            const outcome = valueText(valueField(answer, "outcome"));
            const refused = !/^(?:merge|head|none)$/u.test(outcome);
            const { code } = record(valueField(answer, "error")) ?? {};
            const insert = waiting[from + at]?.name === "insert";
            if (refused && (at > 0 || insert || code !== "EMBEDDED_INADMISSIBLE"))
              failed.push(
                `${what}: record ${from + at}, its push's ${at}, answered ${outcome} ${JSON.stringify(valueField(answer, "error") ?? null).slice(0, 200)}`,
              );
          }
          next += said.length;
          first ??= said.length;
        }
        return first ?? 0;
      };
      const insert = () => ({ name: "insert", args: { key: this.#key() } });
      const spend = async (room: number) => {
        const key = this.#key();
        await this.#registry.mutation("notes:insert", { key });
        return { name: "spend", args: { key, room, body: "spent" } };
      };
      let [most, fewest] = [0, WAITING];
      for (let room = ROOMED; room >= 0; room -= 1) {
        const rest = Array.from({ length: WAITING - 1 }, insert);
        const filed = await sent(`a first record leaving ${room} ranges`, [
          await spend(room),
          ...rest,
        ]);
        [most, fewest] = [Math.max(most, filed), Math.min(fewest, filed)];
        const stood = new Set(this.#store.docs(this.#store.scoped("notes")).map(({ key }) => key));
        const gone = rest.flatMap(({ args }, at) => (stood.has(args.key) ? [] : [at + 1]));
        if (gone.length > 0)
          failed.push(
            `a first record leaving ${room} ranges: records ${gone.join(", ")} never landed, ${filed} filed by the first push`,
          );
      }
      for (let room = EMPTIED; room >= 0; room -= 1) {
        await sent(`a lone record leaving its call ${room} ranges`, [await spend(room)]);
        await sent(`a second record leaving its call ${room} ranges`, [
          insert(),
          await spend(room),
        ]);
        const plain = { name: "parent", args: { key: this.#key(), room } };
        await sent(`a second record of a plain table leaving its call ${room} ranges`, [
          await spend(LIMITS.indexRanges / 2),
          plain,
        ]);
      }
      return { failed, filed: { most, fewest } };
    });
  }

  /** docs/spec/sync/push.yaml, Batch, Refused: what one push of 1, 8 and 100 inserts, and of as
   * many edits of one held text, crosses into the component and reads; and {@link UNCHANGING} and {@link SEQUENCES} drawn
   * sequences of `stride` records, each pushed one record a call on one row and whole on its twin,
   * the two rows, what each record answered and the rows each inserted held equal. */
  async passed(): Promise<{
    failed: string[];
    costs: {
      what: string;
      records: number;
      crossings: number;
      runs: number;
      read: number;
      written: number;
      paged: number;
    }[];
    stood: { records: number; read: number }[];
    spreads: { filed: number; crossings: number; heads: number; bytes: number }[];
    shaped: string[];
  }> {
    return await this.#quiet(async () => {
      const failed: string[] = [];
      const shaped = new Set<string>();
      const costs: {
        what: string;
        records: number;
        crossings: number;
        runs: number;
        read: number;
        written: number;
        paged: number;
      }[] = [];
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      await this.#registry.drain(JOBS);
      let writers = 0;
      const replica = (): string => {
        writers += 1;
        return (0xc000_0000 + writers).toString(16).repeat(4);
      };
      const wired = (
        name: string,
        args: Record<string, Value>,
        counter: number,
        held: readonly HeldSent[] = [],
        prepared = false,
      ) => ({
        n: `notes:${name}`,
        a: args,
        c: counter,
        k: counter,
        s: "0".repeat(32),
        t: EPOCH + counter,
        ...(held.length === 0
          ? { p: new ArrayBuffer(8) }
          : { h: Paged.encode(held.map((each) => ({ ...each, rows: Paged.encode(each.rows) }))) }),
        ...(prepared ? { v: true } : {}),
      });
      type Wired = ReturnType<typeof wired>;
      const asking = (
        replicaId: string,
        records: readonly Wired[],
        by: { readonly partition: string } | { readonly acked: number },
        whole: boolean,
      ) => ({
        request: {
          kind: "push",
          contract: CURRENT_WIRE_CONTRACT_ID,
          replicaId,
          ...by,
          held: {
            writer: Hex.encode(Writer.replica(replicaId).bytes),
            members: [],
            whole,
          },
          records,
        },
      });
      const push = async (
        replicaId: string,
        records: readonly Wired[],
        partition: string = EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
        named = records[0]?.c === 0,
      ): Promise<Value[]> => {
        const by = named ? { partition } : { acked: (records[0]?.c ?? 0) - 1 };
        const send = async (whole: boolean): Promise<Value[]> =>
          await this.#registry.mutation(App.PUSH, asking(replicaId, records, by, whole)).then(
            (value) => [...valueItems(valueField(Registry.value(value), "answers"))],
            async (error: unknown) => {
              if (!whole && Push.unread(error)) return await send(true);
              throw error;
            },
          );
        return await send(false);
      };
      const row = async (): Promise<{ key: string; id: string }> => {
        const key = this.#key();
        await this.#registry.mutation("notes:insert", { key });
        const id = String(this.#row(key)._id);
        this.#ids.set(key, id);
        return { key, id };
      };
      const typed = async (
        { key, id }: { key: string; id: string },
        replicaId: string,
        bodies: readonly (string | undefined)[],
        from: number,
      ): Promise<HeldSent[][]> => {
        this.#settled = true;
        const views = new Map<string, Viewed>();
        const out: HeldSent[][] = [];
        for (const [at, body] of bodies.entries()) {
          if (body === undefined) {
            out.push([]);
            continue;
          }
          const viewed = await this.#view(key, "body", new Map(), views, replicaId);
          const held = await this.#held(viewed, "body", body, from + at);
          out.push([{ ...held, rowId: id, argument: "body" }]);
        }
        return out;
      };

      for (const what of ["insert", "held edit"] as const)
        for (const records of PASSED) {
          const replicaId = replica();
          let sent: Wired[] = [];
          let from = 0;
          if (what === "insert") await push(replicaId, [wired("insert", { key: this.#key() }, 0)]);
          else {
            const at = await row();
            const [first = []] = await typed(at, replicaId, ["a"], 0);
            await push(replicaId, [wired("jot", { id: at.id, body: "a" }, 0, first)]);
            await this.#registry.drain(JOBS);
            const bodies = Array.from({ length: records }, (_, each) => "a".repeat(each + 2));
            const held = await typed(at, replicaId, bodies, 1);
            sent = bodies.map((body, each) =>
              wired("jot", { id: at.id, body }, each + 1, held[each] ?? []),
            );
          }
          from = 1;
          if (what === "insert")
            sent = Array.from({ length: records }, (_, each) =>
              wired("insert", { key: this.#key() }, from + each),
            );
          await this.#registry.drain(JOBS);
          const crossed = () => this.#registry.entered.get("fields:push") ?? 0;
          const [before, ran] = [crossed(), this.#registry.stepped.calls];
          const calls = new Map(this.#registry.entered);
          const answers = await push(replicaId, sent);
          for (const [called, count] of this.#registry.entered)
            if (count > (calls.get(called) ?? 0) && this.#registry.shaped.has(called))
              shaped.add(called);
          costs.push({
            what,
            records,
            crossings: crossed() - before,
            runs: this.#registry.stepped.calls - ran,
            read: this.#registry.used?.documentsRead ?? 0,
            written: this.#registry.used?.documentsWritten ?? 0,
            paged: this.#store.tabled.written["receipts"] ?? 0,
          });
          const outcomes = answers.map((answer) => valueText(valueField(answer, "outcome")));
          if (
            outcomes.length !== records ||
            outcomes.some((each) => !/^(?:merge|head|none)$/u.test(each))
          )
            failed.push(
              `a push of ${records} ${what}s answered ${outcomes.slice(0, 4).join(", ")}`,
            );
          await this.#registry.drain(JOBS);
        }

      // Each record edits a text of its own row, a first round having started them all.
      const spread = async (
        records: number,
        record: (
          id: string,
          body: string,
          each: number,
        ) => { name: string; args: Record<string, Value> },
        label?: string,
      ): Promise<{
        read: number;
        filed: number;
        crossings: number;
        heads: number;
        bytes: number;
      }> => {
        const replicaId = replica();
        const rows: { key: string; id: string }[] = [];
        for (let each = 0; each < records; each += 1) rows.push(await row());
        const spent = { read: 0, filed: 0, crossings: 0, heads: 0, bytes: 0 };
        for (const [round, body] of ["a", "ab"].entries()) {
          if (round === 1 && label !== undefined)
            for (const { id } of rows)
              await this.#store.write(async (ctx) => {
                await ctx.db.patch(this.#store.scoped(App.TABLE), id, { label });
              });
          const sent: Wired[] = [];
          for (const [each, at] of rows.entries()) {
            const counter = round * records + each;
            const [held = []] = await typed(at, replicaId, [body], counter);
            const { name, args } =
              round === 0 ? { name: "jot", args: { id: at.id, body } } : record(at.id, body, each);
            sent.push(wired(name, args, counter, held));
          }
          for (let next = 0; next < records;) {
            const crossings = (this.#registry.crossings = new Map());
            const said = await push(replicaId, sent.slice(next)).catch((error: unknown) => {
              failed.push(
                `a push of ${records - next} rows' edits threw ${message(error).slice(0, 200)}`,
              );
              return [];
            });
            this.#registry.crossings = undefined;
            if (said.length === 0) return spent;
            if (round === 1) {
              const crossed = crossings.get("fields:push");
              spent.read += this.#registry.used?.documentsRead ?? 0;
              spent.filed += said.length;
              spent.crossings += crossed?.calls ?? 0;
              spent.heads += this.#store.tabled.ranged["chunkHeads"] ?? 0;
              spent.bytes += crossed?.args ?? 0;
            }
            next += said.length;
          }
          await this.#registry.drain(JOBS);
        }
        return spent;
      };
      const spreads: { filed: number; crossings: number; heads: number; bytes: number }[] = [];
      for (const records of SPREAD)
        spreads.push(await spread(records, (id, body) => ({ name: "jot", args: { id, body } })));
      const stood: { records: number; read: number }[] = [];
      const job = await this.#store.write(
        async (ctx) =>
          await ctx.db.insert("_scheduled_functions", {
            name: "notes:insert",
            args: { key: this.#key() },
            scheduledTime: EPOCH,
            // ast-grep-ignore: no-ing-name-ts
            state: { kind: "pending" },
          }),
      );
      for (const records of STOOD)
        stood.push({
          records,
          ...(await spread(records, (id, body) => ({
            name: "stride",
            args: { id, body, job, steps: ["echo", "insert"] },
          }))),
        });

      // In the first pass a record that writes comes first; in a later one, behind one that ends its pass.
      for (const writing of [[["insert"]], [["call"], ["insert"]]])
        await spread(
          LADEN.rows,
          (id, body, each) => {
            const steps = writing[each];
            const args: Record<string, Value> =
              steps === undefined ? { id, body } : { id, body, job, steps };
            return { name: steps === undefined ? "jot" : "stride", args };
          },
          "l".repeat(LADEN.label),
        );

      // docs/spec/fields/log.yaml, Inserted: a patch of a row the handler inserted past its
      // record's inserts lands, pushed or called.
      const born = await row();
      const args = { id: born.id, job, steps: ["born"] };
      await push(replica(), [wired("stride", args, 0)]);
      await this.#registry.mutation("notes:stride", args);
      const patched = JSON.stringify(
        this.#store
          .docs(this.#store.scoped(App.PARENTS))
          .flatMap(({ key, n }) => (key === born.key ? [n] : [])),
      );
      if (patched !== "[101,101]")
        failed.push(`a row its run inserted and patched holds ${patched}, pushed then called`);

      // docs/spec/principles.yaml, Convex: a patch the schema refuses throws where the handler
      // makes it, so a handler that catches it goes on and one that does not is refused alone.
      const judged = await row();
      const run = (step: string) => ({ id: judged.id, job, steps: [step] });
      try {
        const answers = await push(
          replica(),
          ["trybad", "bad", "badbody", "mark"].map((step, counter) =>
            wired("stride", run(step), counter),
          ),
        );
        await this.#registry.mutation("notes:stride", run("trybad"));
        const { label, n } = this.#row(judged.key);
        const left = JSON.stringify([
          answers.map((answer) => valueField(valueField(answer, "error") ?? null, "code") ?? null),
          label,
          n,
        ]);
        if (left !== '[[null,"EMBEDDED_REJECTED","EMBEDDED_REJECTED",null],"tmt",0]')
          failed.push(`patches the schema refuses left ${left}`);
      } catch (error) {
        failed.push(`a push of a patch the schema refuses threw ${message(error).slice(0, 200)}`);
      }

      // docs/spec/principles.yaml, Convex: so does one a replace, a nested call or a field limit
      // refuses.
      const far = await row();
      const reach = (step: string) => ({ id: far.id, job, steps: [step] });
      try {
        const answers = await push(
          replica(),
          ["fit", "tryfar", "mark"].map((step, counter) => wired("stride", reach(step), counter)),
        );
        await this.#registry.mutation("notes:stride", reach("tryfar"));
        const { label, n } = this.#row(far.key);
        const left = JSON.stringify([
          answers.map((answer) => valueField(valueField(answer, "error") ?? null, "code") ?? null),
          label,
          n,
          this.#store
            .docs(this.#store.scoped(App.TABLE))
            .filter((doc) => doc.key === `${far.key}-fit`).length,
        ]);
        if (left !== '[["EMBEDDED_INADMISSIBLE",null,null],"rbcdeipmrbcdeip",0,0]')
          failed.push(`writes refused past a patch left ${left}`);
      } catch (error) {
        failed.push(`a push of writes refused past a patch threw ${message(error).slice(0, 200)}`);
      }

      // docs/spec/mutations/admission.yaml, Bound, Partitioned: a device's records pushed as another
      // account write nothing, whether the push names the partition or an answer, and land once as
      // their own.
      const [alice, bob] = ["alice", "bob"].map((subject) => ({
        identity: { tokenIdentifier: `oracle|${subject}`, subject, issuer: "oracle" },
        partition: Partition.encode(`oracle|${subject}`),
      }));
      if (alice === undefined || bob === undefined) throw new TypeError("two accounts");
      const everything = (): Map<string, string> =>
        new Map(
          [...this.#store.newest].map(([table]) => [
            table,
            JSON.stringify(this.#store.docs(table), int64s),
          ]),
        );
      const pushedAs = async (
        { steps, typing, prepared, wide, gone }: (typeof FOREIGN)[number],
        records: number,
        other?: { named: boolean },
      ): Promise<{ left: string[]; heard: string[]; landed: string }> => {
        const at = await row();
        const replicaId = replica();
        const [file, job] = await this.#store.write(async (ctx) => [
          await ctx.db.insert("_storage", { sha256: "", size: 0 }),
          await ctx.db.insert("_scheduled_functions", {
            name: "notes:insert",
            args: { key: this.#key() },
            scheduledTime: EPOCH,
            // ast-grep-ignore: no-ing-name-ts
            state: { kind: "pending" },
          }),
        ]);
        this.#registry.identity = alice.identity;
        await push(replicaId, [wired("insert", { key: this.#key() }, 0)], alice.partition);
        await this.#registry.drain(JOBS);
        const bodies = Array.from({ length: records }, (_, each) =>
          typing ? "t".repeat(each + 1) : undefined,
        );
        const held = await typed(at, replicaId, bodies, 1);
        const sent = bodies.map((body, each) => ({
          ...wired(
            "stride",
            { id: at.id, job, file, steps: [...steps], ...(body === undefined ? {} : { body }) },
            each + 1,
            held[each] ?? [],
            prepared && each === 0,
          ),
          ...(steps.includes("schedule") ? { e: 1 } : {}),
          ...(steps.some((step) => step === "keep" || step === "caught")
            ? {
                r: [{ ordinal: 0, frame: [], operation: "create", table: "notes", rowId: at.id }],
              }
            : {}),
        }));
        if (wide === true) {
          const by = { partition: alice.partition };
          const bare = sent.map((each) => ({ ...each, a: { ...each.a, body: "" } }));
          const room = LIMITS.functionArgumentBytes;
          const size = DocumentSize.value([asking(replicaId, bare, by, true)]);
          const body = "w".repeat(Math.floor((room - size) / 3));
          for (const each of sent) each.a = { ...each.a, body };
        }
        if (gone === true) {
          await this.#registry.mutation("notes:spend", { key: at.key, room: LIMITS.indexRanges });
          await this.#registry.drain(JOBS);
        }
        const before = everything();
        const sizes = new Map([...before.keys()].map((table) => [table, this.#store.count(table)]));
        let heard: string[] = [];
        let left: string[] = [];
        if (other !== undefined) {
          this.#registry.identity = bob.identity;
          const answers = await push(replicaId, sent, alice.partition, other.named);
          heard = answers.map((answer) => valueText(valueField(answer, "outcome")));
          left = [...everything()].flatMap(([table, rows]) =>
            rows === (before.get(table) ?? "[]") ? [] : [table],
          );
          this.#registry.identity = alice.identity;
        }
        let next = 0;
        while (next < records) {
          const answers = await push(replicaId, sent.slice(next), alice.partition, false);
          if (answers.length === 0) throw new TypeError("a push answered no record");
          next += answers.length;
        }
        const doc = this.#store
          .docs(this.#store.scoped(App.TABLE))
          .find(({ key }) => key === at.key);
        const landed = JSON.stringify([
          doc?.label ?? "",
          doc?.body,
          [...this.#store.newest.keys()].sort().flatMap((table) => {
            const grew = this.#store.count(table) - (sizes.get(table) ?? 0);
            return grew === 0 ? [] : [[table, grew]];
          }),
        ]);
        await this.#registry.drain(JOBS);
        this.#registry.identity = null;
        return { left, heard, landed };
      };
      for (const foreign of FOREIGN)
        for (const records of [1, 3]) {
          const own = await pushedAs(foreign, records);
          for (const named of [true, false]) {
            const said = `${records} records that ${foreign.typing ? "type and " : ""}${foreign.wide === true ? "fill a third of a push and " : ""}${foreign.gone === true ? "find their row gone and " : ""}${foreign.steps.join(" and ")}${foreign.prepared ? ", prepared first" : ""}, pushed as another account naming ${named ? "its partition" : "an answer"}`;
            try {
              const { left, heard, landed } = await pushedAs(foreign, records, { named });
              if (heard.length === 0 || heard.some((each) => each !== "unbound"))
                failed.push(`${said}, answered ${heard.join(", ")}, not unbound`);
              if (left.length > 0) failed.push(`${said}, wrote ${left.join(", ")}`);
              if (landed !== own.landed)
                failed.push(
                  `${said}, then as their own left ${landed}, where once left ${own.landed}`,
                );
            } catch (error) {
              failed.push(`${said}, threw ${message(error).slice(0, 300)}`);
            } finally {
              this.#registry.identity = null;
            }
          }
        }

      const draws = new Random(this.seed);
      const pick = <T>(from: readonly T[]): T | undefined =>
        from[Math.floor(draws.next() * from.length)];
      for (let sequence = 0; sequence < UNCHANGING.length + SEQUENCES; sequence += 1) {
        const stored = draws.next() < 0.5;
        const holding = draws.next() < 0.5;
        const drawn =
          UNCHANGING[sequence]?.map((steps) => ({ steps: [...steps], typed: false })) ??
          Array.from({ length: 2 + Math.floor(draws.next() * (STRODE - 1)) }, () => ({
            steps: Array.from(
              { length: Math.floor(draws.next() * 4) },
              () => pick(STEPS) ?? "mark",
            ),
            typed: holding && draws.next() < 0.5,
          }));
        const left = async (whole: boolean): Promise<string> => {
          const replicaId = replica();
          const at = await row();
          await this.#store.write(async (ctx) => {
            await ctx.db.patch(this.#store.scoped(App.TABLE), at.id, { note: "" });
          });
          let from = 0;
          let body = "";
          if (stored) {
            body = "seed";
            const [first = []] = await typed(at, replicaId, [body], 0);
            await push(replicaId, [wired("jot", { id: at.id, body }, 0, first)]);
            await this.#registry.drain(JOBS);
            from = 1;
          }
          const bodies = drawn.map((each) => (each.typed ? (body += "y") : undefined));
          const held = await typed(at, replicaId, bodies, from);
          const dropping = drawn.findIndex(({ steps }) => steps.includes("drop"));
          if (dropping >= 0) {
            const viewed = await this.#view(at.key, NOTE, new Map(), new Map(), replicaId);
            const dropped = await this.#held(viewed, NOTE, "", from + dropping, true);
            held[dropping]?.push({ ...dropped, rowId: at.id });
          }
          const job = await this.#store.write(
            async (ctx) =>
              await ctx.db.insert("_scheduled_functions", {
                name: "notes:insert",
                args: { key: this.#key() },
                scheduledTime: EPOCH,
                // ast-grep-ignore: no-ing-name-ts
                state: { kind: "pending" },
              }),
          );
          const records = drawn.map(({ steps }, each) => ({
            args: {
              id: at.id,
              steps,
              job,
              ...(bodies[each] === undefined ? {} : { body: bodies[each] }),
            },
            held: held[each] ?? [],
            owes: steps.includes("owe"),
            kept: steps
              .filter((step) => step === "keep" || step === "caught")
              .map((_, ordinal) => ({
                ordinal,
                frame: [],
                operation: "create",
                table: "notes",
                rowId: at.id,
              })),
          }));
          const answered: Value[] = [];
          let [next, again] = [0, false];
          while (next < records.length) {
            const calls = records
              .slice(next, whole ? records.length : next + 1)
              .map(({ args, held: holds, owes, kept }, each) => ({
                ...wired("stride", args, from + next + each, holds, again && each === 0),
                ...(owes ? { e: 1 } : {}),
                ...(kept.length === 0 ? {} : { r: kept }),
              }));
            const heard = await push(replicaId, calls);
            if (heard.length === 0) throw new TypeError("a push answered no record");
            const last = heard.at(-1);
            const stale = last !== undefined && valueText(valueField(last, "outcome")) === "stale";
            const filed = stale ? heard.slice(0, -1) : heard;
            answered.push(...filed);
            next += filed.length;
            if (whole && !stale && next < records.length)
              failed.push(
                `${said}: one push stopped at record ${next} of ${records.length}, none stale`,
              );
            again = stale;
          }
          const canceled = this.#store
            .docs("_scheduled_functions")
            .some(
              ({ _id, state }) => _id === job && Reflect.get(Object(state), "kind") === "canceled",
            );
          await this.#registry.drain(JOBS);
          const { _creationTime: _, embedded: __, ...doc } = this.#row(at.key);
          const parents = this.#store
            .docs(this.#store.scoped(App.PARENTS))
            .flatMap(({ key, n }) => (key === at.key ? [n ?? null] : []));
          const text = JSON.stringify(
            convexToJson(
              Registry.value({
                doc,
                parents,
                canceled,
                answers: answered.map((answer) => ({
                  outcome: valueField(answer, "outcome") ?? null,
                  code: valueField(valueField(answer, "error") ?? null, "code") ?? null,
                  data: valueField(valueField(answer, "error") ?? null, "data") ?? null,
                  held: valueField(answer, "held") ?? null,
                })),
              }),
            ),
          );
          const items = valueItems(Registry.value(doc.blocks ?? []));
          return items.reduce<string>(
            (said, item, each) => said.replaceAll(valueText(valueField(item, "_id")), `#${each}`),
            text.replaceAll(at.id, "ID").replaceAll(`"${at.key}"`, '"KEY"'),
          );
        };
        const said = `sequence ${sequence} (${stored ? "stored" : "unstarted"}): ${drawn.map((each) => `${each.typed ? "typed " : ""}${each.steps.join(" ")}`).join(" | ")}`;
        try {
          const [alone, together] = [await left(false), await left(true)];
          if (alone !== together)
            failed.push(`${said}: one record a call left ${alone}, one push ${together}`);
        } catch (error) {
          failed.push(`${said}: threw ${message(error).slice(0, 300)}`);
        }
      }
      return { failed, costs, stood, spreads, shaped: [...shaped] };
    });
  }

  /** docs/spec/sync/drift.yaml, Rotated: the `contracts` table replaced as an operator's `convex
   * import --replace` of it does, by a complete export's row, keeps the caps until
   * `contracts:rotate` draws others, and by a row holding no secret rotates them at the next stamp. */
  async imported(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const reset = { request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID } };
          const caps = async (): Promise<string> => {
            await this.#registry.mutation(App.PUSH, reset);
            const answer = Registry.value(await this.#registry.query("rows:page", {}));
            return JSON.stringify(convexToJson(valueField(answer, "caps") ?? null));
          };
          const imported = async (whole: boolean) =>
            await this.#store.write(async (ctx) => {
              const held = await ctx.db.query("contracts").collect();
              for (const each of held) await ctx.db.delete("contracts", each._id);
              const [stamp] = held;
              await ctx.db.insert(
                "contracts",
                whole && stamp !== undefined
                  ? { wire: stamp.wire, status: stamp.status, secret: stamp.secret }
                  : { wire: CURRENT_WIRE_CONTRACT_ID, status: { kind: "unbegun" } },
              );
            });
          const first = await caps();
          await imported(true);
          const kept = await caps();
          if (kept !== first)
            this.#fail("refused", `a complete export's stamp imported rotated the caps`);
          await this.#registry.mutation("contracts:rotate", {});
          const rotated = await caps();
          if (rotated === kept)
            this.#fail("refused", `contracts:rotate after a complete import kept the caps`);
          await imported(false);
          if ((await caps()) === rotated)
            this.#fail("refused", `an imported stamp holding no secret kept the caps`);
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/queries/pagination.yaml, Asked: an open of `listed` whose `paginationOpts` carry an
   * `endCursor` past `numItems` rows, answered every row up to that cursor, as Convex's own run of
   * those arguments answers them. */
  async ended(): Promise<Failure[]> {
    return await this.#judged(async () => {
      for (let at = 0; at < ENDED; at += 1) {
        const key = this.#key();
        this.#counter += 1;
        await this.#push([
          this.#sent("insert", { key }, this.#counter, key, false, [], this.#local(), (rows) => {
            rows.set(key, { ...EMPTY, key });
          }),
        ]);
      }
      await this.#settle();
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const open = async (paginationOpts: Record<string, Value>) =>
        await this.#landed(`${Transport.READS}/notes:listed`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { paginationOpts, fail: false },
        });
      const rows = (answer: Value): number =>
        valueItems(valueField(valueField(answer, "result") ?? null, "page") ?? []).length;
      // docs/spec/sync/pages.yaml, Stand: the device sends back the deployment cursor it names.
      const cursor = (answer: Value): string => {
        const handed = valueText(
          valueField(valueField(answer, "result") ?? null, "continueCursor"),
        );
        const sealed: unknown = record(JSON.parse(handed))?.e;
        return typeof sealed === "string" ? sealed : "";
      };
      const first = await open({ numItems: ENDED - 1, cursor: null });
      const plain = Registry.value(
        await this.#registry.query("notes:listed", {
          paginationOpts: { numItems: ENDED - 1, cursor: null },
          fail: false,
        }),
      );
      const convex = valueItems(
        valueField(
          Registry.value(
            await this.#registry.query("notes:listed", {
              paginationOpts: {
                numItems: 1,
                cursor: null,
                endCursor: valueText(valueField(plain, "continueCursor")),
              },
              fail: false,
            }),
          ),
          "page",
        ),
      ).length;
      const pulled = rows(await open({ numItems: 1, cursor: null, endCursor: cursor(first) }));
      if (rows(first) !== ENDED - 1 || convex !== ENDED - 1 || pulled !== convex)
        this.#red(
          "refused",
          `an open whose endCursor ends ${rows(first)} rows in answered ${pulled} rows where Convex answers ${convex}`,
        );
    });
  }

  /** docs/spec/queries/pagination.yaml, Asked; docs/spec/sync/pages.yaml, Watch: a held page of
   * `listed` whose last row is deleted `moves` times, its open rerun after each delete with the
   * end its journal pins, each rerun ending at that pin. The reads the moves took. */
  async spanned(moves: number): Promise<Failure | number> {
    return await this.#quiet(async () => {
      try {
        let reads = 0;
        await this.#guard(async () => {
          const keys = Array.from({ length: moves + 1 }, () => this.#key());
          for (const key of keys) await this.#registry.mutation("notes:insert", { key });
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const open = async (paginationOpts: Record<string, Value>): Promise<Value> => {
            reads += 1;
            const answer = await this.#landed(`${Transport.READS}/notes:listed`, {
              [Transport.READ]: { kind: "open" },
              [Transport.ARGS]: { paginationOpts, fail: false },
            });
            if (valueField(answer, "refused") !== undefined)
              this.#fail("refused", `the held page answered ${valueText(answer)}`);
            return answer;
          };
          // docs/spec/sync/pages.yaml, Stand: the device sends back the deployment cursor it names.
          const ended = (answer: Value): string => {
            const handed = valueText(
              valueField(valueField(answer, "result") ?? null, "continueCursor"),
            );
            const sealed: unknown = record(JSON.parse(handed || "null"))?.e;
            return typeof sealed === "string" ? sealed : "";
          };
          const pinned = ended(await open({ numItems: keys.length - 1, cursor: null }));
          if (pinned === "") this.#fail("refused", "the held page ended at no cursor");
          for (const key of keys.slice(1).reverse()) {
            await this.#registry.mutation("notes:remove", { key });
            const again = ended(
              await open({ numItems: keys.length - 1, cursor: null, endCursor: pinned }),
            );
            if (again !== pinned)
              this.#fail(
                "refused",
                `the held page rerun after a delete ended at ${again}, not its pin`,
              );
          }
        });
        return reads;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Guarded: a `spend` that deletes its row, a
   * crossing of the component carrying only its collected rows, and one that patches its `body`,
   * each left every room from past a call's load to none, applied or refused
   * `EMBEDDED_INADMISSIBLE` `limitExceeded` with Convex's text and its row untouched, never its
   * transaction lost though the refusal answers typed ({@link Versions.lost}); each applied at the
   * widest room and refused at none; and a nested call of a module its transaction loaded, by its
   * caller, its own, a query beneath it or a first call beside it, first applied at its context
   * alone, the module's load spent before. */
  async spent(): Promise<Failure[]> {
    return await this.#judged(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const listed: unknown = Reflect.get(Object(Replay.listed(SPENT_LOST)), "keys");
      const keys = new Set(
        (Array.isArray(listed) ? listed : []).flatMap((key: unknown) =>
          typeof key === "string" ? [key] : [],
        ),
      );
      const widest = 2 * LIMITS.callIndexRanges + 32;
      let lost = false;
      for (const body of [undefined, "spent"]) {
        const outcomes = new Set<string>();
        for (let room = widest; room >= 0; room -= 1) {
          const key = `spent-${body ?? "drop"}-${room}`;
          await this.#registry.mutation("notes:insert", { key });
          const answered = await this.#registry
            .mutation("notes:spend", { key, room, ...(body === undefined ? {} : { body }) })
            .then(
              () => "applied",
              (error: unknown) => {
                const data = record(error instanceof ConvexError ? error.data : undefined);
                if (
                  data?.code === "EMBEDDED_INADMISSIBLE" &&
                  data.refusal === "limitExceeded" &&
                  data.message === Limit.text("databaseQueries")
                )
                  return "refused";
                return `lost: ${error instanceof Error ? error.message : String(error)}`;
              },
            );
          const row = this.#store.docs(this.#store.scoped("notes")).find((doc) => doc.key === key);
          const untouched = row !== undefined && row.body !== body;
          if (answered.startsWith("lost") || this.#store.lost !== undefined) {
            if (this.#store.lost !== Versions.LOST || !untouched || !keys.has(key))
              this.#fail(
                "refused",
                `spend ${key} lost its transaction (${this.#store.lost ?? answered.slice(0, 200)})`,
              );
            lost = true;
          }
          if (answered === "refused" && !untouched)
            this.#fail("refused", `spend ${key} refused, its row written`);
          if (answered === "applied" && untouched)
            this.#fail("refused", `spend ${key} applied, its row unwritten`);
          if (room === widest && answered !== "applied")
            this.#fail("refused", `spend ${key} answered ${answered} at the widest room`);
          outcomes.add(answered);
        }
        if (!outcomes.has("refused"))
          this.#fail("refused", `spend ${body ?? "drop"} refused at no room`);
      }
      for (const [kind, name, args] of [
        ["mutation", "notes:outer", { target: "parent" }],
        ["mutation", "notes:outer", { target: "same" }],
        ["mutation", "notes:chained", {}],
        ["query", "notes:paired", {}],
      ] as const) {
        const target = "target" in args ? args.target : name;
        let fitted = widest + 1;
        for (let room = widest; room >= 0; room -= 1) {
          const answered = await this.#registry[kind](name, { room, ...args }).then(
            () => "applied",
            (error: unknown) => {
              const data = record(error instanceof ConvexError ? error.data : undefined);
              return data?.code === "EMBEDDED_INADMISSIBLE" && data.refusal === "limitExceeded"
                ? "refused"
                : `lost: ${error instanceof Error ? error.message : String(error)}`;
            },
          );
          if (answered.startsWith("lost") || this.#store.lost !== undefined)
            this.#fail("refused", `fit ${target} at room ${room} ${answered}`);
          if (answered === "applied") {
            if (fitted !== room + 1)
              this.#fail("refused", `fit ${target} applied at room ${room}, refused above it`);
            fitted = room;
          }
        }
        if (fitted !== LIMITS.callIndexRanges)
          this.#fail(
            "refused",
            `fit ${target} first applied at room ${fitted}, not at ${LIMITS.callIndexRanges}, its module's context, the module loaded`,
          );
      }
      for (let room = widest; room >= 0; room -= 1)
        for (const gap of [0, 6]) {
          const answered = await this.#registry.query("notes:crowded", { room, gap }).then(
            (applied) => Registry.value(applied),
            (error: unknown) => `lost: ${error instanceof Error ? error.message : String(error)}`,
          );
          if (typeof answered !== "number" || this.#store.lost !== undefined)
            this.#fail(
              "refused",
              `crowded ${gap} apart at room ${room}: ${JSON.stringify(answered).slice(0, 200)}`,
            );
          const one = LIMITS.callIndexRanges + 1;
          const expect = room >= 2 * one - 1 ? 2 : room >= one ? 1 : 0;
          if (answered !== expect)
            this.#fail(
              "refused",
              `crowded at room ${room} applied ${answered} of two calls started ${gap} microtasks apart, not ${expect}: each holds back its own load from the one room until the metrics show it`,
            );
        }
      {
        const first = LIMITS.callIndexRanges + Loads.SHARED + 1;
        let fitted = widest + 1;
        for (let room = widest; room >= 0; room -= 1) {
          const answered = await this.#registry.mutation("notes:refit", { room }).then(
            () => "applied",
            (error: unknown) => {
              const data = record(error instanceof ConvexError ? error.data : undefined);
              return data?.code === "EMBEDDED_INADMISSIBLE" && data.refusal === "limitExceeded"
                ? "refused"
                : `lost: ${error instanceof Error ? error.message : String(error)}`;
            },
          );
          if (answered.startsWith("lost") || this.#store.lost !== undefined)
            this.#fail("refused", `refit at room ${room} ${answered}`);
          if (answered === "applied") fitted = room;
        }
        if (fitted !== first)
          this.#fail(
            "refused",
            `refit first applied at room ${fitted}, not at ${first}: a query refused before it started loaded nothing`,
          );
      }
      if (keys.size > 0 && !lost)
        this.#red(
          "refused",
          `spend lost no transaction at any room: delete its row ${SPENT_LOST} in bench/oracle/reds/`,
        );
    });
  }

  /** docs/spec/fields/merge.yaml, Turn: two writers rewrite the same stretch of one held text from
   * the same view through `put`, whose handler takes the value as an undeclared argument
   * (`v.any()`), and push beside each other on one snapshot before a settle; the later commit lands
   * after the earlier's logged write, so it is replaced by its handler's whole write and the row
   * holds its value alone, as a plain column's last committed write stands. */
  async rewritten(): Promise<Failure[]> {
    return await this.#judged(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const { key, viewed } = await this.#grown();
      const replicas = [REPLICA, "d2".repeat(16)] as const;
      const records: Sent[] = [];
      for (const [at, replica] of replicas.entries()) {
        const value = `${at === 0 ? "X" : "Y"}${viewed.slice(1)}`;
        const view = await this.#view(key, "body", new Map(), new Map(), replica);
        if (replica === REPLICA) this.#counter += 1;
        const counter = replica === REPLICA ? this.#counter : 0;
        records.push(
          this.#sent(
            "put",
            { id: view.rowId, field: "body", value },
            counter,
            key,
            false,
            [await this.#held(view, "body", value, counter, true)],
            undefined,
            (rows) => {
              const row = rows.get(key);
              if (row !== undefined) rows.set(key, { ...row, body: value });
            },
          ),
        );
      }
      const began = this.#store.now;
      for (const [at, replica] of replicas.entries()) {
        const record = records[at];
        if (record !== undefined) await this.#push([record], replica, began);
      }
      const merged = `YX${viewed.slice(1)}`;
      const listed = Replay.listed(REWRITTEN) !== undefined;
      try {
        await this.#settle();
      } catch (error) {
        if (!(error instanceof Stop && listed && error.failure.check === "lost")) throw error;
        if (!equalValues(this.#rowValue(key, "body"), merged)) throw error;
        // The listed red alone: the target's body as the settle merged it, every other comparison
        // still held.
        const row = this.#model.get(key);
        if (row !== undefined) this.#model.set(key, { ...row, body: merged });
        this.#hold();
        return;
      }
      if (listed)
        this.#red(
          "lost",
          `two undeclared writes of one held text left the later alone: delete its row ${REWRITTEN} in bench/oracle/reds/`,
        );
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Guarded: the bytes a run of `calls` nested
   * calls over two modules hands each of them. */
  async fanned(calls: number): Promise<number> {
    const names = [`${Transport.MODULE}/notes:inner`, `${Transport.MODULE}/other:touch`];
    const bytes = () =>
      names.reduce((sum, name) => sum + (this.#registry.handed.get(name)?.bytes ?? 0), 0);
    const before = bytes();
    await this.#registry.mutation("notes:fan", { calls });
    return (bytes() - before) / calls;
  }

  /** docs/spec/runtime/limits/transactions.yaml, Guarded: the reserve sums a run's guard adds a
   * call, `calls` calls started together. */
  async swarmed(calls: number): Promise<number> {
    const plus = Meter.plus;
    let added = 0;
    Meter.plus = (a, b) => {
      added += 1;
      return plus(a, b);
    };
    try {
      await this.#registry.query("notes:swarm", { calls });
    } finally {
      Meter.plus = plus;
    }
    return added / calls;
  }

  /** docs/spec/sync/pages.yaml, Nested: the bytes a nested query of a plain `null` crosses, its
   * arguments and its answer. */
  async queried(): Promise<number> {
    const crossings = new Map<string, { calls: number; args: number; result: number }>();
    this.#registry.crossings = crossings;
    await this.#registry.mutation("notes:fan", { calls: 10, query: true });
    this.#registry.crossings = undefined;
    const held = crossings.get(`${Transport.MODULE}/notes:still`);
    return held === undefined ? 0 : (held.args + held.result) / held.calls;
  }

  /** docs/spec/sync/pages.yaml, Chunked: an open of `padded` over two rows, whose value sits just
   * within Convex's return limit while its answer does not, lands whole from more than one chunk,
   * each within the limit, as a search's and a nested query's do; a nested page whose own value
   * Convex refuses is refused; a range callback runs once. */
  async overflown(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const keys = [this.#key(), this.#key(), this.#key(), this.#key()];
      for (const key of [...keys, `${keys[0]}z`])
        await this.#registry.mutation("notes:insert", { key });
      const paginationOpts = { numItems: 2, cursor: null };
      const plain = async (pad: number) =>
        Registry.value(await this.#registry.query("notes:padded", { paginationOpts, pad }));
      const bare = DocumentSize.value(await plain(0));
      const pad = Math.floor((LIMITS.functionResultBytes - 32 - bare) / 2);
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const opened = (args: Record<string, Value>, padding = pad) => ({
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { pad: padding, paginationOpts, ...args },
      });
      for (const [name, args] of [
        ["padded", {}],
        ["padded", { search: keys[0] ?? "" }],
        ["wrapped", {}],
      ] as const) {
        const path = `${Transport.READS}/notes:${name}`;
        const chunks = Replay.#chunks(
          Registry.value(await this.#registry.query(path, opened(args))),
        );
        const whole = await this.#landed(path, opened(args));
        const result = valueField(whole, "result") ?? null;
        if (
          typeof chunks !== "number" ||
          chunks < 2 ||
          valueItems(valueField(result, "page")).length !== 2 ||
          valueText(valueField(result, "pageStatus") ?? null) === "SplitRequired"
        )
          this.#red(
            "refused",
            `${name} ${JSON.stringify(args)}'s two rows within the return limit, their answer past it, answered ${JSON.stringify(chunks ?? null)} chunks of ${JSON.stringify(whole, int64s).slice(0, 300)}, not their two rows whole from more than one chunk`,
          );
      }
      const drawnBare = DocumentSize.value(
        Registry.value(
          await this.#registry.query("notes:padded", { paginationOpts, pad: 0, drawn: true }),
        ),
      );
      const drawnPad = Math.floor((LIMITS.functionResultBytes - 32 - drawnBare) / 2);
      const drawnArgs = opened({ drawn: true }, drawnPad);
      const drawnPath = `${Transport.READS}/notes:padded`;
      const drawnChunks = Replay.#chunks(
        Registry.value(await this.#registry.query(drawnPath, drawnArgs)),
      );
      const drawnPage = valueItems(
        valueField(valueField(await this.#landed(drawnPath, drawnArgs), "result") ?? null, "page"),
      );
      if (drawnChunks < 2 || drawnPage.length !== 2)
        this.#red(
          "refused",
          `padded drawing Math.random and crypto answered ${drawnChunks} chunks of ${drawnPage.length} rows, not their two rows whole from more than one chunk of one evaluation`,
        );
      this.#registry.observed = 0;
      const single = Registry.value(
        await this.#registry.query(`${Transport.READS}/notes:count`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: {},
        }),
      );
      if (Replay.#chunks(single) !== 1 || this.#registry.observed !== 0)
        this.#red(
          "refused",
          `count's one-chunk public open, which renders no field, answered ${Replay.#chunks(single)} chunks reading the caller's identity ${this.#registry.observed} times, not one chunk reading it none`,
        );
      const minted = record(
        Replay.#drawn(Registry.value(await this.#registry.query(drawnPath, drawnArgs))),
      );
      const forged = async (
        drawn: unknown,
        args: Record<string, unknown>,
        path = drawnPath,
        chunk = 1,
      ) => await this.#chunk(path, args, drawn, chunk);
      for (const [what, answered] of [
        [
          "a seed its open did not mint",
          await forged({ ...minted, seed: "f".repeat(32) }, drawnArgs),
        ],
        [
          "its open's pair under other arguments",
          await forged(minted, opened({ drawn: true }, drawnPad - 1)),
        ],
      ] as const)
        if (answered !== "EMBEDDED_INVALID_ARGUMENT")
          this.#red(
            "refused",
            `padded's chunk 1 asked with ${what} answered ${answered}, not EMBEDDED_INVALID_ARGUMENT`,
          );
      await this.#registry.mutation("notes:parent", { key: this.#key() });
      const unrelated = await forged(minted, drawnArgs);
      if (unrelated !== "answered")
        this.#red(
          "refused",
          `padded's chunk 1 asked with its open's pair across a commit to parents, its collaborative rows unchanged, answered ${unrelated}, not its chunk: the capabilities it rendered at the newer snapshot are not its open's`,
        );
      await this.#registry.mutation("notes:edit", {
        key: keys[0] ?? "",
        field: "body",
        value: "edited",
      });
      const stale = await forged(minted, drawnArgs);
      if (stale !== "EMBEDDED_INVALID_ARGUMENT")
        this.#red(
          "refused",
          `padded's chunk 1 asked with its open's pair once its first row changed answered ${stale}, not EMBEDDED_INVALID_ARGUMENT: the newer rows ran at the old evaluation's clock`,
        );
      const prefix = this.#key();
      for (const key of [`${prefix}a`, `${prefix}b`])
        await this.#registry.mutation("notes:insert", { key });
      const branched = {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { prefix, pad: Math.floor((LIMITS.functionResultBytes - 64) / 2) },
      };
      const branchedPath = `${Transport.READS}/notes:branched`;
      const unbound = Registry.value(await this.#registry.query(branchedPath, branched));
      await this.#registry.mutation("notes:insert", { key: `${prefix}c` });
      const shrunk = await forged(Replay.#drawn(unbound), branched, branchedPath, 0);
      if (Replay.#chunks(unbound) !== 2 || shrunk !== "EMBEDDED_INVALID_ARGUMENT")
        this.#red(
          "refused",
          `branched's open of ${Replay.#chunks(unbound)} chunks reading no identity, its set's chunk shrunk to one by a run reading it, answered ${shrunk}, not EMBEDDED_INVALID_ARGUMENT`,
        );
      const past = await this.#landed(
        `${Transport.READS}/notes:wrapped`,
        opened({}, Math.floor((LIMITS.functionResultBytes + 1024 - bare) / 2)),
      );
      if (valueField(past, "refused") === undefined)
        this.#red(
          "refused",
          `wrapped's nested page whose own value is past Convex's return limit, which Convex refuses, answered ${JSON.stringify(past, int64s).slice(0, 300)}, not refused`,
        );
      const twice = Registry.value(
        await this.#registry.query("notes:padded", {
          paginationOpts: { numItems: 1, cursor: null },
          pad: 0,
          twice: [keys[0] ?? "", keys[2] ?? ""],
        }),
      );
      const first = valueField(valueItems(valueField(twice, "page"))[0] ?? null, "key");
      if (first !== keys[0])
        this.#red(
          "refused",
          `padded's range callback, its bound the next of ${JSON.stringify([keys[0], keys[2]])} each call, read from ${JSON.stringify(first)}, not ${String(keys[0])}: it ran more than once`,
        );
    });
  }

  /** Whether `path`'s set query of `chunk` at `drawn` is answered, else its refusal's code. */
  async #chunk(
    path: string,
    args: Record<string, unknown>,
    drawn: unknown,
    chunk = 1,
  ): Promise<string> {
    return await this.#registry
      .query(path, { ...args, [Transport.READ]: { kind: "open", chunk, drawn } })
      .then(
        () => "answered",
        (error: unknown) =>
          String(record(error instanceof ConvexError ? error.data : undefined)?.code),
      );
  }

  /** docs/spec/runtime/globals.yaml, Drawn; docs/spec/sync/pages.yaml, Nested, Chunked: a set
   * query of `drawings` answers its open's evaluation though a commit it read nothing of landed
   * between them, every call beneath it at the page's one clock and snapshot; and
   * docs/spec/mutations/nested.yaml, Random: a pushed `drew`'s nested queries draw from the words
   * its device's calls drew, at its clock, a nested call's answer and a throw read there too. */
  async drawn(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const key = this.#key();
      await this.#registry.mutation("notes:insert", { key });
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const path = `${Transport.READS}/notes:drawings`;
      const opened = (size: number) => ({
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { size },
      });
      const whole = valueField(await this.#landed(path, opened(1)), "result") ?? null;
      const nested = valueItems(valueField(whole, "nested"));
      for (const input of ["clock", "at"]) {
        const [own, ...theirs] = [whole, ...nested].map((each) => valueField(each, input));
        if (nested.length !== 2 || theirs.some((each) => each !== own))
          this.#red(
            "refused",
            `drawings' two nested runs read ${input} ${JSON.stringify(theirs, int64s)}, not their page's ${JSON.stringify(own, int64s)}`,
          );
      }
      const now = valueField(whole, "clock");
      const caught = valueField(whole, "thrown") ?? null;
      if (
        typeof now !== "number" ||
        valueField(caught, "clock") !== now ||
        valueField(caught, "said") !== `Uncaught ConvexError: ${now}`
      )
        this.#red(
          "refused",
          `drawings' nested throw read its clock ${JSON.stringify(caught, int64s)} as it was serialized, not its page's ${JSON.stringify(now)}`,
        );
      const args = opened(LIMITS.functionResultBytes / 2);
      const open = Registry.value(await this.#registry.query(path, args));
      const chunks = Replay.#chunks(open);
      await this.#registry.mutation("notes:parent", { key: this.#key() });
      const later = await this.#chunk(path, args, Replay.#drawn(open));
      if (chunks < 2 || later !== "answered")
        this.#red(
          "refused",
          `drawings' chunk 1 of ${chunks}, asked at its open's seed, clock and snapshot across a commit to parents, answered ${later}, not its chunk: a call beneath it ran on other inputs than its open's`,
        );
      this.#counter += 1;
      const counter = this.#counter;
      await this.#push([
        {
          ...this.#sent(
            "drew",
            { id: this.#row(key)._id },
            counter,
            key,
            false,
            [],
            undefined,
            () => {},
          ),
          asked: true,
        },
      ]);
      const clock = EPOCH + counter;
      const own = EntropyStream.seeded("0".repeat(32));
      const drew = (stream: EntropyStream) => [`${stream.random()} ${stream.uuid()}`, clock];
      const before = own.random();
      const [first, second] = [new EntropyStream(own.word()), new EntropyStream(own.word())];
      const after = own.random();
      const calls = [drew(first), drew(new EntropyStream(first.word())), drew(second)];
      const expect = JSON.stringify([before, after, calls, [clock, clock]]);
      const { label } = this.#row(key);
      if (label !== expect)
        this.#red(
          "refused",
          `a pushed drew (${this.#answers.get(counter)}) wrote ${JSON.stringify(label)}, not its device's ${expect}`,
        );
      this.#counter += 1;
      const refused = EPOCH + this.#counter;
      await this.#push([
        this.#sent("drewLate", { thrown: true }, this.#counter, key, true, [], undefined, () => {}),
      ]);
      const data = valueField(this.#forge ?? null, "data") ?? null;
      if (valueField(data, "clock") !== refused)
        this.#red(
          "refused",
          `a pushed drewLate's throw is kept as ${JSON.stringify(data, int64s)}, not read at its device's clock ${refused}`,
        );
      this.#counter += 1;
      const plain = { thrown: true, plain: true } as const;
      await this.#push([
        {
          ...this.#sent("drewLate", plain, this.#counter, key, true, [], undefined, () => {}),
          asked: true,
        },
      ]);
      const code = valueText(valueField(this.#forge ?? null, "code"));
      if (code !== "EMBEDDED_REJECTED")
        this.#red(
          "refused",
          `a pushed drewLate's Error, whose message is a limit's at any clock but its device's, is refused ${code}, not EMBEDDED_REJECTED`,
        );
    });
  }

  /** docs/spec/mutations/nested.yaml, Serial: a call takes its arguments and options once, as it is
   * made: `copied` and `copies` on the deployment, and a run of the device's `ctx`. */
  async copied(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const key = this.#key();
      await this.#registry.mutation("notes:insert", { key });
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const expect = {
        ran: 1,
        answered: [1, 1, "raised", "answered", "answered", "answered"],
        stale: ["threw", 0],
        threw: ["threw", "rejected"],
        ticked: { a: { n: 1 }, z: { n: 2 } },
        unsent: [true, 1],
      };
      const page = await this.#landed(`${Transport.READS}/notes:copied`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: {},
      });
      for (const [where, answered] of [
        ["hosted", Registry.value(await this.#registry.query("notes:copied", {}))],
        ["in a page", valueField(page, "result") ?? null],
      ] as const)
        if (!equalValues(answered, expect))
          this.#red(
            "refused",
            `copied ${where}, its nested calls' arguments and limits changed after the calls, answered ${JSON.stringify(answered, int64s)}, where plain Convex answers ${JSON.stringify(expect)}`,
          );
      const { _id: id } = this.#row(key);
      const ran = Registry.value(await this.#registry.mutation("notes:copies", { id }));
      const called = this.#row(key).label;
      await this.#registry.drain(JOBS);
      const scheduled = this.#row(key).label;
      if (
        !equalValues(ran, [
          1,
          1,
          0,
          "raised",
          "threw",
          "rejected",
          1,
          1,
          true,
          2,
          true,
          "answered",
          "rejected",
          "rejected",
          "rejected",
          "rejected",
          0,
        ]) ||
        called !== "called" ||
        scheduled !== "scheduled"
      )
        this.#red(
          "refused",
          `copies read its argument, paged, read a mutation's stale option, raised its limits, threw from them and patched what it read ${JSON.stringify(ran)} and labelled its row ${JSON.stringify([called, scheduled])}, where plain Convex reads it once, pages one row, reads no such option, takes the limits its argument raised, throws as it reads them, rejects as it copies them, reads a patch's getter once, by its field's name, refuses a job and a patch at their first fault, each read once, names an absent field in a patch alone, refuses a job at no time or of no function with its argument unread, and labels it ["called","scheduled"]`,
        );
      await this.#registry.mutation("notes:insert", { key: this.#key() });
      for (const system of [false, true])
        for (const shape of ["literal", "instance", "hidden"]) {
          const paged = await this.#registry
            .mutation("notes:copiesPaged", { id, system, shape })
            .then(Registry.value, (error: unknown) => String(error));
          await this.#registry.drain(JOBS);
          if (paged !== 1)
            this.#red(
              "refused",
              `copiesPaged's ${system ? "system " : ""}page, asked for one row by ${shape} options behind a nested call, held ${JSON.stringify(paged)}, not the one Convex reads as it is called`,
            );
        }
      const targets = await this.#registry
        .mutation("notes:targets", { id })
        .then(Registry.value, (error: unknown) => String(error));
      const named = [
        "notes:label",
        "notes:label",
        "rows:first",
        "rows:first",
        "notes:echo",
        "notes:echo",
        "rows:first",
        true,
        true,
        true,
        true,
      ];
      if (!equalValues(targets, named))
        this.#red(
          "refused",
          `targets' jobs and nested calls, their references made another function's by their arguments and after the calls, took ${JSON.stringify(targets)}, where Convex, resolving a job's function before its arguments and a nested call's after them, by the second read of its name, takes ${JSON.stringify(named)}`,
        );
      const nulled = [null, 7];
      const holed = await this.#registry
        .query("notes:holed", {})
        .then(Registry.value, (error: unknown) => String(error));
      if (!equalValues(holed, nulled))
        this.#red(
          "refused",
          `holed's nested query, whose declared answer has a hole, answered ${JSON.stringify(holed)}, where Convex sends the hole as null`,
        );
      const hollow = new Called();
      await hollow.run(async (ctx) => {
        const { db, runQuery, scheduler } = Called.surface(ctx);
        const list: number[] = [];
        list[1] = 7;
        await runQuery("notes:taken", { list });
        await db.insert("notes", { list });
        await scheduler.runAfter(0, "notes:taken", { list });
      });
      const hollows = [
        ...hollow.handed(Asked.nest, "args"),
        ...hollow.handed(Asked.insert, "value"),
        ...hollow.handed(Asked.schedule, "args"),
      ];
      const elements = hollows.map((each) =>
        Object.keys(Object(Reflect.get(Object(each), "list"))),
      );
      if (elements.map(({ length }) => length).join() !== "2,2,2")
        this.#red(
          "refused",
          "the device's nested call, insert and job, each handed an array with a hole, left the hole for the core to refuse, where Convex sends null",
        );
      const shifted = new Called();
      await shifted.run(async (ctx) => {
        const { runQuery, scheduler } = Called.surface(ctx);
        await runQuery(shifting("notes:label", "notes:echo"), {});
        await scheduler.runAfter(0, shifting("notes:label", "notes:echo"), {});
      });
      const second = [
        ...shifted.handed(Asked.nest, "name"),
        ...shifted.handed(Asked.schedule, "name"),
      ];
      if (!equalValues(Registry.value(second), ["notes:echo", "notes:echo"]))
        this.#red(
          "refused",
          `the device's nested call and job, their reference's name another's read again, took ${JSON.stringify(second)}, where Convex takes its second read`,
        );
      const device = new Called();
      await device.run(async (ctx) => {
        const { db, runQuery, scheduler, storage } = Called.surface(ctx);
        const refused = await runQuery("notes:taken", { s: new Map() }).then(
          () => false,
          () => true,
        );
        if (!refused || device.drawn !== 0)
          this.#red(
            "refused",
            `the device's nested call of a Map, which Convex refuses before the call, ${refused ? "refused" : "answered"} and drew ${device.drawn} seeds`,
          );
        const changed = { s: "called" };
        const options = optioned("instance", { transactionLimits: { databaseQueries: 9 } });
        const stored = optioned("hidden", { sha256: "called" });
        const calls = [
          runQuery("notes:taken", changed, options),
          db.insert("notes", changed),
          scheduler.runAfter(0, "notes:taken", changed),
          storage.store(new Blob(["stored"]), stored),
        ];
        changed.s = "changed";
        stored.sha256 = "changed";
        options.transactionLimits.databaseQueries = 1;
        options.transactionLimits = { databaseQueries: 1 };
        await Promise.all(calls);
      });
      const taken = [
        ...device.handed(Asked.nest, "args").slice(-1),
        ...device.handed(Asked.nest, "transactionLimits").slice(-1),
        ...device.handed(Asked.insert, "value"),
        ...device.handed(Asked.schedule, "args"),
        ...device.handed(Asked.fileStore, "sha256"),
      ];
      const own = [
        { s: "called" },
        { databaseQueries: 9 },
        { s: "called" },
        { s: "called" },
        "called",
      ];
      if (JSON.stringify(taken) !== JSON.stringify(own))
        this.#red(
          "refused",
          `the device's queued calls, whose arguments changed after them, took ${JSON.stringify(taken)}, not ${JSON.stringify(own)}`,
        );
      await device.run(async (ctx) => {
        const { runQuery, runMutation } = Called.surface(ctx);
        for (const run of [runQuery, runMutation]) {
          const raising = new Raiser("databaseQueries");
          const raised = {
            get s() {
              raising.raise();
              return "s";
            },
          };
          await run("notes:taken", raised, raising.options);
        }
      });
      const raised = device.handed(Asked.nest, "transactionLimits").slice(-2);
      if (
        JSON.stringify(raised) !== JSON.stringify([{ databaseQueries: 9 }, { databaseQueries: 9 }])
      )
        this.#red(
          "refused",
          `the device's nested query and mutation, whose argument raised the limits they were called with to 9, took ${JSON.stringify(raised)}`,
        );
      const threw: string[] = [];
      await device.run(async (ctx) => {
        const { runQuery, runMutation } = Called.surface(ctx);
        for (const run of [runQuery, runMutation])
          for (const each of unreadable)
            threw.push(await ending(() => run("notes:taken", {}, each)));
      });
      if (threw.join() !== "threw,rejected,threw,rejected")
        this.#red(
          "refused",
          `the device's nested query and mutation, whose limits then whose limit throws, ended ${threw.join()}, where Convex throws the first and rejects the second`,
        );
      await this.#ticked();
      await this.#patched();
      let read = 0;
      let touched = 0;
      const options = {
        get useStaleSnapshot() {
          read += 1;
          return 1;
        },
        get transactionLimits() {
          touched += 1;
          return {};
        },
      };
      const touching = {
        get s() {
          touched += 1;
          return "s";
        },
      };
      await device.run(
        async (ctx) => await Called.surface(ctx).runMutation("notes:taken", {}, options),
      );
      const stale = device.handed(Asked.nest, "useStaleSnapshot").at(-1);
      if (read !== 0 || stale !== false)
        this.#red(
          "refused",
          `the device's nested mutation read a stale option, a query's alone, ${read} times and was called with it ${JSON.stringify(stale)}`,
        );
      read = 0;
      touched = 0;
      const said = await device
        .run(
          async (ctx) => await Called.surface(ctx).runQuery("notes:taken", touching, options),
          "query",
        )
        .then(() => "answered", String);
      if (read !== 1 || touched !== 0 || !said.includes("only supported in mutations"))
        this.#red(
          "refused",
          `the device's query, whose nested call asked a stale snapshot, read that option ${read} times, its limits and argument ${touched} times, and was told ${JSON.stringify(said)}, where Convex reads the option once, nothing after it, and refuses it`,
        );
    });
  }

  /** docs/spec/mutations/nested.yaml, Serial: every call of the device's `ctx` takes its value once,
   * in convex-js's order, whether or not a call waits before it, and a patch's removed fields are
   * those of the value it took. */
  async #ticked(): Promise<void> {
    const own = { a: { n: 1 }, z: { n: 2 } };
    for (const waiting of [false, true]) {
      const device = new Called();
      const removed = new Ticks();
      await device.run(async (ctx) => {
        const { db, runQuery, runMutation, scheduler } = Called.surface(ctx);
        const first = waiting ? runQuery("notes:taken", {}) : Promise.resolve();
        const { tick } = new Ticks();
        const calls = [
          db.patch("notes", "id", {
            get title() {
              return tick();
            },
            get kept() {
              return removed.tick() === 1 ? undefined : "read again";
            },
            gone: undefined,
          }),
          db.insert("notes", new Ticks().under()),
          db.patch("notes", "id", new Ticks().under()),
          db.replace("notes", "id", new Ticks().under()),
          scheduler.runAfter(0, "notes:taken", new Ticks().under()),
          runQuery("notes:taken", new Ticks().under()),
          runMutation("notes:taken", new Ticks().under()),
        ];
        await Promise.all([first, ...calls]);
        const bound = new Ticks().under();
        const query = db.query("notes").withIndex("by_key", (q) => q.eq("key", bound));
        Object.assign(bound, { a: "changed" });
        await query.collect();
      });
      const acting = new Called();
      await acting.run(
        async (ctx) => await Called.surface(ctx).runQuery("notes:taken", new Ticks().under()),
        "action",
      );
      for (const verb of ["patch", "insert", "replace", "runAfter", "runQuery"] as const) {
        const unsent = new Ticks();
        const refusing = new Called();
        const said = await refusing
          .run(async (ctx) => {
            const { db, runQuery, scheduler } = Called.surface(ctx);
            if (waiting) void runQuery("notes:taken", {});
            const value = unsent.refused();
            if (verb === "runQuery") await runQuery("notes:taken", value);
            else if (verb === "runAfter") await scheduler.runAfter(0, "notes:taken", value);
            else if (verb === "insert") await db.insert("notes", value);
            else await db[verb]("notes", "id", value);
          })
          .then(() => "answered", String);
        if (!said.includes("does not fit into a 64-bit") || unsent.reads !== 1)
          this.#red(
            "refused",
            `the device's ${verb}${waiting ? " behind a nested call" : ""} of an out-of-range BigInt under a and a throw under z said ${JSON.stringify(said)} after ${unsent.reads} reads, where Convex refuses the BigInt after one`,
          );
      }
      const [patch] = device.taken.filter(({ op }) => op === Asked.patch);
      const { value, unset } = record(patch?.argument) ?? {};
      const expect = JSON.stringify([{ title: 1 }, ["kept", "gone"]]);
      if (JSON.stringify([value, unset]) !== expect)
        this.#red(
          "refused",
          `the device's patch${waiting ? " behind a nested call" : ""}, whose getters answer otherwise read again, took ${JSON.stringify([value, unset])}, where Convex takes ${expect}`,
        );
      const [bound] = device.handed(Asked.stream, "query");
      const took = {
        insert: device.handed(Asked.insert, "value")[0],
        patch: device.handed(Asked.patch, "value")[1],
        replace: device.handed(Asked.replace, "value")[0],
        runAfter: device.handed(Asked.schedule, "args")[0],
        runQuery: device.handed(Asked.nest, "args").at(-2),
        runMutation: device.handed(Asked.nest, "args").at(-1),
        withIndex: valueField(
          valueItems(
            valueField(valueField(Registry.value(bound), "source") ?? null, "range") ?? null,
          )[0] ?? null,
          "value",
        ),
        action: record(acting.taken.at(-1)?.argument)?.args,
      };
      const wrong = Object.entries(took).filter(
        ([, held]) => JSON.stringify(held) !== JSON.stringify(own),
      );
      if (wrong.length > 0)
        this.#red(
          "refused",
          `the device's calls${waiting ? " behind a nested call" : ""} took ${JSON.stringify(Object.fromEntries(wrong))}, where Convex, reading each field's own by name as the call is made, takes ${JSON.stringify(own)}`,
        );
    }
  }

  /** docs/spec/runtime/shim.yaml, Spelled: the device's patch ends as convex-js's
   * `patchValueToJson` does on the same value, after as many of its reads. */
  async #patched(): Promise<void> {
    const thrower = (read: () => number) => ({
      get x(): never {
        read();
        throw new Error("first");
      },
    });
    const patches: ((read: () => number) => Record<string, unknown>)[] = [
      (read) => ({ a: thrower(read), "z\u00e9": undefined }),
      (read) => ({ b: thrower(read), $a: undefined }),
      () => ({ $b: undefined, $a: 1 }),
      (read) => ({
        made: new Map(),
        get gone() {
          return read() === 1 ? undefined : "back";
        },
      }),
      (read) => ({
        get a() {
          if (read() === 1) return new Map();
          throw new Error("second read");
        },
        "z\u00e9": undefined,
      }),
      (read) => {
        const patch = { made: new Map(), gone: undefined };
        return Object.defineProperty(patch, "toJSON", {
          value(this: unknown): never {
            read();
            throw new Error(this === patch ? "hidden toJSON" : "another receiver");
          },
        });
      },
      (read) => {
        const patch = {
          get a() {
            Object.defineProperty(patch, "later", {
              configurable: true,
              enumerable: true,
              get(): never {
                read();
                throw new Error("added getter");
              },
            });
            return new Map();
          },
          "z\u00e9": undefined,
        };
        return patch;
      },
      (read) => ({
        toJSON() {
          read();
          return "own words";
        },
        gone: undefined,
      }),
    ];
    for (const patch of patches) {
      let reads = 0;
      const read = () => (reads += 1);
      let plain = "answered";
      try {
        patchValueToJson(patch(read));
      } catch (error) {
        plain = String(error);
      }
      const expect = JSON.stringify([plain, reads]);
      reads = 0;
      const said = await new Called()
        .run(async (ctx) => await Called.surface(ctx).db.patch("notes", "id", patch(read)))
        .then(() => "answered", String);
      const got = JSON.stringify([said, reads]);
      if (got !== expect)
        this.#red(
          "refused",
          `the device's patch ended ${got}, its throw and reads, where convex-js's ends ${expect}`,
        );
    }
  }

  /** A tally of one in a keyless room. */
  async #tally(): Promise<{ room: string; id: string }> {
    const room = await this.#store.write(
      async (ctx) => await ctx.app.insert(App.ROOMS, { kind: "shared" }),
    );
    const id = await this.#store.write(
      // oxlint-disable-next-line unicorn/no-thenable -- docs/spec/sync/peers.yaml, Superseded: a field named `then` reads as any other
      async (ctx) => await ctx.app.insert(App.TALLIES, { room, n: 1, then: 1 }),
    );
    return { room, id };
  }

  /** docs/spec/runtime/meta.yaml, Nested: a nested call's own limits on writes, bytes and schedules
   * refuse what passes them and show in its metrics, as plain Convex's `capping` answers. */
  async capped(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const answered = Registry.value(
        await this.#registry.mutation(`${App.PLAIN}:capping`, { key: this.#key() }),
      );
      const expect = [
        [
          1,
          1,
          "answered",
          Limit.text("documentsWritten"),
          "answered",
          Limit.text("functionsScheduled"),
        ],
        Limit.text("bytesWritten"),
      ];
      if (!equalValues(answered, expect))
        this.#red(
          "refused",
          `capping's nested calls, handed one write and one schedule, then one byte, answered ${JSON.stringify(answered, int64s)}, where plain Convex answers ${JSON.stringify(expect)}`,
        );
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Guarded: a call that caught a write past the one it
   * was handed starts another, which writes nothing, and answers, as plain Convex's does. */
  async overspent(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const idle = `${Transport.MODULE}/notes:idle`;
      const before = this.#registry.called.get(idle) ?? 0;
      const answered = Registry.value(
        await this.#registry.mutation("notes:overspent", { key: this.#key() }),
      );
      const ran = (this.#registry.called.get(idle) ?? 0) - before;
      if (ran !== 1 || answered !== true)
        this.#red(
          "refused",
          `a call past a caught write its limit refused started idle ${ran} time(s) and ${answered === true ? "answered" : "threw"}, where plain Convex starts it once and the call answers`,
        );
    });
  }

  /** docs/spec/runtime/meta.yaml, Nested: a call handed `ranges` index ranges that calls another
   * component's mutation or schedules it, as a local Convex backend answered each: the first call
   * reads the component's configuration and its module, then what its handler reads, a schedule the
   * module alone, one by a handle an earlier transaction made the handle's row too, a handle created the module and the
   * handle's index entry, the application's own the entry alone, and an act that is refused leaves no row and no job. */
  async parted(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const write = mutationGeneric({
        args: {},
        handler: async (ctx) => {
          await ctx.db.insert("marks", {});
          return null;
        },
      });
      const read = mutationGeneric({
        args: {},
        handler: async (ctx) => {
          await ctx.db.query("marks").first();
          await ctx.db.insert("marks", {});
          return null;
        },
      });
      // A component may export any name, the one an earlier fix asked for as missing among them.
      const embeddedUnexported = write;
      this.#registry.mount("part", { writes: { write, read, embeddedUnexported } });
      const jobs = (): number =>
        this.#store
          .docs("_scheduled_functions")
          .filter(({ name }) => String(name).includes("part/")).length;
      for (const [acts, ranges, answered, rows, scheduled] of PARTED) {
        const [marked, made] = [this.#store.docs("part/marks").length, jobs()];
        const said = await this.#registry
          .mutation("notes:parted", {
            acts: [...acts],
            ranges,
            handle: "function://part/writes:write",
          })
          .then(String, String);
        const stood = [this.#store.docs("part/marks").length - marked, jobs() - made];
        if (said !== answered || stood[0] !== rows || stood[1] !== scheduled)
          this.#red(
            "refused",
            `a call handed ${ranges} index ranges that makes ${acts.join(", then ")} of a component's mutation answered ${said} and left ${stood.join(" row(s) and ")} job(s), where plain Convex answers ${answered} and leaves ${rows} row(s) and ${scheduled} job(s)`,
          );
      }
    });
  }

  /** docs/spec/runtime/schema.yaml, Reserved: a call handed `ranges` index ranges that gives
   * `embedded` a value reads its row as plain Convex does before it judges the field: a patch and a
   * replace one range, an insert none (docs/spec/runtime/meta.yaml, Nested). */
  async strayed(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const [held, gone] = [this.#key(), this.#key()];
      for (const key of [held, gone]) await this.#registry.mutation("notes:insert", { key });
      const ids = { held: this.#row(held)._id, gone: this.#row(gone)._id };
      await this.#store.write(async (ctx) => await ctx.app.delete("notes", ids.gone));
      for (const [acts, ranges, answered] of STRAYED) {
        const said = await this.#registry
          .mutation("notes:strayed", {
            acts: acts.map(([verb, row]) =>
              row === undefined ? { verb } : { verb, id: ids[row] },
            ),
            ranges,
          })
          .then(String, String);
        if (said !== answered)
          this.#red(
            "refused",
            `a call handed ${ranges} index range(s) that makes ${acts.map((act) => act.join(" of a row ")).join(", then ")}, each write giving embedded a value, answered ${said}, where plain Convex answers ${answered}`,
          );
      }
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Carried: a call whose own arguments pass Convex's
   * limit is refused to its caller, which catches it and goes on, as plain Convex's does. */
  async oversent(): Promise<Failure[]> {
    return await this.#judged(async () => {
      for (const query of [false, true]) {
        const called = query ? "query" : "mutation";
        const sent = DocumentSize.value([{ key: "x".repeat(LIMITS.functionArgumentBytes) }]);
        const expect = Limit.arguments(query ? "notes:echoed" : "notes:stamp", sent);
        const answered = await this.#registry.mutation("notes:oversent", { query }).then(
          (caught) => Registry.value(caught),
          (error: unknown) => `its caller failed: ${String(error)}`,
        );
        if (answered !== expect)
          this.#red(
            "refused",
            `a nested ${called} sent more than Convex's arguments answered ${JSON.stringify(answered)}, where plain Convex's handler catches ${JSON.stringify(expect)}`,
          );
        const [without, past] = [
          await new Replay(this.seed).#oversending(false, false, query),
          await new Replay(this.seed).#oversending(true, false, query),
        ];
        if (!equalValues(without, past))
          this.#red(
            "refused",
            `a pushed record that caught a nested ${called} sent too much came to ${JSON.stringify(past)}, where one that never made it came to ${JSON.stringify(without)}`,
          );
        const deferred = await new Replay(this.seed).#oversending(true, true, query);
        if (deferred.answered !== "nothing")
          this.#red(
            "refused",
            `a nested ${called} sent too much, made past a deferred patch the deployment refuses, had its record answered ${deferred.answered}, where the call is refused for its arguments with the patch still owed`,
          );
      }
    });
  }

  /** docs/spec/sync/push.yaml, Lost; docs/spec/mutations/admission.yaml, Claim: a record naming a
   * row by the id another device minted, first sent before the deployment held that row, refused
   * (`label`) or applied (`parent`), is answered from its receipt when it goes again once the row
   * is there, as first spelled and with the hosted id its device has since learned; one of another
   * seed is another record. */
  async respelled(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const [ours, theirs] = ["c4".repeat(16), "c5".repeat(16)];
      const send = async (
        replicaId: string,
        c: number,
        n: string,
        a: Record<string, Value>,
        s: string,
        i?: string,
      ): Promise<Record<string, unknown>> => {
        const answer = await this.#registry.mutation(App.PUSH, {
          request: {
            kind: "push",
            contract: CURRENT_WIRE_CONTRACT_ID,
            replicaId,
            partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
            records: [
              {
                n: `notes:${n}`,
                a,
                c,
                k: c,
                s,
                t: EPOCH + c,
                ...(i === undefined ? {} : { i, m: 1 }),
              },
            ],
          },
        });
        const [told] = valueItems(valueField(Registry.value(answer), "answers"));
        return record(told) ?? {};
      };
      const spelled = (told: Record<string, unknown>): string => {
        const { outcome, error, effects } = told;
        return JSON.stringify({ outcome, error, effects }, int64s);
      };
      for (const [at, name] of ["label", "parent"].entries()) {
        const minted = Replay.#minted(App.TABLE, theirs, at);
        const seed = `${at}`.repeat(32);
        const args = (id: string): Record<string, Value> =>
          name === "label" ? { id, label: "ours" } : { key: id };
        const first = await send(ours, at, name, args(minted), seed);
        const key = this.#key();
        await send(theirs, at, "insert", { key }, seed, minted);
        const hosted = this.#row(key)._id;
        for (const [how, id] of [
          ["as it first went", minted],
          ["under the row's hosted id", hosted],
        ] as const) {
          const again = await send(ours, at, name, args(id), seed);
          if (spelled(again) !== spelled(first))
            this.#red(
              "refused",
              `a ${name} naming a row the deployment did not hold was answered ${spelled(first)}, and sent again ${how} once the row was inserted ${spelled(again)}`,
            );
        }
        const other = await send(ours, at, name, args(minted), "f".repeat(32));
        if (!spelled(other).includes("taken"))
          this.#red(
            "refused",
            `another record's ${name} at a filed counter was answered ${spelled(other)}, where its seed is not the receipt's`,
          );
      }
    });
  }

  /** docs/spec/fields/log.yaml, Second, Stated: differences that lower a logged writer's entry as well
   * as the missing one's, which no honest device sends, leave the row and the list a record stating
   * those entries itself leaves, whether its ops add an item or insert again what the lowered entry
   * hides. A record whose two peers were both unlogged when it was made, one of them logged since,
   * lands beside that one's item. */
  async lowered(): Promise<Failure[]> {
    return await this.#judged(async () => {
      for (const again of [false, true]) {
        const stated = await new Replay(this.seed).#lowered("stated", again);
        const forged = await new Replay(this.seed).#lowered("lowered", again);
        if (forged !== stated || !stated.includes("mine"))
          this.#red(
            "refused",
            `a record${again ? " that inserts a peer's logged items again" : ""} whose differences lower that peer's entry left ${forged}, where one stating the entry itself left ${stated}`,
          );
      }
      const joined = await new Replay(this.seed).#lowered("joined", false);
      if (!joined.includes("mine") || !joined.includes("b0"))
        this.#red(
          "lost",
          `a record made above two peers' unlogged items, one of them logged before it arrived, left ${joined}`,
        );
    });
  }

  /** What a record adding "mine" leaves in the log and in its row's list, two of four logged items of
   * another device hidden from it, by its own frontier (`stated`) or by its differences (`lowered`),
   * or none hidden and one of two peers' items it stands above logged since (`joined`). */
  async #lowered(way: "stated" | "lowered" | "joined", again: boolean): Promise<string> {
    const { key, id, kind, granted } = await this.#disclosed();
    const fold = new Fold(kind, Fold.TOP);
    const items = (of: Fold): readonly Value[] => valueItems(of.value(undefined) ?? []);
    const authored = ({ logged: [field] = [] }: Sent): [LoggedSent, Logged] =>
      field === undefined
        ? this.#fail("threw", "a laid record holds no logged field")
        : [field, Logged.decode(new Uint8Array(field.row))];
    let clock = 0;
    let early = fold;
    for (let at = 0; at < 4; at++) {
      const texts = [...items(fold), { t: `c${at}` }];
      const [sent, next] = this.#lay(key, id, fold, texts, clock, granted);
      clock = next;
      await this.#push([sent]);
      fold.settle(Writer.replica(REPLICA), sent.counter + 1, 1 + at);
      if (at === 1) early = Fold.decode(kind, Fold.TOP, fold.encode());
    }
    await this.#registry.drain(JOBS);
    const laid = fold.encode();
    const peers = ["b0", "b1"].map((peer) => {
      const from = Fold.decode(kind, Fold.TOP, laid);
      const [sent] = this.#lay(
        key,
        id,
        from,
        [...items(from), { t: peer }],
        0,
        granted,
        peer.repeat(16),
      );
      return sent;
    });
    for (const [at, peer] of peers.entries()) {
      const [, { writer, counter, frontier, ops }] = authored(peer);
      fold.apply(new Logged(writer, counter, 5 + at, frontier, ops));
    }
    if (way === "joined") await this.#push(peers.slice(0, 1), "b0".repeat(16));
    const shown = again ? [...items(early), ...["c2", "c3"].map((t) => ({ t }))] : [...items(fold)];
    const writer = "e7".repeat(16);
    const [low, above] = [early.frontier(), fold.frontier()];
    const [mine] = this.#lay(
      key,
      id,
      again ? early : fold,
      [{ t: "mine" }, ...shown],
      0,
      granted,
      writer,
    );
    const [field, { counter, stamp, ops }] = authored(mine);
    const carol = Writer.replica(REPLICA);
    const [, hidden] =
      low.entries.find(([named]) => named.hex === carol.hex) ??
      this.#fail("threw", "a device that wrote twice is named by no frontier");
    const places = above.entries.flatMap(([named], at) =>
      named.hex === carol.hex ? (way === "joined" ? [] : [[at, hidden]]) : [[at, 0]],
    );
    const bytes = [1, places.length];
    let next = 0;
    for (const [at = 0, to = 0] of places) {
      bytes.push(at - next, to);
      next = at + 1;
    }
    const row = new Logged(
      Writer.replica(writer),
      counter,
      stamp,
      way === "stated" ? low : above,
      ops,
    );
    const sent = {
      ...field,
      row: arrayBuffer(row.encode()),
      ...(way === "stated" ? {} : { delta: arrayBuffer(new Uint8Array([...bytes, 0])) }),
    };
    await this.#push([{ ...mine, asked: true, logged: [sent] }], writer);
    const { failed } = await this.#registry.drain(JOBS);
    if (failed.length > 0) this.#fail("threw", `a settle failed: ${failed.join("; ")}`);
    const filed = this.#store
      .docs("fieldLog")
      .filter((doc) => doc.writer === Writer.replica(writer).hex)
      .map(({ row: logged }) =>
        logged instanceof ArrayBuffer ? Hex.encode(new Uint8Array(logged)) : "",
      );
    const doc = this.#store.docs(this.#store.scoped(App.TABLE)).find((each) => each.key === key);
    return `${JSON.stringify(doc?.[REFS] ?? null, int64s)}, its row ${filed.join() || "none"}`;
  }

  /** What a pushed `oversending` was answered and spent, one plain patch deferred before its call
   * and refused by the deployment's validator where `refused`, its call a query's where `query`. */
  async #oversending(
    sent: boolean,
    refused: boolean,
    query: boolean,
  ): Promise<{ answered: string; read: number; written: number; ranges: number }> {
    const { key, id, viewed } = await this.#grown();
    const other = this.#key();
    if (refused) await this.#registry.mutation("notes:insert", { key: other });
    const ids = refused ? [this.#row(other)._id] : [];
    const viewing = await this.#view(key, "body", new Map(), new Map());
    const body = `${viewed}y`;
    this.#counter += 1;
    const pushed = {
      ...this.#sent(
        "oversending",
        { id, body, ids, sent, query },
        this.#counter,
        key,
        false,
        [{ ...(await this.#held(viewing, "body", body, this.#counter)), argument: "body" }],
        undefined,
        () => undefined,
      ),
      asked: true as const,
    };
    const refusal = "Value does not match validator.";
    this.#store.validator = (_table, doc) => (ids.includes(doc._id) ? refusal : undefined);
    try {
      await this.#push([pushed]);
    } catch (error) {
      if (!message(error).includes(refusal)) throw error;
    } finally {
      this.#store.validator = undefined;
    }
    const used = this.#registry.used;
    return {
      answered: this.#answers.get(pushed.counter) ?? "nothing",
      read: used?.documentsRead ?? 0,
      written: used?.documentsWritten ?? 0,
      ranges: used?.databaseQueries ?? 0,
    };
  }

  /** docs/spec/principles.yaml, Cost: a row read, a revision made of another and the row read again
   * counts it once. */
  async reread(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const keys = [this.#key(), this.#key()];
      for (const key of keys) await this.#registry.mutation("notes:insert", { key });
      const [id, of] = this.#rows("key", keys).map((doc) => doc._id);
      const again = Registry.value(await this.#registry.mutation("notes:reread", { id, of }));
      if (again !== 0)
        this.#red(
          "read",
          `a row read again past a revision of another counted ${JSON.stringify(again)} document(s) read, where a run reads a row once`,
        );
    });
  }

  /** docs/spec/runtime/meta.yaml, Stale, Uncharged: a watched `staled`'s stale calls each count
   * from none to their caller's limits, which the run's hold a settle's reserve below Convex's,
   * whatever their caller read or has left. */
  async staled(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const key = this.#key();
      await this.#registry.mutation("notes:insert", { key });
      const ids = await this.#heavy();
      const { room, id: tally } = await this.#tally();
      const { _id: id } = this.#row(key);
      await this.#claimed("staled", { id, tally, ids }, tally, room, "n");
      const { label } = this.#row(key);
      const limit = Number(valueItems(Values.parse(valueText(Registry.value(label ?? "[]"))))[0]);
      const own = [0, 1, limit];
      const expect = JSON.stringify([limit, own, own, "answered"]);
      if (label !== expect)
        this.#red(
          "refused",
          `a pushed staled (${this.#answers.get(this.#counter)}), its stale calls made past ${ids.length} reads, past the index ranges it was handed and in chunks, wrote ${JSON.stringify(label)}, where plain Convex writes ${expect}`,
        );
    });
  }

  /** docs/spec/mutations/nested.yaml, Seated: a nested call whose writes its limit refuses to seat
   * runs no later call and answers nothing, no pass over the row it deleted started, whichever
   * write the limit falls on; one that answers keeps them all. */
  /** docs/spec/sync/peers.yaml, Joined: a pushed record's insert of a room row and its patch of
   * one, written by its own run, by nested calls alone, by both in either order, the last join
   * after an own write, and by a nested call it caught, leave the row one plain unit naming every cell a committed write wrote, and a
   * caught call's writes none. */
  async lodged(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const unplaced: string[] = [];
      const cases: readonly (readonly ("own" | "nested" | "caught" | "refused")[])[] = [
        ["own"],
        ["nested"],
        ["own", "nested"],
        ["nested", "own"],
        ["nested", "nested"],
        ["nested", "own", "nested"],
        ["caught"],
        ["caught", "own"],
        ["own", "caught"],
        ["own", "refused"],
        ["nested", "refused"],
      ];
      for (const write of ["insert", "patch"] as const)
        for (const steps of cases) {
          if (write === "insert" && steps[0] === "caught" && steps.length > 1) continue;
          const room = await this.#store.write(async (ctx) => {
            const named = await ctx.app.insert(App.ROOMS, { kind: "shared" });
            await ctx.db.insert("keyrings", {
              root: `keyless-${named}`,
              table: App.ROOMS,
              row: named,
              head: `keyless-${named}`,
              length: 1,
              generations: 0,
              removals: 0,
              status: { kind: "keyless" },
            });
            if (write === "patch") await ctx.app.insert(App.TALLIES, { room: named, n: 0 });
            return named;
          });
          const id =
            write === "patch"
              ? await this.#store.read(
                  this.#store.now,
                  async (ctx) =>
                    (await ctx.app.query(App.TALLIES).collect()).find((row) => row["room"] === room)
                      ?._id,
                )
              : undefined;
          this.#counter += 1;
          const key = this.#key();
          const committed = steps.some((step) => step !== "caught");
          const local =
            write === "insert" && committed
              ? Replay.#minted(App.TALLIES, REPLICA, this.#counter)
              : undefined;
          await this.#push([
            this.#sent(
              "lodge",
              { room, n: 1, steps: [...steps], ...(id === undefined ? {} : { id }) },
              this.#counter,
              key,
              false,
              [],
              local,
              () => {},
            ),
          ]);
          const left = await this.#store.read(this.#store.now, async (ctx) => {
            const row = (await ctx.app.query(App.TALLIES).collect()).find(
              (each) => each["room"] === room,
            );
            return row === undefined ? undefined : Embedded.decode(row).units;
          });
          const want = write === "insert" ? ["n", "room"] : ["n"];
          const plain = left?.find(({ unit }) => unit === "");
          const named = new Set(plain?.cells.map(({ cell }) => cell));
          const placed = committed
            ? left?.length === 1 &&
              named.size === want.length &&
              want.every((cell) => named.has(cell))
            : write === "insert"
              ? left === undefined
              : left?.length === 0;
          if (placed !== true)
            unplaced.push(
              `${write} by ${steps.join(", ")}: ${left === undefined ? "no row" : `${left.length} unit(s) naming ${[...named].join(",")}`}`,
            );
        }
      if (unplaced.length > 0)
        this.#red("invariant", `a pushed room row's plain unit: ${unplaced.join("; ")}`);
    });
  }

  /** docs/spec/fields/sealed.yaml, Audience; docs/spec/sync/keys.yaml, Withheld, Borne, Succeeded: a
   * pushed record leaving a tally of room B holding an envelope whose sender records are all of
   * another keyring than a keyed or succeeded one of B is refused `moved` and changes nothing, whichever run wrote it,
   * as is one whose sender handle names no record, `moved` where B's newest key does not seat its
   * author and with no reason where B has none (docs/spec/sync/keys.yaml, Resealed),
   * whatever a later write of the row left standing, and whatever root of B is staged; one that
   * leaves it B's envelope, B's plain value where B is keyless, or none, is applied, which a record writing no collaborative
   * field is answered as `none` (docs/spec/mutations/admission.yaml, Empty). */
  async enveloped(): Promise<Failure[]> {
    return await this.#judged(async () => {
      type Write = "memo" | "count" | "clear" | "delete" | "move";
      type Status = "keyed" | "succeeded" | "staged" | "keyless";
      type Case = {
        steps: readonly { nested: boolean; write: Write }[];
        sealed: "A" | "B" | "unfiled" | "plain";
        from: "A" | "B";
        want: "moved" | "applied" | "lost";
        roots?: readonly Status[];
        placed?: "A";
      };
      const KEYED: readonly Status[] = ["keyed"];
      /** What a refusal files: the replica's admission and the record's receipt. */
      const FILED = ["admissions", "receipts"];
      const own = (write: Write) => ({ nested: false, write });
      const nested = (write: Write) => ({ nested: true, write });
      const cases: readonly Case[] = [
        // Applied first, so the rows a replica's first push files are no refusal's.
        { steps: [own("memo")], sealed: "B", from: "B", want: "applied" },
        { steps: [own("memo")], sealed: "A", from: "B", want: "moved" },
        { steps: [nested("memo")], sealed: "A", from: "B", want: "moved" },
        { steps: [nested("memo"), own("count")], sealed: "A", from: "B", want: "moved" },
        { steps: [own("memo"), nested("count")], sealed: "A", from: "B", want: "moved" },
        { steps: [nested("memo"), own("move")], sealed: "A", from: "A", want: "moved" },
        { steps: [own("memo"), nested("move")], sealed: "A", from: "A", want: "moved" },
        { steps: [own("move")], sealed: "A", from: "A", want: "moved" },
        { steps: [own("memo")], sealed: "A", from: "B", placed: "A", want: "moved" },
        { steps: [own("memo")], sealed: "unfiled", from: "B", want: "moved" },
        {
          steps: [own("memo")],
          sealed: "unfiled",
          from: "B",
          roots: ["keyed", "staged"],
          want: "moved",
        },
        { steps: [own("memo")], sealed: "unfiled", from: "B", roots: ["staged"], want: "lost" },
        { steps: [own("memo")], sealed: "A", from: "B", roots: ["keyless"], want: "moved" },
        { steps: [own("memo")], sealed: "plain", from: "B", roots: ["keyless"], want: "applied" },
        { steps: [own("memo")], sealed: "B", from: "B", placed: "A", want: "applied" },
        { steps: [own("memo")], sealed: "B", from: "B", roots: ["succeeded"], want: "applied" },
        { steps: [nested("memo")], sealed: "B", from: "B", want: "applied" },
        { steps: [nested("memo"), own("clear")], sealed: "A", from: "B", want: "applied" },
        { steps: [nested("memo"), own("delete")], sealed: "A", from: "B", want: "applied" },
        { steps: [nested("memo"), nested("clear")], sealed: "A", from: "B", want: "applied" },
        { steps: [nested("memo"), nested("delete")], sealed: "A", from: "B", want: "applied" },
      ];
      const wrong: string[] = [];
      const spelled = (value: unknown) =>
        value instanceof ArrayBuffer ? Hex.encode(new Uint8Array(value)) : value;
      const stood = async (id: string) =>
        await this.#store.read(this.#store.now, async (ctx) => {
          const row = (await ctx.app.query(App.TALLIES).collect()).find((each) => each._id === id);
          return row === undefined
            ? "gone"
            : JSON.stringify([row["room"], row["n"], spelled(row["memo"]) ?? null]);
        });
      for (const { steps, sealed, from, want, roots = KEYED, placed } of cases) {
        this.#counter += 1;
        const counter = this.#counter;
        const memos = {
          A: Replay.#envelope(counter, 1),
          B: Replay.#envelope(counter, 2),
          unfiled: Replay.#envelope(counter, 3),
          plain: "plain",
        };
        const world = await this.#store.write(async (ctx) => {
          const room = async (handle: number, statuses: readonly Status[]) => {
            const row = await ctx.app.insert(App.ROOMS, {
              kind: statuses.includes("keyless") ? "shared" : "private",
            });
            for (const kind of statuses) {
              const root = `${kind}-${row}`;
              const key = `key-${row}`;
              const keyring = await ctx.db.insert("keyrings", {
                root,
                table: App.ROOMS,
                row,
                head: root,
                length: 2,
                generations: 1,
                removals: 0,
                status:
                  kind === "keyed"
                    ? { kind, key }
                    : kind === "succeeded"
                      ? { kind, key, successor: `next-${row}` }
                      : { kind },
              });
              if (kind === "keyed" || kind === "succeeded")
                await ctx.db.insert("senders", {
                  keyring,
                  key,
                  sender: Hex.encode(Replay.#handle(counter, handle)).padEnd(32, "0"),
                  bytes: new ArrayBuffer(1),
                });
            }
            return row;
          };
          const rooms = { A: await room(1, ["keyed"]), B: await room(2, roots) };
          const held = steps.some(({ write }) => write === "memo") ? {} : { memo: memos.A };
          const pairs = placed === undefined ? {} : { embedded: { pairs: { [rooms.A]: rooms.A } } };
          return {
            rooms,
            id: await ctx.app.insert(App.TALLIES, { room: rooms[from], n: 0, ...held, ...pairs }),
          };
        });
        const before = await stood(world.id);
        const pushing = this.#store.now;
        await this.#push([
          {
            ...this.#sent(
              "enveloped",
              {
                room: world.rooms[sealed === "A" ? "A" : "B"],
                to: world.rooms.B,
                id: world.id,
                memo: memos[sealed],
                steps: steps.map((step) => ({ ...step })),
              },
              counter,
              this.#key(),
              false,
              [],
              undefined,
              () => undefined,
            ),
            asked: true as const,
          },
        ]);
        const data = valueField(this.#forge ?? null, "data") ?? null;
        const reason = valueText(valueField(data, "reason"));
        const answered = [this.#answers.get(counter) ?? "nothing", reason]
          .filter((each) => each !== "")
          .join(" ");
        const after = await stood(world.id);
        const wrote = [...new Set(this.#store.since(pushing).map(({ table }) => table))].filter(
          (table) => !FILED.some((filed) => table.endsWith(filed)),
        );
        const last = steps.at(-1)?.write;
        const applied =
          last === "delete"
            ? "gone"
            : JSON.stringify([world.rooms.B, 0, last === "clear" ? null : spelled(memos[sealed])]);
        const holds =
          want !== "applied"
            ? answered === `rejected EMBEDDED_REJECTED${want === "moved" ? " moved" : ""}` &&
              after === before &&
              wrote.length === 0
            : answered === "none" && after === applied;
        if (!holds)
          wrong.push(
            `${steps.map((step) => `${step.nested ? "nested " : ""}${step.write}`).join(", ")} of a memo sealed ${sealed} on a row of ${from} (${roots.join(" and ")}${placed === undefined ? "" : ", moved there by a plain write"}) answered ${answered}, left ${after} and wrote ${wrote.join(", ")}, wanted ${want}`,
          );
      }
      if (wrong.length > 0) this.#red("refused", `a pushed envelope: ${wrong.join("; ")}`);
    });
  }

  /** The sender handle of room `room`'s record in case `at`. */
  static #handle(this: void, at: number, room: number): Uint8Array {
    return new Uint8Array([room, at & 255, at >> 8, 0, 0, 0, 0, 1]);
  }

  /** docs/spec/fields/sealed.yaml, Envelope: a header, a sender handle and a body no key opens. */
  static #envelope(this: void, at: number, room: number): ArrayBuffer {
    const out = new Bytes();
    out.u32(2);
    out.u32(0);
    out.raw(Replay.#handle(at, room));
    out.raw(new Uint8Array(36));
    return out.finish().slice().buffer;
  }

  async seated(): Promise<Failure[]> {
    return await this.#judged(async () => {
      for (const metric of ["documentsRead", "documentsWritten"]) {
        const verdicts = new Set<boolean>();
        for (let most = 0; most <= 8; most += 1) {
          const keys = [this.#key(), this.#key()];
          const gone = this.#key();
          for (const key of [...keys, gone]) await this.#registry.mutation("notes:insert", { key });
          const ids = keys.map((key) => this.#row(key)._id);
          const counts = () =>
            [`${Transport.MODULE}/notes:idle`, "fields:collect"].map(
              (name) => this.#registry.called.get(name) ?? 0,
            );
          const before = counts();
          const answered = Registry.value(
            await this.#registry.mutation("notes:unseated", {
              ids,
              gone: this.#row(gone)._id,
              limits: { [metric]: most },
            }),
          );
          const [ran = 0, collected = 0] = counts().map((count, at) => count - (before[at] ?? 0));
          const kept = keys.filter((key) =>
            equalValues(Registry.value(this.#row(key).body ?? null), "seated"),
          ).length;
          verdicts.add(answered === true);
          const whole = ran === ids.length;
          if (
            answered === true
              ? !whole || collected !== 1 || kept !== ids.length
              : (!whole && (ran !== 0 || collected !== 0)) || kept !== 0
          )
            this.#red(
              "refused",
              `unseating within ${metric} ${most} ${answered === true ? "answered" : "failed"}, ran ${ran} of its ${ids.length} calls and ${collected} collection(s) and kept ${kept} of its ${ids.length} bodies, where one that ${answered === true ? "answers runs, collects and keeps them all" : "fails to seat a write runs and collects nothing past it"}`,
            );
        }
        if (verdicts.size !== 2)
          this.#red("refused", `unseating's ${metric} never both refused and admitted its writes`);
      }
    });
  }

  /** docs/spec/mutations/nested.yaml, Seated: a record whose run defers its patches, one of them
   * the deployment's validator refuses, answers nothing and keeps none of them, however many reads
   * its handler catches; with none refused, every one is kept. One whose handler leaves `room` bytes
   * of its reads is answered too, refused `limitExceeded` and none kept where the push's crossing
   * reads past them (docs/spec/runtime/limits/transactions.yaml, Replay), but where `reds/` lists
   * the whole push failing so instead (`thrown`). Answers the deferred patches its run walked, too. */
  async deferred(
    patches: number,
    reads: number,
    refused: number | undefined,
    room?: number,
  ): Promise<{ failures: Failure[]; walked: number; limited: boolean; thrown: boolean }> {
    let walked = 0;
    let limited = false;
    let thrown = false;
    const failures = await this.#judged(async () => {
      const { key, id, viewed } = await this.#grown();
      const keys = Array.from({ length: patches }, () => this.#key());
      for (const each of keys) await this.#registry.mutation("notes:insert", { key: each });
      const ids = this.#rows("key", keys).map((doc) => doc._id);
      const padding: string[] = [];
      while (room !== undefined && padding.length * PADDING < LIMITS.bytesRead)
        padding.push(
          await this.#store.write(
            async (ctx) =>
              await ctx.app.insert(App.PARENTS, { key, n: 0, pin: "p".repeat(PADDING) }),
          ),
        );
      const viewing = await this.#view(key, "body", new Map(), new Map());
      const body = `${viewed}y`;
      this.#counter += 1;
      const sent = {
        ...this.#sent(
          "deferring",
          { id, body, ids, reads, padding, room: room ?? 0 },
          this.#counter,
          key,
          false,
          [{ ...(await this.#held(viewing, "body", body, this.#counter)), argument: "body" }],
          undefined,
          () => undefined,
        ),
        asked: true as const,
      };
      const bad = refused === undefined ? undefined : ids[refused];
      const refusal = "Value does not match validator.";
      this.#store.validator = (_table, doc) => (doc._id === bad ? refusal : undefined);
      const entries: unknown = Reflect.get(Rows.prototype, "entries");
      if (typeof entries !== "function") throw new TypeError("Rows.prototype.entries is gone");
      Reflect.set(Rows.prototype, "entries", function* (this: Rows<unknown>) {
        for (const entry of Reflect.apply(entries, this, [])) {
          if (Reflect.has(Object(entry[2]), "stood")) walked += 1;
          yield entry;
        }
      });
      try {
        await this.#push([sent]);
      } catch (error) {
        const data = record(error instanceof ConvexError ? error.data : undefined);
        thrown =
          room !== undefined &&
          Replay.listed(CROSSED) !== undefined &&
          data?.code === "EMBEDDED_INADMISSIBLE" &&
          data.refusal === "limitExceeded" &&
          data.message === Limit.text("bytesRead");
        if (!thrown && !message(error).includes(refusal)) throw error;
      } finally {
        Reflect.set(Rows.prototype, "entries", entries);
        this.#store.validator = undefined;
      }
      const answered = this.#answers.get(sent.counter) ?? "nothing";
      const kept = this.#rows("_id", ids).filter((doc) => doc.label === "deferred").length;
      limited =
        room !== undefined && answered === "limitExceeded EMBEDDED_INADMISSIBLE limitExceeded";
      if (
        (answered === "nothing") !== (refused !== undefined || thrown) ||
        kept !== (refused === undefined && !limited && !thrown ? keys.length : 0)
      )
        this.#red(
          "refused",
          `deferring, the patch of row ${String(refused)} refused and ${reads} reads after it caught, answered ${answered} and kept ${kept} of its ${keys.length} labels, where plain Convex ${refused === undefined ? "keeps them all" : "refuses the call at that patch and keeps none"}`,
        );
    });
    return { failures, walked, limited, thrown };
  }

  /** docs/spec/fields/log.yaml, Snapshot; docs/spec/runtime/meta.yaml, Stale: a held text a nested
   * call alone writes, its push's stale reads on the transaction's own snapshot and on an older one,
   * folds into the row as the transaction began. */
  async relayed(): Promise<Failure[]> {
    return await this.#judged(async () => {
      for (const older of [0, 1]) {
        const { key, viewed } = await this.#grown();
        const sent = await this.#jot(key, ["body"], "y", undefined, "relayed");
        this.#registry.older = older;
        await this.#push([sent]);
        this.#registry.older = 0;
        const answered = this.#answers.get(sent.counter) ?? "nothing";
        const body = valueText(Registry.value(this.#row(key).body ?? null));
        if (answered !== "merge" || body !== `${viewed}y`)
          this.#red(
            "refused",
            `a held text a nested call alone wrote, its push reading a snapshot ${older} version(s) behind, was answered ${answered} and left ${body.length} characters of ${viewed.length + 1}`,
          );
        await this.#settle();
      }
    });
  }

  /** docs/spec/fields/log.yaml, Snapshot: a push of the first and the last of one started row's held
   * texts, as their refs sort, beside a push of the one between: the indexes either reads what the
   * other writes through, over which Convex would run the later again. */
  async beside(): Promise<{ failures: Failure[]; indexes: string[] }> {
    const indexes = new Set<string>();
    const failures = await this.#judged(async () => {
      const { key, id } = await this.#inserted();
      const names = ["body", NOTE, ...TEXTS]
        .map((name) => ({ name, ref: Lineage.ref(App.TABLE, id, name) }))
        .sort((a, b) => (a.ref < b.ref ? -1 : 1))
        .map(({ name }) => name);
      await this.#push([await this.#jot(key, names, "seed")]);
      await this.#settle();
      const pushed = async (named: readonly string[]) => {
        await this.#push([await this.#jot(key, named, "x")]);
        return this.#store.footprint;
      };
      const outer = await pushed([...names.slice(0, 1), ...names.slice(-1)]);
      const inner = await pushed(names.slice(1, 2));
      for (const read of [
        ...this.#store.overlap(outer.reads, inner.writes),
        ...this.#store.overlap(inner.reads, outer.writes),
      ])
        indexes.add(`${read.table}.${"index" in read ? read.index : "_id"}`);
    });
    return { failures, indexes: [...indexes].sort() };
  }

  /** docs/spec/runtime/limits/transactions.yaml, Replay: one record writing the held body of each of
   * `rows` rows, started by records of {@link STARTING} rows before it or holding no chunk, its
   * handler reading `reads` index ranges of its own, as `how` sends it: how it was answered, the rows it wrote, whether its push started a crossing for its
   * run beside the one that files a refusal, and how the device's next record was. */
  async strewn(rows: number, started: boolean, reads = 0, how: Sort = "sent"): Promise<Strewn> {
    let answered = "nothing";
    let kept = 0;
    let crossed = 0;
    let next: string | undefined;
    const failures = await this.#judged(async () => {
      const keys = Array.from({ length: rows }, () => this.#key());
      for (const key of keys) await this.#registry.mutation("notes:insert", { key });
      for (const [at, { _id }] of this.#rows("key", keys).entries()) {
        const key = keys[at];
        if (key !== undefined && typeof _id === "string") this.#ids.set(key, _id);
      }
      const strew = async (
        named: readonly string[],
        body: string,
        reads = 0,
        how: Sort = "sent",
      ): Promise<number> => {
        this.#counter += 1;
        const held: HeldSent[] = [];
        for (const key of named)
          held.push(
            await this.#held(
              await this.#view(key, "body", new Map(), new Map()),
              "body",
              body,
              this.#counter,
              true,
            ),
          );
        const ids = named.map((key) => this.#ids.get(key) ?? "");
        const sent = this.#sent(
          "strewing",
          { ids, body, reads, ...(how === "retiring" ? { retired: REPLICA } : {}) },
          this.#counter,
          named[0] ?? "",
          false,
          held,
          undefined,
          () => undefined,
        );
        const prepared = how === "prepared";
        this.#registry.older = prepared ? 1 : 0;
        try {
          await this.#push([
            { ...sent, asked: true as const, ...(prepared ? { prepared: true as const } : {}) },
          ]);
        } finally {
          this.#registry.older = 0;
        }
        return this.#counter;
      };
      for (let at = 0; started && at < rows; at += STARTING)
        await strew(keys.slice(at, at + STARTING), "a");
      const crossings = () => this.#registry.called.get("fields:push") ?? 0;
      crossed = -crossings();
      try {
        answered = this.#answers.get(await strew(keys, "ab", reads, how)) ?? "nothing";
      } finally {
        crossed += crossings();
      }
      kept = this.#rows("key", keys).filter(({ body }) => body === "ab").length;
      if (how === "retiring")
        next = this.#answers.get(await strew(keys.slice(0, 1), "abc")) ?? "nothing";
    });
    const filed = answered === LIMITED && crossed === 1;
    return { failures, answered, kept, crossed: !filed, ...(next === undefined ? {} : { next }) };
  }

  /** The most index ranges a handler of {@link strewn} reads that `within` holds of, found by
   * halving: `within` holds of a handler reading none and of no handler reading a transaction's. */
  async #edge(how: Sort, within: (run: Strewn) => boolean): Promise<number> {
    let low = 0;
    let high: number = LIMITS.indexRanges;
    while (high - low > 1) {
      const reads = (low + high) >> 1;
      if (within(await new Replay(this.seed).strewn(LIMITS.recordCommands, false, reads, how)))
        low = reads;
      else high = reads;
    }
    return low;
  }

  /** docs/spec/runtime/limits/transactions.yaml, Replay: a record of as many held texts as it may
   * hold, each a row's, merges where its handler reads all but what {@link STREWN} spends, and past that is
   * refused `limitExceeded`, writing nothing, at every room and never thrown, a refused run that
   * retired its own device leaving the device its next record (docs/spec/fields/log.yaml, Hold); and a
   * push reads no head of a field it does not name (docs/spec/fields/log.yaml, Snapshot). */
  async strewed(): Promise<Failure[]> {
    const { failures, indexes } = await new Replay(this.seed).beside();
    const red = (message: string): void => {
      failures.push({ step: 0, check: "refused", message });
    };
    const read = indexes.filter((index) => !SHARED.has(index));
    if (read.length > 0)
      red(`pushes of two fields of one row conflict on ${read.join(", ")}, which neither names`);
    for (const { started, each, once } of STREWN) {
      const merges = LIMITS.indexRanges - each * LIMITS.recordCommands - once;
      for (const reads of [merges, merges + 64, LIMITS.indexRanges]) {
        const rows = LIMITS.recordCommands;
        const run = await new Replay(this.seed).strewn(rows, started, reads);
        failures.push(...run.failures);
        if (run.failures.length > 0) continue;
        const merged = run.answered === "merge" && run.kept === rows;
        if (!merged && (run.answered !== LIMITED || run.kept !== 0))
          red(
            `a push of ${rows} fields reading ${reads} answered ${run.answered}, ${run.kept} kept`,
          );
        if (reads === merges && !merged)
          red(
            `a push of ${rows} ${started ? "started" : "unstarted"} fields, spending more than ${each} index ranges a field and ${once} beside them, was refused its handler's ${reads}`,
          );
      }
    }
    const unadmitted = (run: Strewn): boolean =>
      run.answered === "nothing" &&
      run.failures.some(({ message }) => message.includes(UNADMITTED));
    for (const how of ["sent", "retiring", "prepared"] as const) {
      const held = await this.#edge(how, (run) => run.answered === "merge" || unadmitted(run));
      const crossed = await this.#edge(how, (run) => run.crossed);
      const past = [held + 1, crossed, crossed + 1];
      for (let reads = held + LOADING; reads < crossed; reads += LOADING) past.push(reads);
      for (const reads of past) {
        const run = await new Replay(this.seed).strewn(LIMITS.recordCommands, false, reads, how);
        if (
          run.answered !== LIMITED ||
          run.kept !== 0 ||
          (how === "retiring" && run.next !== "merge")
        )
          red(
            `a push (${how}) reading ${reads}, past the ${held} its crossing holds and of the ${crossed} it starts within, answered ${run.answered}, ${run.kept} kept, and its device's next record ${run.next ?? "nothing"}: ${run.failures.map(({ message }) => message).join("; ")}`,
          );
      }
    }
    const thrown = unadmitted(
      await new Replay(this.seed).strewn(LIMITS.recordCommands, false, 0, "retiring"),
    );
    if (thrown !== (Replay.listed(RETIRES) !== undefined))
      red(
        thrown
          ? "a push whose run retired its own device threw"
          : `no push whose run retired its own device threw: delete its row ${RETIRES} in bench/oracle/reds/`,
      );
    return failures;
  }

  /** docs/spec/runtime/limits/transactions.yaml, Replay: a push whose handler leaves its transaction
   * half a document to two documents of reads is answered, its writer's admission row holding a
   * receipt of 600 KB: some of them are refused, and each left a document or more merges, but where
   * `reds/` lists one refused. */
  async crossed(): Promise<Failure[]> {
    const failures: Failure[] = [];
    const ended = new Set<string>();
    for (const room of [0.5, 0.75, 1, 1.25, 1.5, 2]) {
      const run = await new Replay(this.seed).deferred(
        3,
        0,
        undefined,
        room * LIMITS.documentBytes,
      );
      failures.push(...run.failures);
      if (run.failures.length > 0) continue;
      const end = run.thrown ? "thrown" : run.limited ? "refused" : "merged";
      ended.add(room >= 1 && end === "refused" ? "narrowed" : end);
    }
    if (ended.has("narrowed") !== (Replay.listed(NARROWED) !== undefined))
      failures.push({
        step: 0,
        check: "refused",
        message: ended.has("narrowed")
          ? "a push of deferring left a document of reads or more was refused"
          : `every push of deferring left a document of reads merged: delete its row ${NARROWED} in bench/oracle/reds/`,
      });
    for (const each of ["merged", "refused"])
      if (!ended.has(each))
        failures.push({
          step: 0,
          check: "refused",
          message: `no push of deferring's rooms was ${each}`,
        });
    if (Replay.listed(CROSSED) !== undefined && !ended.has("thrown"))
      failures.push({
        step: 0,
        check: "refused",
        message: `every refusal of deferring's rooms was answered: delete its row ${CROSSED} in bench/oracle/reds/`,
      });
    return failures;
  }

  /** docs/spec/sync/pages.yaml, Caller, Chunked: an open of `knowing`, whose nested calls alone read
   * the caller's identity, says so and seals it: its set answers that caller and no other. */
  async knowing(): Promise<Failure[]> {
    return await this.#judged(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const path = `${Transport.READS}/notes:knowing`;
      const as = (subject: string) => {
        this.#registry.identity = {
          tokenIdentifier: `oracle|${subject}`,
          subject,
          issuer: "oracle",
        };
      };
      for (const over of [false, true])
        for (const thrown of [false, true]) {
          as("alice");
          const args = {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: { thrown, over, size: LIMITS.functionResultBytes / 2 },
          };
          const open = Registry.value(await this.#registry.query(path, args));
          const drawn = Replay.#drawn(open) ?? null;
          const own = await this.#chunk(path, args, drawn);
          as("bob");
          const other = await this.#chunk(path, args, drawn);
          const answered = [valueField(drawn, "caller"), own, other];
          const expect = [true, "answered", "EMBEDDED_INVALID_ARGUMENT"];
          if (JSON.stringify(answered) !== JSON.stringify(expect))
            this.#red(
              "refused",
              `knowing's open, its nested call ${over ? "two deep" : "one deep"} reading the caller's identity and ${thrown ? "throwing" : "answering nothing"}, sealed its caller, answered its own chunk 1 and another caller's as ${JSON.stringify(answered)}, not ${JSON.stringify(expect)}`,
            );
        }
    });
  }

  /** docs/spec/runtime/kernel.yaml, Bounded: a page of `long` past what a Convex value holds is
   * refused as Convex refuses the call, and one as full as it holds answered; so is each `long`
   * that `longer` calls, hosted and in a page, and each `longed` that `longest` calls, whose
   * write a refusal drops. */
  async bounded(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const key = this.#key();
      await this.#registry.mutation("notes:insert", { key });
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const expect = (name: string) => {
        const invalid = `Function notes.js:${name} return value invalid:`;
        return [
          "answered",
          `${invalid} Array length is too long (8193 > maximum length 8192)`,
          `${invalid} Object has too many fields (1025 > maximum number 1024)`,
          `${invalid} Array length is too long (8193 > maximum length 8192)`,
          `${invalid} Value is too nested (nested 65 levels deep > maximum nesting 64)`,
          `Function notes.js:${name} return value is too large (actual: 17.00 MiB, limit: 16 MiB)`,
          `Function notes.js:${name} return value is too large (actual: 16.12 MiB, limit: 16 MiB)`,
        ];
      };
      const opened = async (name: string, args: Record<string, Value>) =>
        await this.#landed(`${Transport.READS}/${name}`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: args,
        });
      const paged: string[] = [];
      for (const shape of LONG) {
        const page = await opened("notes:long", { shape });
        paged.push(
          valueField(page, "result") === undefined
            ? valueText(valueField(page, "refused") ?? valueField(page, "withheld") ?? null)
            : "answered",
        );
      }
      const longer = Registry.value(await this.#registry.query("notes:longer", {}));
      const within = valueField(await opened("notes:longer", {}), "result") ?? null;
      const { _id: id } = this.#row(key);
      const longest = Registry.value(await this.#registry.mutation("notes:longest", { id }));
      const { label } = this.#row(key);
      for (const [what, answered, expected] of [
        ["long's pages", paged, expect("long")],
        ["longer, hosted,", longer, expect("long")],
        ["longer, in a page,", within, expect("long")],
        ["longest", longest, expect("longed")],
        ["longest's row", label, "full"],
      ] as const)
        if (JSON.stringify(answered) !== JSON.stringify(expected))
          this.#red(
            "refused",
            `${what} ended ${JSON.stringify(answered)}, where Convex ends it ${JSON.stringify(expected)}`,
          );
    });
  }

  /** docs/spec/sync/pages.yaml, Chunked: the chunks of an open of `padded` over `rows` rows, padded
   * so its value sits just within Convex's return limit, or why it did not land whole. */
  async chunked(rows: number): Promise<number | Failure> {
    return await this.#quiet(async () => {
      let chunks = 0;
      try {
        await this.#guard(async () => {
          for (let at = 0; at < rows; at += 1)
            await this.#registry.mutation("notes:insert", { key: this.#key() });
          const paginationOpts = { numItems: rows, cursor: null };
          const bare = DocumentSize.value(
            Registry.value(await this.#registry.query("notes:padded", { paginationOpts, pad: 0 })),
          );
          const pad = Math.floor((LIMITS.functionResultBytes - 1024 - bare) / rows);
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const path = `${Transport.READS}/notes:padded`;
          const args = {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: { paginationOpts, pad },
          };
          const counted = Replay.#chunks(Registry.value(await this.#registry.query(path, args)));
          const whole = await this.#landed(path, args);
          const page = valueItems(valueField(valueField(whole, "result") ?? null, "page"));
          if (page.length !== rows)
            this.#fail(
              "refused",
              `padded's ${rows} rows answered ${counted} chunks of ${page.length} rows, not their rows whole`,
            );
          chunks = counted;
        });
        return chunks;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/queries/pagination.yaml, Single: `retried`, whose handler catches a paginate the
   * SDK refuses for its count and then paginates, answers its page hosted and as an open, as
   * Convex counts only the reads it journaled; `caught`, which catches a nested query's throw
   * after that query read its page and then paginates, is refused as a catch in one handler is;
   * `leafed`, a mutation paginating twice, answers both pages. */
  /** docs/spec/fields/lineage.yaml, Inline: `aliased` walks one parent's id as a parent and,
   * through a union with a string, as a block; the nested `child` it calls is handed the
   * parent's pair beside the block's. */
  async aliased(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const parent = Registry.value(
        await this.#registry.mutation("notes:parent", { key: this.#key() }),
      );
      await this.#registry.mutation("notes:aliased", { parent, key: this.#key() });
      const given = record(this.#registry.handed.get(`${Transport.MODULE}/notes:child`)?.given);
      const crossed = mutationTransportCrossing.decode(given?.[Transport.FIELD]);
      const named = "join" in crossed ? crossed.join.named : [];
      const tables = named.filter(({ id }) => id === parent).map(({ table }) => table);
      if (!tables.includes(App.PARENTS) || !tables.includes(App.BLOCKS))
        this.#red(
          "refused",
          `a parent's id walked as a parent and a block handed its nested call the pairs of ${JSON.stringify(tables)}, not both tables`,
        );
    });
  }

  async retried(): Promise<Failure[]> {
    return await this.#judged(async () => {
      await this.#registry.mutation("notes:insert", { key: this.#key() });
      const args = { paginationOpts: { numItems: 1, cursor: null } };
      const hosted = Registry.value(await this.#registry.query("notes:retried", args));
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const open = await this.#landed(`${Transport.READS}/notes:retried`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: args,
      });
      if (
        valueItems(valueField(hosted, "page")).length !== 1 ||
        valueField(open, "refused") !== undefined
      )
        this.#red(
          "refused",
          `retried's page after a refused paginate answered ${JSON.stringify(hosted, int64s).slice(0, 200)} hosted, ${JSON.stringify(open, int64s).slice(0, 200)} as an open, not its row`,
        );
      const leafed = Registry.value(await this.#registry.mutation("notes:leafed", {}));
      if (leafed !== 2)
        this.#red(
          "refused",
          `leafed's two pages in one mutation answered ${JSON.stringify(leafed, int64s).slice(0, 200)}, not 2 rows`,
        );
      const caught = await this.#landed(`${Transport.READS}/notes:caught`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: args,
      });
      if (valueField(caught, "refused") !== undefined)
        this.#red(
          "refused",
          `caught's page after catching a nested query's throw past its read page answered ${JSON.stringify(caught, int64s).slice(0, 300)}, refused where Convex drops a throwing call's journal`,
        );
    });
  }

  /** docs/spec/sync/peers.yaml, Superseded: `tally`, claiming a foreign room record's `n` it
   * writes one past what its nested `tallied` read, and `thenned`, claiming the `then` it writes
   * one past what it read, hand the component those reads, so neither claim reads as blind;
   * `told`, overwriting `then` without reading it, hands none, though a promise resolving its rows
   * probes their `then`; `retally`, claiming the `n` it writes past the throw of the nested call
   * that read it and threw on it, an `Error`, a `ConvexError` or a string, hands the component
   * that read and catches what plain Convex's caller catches; and each hands every read past
   * {@link LIMITS.arrayItems} cells. */
  async tallied(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { room, id } = await this.#tally();
          const probes = LIMITS.arrayItems + 1;
          const checks: [Claimed, Record<string, Value>, string, boolean][] = [
            ["tally", { id }, "n", true],
            ["tally", { id, probes }, "n", true],
            ["tally", { id, lazy: "getter" }, "n", true],
            ["tally", { id, lazy: "symbol" }, "n", false],
            ["tally", { id, lazy: "sliced" }, "n", false],
            ["recount", { id }, "n", true],
            ["recount", { id, thrown: true }, "n", true],
            ["recount", { id, lazy: "getter" }, "n", true],
            ["recount", { id, lazy: "symbol" }, "n", false],
            ["recount", { id, lazy: "sliced" }, "n", false],
            ["recount", { id, none: true }, "n", true],
            ["recount", { id, brim: LIMITS.functionResultBytes }, "n", true],
            [
              "recount",
              { id, brim: LIMITS.functionResultBytes - 2, heavy: await this.#heavy() },
              "n",
              true,
            ],
            [
              "recount",
              {
                id,
                brim: LIMITS.functionResultBytes - 2,
                padding: LIMITS.functionArgumentBytes - 4000,
                polls: 1000,
              },
              "n",
              true,
            ],
            ["thenned", { id }, "then", true],
            ["told", { id }, "then", false],
          ];
          for (const [thrown, probed] of [
            ["error", undefined],
            ["convex", undefined],
            ["string", undefined],
            ["convex", probes],
          ] as const) {
            const expect = valueText(
              Registry.value(await this.#registry.mutation(`${App.PLAIN}:retally`, { thrown })),
            );
            checks.push([
              "retally",
              { id, thrown, expect, ...(probed === undefined ? {} : { probes: probed }) },
              "n",
              true,
            ]);
          }
          // V8's `NoSideEffectsToString` (src/objects/objects.cc): an array's own `toString` is no
          // `Object.prototype.toString`, so `[object Array]`; an accessor `constructor` is no data
          // property, unread, so `[object Object]`.
          // A `Date`'s and a `RegExp`'s own `toString` likewise, so their `class_name`. A proxy V8
          // spells by its target, its traps convex-js's `serializeConvexErrorData` calls: its one
          // `in` test, and for a tagged one its data read twice and its data and symbol set. A
          // tagged object whose data getter throws throws that; an untagged `Error`'s data is
          // dropped; an `Error` of no prototype is no `Error` to convex-backend; an empty tag
          // spells empty. Each as the pinned convex-local-backend answers.
          for (const [thrown, spelling] of [
            ["array", "[object Array]"],
            ["getter", "[object Object]"],
            ["date", "[object Date]"],
            ["regexp", "[object RegExp]"],
            ["proxy", "[object trapped has]"],
            [
              "tagged",
              "[object trapped has,get,get,set,getOwnPropertyDescriptor,defineProperty,set,getOwnPropertyDescriptor,defineProperty]",
            ],
            ["unread", "Error: getter"],
            ["untagged", "Error: m"],
            ["protoless", "m"],
            ["blank", "[object ]"],
            ["read", "TypeError: Cannot set property data of #<Object> which has only a getter"],
            ["keyless", "Error: m"],
          ] as const)
            checks.push([
              "retally",
              { id, thrown, expect: `Error Uncaught ${spelling}` },
              "n",
              true,
            ]);
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          for (const thrown of ["error", "convex", "string", "reworded"] as const) {
            const expect = valueText(
              Registry.value(await this.#registry.query(`${App.PLAIN}:spelt`, { thrown })),
            );
            const hosted = valueText(
              Registry.value(await this.#registry.query("notes:spelt", { thrown })),
            );
            const paged = valueText(
              valueField(
                await this.#landed(`${Transport.READS}/notes:spelt`, {
                  [Transport.READ]: { kind: "open" },
                  [Transport.ARGS]: { thrown },
                }),
                "result",
              ),
            );
            if (hosted !== expect || paged !== expect)
              this.#fail(
                "refused",
                `spelt caught ${hosted} hosted and ${paged} in a page of its nested ${thrown} throw, where plain Convex catches ${expect}`,
              );
          }
          for (const [kind, args, cell, reads] of checks) {
            const read = await this.#claimed(kind, args, id, room, cell);
            const named = [
              `${App.TALLIES}\u0000${id}\u0000${cell}`,
              `${App.TALLIES}\u0000${id}\u0000`,
            ];
            const said = `${kind} ${JSON.stringify(args).slice(0, 200)}`;
            if (read === undefined)
              this.#fail("threw", `${said}'s run answered the component no room naming its claim`);
            else if (read.some((each) => named.includes(each)) !== reads)
              this.#fail(
                "refused",
                `${said}'s claimed write of ${id}'s ${cell}, ${reads ? "derived from a read of it" : "written blind"}, answered the component a read of ${JSON.stringify(read.slice(0, 8))}`,
              );
          }
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** `count` rows of `notes`, each with a 900 KiB label of `fill`. */
  async #heavy(count = 10, fill = "x"): Promise<string[]> {
    const ids: string[] = [];
    for (let at = 0; at < count; at += 1) {
      const key = this.#key();
      await this.#registry.mutation("notes:insert", { key });
      const heavy = this.#store
        .docs(this.#store.scoped(App.TABLE))
        .find((doc) => doc.key === key)?._id;
      if (typeof heavy !== "string")
        throw new EmbeddedInvariantError("oracle: the insert left no row");
      await this.#registry.mutation("notes:label", { id: heavy, label: fill.repeat(900 * 1024) });
      ids.push(heavy);
    }
    await this.#registry.mutation(App.PUSH, {
      request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
    });
    return ids;
  }

  /** docs/spec/sync/pages.yaml, Nested: `check`'s call answered as plain Convex's does, or refused
   * typed at a bound `reds/` lists for it (side `replay`). */
  #bounded(check: string, answered: unknown, said: string): void {
    const listed = Replay.listed(check) !== undefined;
    if (answered === "answered") {
      if (listed)
        this.#red(
          "refused",
          `${said} answered as plain Convex's: delete its row ${check} in bench/oracle/reds/`,
        );
      return;
    }
    if (!listed || answered !== "limitExceeded")
      this.#red(
        "refused",
        `${said} answered ${JSON.stringify(answered)}, where plain Convex answers`,
      );
  }

  /** docs/spec/fields/sealed.yaml, Looked: a call naming a row its caller was shown nothing of
   * answers as one naming no row, unless `reds/` lists `check` (side `replay`). */
  #alike(check: string, said: string, [row, none]: readonly [string, string]): void {
    const listed = Replay.listed(check) !== undefined;
    if (row === none) {
      if (listed)
        this.#fail(
          "refused",
          `${said} answered alike: delete its row ${check} in bench/oracle/reds/`,
        );
    } else if (!listed) this.#fail("refused", `${said} answered ${row}, its twin ${none}`);
  }

  /** The listed row of `check` (side `replay`). */
  static listed(this: void, check: string): Json | undefined {
    return LISTED.find((row) => row.side === "replay" && row.check === check);
  }

  /** The read cells a push of `kind` claiming `cell` of tally `id` hands the component in its one
   * crossing (docs/spec/fields/log.yaml, Hold), or `undefined` where it names no room with a claim. */
  async #claimed(
    kind: Claimed,
    args: Record<string, Value>,
    id: string,
    room: string,
    cell: string,
  ): Promise<string[] | undefined> {
    const handed: unknown[] = [];
    this.#registry.handing = (called, given) => {
      if (this.#registry.component(called)) handed.push(given);
    };
    this.#counter += 1;
    try {
      await this.#push([
        {
          ...this.#sent(kind, args, this.#counter, this.#key(), false, [], undefined, () => {}),
          asked: true,
          claims: [
            {
              writer: "e3".repeat(16),
              counter: 1,
              frame: { room, header: new ArrayBuffer(0), signature: new ArrayBuffer(0) },
              cells: [{ table: App.TALLIES, rowId: id, cell }],
            },
          ],
        },
      ]);
    } finally {
      this.#registry.handing = undefined;
    }
    const rooms = handed.flatMap((args) => {
      const found: Value[] = [];
      const walk = (value: Value): void => {
        if (valueField(value, "claims") !== undefined && valueField(value, "read") !== undefined)
          found.push(value);
        for (const each of Array.isArray(value)
          ? value
          : typeof value === "object" && value !== null && !(value instanceof ArrayBuffer)
            ? Object.values(value)
            : [])
          walk(each);
      };
      walk(Registry.value(args));
      return found;
    });
    if (rooms.length === 0) return undefined;
    return rooms
      .flatMap((each) => valueItems(valueField(each, "read") ?? []))
      .flatMap((each) => (Array.isArray(each) ? each : [each]))
      .map((each) =>
        ["table", "id", "cell"].map((key) => valueText(valueField(each, key) ?? "")).join("\u0000"),
      );
  }

  /** docs/spec/queries/pagination.yaml, Journal: a query no subscription runs carries no journal,
   * so a page of one row asked after a page of two answers one. */
  async journaled(): Promise<Failure[]> {
    return await this.#judged(async () => {
      for (const key of [this.#key(), this.#key()])
        await this.#registry.mutation("notes:insert", { key });
      const listed = async (numItems: number): Promise<number> =>
        valueItems(
          valueField(
            Registry.value(
              await this.#registry.query("notes:listed", {
                paginationOpts: { numItems, cursor: null },
                fail: false,
              }),
            ),
            "page",
          ),
        ).length;
      const two = await listed(2);
      const one = await listed(1);
      if (two !== 2 || one !== 1)
        this.#red(
          "refused",
          `listed's page of two then of one answered ${two} and ${one} rows, not 2 and 1`,
        );
    });
  }

  /** docs/spec/runtime/client.yaml, Scanned: a page that reads its last row as it reaches its
   * `maximumRowsRead` is done, as Convex's index range finds no next row before it counts one. */
  async exhausted(): Promise<Failure[]> {
    return await this.#judged(async () => {
      for (let row = 0; row < 4; row += 1)
        await this.#registry.mutation("notes:insert", { key: this.#key() });
      const page = Registry.value(
        await this.#registry.query("notes:listed", {
          paginationOpts: { numItems: 10, cursor: null, maximumRowsRead: 4 },
          fail: false,
        }),
      );
      const rows = valueItems(valueField(page, "page")).length;
      const done = valueField(page, "isDone");
      const status = valueField(page, "pageStatus");
      if (rows !== 4 || done !== true || status !== "SplitRecommended")
        this.#red(
          "refused",
          `four rows read at maximumRowsRead 4 answered ${rows} rows, isDone ${JSON.stringify(done)} and ${JSON.stringify(status)}, not 4, true and SplitRecommended`,
        );
    });
  }

  /** docs/spec/runtime/client.yaml, Scanned: a page its byte limit cut reads through its last row
   * and no further, so a row written past it lands in none of its reads, however few rows it held. */
  async cut(): Promise<Failure[]> {
    return await this.#judged(async () => {
      await this.#registry.mutation("notes:insert", { key: this.#key() });
      const page = Registry.value(
        await this.#registry.query("notes:listed", {
          paginationOpts: { numItems: 10, cursor: null, maximumBytesRead: 1 },
          fail: false,
        }),
      );
      const status = valueField(page, "pageStatus");
      const reads = this.#store.queried;
      const version = this.#store.now;
      await this.#registry.mutation("notes:insert", { key: this.#key() });
      const overlaps = this.#store.overlap(reads, this.#store.since(version)).length;
      if (status !== "SplitRequired" || overlaps !== 0)
        this.#red(
          "refused",
          `one row read at maximumBytesRead 1 answered ${JSON.stringify(status)} and a row written past it landed in ${overlaps} of its reads, not SplitRequired and none`,
        );
    });
  }

  /** docs/spec/queries/pagination.yaml, Grown: an open of `repeated`, whose handler returns one
   * 900 KiB row 20 times, past Convex's return limit, refused `limitExceeded` though its answer
   * carries the row once. */
  async repeated(): Promise<Failure[]> {
    return await this.#judged(async () => {
      const key = this.#key();
      await this.#registry.mutation("notes:insert", { key });
      const page = Registry.value(
        await this.#registry.query("notes:padded", {
          paginationOpts: { numItems: 1, cursor: null },
          pad: 0,
        }),
      );
      const id = valueText(valueField(valueItems(valueField(page, "page"))[0] ?? null, "_id"));
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const bulk = DocumentSize.value(
        Registry.value(await this.#registry.query("notes:bulky", { id, pad: 0 })),
      );
      const near = LIMITS.functionResultBytes - bulk - 8;
      const hosted = Registry.value(await this.#registry.query("notes:bulked", { id, pad: near }));
      const bulked = await this.#landed(`${Transport.READS}/notes:bulked`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { id, pad: near },
      });
      if (hosted !== near || valueField(bulked, "refused") !== undefined)
        this.#red(
          "refused",
          `bulked's nested value 8 bytes within Convex's return limit answered ${JSON.stringify(hosted)} hosted, ${JSON.stringify(bulked, int64s).slice(0, 300)} as an open, not ${near} both`,
        );
      const shadows = await this.#landed(`${Transport.READS}/notes:shadows`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { id },
      });
      const stored = valueItems(valueField(shadows, "changes") ?? []).find(
        (change) => valueField(change, "rowId") === id,
      );
      if (valueField(valueField(stored ?? null, "fields") ?? null, "key") === "edited")
        this.#red(
          "refused",
          `shadows' nested [edited row, row] stored the edited copy as its row: ${JSON.stringify(stored, int64s).slice(0, 300)}`,
        );
      const deeper = await this.#landed(`${Transport.READS}/notes:deeper`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { depth: LIMITS.valueNesting },
      });
      if (valueField(deeper, "refused") !== undefined)
        this.#red(
          "refused",
          `deeper's nested value ${LIMITS.valueNesting} deep, which Convex carries, answered ${JSON.stringify(deeper, int64s).slice(0, 300)}`,
        );
      const opened = async (name: string) =>
        await this.#landed(`${Transport.READS}/notes:${name}`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: {},
        });
      const fell = await opened("fell");
      if (valueField(fell, "result") !== true)
        this.#red(
          "refused",
          `fell's nested query falling through returns v.null() answered ${JSON.stringify(fell, int64s).slice(0, 300)}, not true as Convex's null`,
        );
      const widened = await opened("widened");
      if (valueText(valueField(widened, "refusal") ?? null) !== "limitExceeded")
        this.#red(
          "refused",
          `widened's nested value of 8,193 items under v.any() answered ${JSON.stringify(widened, int64s).slice(0, 300)}, not limitExceeded`,
        );
      const siblings = await opened("siblings");
      if (valueField(siblings, "result") !== "answered")
        this.#red(
          "refused",
          `siblings' nested query reading nothing under one index range answered ${JSON.stringify(siblings, int64s).slice(0, 300)}, where plain Convex answers it`,
        );
      const budgeted = Registry.value(await this.#registry.mutation("notes:budgeted", {}));
      if (budgeted !== "answered")
        this.#red(
          "refused",
          `budgeted's nested mutation reading nothing under one index range answered ${JSON.stringify(budgeted, int64s)}, where plain Convex answers it`,
        );
      for (const [cap, expected] of [
        [0, Limit.text("databaseQueries")],
        [1, "answered"],
      ] as const) {
        const validating = this.#key();
        const validated = await this.#registry
          .mutation(`${App.PLAIN}:validated`, { key: validating, cap })
          .then(Registry.value, (error: unknown) => `lost: ${String(error)}`);
        if (
          validated !== expected ||
          this.#store.lost !== undefined ||
          !this.#store.docs(this.#store.scoped("notes")).some((doc) => doc.key === validating)
        )
          this.#red(
            "refused",
            `validated's call of a module its caller's cap of ${cap} leaves ${cap} index range(s) to load answered ${JSON.stringify(validated, int64s).slice(0, 300)}, where plain Convex's ${cap === 0 ? "fails, is caught" : "answers"} and its caller commits`,
          );
      }
      const overran = await opened("overran");
      if (
        valueText(valueField(overran, "code") ?? null) !== "EMBEDDED_INADMISSIBLE" ||
        valueText(valueField(overran, "refusal") ?? null) !== "limitExceeded"
      )
        this.#red(
          "refused",
          `overran's nested query reading three index ranges within one answered ${JSON.stringify(overran, int64s).slice(0, 300)}, not EMBEDDED_INADMISSIBLE limitExceeded`,
        );
      const metered = await opened("metered");
      if (Number(valueField(metered, "result") ?? 0) < 3)
        this.#red(
          "refused",
          `metered's metrics read after its nested query began, which reads three index ranges, answered ${JSON.stringify(metered, int64s).slice(0, 300)}, not the three spent`,
        );
      const outlived = await this.#landed(`${Transport.READS}/notes:outlived`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { id },
      });
      if (valueField(outlived, "result") !== 1 || valueField(outlived, "withheld") !== undefined)
        this.#red(
          "refused",
          `outlived, returning while its nested query still reads a row by id it does not return, answered ${JSON.stringify(outlived, int64s).slice(0, 300)}, not 1 with no mark`,
        );
      const brim = LIMITS.functionResultBytes - DocumentSize.value("");
      for (const [size, expect, drawn] of [
        [brim, "answered", undefined],
        [brim, "answered", "own"],
        [brim, "answered", "nested"],
        [brim + 1, "limitExceeded", undefined],
      ] as const) {
        const args = { id, size, ...(drawn === undefined ? {} : { drawn }) };
        const hosted = Registry.value(await this.#registry.query("notes:brims", args));
        const brims = await this.#landed(`${Transport.READS}/notes:brims`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: args,
        });
        if (hosted !== expect || valueField(brims, "result") !== expect)
          this.#red(
            "refused",
            `brims, catching a nested value of ${size === brim ? "exactly" : "one byte past"} Convex's return limit beside the row its run read${drawn === undefined ? "" : `, a Math.random draw of ${drawn === "own" ? "its own" : "its nested query's"} among it`}, answered ${JSON.stringify(hosted)} hosted and ${JSON.stringify(brims, int64s).slice(0, 300)} as an open, not ${expect} as plain Convex's`,
          );
      }
      const zeroed = await opened("zeroed");
      if (valueField(zeroed, "result") !== "limitExceeded")
        this.#red(
          "refused",
          `zeroed, catching a nested value past Convex's return limit whose JSON text is within it, answered ${JSON.stringify(zeroed, int64s).slice(0, 300)}, not limitExceeded`,
        );
      const value = LIMITS.functionResultBytes - DocumentSize.value("");
      const convex = LIMITS.functionArgumentBytes - DocumentSize.value([{ s: "", size: value }]);
      const largest = Number.MAX_SAFE_INTEGER;
      const counts = Limit.METRICS.map(() => largest);
      /** docs/spec/sync/pages.yaml, Nested: the framing a nested query of `handing` may carry beside
       * its arguments, every number at its largest: its token, draw, chunk, spare, its caller's
       * metrics, a run again's tape of the first run's one reading (the page's own, where open),
       * the deployment's module mask and, where open, its component path, call chain and keyring. */
      const framing = (open: boolean) =>
        DocumentSize.value([
          {
            [Transport.ARGS]: {},
            [Transport.FIELD]: nestedQueryCrossing.encode({
              token: "0".repeat(32),
              drawn: { seed: largest, clock: largest, upTo: BigInt(largest) },
              framed: {
                chunk: largest,
                spare: largest,
                seen: { used: counts, remaining: counts },
                tape: open ? [largest] : [],
              },
              ...(open
                ? {
                    transport: {
                      installation: INSTALLATION,
                      stack: ["notes:handing"],
                      page: true,
                      keys: { caps: new ArrayBuffer(32) },
                    },
                  }
                : {}),
              loaded: "0".repeat(2 * MASK),
            }),
          },
        ]) - DocumentSize.value([{}]);
      for (const open of [false, true]) {
        const path = open ? "open" : "hosted";
        const handed = async (pad: number, known?: ArrayBuffer) =>
          open
            ? valueField(
                await this.#landed(`${Transport.READS}/notes:handing`, {
                  [Transport.READ]: { kind: "open", ...(known === undefined ? {} : { known }) },
                  [Transport.ARGS]: { pad, size: value },
                }),
                "result",
              )
            : Registry.value(await this.#registry.query("notes:handing", { pad, size: value }));
        const edge = await handed(convex);
        if (edge !== "answered" && edge !== "limitExceeded")
          this.#red(
            "refused",
            `handing, ${path}, catching a nested query of a value at Convex's return limit handed arguments at Convex's argument limit, answered ${JSON.stringify(edge)}, not answered or the limit its handler catches`,
          );
        const past = await handed(convex + 1);
        if (past !== "limitExceeded")
          this.#red(
            "refused",
            `handing, ${path}, catching a nested query handed arguments one byte past Convex's argument limit, answered ${JSON.stringify(past)}, not a typed limitExceeded`,
          );
        let [low, high] = [convex - 4096, convex + 1];
        if ((await handed(low)) !== "answered")
          return this.#red(
            "refused",
            `handing, ${path}, refused arguments 4 KiB within Convex's argument limit`,
          );
        while (high - low > 1) {
          const mid = Math.floor((low + high) / 2);
          if ((await handed(mid)) === "answered") low = mid;
          else high = mid;
        }
        const bound = framing(open);
        this.#bounded(
          `ended handing framed ${path}`,
          await handed(convex - bound),
          `handing, ${path}, catching a nested query of a value whose answer needs more than one return, handed arguments ${bound} bytes within Convex's argument limit, the framing docs/spec/sync/pages.yaml, Nested states (it answers ${convex - low} bytes within),`,
        );
        const beyond = await handed(low + 1);
        if (beyond !== "limitExceeded")
          this.#red(
            "refused",
            `handing, ${path}, catching a nested query of a value whose answer needs more than one return, handed arguments one byte past the most it answers (${convex - low} bytes within Convex's argument limit), answered ${JSON.stringify(beyond)}, not a typed limitExceeded on every call`,
          );
        if (open)
          this.#bounded(
            "ended handing asked",
            await handed(convex - bound, new ArrayBuffer(8000)),
            `handing, open, a page naming 1,000 rows it holds, its nested query handed arguments ${bound} bytes within Convex's argument limit, as its query's own ask stays with the page (docs/spec/sync/pages.yaml, Nested),`,
          );
      }
      const systemed = await opened("systemed");
      if (valueField(systemed, "result") !== true)
        this.#red(
          "refused",
          `systemed's system read after a nested query began answered ${JSON.stringify(systemed, int64s).slice(0, 300)}, not after that query answered`,
        );
      await this.#registry.mutation("notes:label", { id, label: "x".repeat(900 * 1024) });
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const answer = await this.#landed(`${Transport.READS}/notes:repeated`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { id, times: 20 },
      });
      if (valueText(valueField(answer, "refusal")) !== "limitExceeded")
        this.#red(
          "refused",
          `repeated's 20 copies of a 900 KiB row answered ${JSON.stringify(answer, int64s).slice(0, 300)}, not limitExceeded`,
        );
      const ids = await this.#heavy();
      const weighs = await this.#landed(`${Transport.READS}/notes:weighs`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { ids, size: LIMITS.functionResultBytes - 2 },
      });
      this.#bounded(
        "ended weighs",
        valueField(weighs, "result"),
        `weighs, catching a nested value at Convex's return limit whose run read ten 900 KiB rows, answered ${JSON.stringify(weighs, int64s).slice(0, 300)}`,
      );
      const escaped = await this.#landed(`${Transport.READS}/notes:weighs`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { ids: await this.#heavy(4, "\u0001"), size: 1 },
      });
      if (valueField(escaped, "result") !== "answered")
        this.#red(
          "refused",
          `weighs, catching a one-character nested value whose run read four 900 KiB rows its JSON spells six times larger, answered ${JSON.stringify(escaped, int64s).slice(0, 300)}, not as plain Convex's`,
        );
      for (const given of [
        {},
        { read: 1 },
        { read: 2 },
        ...["used", "left", "queries"].flatMap((metered) => [
          { metered },
          { metered, read: 2 },
          { metered, other: ids[0] },
        ]),
      ]) {
        const drawers = await this.#landed(`${Transport.READS}/notes:drawers`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { id, size: LIMITS.functionResultBytes - 200, ...given },
        });
        if (valueField(drawers, "result") !== "answered")
          this.#red(
            "refused",
            `drawers ${JSON.stringify(given)}, catching a nested value of two chunks with a Math.random getter, answered ${JSON.stringify(drawers, int64s).slice(0, 300)}, not as plain Convex's`,
          );
      }
      for (const [check, polls, padded] of [
        ["ended drawers spent", 15, LIMITS.functionArgumentBytes - 2000],
        ["ended drawers replay", 1000, LIMITS.functionArgumentBytes - 4000],
      ] as const) {
        const drawers = await this.#landed(`${Transport.READS}/notes:drawers`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: {
            id,
            size: LIMITS.functionResultBytes - 200,
            metered: "queries",
            padded,
            polls,
          },
        });
        this.#bounded(
          check,
          valueField(drawers, "result"),
          `drawers, catching a nested value of two chunks whose nested spent, handed arguments ${LIMITS.functionArgumentBytes - padded} bytes within Convex's argument limit, read its metrics ${polls} times more`,
        );
      }
      const polled = await this.#landed(`${Transport.READS}/notes:polled`, {
        [Transport.READ]: { kind: "open" },
        [Transport.ARGS]: { times: 1_900_000 },
      });
      this.#bounded(
        "ended polled",
        valueField(polled, "result"),
        "polled, catching a nested query that read its metrics 1,900,000 times",
      );
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Query: an open of `skimmed`, whose handler spends
   * every index range `PAGE_LIMITS` leaves it before its page, answered its page, and one whose
   * handler reads one range more beside its page refused `limitExceeded`. */
  async skimmed(): Promise<Failure[]> {
    return await this.#judged(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      const open = async (sibling: boolean) => {
        const answer = await this.#landed(`${Transport.READS}/notes:skimmed`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { paginationOpts: { numItems: 1, cursor: null }, sibling },
        });
        return answer;
      };
      const within = await open(false);
      if (valueField(within, "result") === undefined)
        this.#red(
          "refused",
          `skimmed answered ${JSON.stringify(within, int64s).slice(0, 300)}, its page refused`,
        );
      const beyond = await open(true);
      if (
        record(JSON.parse(valueText(valueField(beyond, "data")) || "null"))?.refusal !==
        "limitExceeded"
      )
        this.#red(
          "refused",
          `skimmed with a sibling range answered ${JSON.stringify(beyond, int64s).slice(0, 300)}, not limitExceeded`,
        );
    });
  }

  /** docs/spec/runtime/limits/transactions.yaml, Text, Query: an open of `topped`, whose handler
   * reads index ranges until its metrics show none left, answered where it then stops or reads a
   * page, its metrics never past Convex's limit, and refused `limitExceeded` where it reads one
   * range more, as plain Convex refuses that read. */
  async topped(): Promise<Failure[]> {
    return await this.#judged(async () => {
      await this.#registry.mutation(App.PUSH, {
        request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
      });
      for (const beyond of ["nothing", "page", "range"] as const) {
        const answer = await this.#landed(`${Transport.READS}/notes:topped`, {
          [Transport.READ]: { kind: "open" },
          [Transport.ARGS]: { beyond },
        });
        const refused = record(JSON.parse(valueText(valueField(answer, "data")) || "null"));
        if (
          beyond === "range"
            ? refused?.refusal !== "limitExceeded"
            : valueField(answer, "result") !== "within"
        )
          this.#red(
            "refused",
            `topped, reading ${beyond} once its metrics show no index range left, answered ${JSON.stringify(answer, int64s).slice(0, 300)}, not ${beyond === "range" ? "limitExceeded" : "metrics within Convex's limit"}`,
          );
      }
    });
  }

  /** docs/spec/errors/codes.yaml, Forged: a page of `listed`, whose handler throws a `ConvexError`
   * naming `EMBEDDED_COMMIT_INDETERMINATE`, answered the application's error, no code of it. */
  async listed(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const answer = await this.#landed(`${Transport.READS}/notes:listed`, {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: { paginationOpts: { numItems: 1, cursor: null }, fail: true },
          });
          const page = answer;
          const code = valueField(page, "code");
          const data = valueText(valueField(page, "data"));
          if (
            code !== undefined ||
            data !== JSON.stringify({ code: "EMBEDDED_COMMIT_INDETERMINATE" })
          )
            this.#fail(
              "refused",
              `listed answered ${JSON.stringify(page, int64s).slice(0, 300)}, the application's error refused`,
            );
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/queries/watches.yaml, Arguments: `notes:echoed`, which declares no arguments, and
   * its read take arguments it never named and hand them to its handler, as plain Convex's
   * `echoed` does, and so does `notes:echo`, called and pushed, as plain Convex's `echo`. */
  async echoed(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const plain = await this.#answer(`${App.PLAIN}:echoed`, ECHOED);
          const echoed = await this.#answer("notes:echoed", ECHOED);
          const read = await this.#answer(`${Transport.READS}/notes:echoed`, {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: ECHOED,
          });
          if (echoed !== plain || !read.includes(plain))
            this.#fail(
              "refused",
              `notes:echoed answered ${echoed} and its read ${read.slice(0, 300)}, plain Convex's ${plain}`,
            );
          const control = await this.#answer(`${App.PLAIN}:echo`, ECHOED, "mutation");
          const echo = await this.#answer("notes:echo", ECHOED, "mutation");
          if (echo !== control)
            this.#fail("refused", `notes:echo answered ${echo}, plain Convex's ${control}`);
          this.#counter += 1;
          await this.#push([
            this.#sent(
              "echo",
              ECHOED,
              this.#counter,
              this.#key(),
              false,
              [],
              undefined,
              () => undefined,
            ),
          ]);
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Collected: a device's edit of a held text whose row the deployment
   * deleted since, its handler returning where the row is missing, is answered as plain Convex
   * answers it, and starts the pass that leaves no chunk document of the text: one never edited, and
   * one a device's edit grew; and a device's delete of the row starts it at once. */
  async mended(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          for (const [grown, late] of [
            [false, true],
            [true, true],
            [true, false],
          ]) {
            const { key, id } = grown ? await this.#grown() : await this.#inserted();
            const gone = (rows: Map<string, Row>) => void rows.delete(key);
            if (late) {
              const edit = { ...(await this.#jot(key, ["body"], "x")), name: "mend" as const };
              await this.#store.write(async (ctx) => {
                await ctx.app.delete("notes", id);
              });
              gone(this.#model);
              await this.#push([edit]);
            } else {
              this.#counter += 1;
              await this.#push([
                this.#sent("remove", { key }, this.#counter, key, false, [], undefined, gone),
              ]);
            }
            await this.#settle();
            const field = Lineage.ref(App.TABLE, id, "body");
            const left = (["chunkHeads", "chunkBodies", "chunkMaps", "chunkNames"] as const).filter(
              (table) => this.#store.docs(table).some((doc) => doc.field === field),
            );
            if (left.length > 0)
              this.#fail("threw", `a deleted row's text stands in ${left.join(", ")}`);
          }
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Reseeded: a device's push onto a held text a plain patch wrote since
   * its last fold is filed at once, whether the device edited it before the patch reached it or
   * after, or handed it back unedited. An
   * edit of a text the device had folded, or whose patch it saw, stands beside the patch; one keyed on
   * the seed the patch replaced is its handler's whole write (docs/spec/fields/log.yaml, Unlanded). */
  async outside(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          for (const grown of [false, true])
            for (const seen of [false, true])
              for (const typing of ["x", ""]) {
                const { key, id } = grown ? await this.#grown() : await this.#inserted();
                const early = seen ? undefined : await this.#jot(key, ["body"], typing);
                await this.#store.write(async (ctx) => {
                  await ctx.app.patch(App.TABLE, id, { body: "outside" });
                });
                const sent = early ?? (await this.#jot(key, ["body"], typing));
                const shown = seen || grown ? `outside${typing}` : typing;
                const filed = async (record: Sent): Promise<void> => {
                  await this.#push([
                    {
                      ...record,
                      apply: (model) => {
                        const row = model.get(key);
                        if (row !== undefined) model.set(key, { ...row, body: shown });
                      },
                    },
                  ]);
                };
                if (grown && !seen) {
                  const refused = await filed(sent).then(
                    () => undefined,
                    (error: unknown) => message(error),
                  );
                  if (refused?.includes(Transport.REKEY) !== true)
                    this.#fail(
                      "refused",
                      `an edit keyed on the text a patch replaced answered ${refused ?? "applied"}, not ${Transport.REKEY}`,
                    );
                  const viewed = await this.#view(key, "body", new Map(), new Map());
                  await filed({
                    ...sent,
                    args: { ...sent.args, body: shown },
                    held: [
                      {
                        ...(await this.#held(viewed, "body", shown, sent.counter)),
                        argument: "body",
                      },
                    ],
                  });
                } else await filed(sent);
              }
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/storage/ids.md, Behind; docs/spec/sync/pages.yaml, Transport: a page's read and a
   * forwarded call handed the id a device minted for a row answer as the row's hosted id does,
   * and one no replay inserted as a deleted row's, each paying one component call past the hosted
   * id's; a minted id of another table, one of a file and a text that is no id are refused as
   * Convex refuses an argument. */
  async mapped(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { id } = await this.#grown();
          const gone = await this.#grown();
          await this.#store.write(async (ctx) => {
            await ctx.app.delete("notes", gone.id);
          });
          /** docs/spec/fields/lineage.yaml, Filed */
          const block = this.#store
            .docs("mints")
            .find(({ ids }) => Array.isArray(ids) && ids.includes(id));
          if (!Array.isArray(block?.ids) || typeof block.last !== "number")
            this.#fail("threw", `the insert of ${id} filed no minted id`);
          const first = block.last - block.ids.length + 1;
          const lineage = Replay.#minted(App.TABLE, REPLICA, first + block.ids.indexOf(id));
          const wrong: string[] = [];
          const called = async (run: () => Promise<string>): Promise<[string, string]> => {
            const before = new Map(this.#registry.entered);
            const answer = await run();
            const calls = [...this.#registry.entered]
              .map(([name, count]) => [name, count - (before.get(name) ?? 0)] as const)
              .filter(([, count]) => count > 0)
              .map(([name, count]) => `${name} ${count}`)
              .sort();
            return [answer, calls.join(", ")];
          };
          const read = async (name: string, args: Record<string, unknown>) =>
            await called(
              async () =>
                await this.#answer(`${Transport.READS}/notes:${name}`, {
                  [Transport.READ]: { kind: "open" },
                  [Transport.ARGS]: args,
                }),
            );
          const forward = async (target: string) =>
            await called(async () => {
              this.#counter += 1;
              const request = {
                kind: "forward",
                epoch: this.#epoch ?? null,
                replicaId: REPLICA,
                mutationId: `mapped-${this.#counter}`,
                partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
                contract: CURRENT_WIRE_CONTRACT_ID,
                crossed: false,
                functionName: "notes:label",
                args: { id: target, label: "forwarded" },
              };
              return await this.#registry.mutation(App.PUSH, { request }).then(
                (answer) => {
                  const told = Registry.value(answer);
                  const refusal = Replay.#refusal(told);
                  return JSON.stringify(refusal ?? told, int64s);
                },
                (error: unknown) =>
                  error instanceof ConvexError ? JSON.stringify(error.data) : String(error),
              );
            });
          const named = (calls: string): string =>
            [...calls.split(", ").filter((call) => call !== ""), "rows:named 1"].sort().join(", ");
          const compared = (
            what: string,
            [answer, calls]: [string, string],
            [want, hosted]: [string, string],
          ): void => {
            const ids = /\b[0-9a-z]{32}\b/g;
            if (answer.replaceAll(ids, "id") !== want.replaceAll(ids, "id"))
              wrong.push(`${what} answered ${answer.slice(0, 240)}, want ${want.slice(0, 240)}`);
            if (calls !== named(hosted))
              wrong.push(`${what} called ${calls}, want ${named(hosted)}`);
          };
          const unknown = Replay.#minted(App.TABLE, REPLICA, 0xffff);
          const page = async (target: string) => await read("bulky", { id: target, pad: 1 });
          const live = await page(id);
          if (live[1] !== "rows:page 1") wrong.push(`a hosted id's read called ${live[1]}`);
          compared("a minted id's read", await page(lineage), live);
          compared("a missing minted id's read", await page(unknown), await page(gone.id));
          compared("a minted id's forward", await forward(lineage), await forward(id));
          compared("a missing minted id's forward", await forward(unknown), await forward(gone.id));
          for (const [what, name, args] of [
            ["another table's", "bulky", { id: Replay.#minted(App.ROOMS, REPLICA, 1), pad: 1 }],
            ["a malformed", "bulky", { id: "nonsense", pad: 1 }],
            ["a file's minted", "stored", { file: Replay.#minted("_storage", REPLICA, 1) }],
          ] as const) {
            const [refused] = await read(name, args);
            if (!/ArgumentValidationError|"code":"EMBEDDED_INVALID_ARGUMENT"/.test(refused))
              wrong.push(`${what} id's read answered ${refused.slice(0, 240)}`);
          }
          if (wrong.length > 0) this.#fail("refused", wrong.join("; "));
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/sync/pages.yaml, Sealed; docs/spec/sync/reset.md, Refused, Unanswered: what each
   * page's read calls of the component, one that returns no collaborative field, holds no file's URL
   * and spells one chunk calling nothing, though a row of it names a file; and each read at every step of a reset that mints the items
   * of {@link PLAIN} notes again: that page answers each note's items as they stood on one side of
   * its one write, notes of both sides beside each other, and every other page is refused the
   * mismatch a device leaves unanswered, until the reset ends. */
  async plain(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const reset = { request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID } };
          await this.#registry.mutation(App.PUSH, reset);
          await this.#registry.drain(JOBS);
          // docs/spec/sync/reset.md, Current, Ids: a reset runs only over some field's state, and a
          // deployment's first keeps the ids it gave, so an earlier one's index stands.
          await this.#grown();
          await this.#store.write(async (ctx) => {
            await ctx.db.insert("minted", { index: 0 });
          });
          const ids: string[] = [];
          for (let at = 0; at < PLAIN; at += 1) {
            const key = this.#key();
            const value = [{ k: "a" }, { k: "b" }];
            await this.#registry.mutation("notes:born", { key, field: "items", value });
            const row = this.#store
              .docs(this.#store.scoped(App.TABLE))
              .find((doc) => doc.key === key);
            ids.push(String(row?._id));
            await this.#registry.mutation("notes:label", {
              id: String(row?._id),
              label: "l".repeat(LIMITS.documentBytes - 4096),
            });
          }
          await this.#store.write(async (ctx) => {
            const file = await ctx.db.insert("_storage", { sha256: "", size: 0 });
            await ctx.app.insert("filings", { file });
          });
          await this.#registry.drain(JOBS);
          const [first] = ids;
          const last = ids.at(-1);
          if (first === undefined || last === undefined)
            this.#fail("threw", "no note was inserted");
          const pages: [string, string, Record<string, Value>, string, "alone"?][] = [
            [
              "a page returning no collaborative field",
              "named",
              { ids: [first, last], pad: 1 },
              "",
            ],
            ["a page returning one", "bulky", { id: first, pad: 1 }, "rows:page 1"],
            [
              "a page returning one its device holds",
              "bulky",
              { id: first, pad: 1 },
              "rows:page 1",
              "alone",
            ],
            [
              "a page naming a file",
              "filings",
              { paginationOpts: { numItems: 1, cursor: null } },
              "",
            ],
            ["a page returning a file's URL", "linked", {}, "protocol:seals 1, rows:page 1"],
            [
              "a page of more than one chunk",
              "named",
              { ids: [first], pad: LIMITS.functionResultBytes - 256 },
              "rows:page 1",
            ],
          ];
          const read = async (name: string, args: Record<string, Value>, known?: ArrayBuffer) => {
            const before = new Map(this.#registry.entered);
            const answer = await this.#registry
              .query(`${Transport.READS}/notes:${name}`, {
                [Transport.READ]: { kind: "open", ...(known === undefined ? {} : { known }) },
                [Transport.ARGS]: args,
              })
              .then(
                (answered) => ({ answered: Registry.value(answered) }),
                (error: unknown) => ({
                  refused:
                    error instanceof ConvexError
                      ? String(record(error.data)?.code)
                      : message(error).slice(0, 200),
                }),
              );
            const calls = [...this.#registry.entered]
              .map(([called, count]) => [called, count - (before.get(called) ?? 0)] as const)
              .filter(([, count]) => count > 0)
              .map(([called, count]) => `${called} ${count}`)
              .sort()
              .join(", ");
            return { answer, calls };
          };
          const listed = (answered: Value, name: "changes" | "files") =>
            valueItems(
              valueField(
                jsonToConvex(JSON.parse(valueText(valueField(answered, "text") ?? null))),
                name,
              ) ?? null,
            );
          /** docs/spec/sync/pages.yaml, Known: the fingerprints a device names once it holds what
           * `name` answers. */
          const printed = async (
            name: string,
            args: Record<string, Value>,
          ): Promise<ArrayBuffer> => {
            const { answer } = await read(name, args);
            if ("refused" in answer) this.#fail("threw", `${name} was refused ${answer.refused}`);
            const prints = new Prints();
            return arrayBuffer(
              Buffer.concat(
                listed(answer.answered, "changes").map((change) => {
                  const { table, rowId, fields, embedded, ...rest } = record(change) ?? {};
                  const { units, lineage, refs } = rest;
                  return prints.member(
                    String(table),
                    String(rowId),
                    prints.plain(embedded === undefined ? fields : { ...record(fields), embedded }),
                    [],
                    units instanceof ArrayBuffer ? units : undefined,
                    {
                      ...(typeof lineage === "string" ? { lineage } : {}),
                      ...(refs instanceof ArrayBuffer ? { refs } : {}),
                    },
                  );
                }),
              ),
            );
          };
          const wrong = new Set<string>();
          const answering = async (when: string): Promise<void> => {
            for (const [what, name, args, want, alone] of pages) {
              const known = alone === undefined ? undefined : await printed(name, args);
              const { answer, calls } = await read(name, args, known);
              if (
                known !== undefined &&
                "answered" in answer &&
                !listed(answer.answered, "changes").every(
                  (row) => valueField(row, "print") !== undefined,
                )
              )
                this.#fail("threw", `${what}, ${when}, answered a row the read named whole`);
              if ("refused" in answer) wrong.add(`${what}, ${when}, was refused ${answer.refused}`);
              else if (name !== "named") {
                const files = listed(answer.answered, "files").length;
                if (files !== (name === "linked" ? 1 : 0))
                  wrong.add(`${what}, ${when}, listed ${files} files`);
              }
              if (calls !== want)
                wrong.add(
                  `${what}, ${when}, called ${calls || "nothing"}, not ${want || "nothing"}`,
                );
            }
          };
          const items = (id: string): string => {
            const row = this.#store
              .docs(this.#store.scoped(App.TABLE))
              .find((doc) => doc._id === id);
            return JSON.stringify(
              (Array.isArray(row?.items) ? row.items : []).map((item) => record(item)?._id),
            );
          };
          await answering("no reset running");
          const held = new Map<string, ArrayBuffer>();
          for (const [what, name, args, , alone] of pages)
            if (alone !== undefined) held.set(what, await printed(name, args));
          const before = [items(first), items(last)];
          await this.#store.write(async (ctx) => {
            const stamp = await ctx.db.query("contracts").first();
            if (stamp !== null) await ctx.db.patch(stamp._id, { wire: "another contract" });
          });
          await this.#registry.mutation(App.PUSH, reset);
          const shown: string[][] = [];
          for (let step = 0; step < JOBS && this.#registry.pending; step += 1) {
            const [stamp] = this.#store.docs("contracts");
            if (record(stamp?.status)?.kind !== "reset") break;
            for (const [what, name, args, want] of pages) {
              const { answer } = await read(name, args, held.get(what));
              if (want !== "") {
                if (!("refused" in answer) || answer.refused !== "EMBEDDED_PROTOCOL_MISMATCH")
                  wrong.add(
                    `${what}, a reset running, was ${"refused" in answer ? `refused ${answer.refused}` : "answered"}, not refused EMBEDDED_PROTOCOL_MISMATCH`,
                  );
              } else if ("refused" in answer)
                wrong.add(`${what}, a reset running, was refused ${answer.refused}`);
              else {
                if (name !== "named") continue;
                const { result } = record(
                  JSON.parse(valueText(valueField(answer.answered, "text") ?? null)),
                ) ?? { result: "null" };
                const names = record(JSON.parse(String(result)))?.names;
                shown.push((Array.isArray(names) ? names : []).map((each) => JSON.stringify(each)));
              }
            }
            const failed = await this.#registry.step();
            if (failed !== undefined) this.#fail("threw", `the reset failed: ${failed}`);
          }
          await this.#registry.drain(JOBS);
          const after = [items(first), items(last)];
          if (before.some((held, at) => held === after[at]))
            this.#fail("threw", `the reset minted no items again: ${after.join(" and ")}`);
          for (const names of shown)
            if (
              names.length !== before.length ||
              names.some((each, at) => each !== before[at] && each !== after[at])
            )
              wrong.add(
                `a page a reset ran beside answered items ${names.join(" and ")}, neither ${before.join(" and ")} nor ${after.join(" and ")}`,
              );
          if (
            shown.length > 0 &&
            !shown.some(([one, two]) => one === after[0] && two === before[1])
          )
            this.#fail(
              "threw",
              `${shown.length} reads beside the reset met no note minted again beside one that was not`,
            );
          await answering("the reset ended");
          if (wrong.size > 0) this.#fail("refused", [...wrong].join("; "));
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/queries/watches.yaml, Arguments; docs/spec/queries/pagination.yaml, Asked: a nested
   * query whose arguments are omitted or name the transport's own field, and a read handed
   * `paginationOpts` a query never pages by, or ones naming a `null` `endCursor`, each answer as
   * plain Convex's controls of the same name do, and a page of no item is refused as
   * a production deployment redacts Convex's own error (docs/spec/errors/redaction.yaml, Always); a read handed authored
   * arguments named as its own and the transports' fields, apart from its request, and a mutation
   * called and pushed with them, answer them as plain Convex's `echoed` and `echo` do. */
  async argued(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const cases: [string, Record<string, unknown>, string?][] = [
            ["omitted", {}],
            ["carried", {}],
            ["inherited", {}],
            ["inherited", { toString: "own" }],
            ["echoed", { paginationOpts: { numItems: 0, cursor: null } }],
            ["echoed", { paginationOpts: { numItems: 2, cursor: null, endCursor: null } }],
            ["paged", { paginationOpts: { numItems: 2, cursor: null, endCursor: null } }],
            ["paged", { paginationOpts: { numItems: 0, cursor: null } }, "Server Error"],
          ];
          for (const [name, args, refused] of cases) {
            const plain =
              refused === undefined
                ? `"result":${await this.#answer(`${App.PLAIN}:${name}`, args)}`
                : `"refused":${JSON.stringify(refused)}`;
            const read = await this.#answer(`${Transport.READS}/notes:${name}`, {
              [Transport.READ]: { kind: "open" },
              [Transport.ARGS]: args,
            });
            if (!read.includes(plain))
              this.#fail(
                "refused",
                `notes:${name} ${JSON.stringify(args)} read ${read.slice(0, 300)}, plain Convex's ${plain.slice(0, 300)}`,
              );
          }
          // docs/spec/queries/watches.yaml, Arguments: convex-backend's own words for these, run on
          // its pinned build.
          const open = async (name: string, args: Value) =>
            await this.#answer(`${Transport.READS}/notes:${name}`, {
              [Transport.READ]: { kind: "open" },
              [Transport.ARGS]: args,
            });
          const refusals: [Value, string][] = [
            [[], "[]"],
            [null, "null"],
            ["x", '"x"'],
            [[1, "b"], '[1.0, "b"]'],
            [1n, "1"],
            [new Uint8Array([1]).buffer, 'b"AQ=="'],
          ];
          for (const [args, received] of refusals) {
            const words = `ArgumentValidationError: Expected to receive an object as the function's argument. Instead received: ${received}`;
            const held = await open("omitted", args);
            if (!held.includes(`"refused":${JSON.stringify(words)}`))
              this.#fail(
                "refused",
                `notes:omitted handed ${received} read ${held.slice(0, 300)}, where Convex refuses it: ${words}`,
              );
          }
          for (const args of [[], null, "x", [1, "b"]]) {
            const taken = await open("echoed", args);
            if (!taken.includes(`"result":${JSON.stringify(args)}`))
              this.#fail(
                "refused",
                `notes:echoed, which declares no arguments, handed ${JSON.stringify(args)} read ${taken.slice(0, 300)}, where Convex hands its handler that value`,
              );
          }
          await this.#unobjected();
          const authored = { embeddedRead: "x", embeddedTransport: 1 };
          const plain = await this.#answer(`${App.PLAIN}:echoed`, authored);
          const read = await this.#answer(`${Transport.READS}/notes:echoed`, {
            [Transport.READ]: { kind: "open" },
            [Transport.ARGS]: authored,
          });
          if (!read.includes(`"result":${plain}`))
            this.#fail(
              "refused",
              `notes:echoed read ${read.slice(0, 300)} handed embeddedRead apart, plain Convex's ${plain}`,
            );
          const control = await this.#answer(`${App.PLAIN}:echo`, authored, "mutation");
          const echo = await this.#answer("notes:echo", authored, "mutation");
          if (echo !== control)
            this.#fail("refused", `notes:echo answered ${echo}, plain Convex's ${control}`);
          this.#counter += 1;
          await this.#push([
            this.#sent(
              "echo",
              authored,
              this.#counter,
              this.#key(),
              false,
              [],
              undefined,
              () => undefined,
            ),
          ]);
          // docs/spec/fields/sealed.yaml, Rooted; docs/spec/fields/log.yaml, Prepared: a run
          // handed its held argument as its crossing prepares it, refused by that crossing's
          // audit, is rejected, never answered stale.
          {
            const { key, id, viewed } = await this.#grown();
            const viewing = await this.#view(key, "body", new Map(), new Map());
            const tally = await this.#store.write(async (ctx) => {
              const room = await ctx.app.insert(App.ROOMS, { kind: "shared" });
              return await ctx.app.insert(App.TALLIES, { room, n: 0 });
            });
            const body = `${viewed}m`;
            this.#counter += 1;
            const memoing = {
              ...this.#sent(
                "memoing",
                { id, body, tally },
                this.#counter,
                key,
                false,
                [{ ...(await this.#held(viewing, "body", body, this.#counter)), argument: "body" }],
                undefined,
                () => undefined,
              ),
              asked: true as const,
            };
            const before = await this.#store.read(
              this.#store.now,
              async (ctx) => (await ctx.app.get("notes", id))?.["body"],
            );
            await this.#push([memoing]);
            const audited = this.#answers.get(memoing.counter) ?? "none";
            if (audited !== "rejected EMBEDDED_REJECTED")
              this.#fail(
                "refused",
                `memoing, its held body as its crossing prepares it and a plain memo in an unrooted room, answered ${audited}, where its crossing's audit refuses it`,
              );
            // docs/spec/fields/log.yaml, Hold: a refused run's writes roll back with its transport.
            const [after, memo] = await this.#store.read(this.#store.now, async (ctx) => [
              (await ctx.app.get("notes", id))?.["body"],
              (await ctx.app.get(App.TALLIES, tally))?.["memo"],
            ]);
            if (after !== before || memo !== undefined)
              this.#fail(
                "refused",
                `memoing, refused, left its body ${JSON.stringify(after).slice(0, 80)} (was ${JSON.stringify(before).slice(0, 80)}) and its memo ${JSON.stringify(memo)}, where its run's writes roll back`,
              );
          }
          // docs/spec/fields/log.yaml, Prepared: a run handed a held argument staler than the one
          // its crossing prepares, which its handler throws on as handed, goes again prepared
          // first, never refused for good (principles.Lossless).
          const { key, id, viewed } = await this.#grown();
          const viewing = await this.#view(key, "body", new Map(), new Map());
          await this.#registry.mutation("notes:jot", { id, body: `${viewed}x` });
          const body = `${viewed}y`;
          this.#counter += 1;
          const strict = {
            ...this.#sent(
              "strict",
              { id, body },
              this.#counter,
              key,
              false,
              [{ ...(await this.#held(viewing, "body", body, this.#counter)), argument: "body" }],
              undefined,
              () => undefined,
            ),
            asked: true as const,
          };
          await this.#push([strict]);
          // docs/spec/files/storage.yaml, Replayed: a file a nested call stored, which no upload
          // of its replica bound, is held to that upload as a file its own run stored is.
          const storageId = await this.#store.write(
            async (ctx) => await ctx.db.insert("_storage", { sha256: "", size: 0 }),
          );
          const filing = {
            ...this.#sent("filing", {}, 0, this.#key(), false, [], undefined, () => {}),
            asked: true as const,
            files: [{ ordinal: 0, storageId, frame: [{ function: "notes:filed", index: 0 }] }],
          };
          await this.#push([filing], "e5".repeat(16));
          const filedAnswer = this.#answers.get(filing.counter) ?? "none";
          if (filedAnswer !== "stale")
            this.#fail(
              "refused",
              `filing, whose nested call stored a file no upload of its replica bound, answered ${filedAnswer}, where its own run's store of it answers stale`,
            );
          // docs/spec/runtime/limits/transactions.yaml, Replay: a record whose argument fits
          // Convex's limit runs, its transport handed that argument once.
          const weighty = {
            ...this.#sent(
              "weighty",
              { pad: Array.from({ length: 9 }, () => "w".repeat(1 << 20)) },
              0,
              this.#key(),
              false,
              [],
              undefined,
              () => {},
            ),
            asked: true as const,
          };
          const weighed = await this.#push([weighty], "e6".repeat(16)).then(
            () => this.#answers.get(weighty.counter) ?? "none",
            (error: unknown) => (error instanceof Error ? error.message : String(error)),
          );
          if (weighed !== "none")
            this.#fail(
              "refused",
              `weighty, its 9 MiB argument within Convex's 16 MiB, answered ${weighed.slice(0, 200)}, where plain Convex runs it`,
            );
          const answered = this.#answers.get(strict.counter) ?? "none";
          if (answered !== "stale")
            this.#fail(
              "refused",
              `strict, handed a body a hosted write outgrew since its device's view, answered ${answered}, where its crossing prepares the body grown and the record goes again prepared first`,
            );
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Hold, Prepared: a run that wrote and then threw is refused, and
   * one handed a held argument staler than its crossing prepares answers stale, each one's writes
   * rolled back with its transport, the one call of the push that throws; sent again prepared first
   * it files, and no call throws; its own replay, as its replica's next record waits for the stale
   * one's resend. */
  async rolled(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const failed = this.#key();
          this.#counter += 1;
          const refused = {
            ...this.#sent(
              "insert",
              { key: failed, fail: true },
              this.#counter,
              failed,
              false,
              [],
              this.#local(),
              (rows) => {
                rows.set(failed, { ...EMPTY, key: failed });
              },
            ),
            asked: true as const,
          };
          await this.#push([refused]);
          const said = this.#answers.get(refused.counter) ?? "none";
          const inserted = await this.#store.read(
            this.#store.now,
            async (ctx) =>
              (await ctx.app.query("notes").collect()).filter((row) => row["key"] === failed)
                .length,
          );
          if (said !== "rejected EMBEDDED_REJECTED" || inserted !== 0)
            this.#fail(
              "refused",
              `insert, refused after it inserted, answered ${said} and left ${inserted} note(s) it inserted, where its run's writes roll back`,
            );
          const { key, id, viewed } = await this.#grown();
          const viewing = await this.#view(key, "body", new Map(), new Map());
          await this.#registry.mutation("notes:jot", { id, body: `${viewed}x` });
          const body = `${viewed}z`;
          const tagged = this.#key();
          this.#registry.threw.length = 0;
          this.#counter += 1;
          const tag = {
            ...this.#sent(
              "tag",
              { key: tagged, id, body },
              this.#counter,
              key,
              false,
              [{ ...(await this.#held(viewing, "body", body, this.#counter)), argument: "body" }],
              undefined,
              () => undefined,
            ),
            asked: true as const,
          };
          await this.#push([tag]);
          const answered = this.#answers.get(tag.counter) ?? "none";
          const [kept, tags] = await this.#store.read(this.#store.now, async (ctx) => [
            (await ctx.app.get("notes", id))?.["body"],
            (await ctx.app.query(App.PARENTS).collect()).filter((row) => row["key"] === tagged)
              .length,
          ]);
          if (answered !== "stale" || kept !== `${viewed}x` || tags !== 0)
            this.#fail(
              "refused",
              `tag, its held body staler than its crossing prepares, answered ${answered}, left its body ${JSON.stringify(kept).slice(0, 80)} and ${tags} parent(s) it inserted, where it answers stale and its run's writes roll back`,
            );
          const left = this.#registry.threw.splice(0);
          await this.#push([{ ...tag, prepared: true }]);
          const filed = this.#answers.get(tag.counter) ?? "none";
          const [merged, stood] = await this.#store.read(this.#store.now, async (ctx) => [
            (await ctx.app.get("notes", id))?.["body"],
            (await ctx.app.query(App.PARENTS).collect()).filter((row) => row["key"] === tagged)
              .length,
          ]);
          if (
            filed !== "merge" ||
            (merged !== `${viewed}xz` && merged !== `${viewed}zx`) ||
            stood !== 1
          )
            this.#fail(
              "refused",
              `tag, sent again prepared first, answered ${filed}, left its body ${JSON.stringify(merged).slice(0, 80)} and ${stood} parent(s) it inserted, where it files on both writes`,
            );
          const [outer, ...others] = left;
          const resent = this.#registry.threw.splice(0);
          if (
            outer?.startsWith(`${Transport.MODULE}/`) !== true ||
            others.length > 0 ||
            resent.length > 0
          )
            this.#fail(
              "refused",
              `tag threw out of ${JSON.stringify(left)} answered stale and of ${JSON.stringify(resent)} sent prepared, where only its transport throws, to roll its run's writes back, and a crossing that wrote nothing answers what it found`,
            );
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/fields/base.yaml, Declared; docs/spec/fields/log.yaml, Prepared; principles.NoLoss:
   * a record whose handler writes one declared argument to two held texts of a row, a hosted
   * write having grown one of them since its device's view, is applied, sent again prepared
   * first where it is answered `stale`: each text takes the record's edit at its own head and the
   * hosted write stands. The listed red is the record refused: any other end fails. */
  async doubled(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const [other] = TEXTS;
          const { key, id } = await this.#inserted();
          await this.#push([await this.#jot(key, ["body", other], "seed")]);
          await this.#settle();
          const body = await this.#view(key, "body", new Map(), new Map());
          const text = await this.#view(key, other, new Map(), new Map());
          const viewed = valueText(await body.field.render());
          await this.#registry.mutation("notes:jot", { id, body: `${viewed}x` });
          const typed = `${viewed}y`;
          this.#counter += 1;
          const counter = this.#counter;
          const record: Sent = {
            ...this.#sent(
              "doubled",
              { id, body: typed },
              counter,
              key,
              false,
              [
                { ...(await this.#held(body, "body", typed, counter)), argument: "body" },
                { ...(await this.#held(text, other, typed, counter)), argument: "body" },
              ],
              undefined,
              () => undefined,
            ),
            asked: true,
          };
          const ended = async (sent: Sent): Promise<string> => {
            try {
              await this.#push([sent]);
            } catch (error) {
              if (error instanceof Stop && error.failure.check === "invariant")
                return error.failure.message;
              throw error;
            }
            return this.#answers.get(sent.counter) ?? "none";
          };
          const first = await ended(record);
          const answered = first === "stale" ? await ended({ ...record, prepared: true }) : first;
          await this.#registry.drain(JOBS);
          const [left, twin] = await this.#store.read(this.#store.now, async (ctx) => {
            const row = await ctx.app.get("notes", id);
            const held = (name: string): string => {
              const value: unknown = row?.[name];
              return typeof value === "string" ? value : "";
            };
            return [held("body"), held(other)];
          });
          const whole =
            answered === "none" &&
            (left === `${viewed}xy` || left === `${viewed}yx`) &&
            twin === typed;
          const cause = valueField(this.#doubled ?? null, "data") ?? null;
          const refused =
            first === "stale" &&
            answered === "rejected EMBEDDED_REJECTED" &&
            valueText(valueField(cause, "code")) === "EMBEDDED_INVARIANT" &&
            valueText(valueField(cause, "message")) === "a record prepared first went stale" &&
            left === `${viewed}x` &&
            twin === viewed;
          const said = `doubled, one argument written to two held texts, one grown by a hosted write since its device's view, answered ${first} then ${answered.slice(0, 160)} carrying ${JSON.stringify(cause)}, its body ending ${JSON.stringify(left.slice(-3))} and its other text ${JSON.stringify(twin.slice(-3))}`;
          const listed = Replay.listed(DOUBLED) !== undefined;
          if (whole && listed)
            this.#red(
              "refused",
              `${said}, as its handler's writes merge: delete its row ${DOUBLED} in bench/oracle/reds/`,
            );
          if (!whole && !(listed && refused))
            this.#fail(
              "refused",
              `${said}, where the record is applied, each text taking its edit at its own head`,
            );
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Hold; docs/spec/runtime/limits/transactions.yaml, Replay: a run
   * holding a field that spends its transaction to within fewer index ranges than the crossing
   * after it reads and throws, or to its own limit, is filed refused `limitExceeded`, its writes
   * rolled back: the crossing that files it reads no row its run's transport read. */
  async drained(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          for (const room of [8, 0]) {
            const { key, id, viewed } = await this.#grown();
            const viewing = await this.#view(key, "body", new Map(), new Map());
            const body = `${viewed}y`;
            const tagged = this.#key();
            this.#counter += 1;
            const drained = {
              ...this.#sent(
                "drained",
                { key: tagged, id, body, room },
                this.#counter,
                key,
                false,
                [{ ...(await this.#held(viewing, "body", body, this.#counter)), argument: "body" }],
                undefined,
                () => undefined,
              ),
              asked: true as const,
            };
            await this.#push([drained]);
            const answered = this.#answers.get(drained.counter) ?? "none";
            const [kept, tags] = await this.#store.read(this.#store.now, async (ctx) => [
              (await ctx.app.get("notes", id))?.["body"],
              (await ctx.app.query(App.PARENTS).collect()).filter((row) => row["key"] === tagged)
                .length,
            ]);
            if (
              answered !== "limitExceeded EMBEDDED_INADMISSIBLE limitExceeded" ||
              kept !== viewed ||
              tags !== 0
            )
              this.#fail(
                "refused",
                `drained, spent to within ${room} index ranges, answered ${answered}, left its body ${JSON.stringify(kept).slice(0, 80)} and ${tags} parent(s) it inserted, where it is refused limitExceeded, the crossing after its run held back, and its run's writes roll back`,
              );
          }
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** docs/spec/fields/log.yaml, Hold: a record signed in by a Convex Auth session reads it twice,
   * its first answer changed between them, and the second is the session as Convex answers it:
   * the push's one read of the session hands each read its own value. */
  async sessioned(): Promise<Failure | undefined> {
    const cloud = process.env.CONVEX_CLOUD_URL;
    process.env.CONVEX_CLOUD_URL = "https://oracle.convex.cloud";
    try {
      return await this.#quiet(async () => {
        try {
          await this.#guard(async () => {
            let asked = 0;
            this.#registry.add(
              "auth/public:getSession",
              authSession((session) => {
                asked += 1;
                return session === "session-alice" ? { userId: "alice" } : null;
              }),
            );
            this.#registry.identity = {
              tokenIdentifier: "oracle|alice",
              subject: "session-alice",
              issuer: "https://oracle.convex.cloud/components/auth",
            };
            const answer = await this.#registry.mutation(App.PUSH, {
              request: {
                kind: "push",
                contract: CURRENT_WIRE_CONTRACT_ID,
                replicaId: "e3".repeat(16),
                partition: Partition.encode("alice"),
                records: [
                  {
                    n: "notes:sessioned",
                    a: {},
                    c: 0,
                    k: 0,
                    s: "0".repeat(32),
                    t: EPOCH,
                  },
                ],
              },
            });
            const [each] = valueItems(valueField(Registry.value(answer), "answers"));
            const outcome = valueField(each ?? null, "outcome");
            if (typeof outcome !== "string" || !["merge", "head", "none"].includes(outcome))
              this.#fail(
                "refused",
                `sessioned, its first session read changed before its second and a read Convex Auth refuses, answered ${JSON.stringify(each, int64s).slice(0, 300)}, where each read is its own value and the refused one throws`,
              );
            // The push's own read; the two plain reads are served from it, and Convex Auth's
            // validator refuses the third before its handler runs.
            if (asked !== 1)
              this.#fail(
                "refused",
                `sessioned's reads reached Convex Auth's handler ${asked} times, where the push's read serves both plain reads and its validator refuses the third`,
              );
          });
          return undefined;
        } catch (error) {
          if (error instanceof Stop) return error.failure;
          throw error;
        }
      });
    } finally {
      if (cloud === undefined) Reflect.deleteProperty(process.env, "CONVEX_CLOUD_URL");
      else process.env.CONVEX_CLOUD_URL = cloud;
    }
  }

  /** docs/spec/sync/pages.yaml, Caller: a page whose handler read the caller's Convex Auth
   * session and then changed that answer's `userId`, or made a call Convex Auth refuses and caught
   * it, seals its capabilities for the caller still, reading no session its handler read: a follow
   * under each is served. */
  async signed(): Promise<Failure | undefined> {
    const cloud = process.env.CONVEX_CLOUD_URL;
    process.env.CONVEX_CLOUD_URL = "https://oracle.convex.cloud";
    try {
      return await this.#quiet(async () => {
        try {
          await this.#guard(async () => {
            await this.#registry.mutation(App.PUSH, {
              request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
            });
            const key = this.#key();
            this.#counter += 1;
            await this.#push([
              this.#sent(
                "insert",
                { key },
                this.#counter,
                key,
                false,
                [],
                this.#local(),
                (rows) => {
                  rows.set(key, { ...EMPTY, key });
                },
              ),
            ]);
            await this.#settle();
            await this.#push([await this.#jot(key, ["body"], "seen")]);
            await this.#settle();
            const id = this.#ids.get(key);
            if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
            let read: string[] = [];
            this.#registry.add(
              "auth/public:getSession",
              authSession((session) => {
                read.push(session);
                return session === "session-alice"
                  ? { userId: "alice" }
                  : session === "session-bob"
                    ? { userId: "bob" }
                    : null;
              }),
            );
            this.#registry.identity = {
              tokenIdentifier: "oracle|alice",
              subject: "session-alice",
              issuer: "https://oracle.convex.cloud/components/auth",
            };
            const changes = [
              { change: "none" },
              { change: "user" },
              { change: "refused" },
              ...[0, 1, 2].map((odd) => ({ change: "none", odd }) as const),
            ] as const;
            for (const asked of changes) {
              const change = "odd" in asked ? `getter ${asked.odd}` : asked.change;
              let page: Value;
              read = [];
              try {
                page = await this.#landed(`${Transport.READS}/notes:signed`, {
                  [Transport.READ]: { kind: "open" },
                  [Transport.ARGS]: { paginationOpts: { numItems: 1, cursor: null }, ...asked },
                });
              } catch (error) {
                this.#fail(
                  "read",
                  `signed (${change}) threw ${String(error).slice(0, 200)}, where a page whose handler changed or failed its own session read is answered`,
                );
              }
              if (new Set(read).size !== read.length)
                this.#fail(
                  "read",
                  `signed (${change}) read ${read.join(", ")}, where the page seals under the read its handler made of the caller's session`,
                );
              const upTo = valueField(page, "upTo");
              const [change0] = valueItems(valueField(page, "changes") ?? []).filter(
                (row) => valueField(row, "rowId") === id,
              );
              const [held] = valueItems(valueField(change0 ?? null, "caps") ?? []).filter(
                (cap) => valueField(cap, "field") === "body",
              );
              const handed = fieldValue(valueField(change0 ?? null, "fields"), "body");
              if (held === undefined || handed === undefined || typeof upTo !== "bigint")
                this.#fail("read", `signed (${change}) disclosed no capability for body`);
              const cap = Seal.held(valueText(valueField(held, "tag")), handed);
              const answer = Registry.value(
                await this.#registry.query("embedded:pull", {
                  request: {
                    kind: "follow",
                    writer: WRITER,
                    rows: [
                      {
                        table: App.TABLE,
                        rowId: id,
                        fields: [
                          { name: "body", field: Lineage.ref(App.TABLE, id, "body"), cap, upTo },
                        ],
                      },
                    ],
                  },
                }),
              );
              const [row] = valueItems(valueField(answer, "follow"));
              const [field] = valueItems(row ?? null);
              const kind = valueField(field ?? null, "kind");
              if (kind !== "started")
                this.#fail(
                  "read",
                  `a follow by the caller under signed (${change})'s capability for body answered ${JSON.stringify(field ?? null, int64s).slice(0, 200)}, where the page sealed it for the caller's own session`,
                );
            }
            this.#registry.identity = {
              tokenIdentifier: "oracle|gone",
              subject: "session-gone",
              issuer: "https://oracle.convex.cloud/components/auth",
            };
            read = [];
            await this.#landed(`${Transport.READS}/notes:signed`, {
              [Transport.READ]: { kind: "open" },
              [Transport.ARGS]: { paginationOpts: { numItems: 1, cursor: null }, change: "none" },
            });
            if (read.length !== 1)
              this.#fail(
                "read",
                `signed, its caller's session gone, read ${read.join(", ")}, where the page takes the answer its handler read, that the session is gone`,
              );
          });
          return undefined;
        } catch (error) {
          if (error instanceof Stop) return error.failure;
          throw error;
        }
      });
    } finally {
      this.#registry.identity = null;
      if (cloud === undefined) Reflect.deleteProperty(process.env, "CONVEX_CLOUD_URL");
      else process.env.CONVEX_CLOUD_URL = cloud;
    }
  }

  /** The capability each field of the row `id` is handed by a read of `name`. */
  async #disclosing(id: string, name: string, args: Record<string, Value>): Promise<Capped> {
    const page = await this.#landed(`${Transport.READS}/notes:${name}`, {
      [Transport.READ]: { kind: "open" },
      [Transport.ARGS]: args,
    });
    const caps = new Map<string, { cap: string; upTo: bigint }>();
    const upTo = valueField(page, "upTo");
    for (const change of valueItems(valueField(page, "changes") ?? []))
      if (valueField(change, "rowId") === id && typeof upTo === "bigint")
        for (const held of valueItems(valueField(change, "caps") ?? [])) {
          const field = valueText(valueField(held, "field"));
          const handed = fieldValue(valueField(change, "fields"), field);
          if (handed === undefined)
            this.#fail("read", `a page capped ${field} it handed no value of`);
          caps.set(field, { cap: Seal.held(valueText(valueField(held, "tag")), handed), upTo });
        }
    return caps;
  }

  /** The kind a follow of the row `id`'s field `name` answers under `caps`. */
  async #following(id: string, caps: Capped, name: string): Promise<string> {
    return valueText(valueField(await this.#follow(id, caps, name), "kind"));
  }

  /** What a follow of the row `id`'s field `name` answers under `caps` a device holding it at
   * `version`, or holding none of it. */
  async #follow(id: string, caps: Capped, name: string, version?: Value): Promise<Value> {
    const handed = caps.get(name);
    if (handed === undefined) this.#fail("read", `the page disclosed no ${name}`);
    const answer = Registry.value(
      await this.#registry.query("embedded:pull", {
        request: {
          kind: "follow",
          writer: WRITER,
          rows: [
            {
              table: App.TABLE,
              rowId: id,
              fields: [
                {
                  name,
                  field: Lineage.ref(App.TABLE, id, name),
                  ...handed,
                  ...(version === undefined ? {} : { version }),
                },
              ],
            },
          ],
        },
      }),
    );
    const [row] = valueItems(valueField(answer, "follow"));
    const [field] = valueItems(row ?? null);
    return field ?? null;
  }

  /** The note `key`'s `name` written `value` by the writer `byte` repeats to, its own push and its settle:
   * `made` before others' writes landed, or its device having typed `past` characters more than its
   * handler keeps. Answers the index ranges its push began, by table. */
  async #wrote(
    key: string,
    name: "body" | "rich" | "items" | typeof TASKS,
    value: Value,
    byte: string,
    { made, past }: { readonly made?: HeldSent; readonly past?: string } = {},
  ): Promise<Record<string, number>> {
    const writer = byte.repeat(32 / byte.length);
    const typed = past === undefined ? value : `${valueText(value)}${past}`;
    const rows = made ?? (await this.#made(key, name, typed, writer));
    const sent =
      past === undefined
        ? this.#sent(
            name === TASKS ? "lay" : "edit",
            name === TASKS ? { id: rows.rowId, field: name, value } : { key, field: name, value },
            rows.counter,
            key,
            false,
            [{ ...rows, argument: "value" }],
            undefined,
            () => undefined,
          )
        : this.#sent(
            "capped",
            { id: rows.rowId, body: typed, most: valueText(value).length },
            rows.counter,
            key,
            false,
            [{ ...rows, argument: "body" }],
            undefined,
            () => undefined,
          );
    await this.#push([{ ...sent, asked: true }], writer);
    if (this.#answers.get(rows.counter) === "stale")
      await this.#push([{ ...sent, asked: true, prepared: true }], writer);
    const { ranged } = this.#store.tabled;
    await this.#registry.drain(JOBS);
    if (this.#answers.get(rows.counter) !== "merge")
      this.#fail("threw", `a write of ${name} answered ${this.#answers.get(rows.counter)}`);
    return ranged;
  }

  /** The record of `writer`'s device typing `value` over the note `key`'s `name` as it stands. */
  async #made(
    key: string,
    name: "body" | "rich" | "items" | typeof TASKS,
    value: Value,
    writer: string,
    counter = 0,
  ): Promise<HeldSent> {
    return await this.#held(
      await this.#view(key, name, new Map(), new Map(), writer),
      name,
      value,
      counter,
    );
  }

  /** What stands of a body past its saved text once a device restores that text, written on the body
   * as it stood before others typed `hello` on it `by` way of a character taken back, of one the
   * handler cut from the record that typed it, of one two of them deleted, or of one deleted
   * before the record that typed it landed (docs/spec/sync/peers.yaml, Ahead), and the restored
   * field's verdict, none where it applied (docs/spec/mutations/revisions.yaml, Patch). */
  async #restoredBeside(
    saved: string,
    by: "retyped" | "corrected" | "twice" | "ahead",
  ): Promise<{ readonly verdict: string; readonly past: string }> {
    const { key, id } = await this.#inserted();
    await this.#wrote(key, "body", saved, "e1");
    const revId = valueText(Registry.value(await this.#registry.mutation("notes:save", { id })));
    const base = `${saved}undone`;
    await this.#wrote(key, "body", base, "e5");
    const writer = "e4".repeat(16);
    const made = async (past: string, byte: string, counter = 0): Promise<HeldSent> =>
      await this.#made(key, "body", `${base}${past}`, byte.repeat(16), counter);
    const { argument: _, ...held } = await this.#made(key, "body", saved, writer);
    if (by === "corrected") await this.#wrote(key, "body", `${base}hello`, "e6", { past: "!" });
    else if (by === "retyped")
      for (const [byte, typed] of [
        ["e6", "helo"],
        ["e7", "hel"],
        ["e8", "hello"],
      ] as const)
        await this.#wrote(key, "body", `${base}${typed}`, byte);
    else if (by === "twice") {
      await this.#wrote(key, "body", `${base}hello!`, "e6");
      const deleted = [await made("hello", "e7"), await made("hello", "e8")] as const;
      await this.#wrote(key, "body", `${base}hello`, "e7", { made: deleted[0] });
      await this.#wrote(key, "body", `${base}hello`, "e8", { made: deleted[1] });
    } else {
      await (
        await this.#early(key, base, "e5", "body", `${base}hello!`, Replay.#untyped("hello", "!"))
      )();
    }
    const args = { id, revId };
    const sent = this.#sent("restore", args, 0, key, false, [held], undefined, () => undefined);
    await this.#push([sent], writer);
    await this.#registry.drain(JOBS);
    const body = valueText(this.#rowValue(key, "body"));
    return {
      verdict: this.#verdicts.get(0)?.join() ?? "none",
      past: body.startsWith(saved) ? body.slice(saved.length) : `not the ${saved.length} saved`,
    };
  }

  /** What stands of a note's `name` once a device restores `saved`, written on `base`, others having
   * written it each of `since` in turn, and the restored field's verdict, none where it applied
   * (docs/spec/mutations/revisions.yaml, Patch). */
  async #restoredOver(
    name: "body" | "rich",
    saved: Value,
    base: Value,
    since: readonly Value[],
  ): Promise<{ readonly verdict: string; readonly left: Value | undefined }> {
    const { key, id } = await this.#inserted();
    await this.#wrote(key, name, saved, "e1");
    const revId = valueText(Registry.value(await this.#registry.mutation("notes:save", { id })));
    await this.#wrote(key, name, base, "e5");
    const writer = "e4".repeat(16);
    const { argument: _, ...held } = await this.#made(key, name, saved, writer);
    for (const [at, value] of since.entries())
      await this.#wrote(key, name, value, ["e6", "e7", "e8"][at] ?? "e9");
    const args = { id, revId };
    const sent = this.#sent("restore", args, 0, key, false, [held], undefined, () => undefined);
    await this.#push([sent], writer);
    await this.#registry.drain(JOBS);
    return { verdict: this.#verdicts.get(0)?.join() ?? "none", left: this.#rowValue(key, name) };
  }

  /** The delete of `gone`, typed after `kept` at the end of a text. */
  static #untyped(
    this: void,
    kept: string,
    gone: string,
  ): (ops: readonly Chunked[], author: Author) => Chunked | undefined {
    return (ops, author) => {
      const [span] = ops.flatMap((op) => (op.kind === "insert" ? op.spans : []));
      if (span === undefined) return undefined;
      const run = span.run.map((at) => (at.kind === "at" ? { ...at, author } : at));
      return {
        kind: "delete",
        spans: [{ run, off: span.off + kept.length, len: gone.length }],
      };
    };
  }

  /** `written` made of `name` standing `base` by the writer of `byte`, who folded it last, and what
   * `gone` takes of it taken by another before that record lands (docs/spec/sync/peers.yaml, Ahead):
   * what lands it. */
  async #early(
    key: string,
    base: Value,
    byte: string,
    name: "body" | "items",
    written: Value,
    gone: (ops: readonly Chunked[], author: Author) => Chunked | undefined,
  ): Promise<() => Promise<void>> {
    const made = async (value: Value, writer: string, counter = 0): Promise<HeldSent> =>
      await this.#made(key, name, value, writer.repeat(16), counter);
    const typed = await made(written, byte, 1);
    const seen = await made(base, "e7");
    const over = await this.#view(key, name, new Map(), new Map(), "e7".repeat(16));
    // The head names the index of the writer that folded it last.
    const { last } = over.field.control;
    const [row] = typed.rows;
    if (last === undefined || row === undefined) this.#fail("threw", "no typed row to name");
    const { ops } = Chunk.decode(new Uint8Array(row.row), Chunk.OWN, writerTie(last.writer));
    const op = gone(ops, Author.device(last.index));
    if (op === undefined) this.#fail("threw", `a write of ${name} that made nothing to take`);
    const early = new Chunk([{ kind: "ahead", op, spans: op.spans }]);
    const deleted = buffer(early.encode(Chunk.OWN, writerTie(over.writer)));
    await this.#wrote(key, name, base, "e7", {
      made: { ...seen, rows: [{ address: row.address, row: deleted }] },
    });
    return async () => {
      await this.#wrote(key, name, written, byte, { made: typed });
    };
  }

  /** The kind a follow of a held list or tree of 40 items answers a device one write behind it, that
   * write leaving it as `edited` (docs/spec/fields/log.yaml, Follow). */
  async #itemed(name: "items" | typeof TASKS, edited: (items: Value[]) => void): Promise<string> {
    const { key, id } = await this.#inserted();
    const wrote = async (items: Value[], byte: string): Promise<void> => {
      await this.#wrote(key, name, items, byte);
      await this.#registry.drain(JOBS);
    };
    const follow = async (version?: Value): Promise<Value> =>
      await this.#follow(id, await this.#disclosing(id, "admitted", { id }), name, version);
    await wrote(
      Array.from({ length: 40 }, (_, at) => ({
        [name === TASKS ? "t" : "k"]: `item ${at} of the list, a line of text`,
      })),
      "e1",
    );
    const version = valueField(await follow(), "control");
    if (version === undefined) this.#fail("read", "a follow of a list named no version");
    const items = [...valueItems(this.#rowValue(key, name))];
    edited(items);
    await wrote(items, "e2");
    return valueText(valueField(await follow(version), "kind"));
  }

  /** What a follow of a note's `name` tells a reader who holds it as it stood once his page showed it
   * at `shown` and `others` began, and asks once they ended, `barred` meanwhile or not: whether a
   * device holding that version, and one holding none of it, is handed `secret`. */
  async #taken(
    name: "body" | "rich" | "items" | typeof TASKS,
    shown: Value,
    others: (replay: Replay, key: string) => Promise<() => Promise<unknown>>,
    secret: string,
    [barred, stays]: readonly [boolean, boolean],
  ): Promise<[string, string]> {
    const { key, id } = await this.#inserted();
    await this.#wrote(key, name, shown, "e1");
    const end = await others(this, key);
    const caps = await this.#disclosing(id, "admitted", { id });
    const version = valueField(await this.#follow(id, caps, name), "control");
    if (version === undefined) this.#fail("read", `a first follow of ${name} named no version`);
    if (barred) await this.#registry.mutation("notes:label", { id, label: "barred" });
    await end();
    if (barred) await this.#registry.mutation("notes:label", { id, label: "readmitted" });
    const left = Replay.#spells(this.#rowValue(key, name), secret);
    if ((name === TASKS || name === "items") && left !== stays)
      this.#fail("threw", `${secret} ${left ? "stands" : "does not stand"} in ${name}`);
    const again = await this.#disclosing(id, "admitted", { id });
    const told = async (held?: Value): Promise<string> => {
      const answer = await this.#follow(id, again, name, held);
      const kind = valueText(valueField(answer, "kind"));
      if (kind === "renew") this.#fail("read", `a reader's follow of ${name} was not served`);
      return `${kind}, ${Replay.#spells(answer, secret) ? "handed" : "untold"}`;
    };
    return [await told(version), await told()];
  }

  /** What the tail of a logged `field` hands a reader who was shown it as `shown`, once other
   * devices wrote it `written` and then `shown` again, `barred` meanwhile or not: whether his read
   * past the cursor he holds, and one holding none of it, is handed `secret`. */
  async #tailed(
    field: string,
    shown: { t: string },
    written: (item: Value) => Value,
    secret: string,
    barred: boolean,
  ): Promise<[string, string]> {
    const { key, id } = await this.#inserted();
    const writers = ["e1", "e2", "e3"].map((byte) => byte.repeat(16)).values();
    const lay = async (value: Value): Promise<Value> => {
      const writer = writers.next().value;
      if (writer === undefined) this.#fail("threw", "a write past the writers");
      const args = { id, field, value };
      const sent = this.#sent("lay", args, 0, key, false, [], undefined, () => undefined);
      await this.#push([{ ...sent, asked: true }], writer);
      await this.#registry.drain(JOBS);
      const row = this.#store.docs(this.#store.scoped(App.TABLE)).find((doc) => doc._id === id);
      return Registry.value(row?.[field] ?? null);
    };
    const tail = async (cursor: Value): Promise<Value> => {
      const granted = (await this.#disclosing(id, "admitted", { id })).get(field);
      if (granted === undefined) this.#fail("read", `the page disclosed no ${field}`);
      const answer = Registry.value(
        await this.#registry.query("embedded:pull", {
          request: {
            kind: "tail",
            follows: [
              {
                table: App.TABLE,
                rowId: id,
                name: field,
                field: Lineage.ref(App.TABLE, id, field),
                ...granted,
                cursor,
              },
            ],
          },
        }),
      );
      const [tailed = null] = valueItems(valueField(answer, "tails"));
      if (valueField(tailed, "refusal") !== undefined)
        this.#fail("read", `a reader's tail of ${field} was refused`);
      if (valueField(tailed, "cursor") === undefined)
        this.#fail("read", `a reader's tail of ${field} named no cursor`);
      return tailed;
    };
    const first = await lay([shown]);
    const [item] = valueItems(first);
    if (item === undefined) this.#fail("threw", `the write left no item in ${field}`);
    const cursor = valueField(await tail(null), "cursor") ?? null;
    if (cursor === null) this.#fail("read", `a first tail of ${field} moved no cursor`);
    if (barred) await this.#registry.mutation("notes:label", { id, label: "barred" });
    if (!Replay.#spells(await lay(written(item)), secret))
      this.#fail("threw", `the write of ${field} left no ${secret}`);
    if (!equalValues(await lay(first), first))
      this.#fail("threw", `the write that took ${secret} back left ${field} otherwise`);
    if (barred) await this.#registry.mutation("notes:label", { id, label: "readmitted" });
    const told = async (held: Value) =>
      Replay.#spells(await tail(held), secret) ? "handed" : "untold";
    return [await told(cursor), await told(null)];
  }

  /** Whether any text or bytes of `value` spell `text`. */
  static #spells(this: void, value: Value, text: string): boolean {
    if (typeof value === "string") return value.includes(text);
    if (value instanceof ArrayBuffer) return Buffer.from(value).includes(text);
    if (Array.isArray(value)) return value.some((each) => Replay.#spells(each, text));
    if (value === null || typeof value !== "object") return false;
    return Object.values(value).some((each) => each !== undefined && Replay.#spells(each, text));
  }

  /** What {@link barred}'s record is answered, and sent again, and what a follow under the
   * capability he was last handed answers: another replica having written the body since
   * (`written`), or another note's. */
  async #answeredBarred(
    way: Barred,
    written: boolean,
  ): Promise<{ readonly answered: string; readonly followed: string }> {
    const beside = await this.#grown();
    // A writer no page handed the note keys his record on the empty text it began as.
    const stranger = way === "unread" ? "e8".repeat(16) : undefined;
    const { key, id, viewed } =
      stranger === undefined ? await this.#grown() : { ...(await this.#inserted()), viewed: "" };
    const caps = await this.#disclosing(id, "admitted", { id });
    if (!caps.has("body")) this.#fail("read", "the note was never disclosed");
    await this.#registry.mutation("notes:label", { id, label: "barred" });
    await this.#registry.drain(JOBS);
    const viewing = await this.#view(key, "body", new Map(), new Map(), stranger);
    const on = written ? { key, id, viewed } : beside;
    const theirs = `${on.viewed}theirs`;
    if (way === "outside")
      await this.#store.write(async (ctx) => {
        await ctx.app.patch(on.id, { body: theirs });
      });
    else {
      const other = "e7".repeat(16);
      const view = await this.#view(on.key, "body", new Map(), new Map(), other);
      const held = [{ ...(await this.#held(view, "body", theirs, 0)), argument: "body" }];
      const args = { id: on.id, body: theirs };
      const sent = this.#sent("jot", args, 0, on.key, false, held, undefined, () => undefined);
      await this.#push([{ ...sent, asked: true }], other);
      await this.#registry.drain(JOBS);
    }
    if (this.#rowValue(on.key, "body") !== theirs)
      this.#fail("threw", `the other write never landed, answered ${this.#answers.get(0)}`);
    if ((await this.#disclosing(id, "admitted", { id })).size > 0)
      this.#fail("read", "the note is still disclosed to the writer it bars");
    const followed = await this.#following(id, caps, "body");
    const body = `${viewed}his`;
    if (stranger === undefined) this.#counter += 1;
    const counter = stranger === undefined ? this.#counter : 0;
    const tie = writerTie(viewing.writer);
    // A deletion of what the writer at the index past his own typed, under a tie no writer has.
    const past = Author.device(viewing.own + 1);
    const spelled =
      way === "forged"
        ? viewing.field
            .diff(body, Author.device(viewing.own), tie, this.#offs)
            .map(({ address, ops }) => ({
              address: [...address],
              row: buffer(
                new Chunk(
                  ops.map(({ spans }) => ({
                    kind: "delete",
                    spans: spans.map((span) => ({
                      ...span,
                      run: span.run.map((element) =>
                        element.kind === "at"
                          ? { ...element, author: past, tie: new Tie(7, 7) }
                          : element,
                      ),
                    })),
                  })),
                ).encode(Chunk.OWN, tie),
              ),
            }))
        : undefined;
    const held = {
      ...(await this.#held(viewing, "body", body, counter)),
      ...(spelled === undefined ? {} : { rows: spelled }),
      argument: "body",
    };
    const his = this.#sent(
      "barred",
      {
        id,
        body,
        most: body.length,
        by: way === "quiet" ? "drop" : "refuse",
      },
      counter,
      key,
      false,
      [held],
      undefined,
      () => undefined,
    );
    const answered: string[] = [];
    for (let sent = 0; sent < 2; sent += 1) {
      this.#barred = undefined;
      try {
        await this.#push(
          [{ ...his, asked: true, ...(way === "claimed" ? { prepared: true as const } : {}) }],
          stranger,
        );
        answered.push(JSON.stringify(this.#barred ?? null, int64s));
      } catch (error) {
        if (error instanceof Stop) throw error;
        answered.push(`threw ${message(error)}`);
      }
    }
    return { answered: answered.join(", again "), followed };
  }

  /** Two devices that opened a body a write outside left over its log, each typing before the other's
   * fold reached it (`plain`, a body the log itself wrote): `followed`, keyed on that value laid over the log, as a follow hands it; `early`,
   * on the value alone, as a page hands it; or `vanished`, on the laid value once the write was taken
   * back and the log moved on under its numbers. What each first push answers, how many documents it
   * read, and the body once each record sent back was keyed again on the state a follow then hands. */
  async #overlaid(
    way: "plain" | "followed" | "early" | "vanished",
  ): Promise<{ readonly answered: string; readonly read: number[]; readonly body: string }> {
    const { key, id, viewed } = await this.#grown();
    const page = "outside";
    const patch = async (body: string): Promise<void> => {
      await this.#store.write(async (ctx) => {
        await ctx.app.patch(id, { body });
      });
    };
    if (way === "plain") await this.#registry.mutation("notes:jot", { id, body: page });
    else await patch(page);
    await this.#registry.drain(JOBS);
    const opened = async (writer: string): Promise<Viewed> => {
      const laid = await this.#view(key, "body", new Map(), new Map(), writer);
      if (way !== "early") return laid;
      const { ref: field, rowId, table } = laid;
      const kind = this.#kind("body");
      return await this.#store.read(this.#store.now, async (ctx) => {
        const first = Field.first({ field, table, rowId, name: "body" }, kind, page);
        const alone = Field.seeded(queried(ctx), first, kind, page);
        await alone.all();
        return { ...laid, field: alone, stored: false };
      });
    };
    const typing = [
      ["e5".repeat(16), (text: string) => `A ${text}`],
      ["e6".repeat(16), (text: string) => `${text} B`],
    ] as const;
    const views: Viewed[] = [];
    for (const [writer] of typing) views.push(await opened(writer));
    if (way === "vanished") {
      await patch(viewed);
      // Past a chunk's bound, so the log numbers new chunks where the laid value numbered its own.
      const between = `${viewed.slice(0, 100)}${"xy".repeat(4_000)}${viewed.slice(100)}`;
      await this.#registry.mutation("notes:jot", { id, body: between });
      await this.#registry.drain(JOBS);
    }
    const push = async (at: number, view: Viewed): Promise<string> => {
      const typed = typing[at];
      if (typed === undefined) this.#fail("threw", `no device ${at}`);
      const [writer, type] = typed;
      const body = type(valueText(await view.field.render()));
      const held = { ...(await this.#held(view, "body", body, 0)), argument: "body" };
      const sent = this.#sent(
        "jot",
        { id, body },
        0,
        key,
        false,
        [held],
        undefined,
        () => undefined,
      );
      try {
        await this.#push([{ ...sent, asked: true }], writer);
        if (this.#answers.get(0) !== "stale") return this.#answers.get(0) ?? "nothing";
        // Another's typing moved the text since: it goes again on the merged one.
        await this.#push([{ ...sent, asked: true, prepared: true }], writer);
        return `stale then ${this.#answers.get(0) ?? "nothing"}`;
      } catch (error) {
        if (Push.rekeyed(error)) return "keyed again";
        if (Push.unread(error)) return "unread";
        throw error;
      }
    };
    const answered: string[] = [];
    const read: number[] = [];
    for (const [at, view] of views.entries()) {
      const before = this.#store.counted.read;
      const first = await push(at, view);
      read.push(this.#store.counted.read - before);
      answered.push(first);
      if (first !== "keyed again") continue;
      const [writer] = typing[at] ?? typing[0];
      const again = await push(at, await this.#view(key, "body", new Map(), new Map(), writer));
      if (again !== "merge") answered.push(`then ${again}`);
    }
    await this.#registry.drain(JOBS);
    return { answered: answered.join(), read, body: valueText(this.#rowValue(key, "body")) };
  }

  /** What a follow under the capability a barred reader was last handed answers, before anyone writes
   * the body, once it is written, asked again with nothing written since, and once it is written back
   * as his page showed it: a body written through its log, one with a log written outside Embedded,
   * or one with none written so. */
  async #followedBarred(way: "logged" | "outside" | "bare"): Promise<string[]> {
    const { id, viewed } =
      way === "bare" ? { ...(await this.#inserted()), viewed: "" } : await this.#grown();
    const caps = await this.#disclosing(id, "admitted", { id });
    await this.#registry.mutation("notes:label", { id, label: "barred" });
    const kinds = [await this.#following(id, caps, "body")];
    for (const body of [`${viewed}theirs`, undefined, viewed]) {
      if (body !== undefined)
        await (way === "logged"
          ? this.#registry.mutation("notes:jot", { id, body })
          : this.#store.write(async (ctx) => {
              await ctx.app.patch(id, { body });
            }));
      await this.#registry.drain(JOBS);
      kinds.push(await this.#following(id, caps, "body"));
    }
    return kinds;
  }

  /** What a `status` and a `markers` read naming another replica's writer answer, before that writer
   * first writes a note's body and after: a caller of another account, or of the writer's own. */
  async #statusBeside(caller: "another" | "own"): Promise<[string, string]> {
    const { key, id, viewed } = await this.#grown();
    const other = "e7".repeat(16);
    const writer = Hex.encode(Writer.replica(other).bytes);
    const asked = async (): Promise<string> => {
      const bob = "https://oracle|bob";
      if (caller === "another")
        this.#registry.identity = { tokenIdentifier: bob, subject: "bob", issuer: "oracle" };
      const field = Lineage.ref(App.TABLE, id, "body");
      const answered: Value[] = [];
      for (const request of [
        { kind: "status", writer, field, record: 0 },
        { kind: "markers", member: writer },
      ])
        answered.push(Registry.value(await this.#registry.query("embedded:pull", { request })));
      this.#registry.identity = null;
      return JSON.stringify(answered, int64s);
    };
    const before = await asked();
    const body = `${viewed}theirs`;
    const view = await this.#view(key, "body", new Map(), new Map(), other);
    const held = [{ ...(await this.#held(view, "body", body, 0)), argument: "body" }];
    const sent = this.#sent("jot", { id, body }, 0, key, false, held, undefined, () => undefined);
    await this.#push([{ ...sent, asked: true }], other);
    await this.#registry.drain(JOBS);
    if (this.#rowValue(key, "body") !== body)
      this.#fail("threw", `the other write never landed, answered ${this.#answers.get(0)}`);
    return [await asked(), before];
  }

  /** The public `open` and `tail` of the logged list a page of the row `id` showed a reader, holding
   * one item texted `v1`: its log unbegun, or begun on an empty list before a write outside Embedded
   * put the item there (`laid`). `outside` and `lay` write one item texted `v{n}` in its place,
   * outside Embedded and through a mutation. */
  async #listing(laid: boolean) {
    const { key, id } = await this.#inserted();
    const of = (n: number): { t: string }[] => (n === 0 ? [] : [{ t: `v${n}` }]);
    const outside = async (n: number) => {
      await this.#store.write(async (ctx) => {
        await ctx.app.patch(id, { [REFS]: of(n) });
      });
    };
    const lay = async (n: number) => {
      await this.#registry.mutation("notes:lay", { id, field: REFS, value: of(n) });
      await this.#registry.drain(JOBS);
    };
    if (laid) {
      await outside(0);
      await lay(0);
    }
    await outside(1);
    const page = async (): Promise<Granted> => {
      const caps = await this.#disclosing(id, "admitted", { id });
      return caps.get(REFS) ?? this.#fail("read", `the page disclosed no ${REFS}`);
    };
    const open = async (value: Value, granted: Granted): Promise<Granted | undefined> => {
      const answer = Registry.value(
        await this.#registry.mutation(App.PUSH, {
          request: {
            kind: "open",
            contract: CURRENT_WIRE_CONTRACT_ID,
            epoch: this.#epoch ?? null,
            fields: [
              {
                table: App.TABLE,
                rowId: id,
                field: REFS,
                digest: hashValue(Domain.PLAIN, value),
                ...granted,
              },
            ],
          },
        }),
      );
      await this.#registry.drain(JOBS);
      const [given = null] = valueItems(valueField(answer, "fields") ?? []);
      const [cap, upTo] = [valueField(given, "cap"), valueField(given, "upTo")];
      return typeof cap === "string" && typeof upTo === "bigint" ? { cap, upTo } : undefined;
    };
    /** Whether a tail under `granted` reads the item texted `v{n}`. */
    const reads = async (granted: Granted, n: number): Promise<boolean> => {
      const answer = Registry.value(
        await this.#registry.query("embedded:pull", {
          request: {
            kind: "tail",
            follows: [
              {
                table: App.TABLE,
                rowId: id,
                name: REFS,
                field: Lineage.ref(App.TABLE, id, REFS),
                ...granted,
                cursor: null,
              },
            ],
          },
        }),
      );
      const [tailed = null] = valueItems(valueField(answer, "tails"));
      return valueItems(valueField(tailed, "rows") ?? []).some((row) => {
        const bytes = valueField(row, "row");
        return (
          bytes instanceof ArrayBuffer && new TextDecoder("latin1").decode(bytes).includes(`v${n}`)
        );
      });
    };
    /** What the row holds. */
    const listed = (): Value => {
      const row = this.#store.docs(this.#store.scoped(App.TABLE)).find((doc) => doc._id === id);
      return Registry.value(row?.[REFS] ?? null);
    };
    return { key, id, of, listed, outside, lay, page, open, reads };
  }

  /** docs/spec/fields/log.yaml, Seeded: what the public `open` answers a barred reader, under the
   * capability of the page that showed him `v1`, once `v7` was written over it (`way`) or nothing
   * was: for the item he was shown and for two he guesses, `v7` and `v8`; and whether a tail under
   * any capability so answered reads him `v7`. */
  async #namedBarred(way: "unwritten" | "outside" | "begun" | "laid"): Promise<{
    readonly named: string;
    readonly guessed: [string, string];
    readonly read: boolean;
  }> {
    const { id, of, outside, lay, page, open, reads } = await this.#listing(way === "laid");
    const shown = await page();
    await this.#registry.mutation("notes:label", { id, label: "barred" });
    if (way === "outside") await outside(7);
    else if (way !== "unwritten") await lay(7);
    let read = await reads(shown, 7);
    const answered = async (n: number): Promise<string> => {
      const granted = await open(of(n), shown);
      if (granted === undefined) return "nothing";
      read ||= await reads(granted, 7);
      return "a capability";
    };
    const guessed: [string, string] = [await answered(7), await answered(8)];
    return { named: await answered(1), guessed, read };
  }

  /** docs/spec/fields/log.yaml, Seeded; docs/spec/fields/lineage.yaml, Rendered: a list whose item
   * names a block a device made is opened by its page's reader under either spelling of that block,
   * the hosted id his page returned or the id its device minted, by which a device files it. */
  async #namedMinted(): Promise<void> {
    const { id, page, open } = await this.#listing(false);
    this.#counter += 1;
    const local = this.#local(App.BLOCKS);
    const key = this.#key();
    const made = this.#sent("block", { key }, this.#counter, key, false, [], local, () => {});
    await this.#push([{ ...made, asked: true }]);
    await this.#registry.drain(JOBS);
    const block = this.#store.docs(this.#store.scoped(App.BLOCKS)).find((each) => each.key === key);
    if (block === undefined) this.#fail("threw", "the device's block never landed");
    const naming = (ref: string): Value => [{ t: "v1", ref }];
    await this.#store.write(async (ctx) => {
      await ctx.app.patch(id, { [REFS]: naming(block._id) });
    });
    for (const [spelled, ref] of [
      ["the id its device minted", local],
      ["its hosted id", String(block._id)],
    ] as const)
      if ((await open(naming(ref), await page())) === undefined)
        this.#fail("read", `the open of a list naming a block by ${spelled} was answered nothing`);
  }

  /** docs/spec/fields/log.yaml, Seeded: a device's write that leaves the list as it was logs a row
   * beside the seed in the seed's transaction and reruns no page, and the list's reader is still
   * answered under the capability he was handed before it. */
  async #namedUnmoved(): Promise<void> {
    const other = await this.#listing(false);
    await other.lay(1);
    const { key, id, listed, page, open } = await this.#listing(false);
    await this.#store.write(async (ctx) => {
      await ctx.app.patch(id, { [REFS]: other.listed() });
    });
    const [shown, before] = [await page(), JSON.stringify(listed(), int64s)];
    this.#counter += 1;
    const same = this.#sent("trim", { id }, this.#counter, key, false, [], undefined, () => {});
    await this.#push([{ ...same, asked: true }]);
    await this.#registry.drain(JOBS);
    const rows = this.#store.docs("fieldLog").filter((doc) => doc.rowId === id);
    if (
      JSON.stringify(listed(), int64s) !== before ||
      rows.length !== 2 ||
      rows[0]?.ts !== rows[1]?.ts
    )
      this.#fail(
        "threw",
        `the unmoving write logged ${rows.length} rows and left the list ${JSON.stringify(listed(), int64s)}`,
      );
    if ((await open(listed(), shown)) === undefined)
      this.#fail("read", "the open of a list a later write left as it was answered nothing");
  }

  /** docs/spec/fields/log.yaml, Seeded; principles.NoLoss: a reader the application still admits.
   * The open of what his page shows him is answered, whether nobody wrote since (`v1`) or his page
   * ran again over the write of `v7` that logged its seed, or an outside write's adoption, in its own
   * transaction, and a tail under it then reads `v7`. An item he added to the empty list, sent once
   * another's write logged an outside one's in its own transaction, stands beside that write's. */
  async #namedAdmitted(): Promise<void> {
    for (const laid of [false, true]) {
      const { listed, lay, page, open, reads } = await this.#listing(laid);
      const current = async () => {
        return await open(listed(), await page());
      };
      if ((await current()) === undefined)
        this.#fail("read", "the open of a list nobody wrote since its page was answered nothing");
      await lay(7);
      const granted = await current();
      if (granted === undefined || !(await reads(granted, 7)))
        this.#fail("read", "the open of a list a later page shows was answered no reading of it");
    }
    await new Replay(this.seed).#namedMinted();
    await new Replay(this.seed).#namedUnmoved();
    const { key, id, of, listed, outside, lay, page } = await this.#listing(true);
    await outside(0);
    const kind = this.#app.installation.kinds.get(App.TABLE)?.get(REFS);
    if (kind === undefined) this.#fail("threw", "the app declares no refs kind");
    const [his] = this.#lay(key, id, new Fold(kind, Fold.TOP), of(5), 0, await page());
    await outside(2);
    await lay(7);
    const added = { name: "trim" as const, args: { id, add: "v5" }, asked: true as const };
    await this.#push([
      { ...his, ...added, logged: his.logged?.map(({ argument: _, ...row }) => row) },
    ]);
    await this.#registry.drain(JOBS);
    const kept = JSON.stringify(listed(), int64s);
    if (!kept.includes("v5") || !kept.includes("v7"))
      this.#fail("lost", `a record beside another's write left the list ${kept}`);
  }

  /** docs/spec/fields/log.yaml, Unshown; principles.Authorization: a writer the application refuses,
   * shown a note's body before it barred him, pushes his record over that body himself, as no honest
   * device does. His answer is the same whether or not another replica wrote the body since: where
   * its argument is prepared from the head's, where an outside write seeded the body again, and where
   * his ops name another author's items, and where he says his record was answered `stale`, so that
   * the application checks the length of the text the head prepares; where the application drops his
   * write without refusing it; and where he was never shown the note and knows only its id. */
  async barred(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const ways: [Barred, string][] = [
            ["stale", "a barred writer's record over the body he last saw"],
            ["outside", "a barred writer's record over a body seeded again outside"],
            ["forged", "a barred writer's record of another author's items"],
            ["claimed", "a barred writer's record he says to prepare first"],
            ["quiet", "a barred writer's record the application drops without a word"],
            [
              "unread",
              "a record of a writer never shown the note, over the empty text it began as",
            ],
          ];
          for (const [way, said] of ways) {
            const written = await new Replay(this.seed).#answeredBarred(way, true);
            const alone = await new Replay(this.seed).#answeredBarred(way, false);
            this.#say(
              `barred ${way}: written ${written.answered}, followed ${written.followed}; alone ${alone.answered}, followed ${alone.followed}`,
            );
            if (!["forged", "quiet"].includes(way) && !alone.answered.includes("NOT_A_MEMBER"))
              this.#fail("threw", `${said}, nobody else writing it, answered ${alone.answered}`);
            this.#alike(`barred ${way}`, `${said}, another's write since,`, [
              written.answered,
              alone.answered,
            ]);
          }
          // docs/spec/fields/log.yaml, Reseeded; lean/Embedded/Told.lean, all_stay, counted_wrong
          const followed = await new Replay(this.seed).#overlaid("followed");
          this.#say(`overlaid followed: ${JSON.stringify(followed)}`);
          const plain = await new Replay(this.seed).#overlaid("plain");
          // The first push replaces the log's documents (docs/spec/fields/log.yaml, Reseeded).
          if ((followed.read[1] ?? 0) > (plain.read[1] ?? 0))
            this.#fail(
              "read",
              `a record typed on a body written outside over its log read ${followed.read[1]} documents, and one typed on the log's own ${plain.read[1]}`,
            );
          if (followed.answered !== plain.answered || followed.body !== "A outside B")
            this.#fail(
              "lost",
              `two devices each typed on a body written outside over its log, and it stands ${JSON.stringify(followed.body)}, answered ${followed.answered}`,
            );
          for (const [way, said] of [
            [
              "early",
              "two devices' records of a body written outside over its log, keyed on it alone,",
            ],
            [
              "vanished",
              "two devices' records of a body written outside and taken back, its log moved on,",
            ],
          ] as const) {
            const { answered } = await new Replay(this.seed).#overlaid(way);
            this.#alike(`overlaid ${way}`, said, [answered, "keyed again,keyed again"]);
          }
          const logged = await new Replay(this.seed).#followedBarred("logged");
          const outside = await new Replay(this.seed).#followedBarred("outside");
          const bare = await new Replay(this.seed).#followedBarred("bare");
          this.#say(
            `barred follow: logged ${logged.join()}; outside ${outside.join()}; bare ${bare.join()}`,
          );
          if (logged.join() !== "started,renew,renew,renew")
            this.#fail(
              "read",
              `a follow under a barred reader's last capability answered ${logged.join()} as the body was written, let be and written back: it tells him once, and is renewed for good`,
            );
          for (const [check, said, kinds] of [
            ["barred follow outside", "a body with a log written outside,", outside],
            ["barred follow back", "a body with no log written outside,", bare],
          ] as const)
            this.#alike(check, `a barred reader's follow of ${said} then written back,`, [
              String(kinds[1]),
              String(kinds[3]),
            ]);
          this.#alike(
            "barred status",
            "a status and a markers read naming another account's writer, once it wrote the body,",
            await new Replay(this.seed).#statusBeside("another"),
          );
          const [own, unmet] = await new Replay(this.seed).#statusBeside("own");
          if (!own.includes('"index"') || !own.includes('"ready"') || unmet.includes('"index"'))
            this.#fail(
              "read",
              `a status and a markers read of a writer of the caller's own account answered ${own} once it wrote the body, and ${unmet} before`,
            );
          const told: string[] = [];
          for (const way of ["outside", "begun", "laid"] as const) {
            const { named, guessed, read } = await new Replay(this.seed).#namedBarred(way);
            this.#say(`barred open ${way}: named ${named}, guessed ${guessed.join(" and ")}`);
            this.#alike(
              `barred guess ${way}`,
              `a barred reader's open naming what a list now holds, written ${way},`,
              guessed,
            );
            if (read)
              this.#fail(
                "read",
                `a barred reader's open of a list, written ${way}, answered a capability that reads him the write`,
              );
            told.push(named);
          }
          const { named } = await new Replay(this.seed).#namedBarred("unwritten");
          this.#alike(
            "barred named",
            "a barred reader's open naming the list he was shown, written since,",
            [told.join(), told.map(() => named).join()],
          );
          await new Replay(this.seed).#namedAdmitted();
          // docs/spec/fields/log.yaml, Follow; principles.Authorization
          const secret = "SECRETTEXT";
          // Past the weight a kept fold's records may reach (docs/spec/fields/merge.yaml, Floor).
          const page = "shown ".repeat(500);
          const linked = (value: string) => ({
            text: page,
            marks: [{ from: 0, to: 6, key: "link", value }],
          });
          // docs/spec/mutations/revisions.yaml, Patch; lean/Embedded/Told.lean, restore_keeps
          for (const by of ["retyped", "corrected", "twice", "ahead"] as const) {
            const { verdict, past } = await new Replay(this.seed).#restoredBeside(page, by);
            this.#say(`restored beside, ${by}: ${verdict} ${JSON.stringify(past)}`);
            if (verdict !== "" || past !== "hello")
              this.#fail(
                "lost",
                `a restore of a body, written before others typed "hello" on it (${by}), was judged ${JSON.stringify(verdict)} and left ${JSON.stringify(past)} past the saved text`,
              );
          }
          const undone = `Saved ${page}undone`;
          const bold = [{ from: 0, to: 5, key: "bold", value: true }];
          const overs: [string, string, "body" | "rich", Value, Value, Value[]][] = [
            ["typed", "typed on it", "body", `Saved ${page}`, undone, [`${undone}hello`]],
            [
              "removed",
              "deleted a character it keeps and typed on it",
              "body",
              `Saved ${page}`,
              undone,
              [undone.slice(1), `${undone.slice(1)}hello`],
            ],
            [
              "marked",
              "made a word it keeps bold and typed on it",
              "rich",
              { text: `Saved ${page}`, marks: [] },
              { text: undone, marks: [] },
              [
                { text: undone, marks: bold },
                { text: `${undone}hello`, marks: bold },
              ],
            ],
          ];
          for (const [way, said, name, saved, base, since] of overs) {
            const { verdict, left } = await new Replay(this.seed).#restoredOver(
              name,
              saved,
              base,
              since,
            );
            const text =
              typeof left === "string" ? left : valueText(valueField(left ?? null, "text"));
            this.#alike(
              `restored over ${way}`,
              `a restore of a ${name} written before others ${said}`,
              [
                text.endsWith("hello") ? "what they typed" : `${verdict}, and none of it`,
                "what they typed",
              ],
            );
          }
          // docs/spec/fields/log.yaml, Follow; principles.Cost
          const edits: [string, "items" | typeof TASKS, (items: Value[]) => void][] = [
            ["put", "items", (items) => items.splice(7, 0, { k: "added" })],
            [
              "changed",
              "items",
              (items) => items.splice(7, 1, { ...record(items[7] ?? null), k: "changed" }),
            ],
            ["dropped", "items", (items) => items.splice(7, 1)],
            [
              "typed in",
              TASKS,
              (items) => items.splice(7, 1, { ...record(items[7] ?? null), t: "item 7, typed in" }),
            ],
          ];
          for (const [way, name, edited] of edits)
            this.#alike(
              `listed ${way}`,
              `a follow of ${name} one write behind, an item of it ${way},`,
              [await new Replay(this.seed).#itemed(name, edited), "followed"],
            );
          const unreached = await new Replay(this.seed).#restoredBeside("shown", "retyped");
          this.#say(`restored beside, unreached: ${JSON.stringify(unreached)}`);
          if (unreached.verdict !== "replaced")
            this.#fail(
              "read",
              `a restore written on a version no kept fold reaches was judged ${JSON.stringify(unreached.verdict)}`,
            );
          const typed = `${page}${secret}`;
          const word = "linked ";
          const worded = (marks: Value[]) => ({ text: `${word}${page}`, marks });
          const over = { from: 0, to: word.length, key: "link", value: secret };
          const back =
            (name: "body" | "rich", shown: Value, written: Value): Others =>
            async (replay, key) => {
              await Promise.resolve();
              return async () => {
                await replay.#wrote(key, name, written, "e2");
                await replay.#wrote(key, name, shown, "e3");
              };
            };
          const lines = (key: string): Value[] =>
            Array.from({ length: 40 }, (_, at) => ({ [key]: `${at}: ${"shown ".repeat(8)}` }));
          const keyed = lines("k");
          const first =
            (fields: { readonly [key: string]: Value | undefined }) =>
            ([item = null, ...rest]: readonly Value[]): Value[] => [
              { ...valueObject(item), ...fields },
              ...rest,
            ];
          type Edited = (items: readonly Value[]) => Value[];
          const edited =
            (name: "items" | typeof TASKS, ...edits: readonly Edited[]): Others =>
            async (replay, key) => {
              await Promise.resolve();
              return async () => {
                for (const [at, edit] of edits.entries())
                  await replay.#wrote(
                    key,
                    name,
                    edit(valueItems(replay.#rowValue(key, name))),
                    `e${at + 2}`,
                  );
              };
            };
          const raced =
            (name: "items" | typeof TASKS, edit: Edited): Others =>
            async (replay, key) => {
              const items = valueItems(replay.#rowValue(key, name));
              const made = await replay.#made(key, name, edit(items), "e3".repeat(16));
              await replay.#wrote(key, name, items.slice(1), "e2");
              return async () => await replay.#wrote(key, name, edit(items), "e3", { made });
            };
          // An item's text, and what typed into it passes one chunk's characters and so re-keys it.
          const filled = "shown ".repeat(682);
          const more = "typed ".repeat(342);
          // docs/spec/fields/log.yaml, Follow; lean/Embedded/Told.lean, follow_untold
          const takes: readonly [
            string,
            "body" | "rich" | "items" | typeof TASKS,
            Value,
            Others,
            boolean,
            string,
          ][] = [
            [
              "typed and left",
              "body",
              page,
              async (replay, key) => async () => await replay.#wrote(key, "body", typed, "e2"),
              false,
              "followed, handed",
            ],
            [
              "typed, deleted, its reader barred between",
              "body",
              page,
              back("body", page, typed),
              true,
              UNTOLD,
            ],
            ["typed, deleted", "body", page, back("body", page, typed), false, UNTOLD],
            [
              "typed and cut by its own record's handler",
              "body",
              page,
              async (replay, key) => async () =>
                await replay.#wrote(key, "body", page, "e2", { past: secret }),
              false,
              UNTOLD,
            ],
            [
              "deleted before the record that typed it landed, its reader between the two",
              "body",
              page,
              async (replay, key) =>
                await replay.#early(
                  key,
                  page,
                  "e1",
                  "body",
                  `${page}kept${secret}`,
                  Replay.#untyped("kept", secret),
                ),
              false,
              UNTOLD,
            ],
            [
              "a link written over",
              "rich",
              linked("shown"),
              back("rich", linked("shown"), linked(secret)),
              false,
              UNTOLD,
            ],
            [
              "a link laid on a word deleted first",
              "rich",
              worded([]),
              async (replay, key) => {
                const made = await replay.#made(key, "rich", worded([over]), "e3".repeat(16));
                return async () => {
                  await replay.#wrote(key, "rich", { text: page, marks: [] }, "e2");
                  await replay.#wrote(key, "rich", worded([over]), "e3", { made });
                };
              },
              false,
              UNTOLD,
            ],
            [
              "typed into an item's text, that text re-keyed as another typed on, and deleted",
              TASKS,
              [filled, ...Array.from({ length: 200 }, () => "")].map((t) => ({ t })),
              edited(
                TASKS,
                first({ t: `${secret}${filled}` }),
                first({ t: `${secret}${more}${filled}` }),
                first({ t: `${more}${filled}` }),
              ),
              false,
              UNTOLD,
            ],
            [
              "an item put and left",
              "items",
              keyed,
              edited("items", (items) => [...items, { k: secret }]),
              false,
              "followed, handed",
            ],
            [
              "an item put and dropped",
              "items",
              keyed,
              edited(
                "items",
                (items) => [...items, { k: secret }],
                (items) => items.slice(0, -1),
              ),
              false,
              UNTOLD,
            ],
            [
              "an item's value changed and changed back",
              "items",
              keyed,
              edited("items", first({ k: secret }), first(valueObject(keyed[0]) ?? {})),
              false,
              UNTOLD,
            ],
            [
              "an item's value changed that another dropped first",
              "items",
              keyed,
              raced("items", first({ k: secret })),
              false,
              UNTOLD,
            ],
            [
              "text typed into an item that another dropped first",
              TASKS,
              lines("t"),
              raced(TASKS, first({ t: `0: ${"shown ".repeat(8)}${secret}` })),
              false,
              UNTOLD,
            ],
            [
              "an item dropped before the record that put it landed, its reader between the two",
              "items",
              keyed,
              async (replay, key) => {
                const items = [...valueItems(replay.#rowValue(key, "items"))];
                const put = [...items, { k: secret }];
                return await replay.#early(key, items, "e1", "items", put, (ops, author) => {
                  const [item] = ops.flatMap((op) => (op.kind === "put" ? op.items : []));
                  if (item === undefined) return undefined;
                  return { kind: "drop", id: new ItemId(author, item.id.counter), spans: [] };
                });
              },
              false,
              UNTOLD,
            ],
          ];
          for (const [said, name, shown, others, barred, expected] of takes) {
            const told = await new Replay(this.seed).#taken(name, shown, others, secret, [
              barred,
              expected !== UNTOLD,
            ]);
            this.#say(`taken, ${said}: ${told.join("; ")}`);
            if (told[0] !== expected)
              this.#fail("read", `a follow past ${name} ${said} was ${told[0]}, not ${expected}`);
            if (expected === UNTOLD && told[1] !== UNTOLD)
              this.#fail("read", `a first follow past ${name} ${said} was ${told[1]}`);
          }
          // docs/spec/fields/log.yaml, Follow; principles.Authorization
          for (const order of ["before", "after"] as const) {
            const told = await new Replay(this.seed).#taken(
              TASKS,
              [{ t: "parent" }, { t: "beside" }],
              async (replay, key) => {
                const [parent = null, beside = null] = valueItems(replay.#rowValue(key, TASKS));
                const child = { t: secret, parent: valueText(valueField(parent, "_id")) };
                const put = [parent, child, beside];
                const dropped = await replay.#made(key, TASKS, [beside], "e3".repeat(16));
                const made = await replay.#made(key, TASKS, put, "e2".repeat(16));
                const writes = [
                  async () => await replay.#wrote(key, TASKS, put, "e2", { made }),
                  async () => await replay.#wrote(key, TASKS, [beside], "e3", { made: dropped }),
                ];
                return async () => {
                  for (const write of order === "after" ? writes : writes.reverse()) await write();
                };
              },
              secret,
              [false, false],
            );
            this.#alike(
              `hidden child, node dropped ${order}`,
              `a reader's follow of a tree, and a first follow, once a child was put under a node another writer dropped ${order} it, no page showing it,`,
              [told.map((each) => each.replace(/.*, /, "")).join(), "untold,untold"],
            );
          }
          // docs/spec/fields/log.yaml, Feed; principles.Authorization
          const lists: [string, (item: Value) => Value][] = [
            [REFS, (item) => [item, { t: secret }]],
            [REFS, (item) => [{ ...record(item), t: `shown${secret}` }]],
            [OUTLINE, (item) => [item, { t: secret, parent: valueText(valueField(item, "_id")) }]],
          ];
          const tails: [string, string][] = [];
          for (const [field, written] of lists)
            for (const barred of [true, false]) {
              const reader = new Replay(this.seed);
              const told = await reader.#tailed(field, { t: "shown" }, written, secret, barred);
              // One never barred might have been shown it, so only that he is served is asked.
              if (barred) tails.push(told);
            }
          for (const [at, check, said] of [
            [0, "barred tailed", "past the cursor he holds"],
            [1, "barred tailed first", "holding none of it"],
          ] as const)
            this.#alike(
              check,
              `a reader's tail of a list's item, an item's text and a tree's child written and taken back, read ${said},`,
              [tails.map((told) => told[at]).join(), tails.map(() => "untold").join()],
            );
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** What `name` answers `args`, or the text of its refusal. */
  /** docs/spec/sync/pages.yaml, Chunked: how many chunks an answer spans, one naming no part. */
  static #chunks(this: void, answer: Value): number {
    const part = valueField(answer, "part");
    if (part === undefined) return 1;
    const chunks = valueField(part, "chunks");
    return typeof chunks === "number" ? chunks : 0;
  }

  static #digest(this: void, answer: Value): Value | undefined {
    return valueField(valueField(answer, "part") ?? null, "digest");
  }

  static #drawn(this: void, answer: Value): Value | undefined {
    return valueField(valueField(answer, "part") ?? null, "drawn");
  }

  /** docs/spec/sync/pages.yaml, Chunked: a read's answer as the device lands it, each later chunk
   * read at its index, every chunk naming one digest and the text they spell digesting to it. */
  async #landed(name: string, args: Record<string, unknown>): Promise<Value> {
    const request = record(args[Transport.READ]) ?? {};
    const first = Registry.value(await this.#registry.query(name, args));
    const drawn = Replay.#drawn(first);
    const chunk = async (at: number) =>
      Registry.value(
        await this.#registry.query(name, {
          ...args,
          [Transport.READ]: { ...request, chunk: at, drawn },
        }),
      );
    if (DocumentSize.value(first) > LIMITS.functionResultBytes)
      this.#fail("refused", `${name}'s chunk 0 is past Convex's return limit`);
    const digest = Replay.#digest(first);
    const chunks = Replay.#chunks(first);
    let text = valueText(valueField(first, "text") ?? null);
    for (let at = 1; at < chunks; at += 1) {
      const later = await chunk(at);
      if (
        Replay.#digest(later) !== digest ||
        Replay.#chunks(later) !== chunks ||
        DocumentSize.value(later) > LIMITS.functionResultBytes
      )
        this.#fail(
          "refused",
          `${name}'s chunk ${at} named another answer than its chunk 0, or was past the return limit`,
        );
      text += valueText(valueField(later, "text") ?? null);
    }
    if (
      chunks > 1 &&
      Hex.encode(new Hasher(Domain.CHUNK).fixed(Bytes.utf8(text)).finish()) !== digest
    )
      this.#fail("refused", `${name}'s chunks spell a text their digest does not name`);
    const answer = Values.decodeJson(JSON.parse(text));
    if (answer !== null && typeof answer === "object" && !Array.isArray(answer)) {
      const { result } = answer;
      if (typeof result === "string") answer.result = Values.decodeJson(JSON.parse(result));
    }
    return Values.convex(answer);
  }

  async #answer(
    name: string,
    args: Record<string, unknown>,
    kind: "query" | "mutation" = "query",
  ): Promise<string> {
    try {
      const answered = name.startsWith(`${Transport.READS}/`)
        ? await this.#landed(name, args)
        : kind === "query"
          ? Registry.value(await this.#registry.query(name, args))
          : Registry.value(await this.#registry.mutation(name, args));
      return JSON.stringify(answered, int64s);
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
  }

  /** docs/spec/fields/disclosure.yaml, Capability, Absent: a page of `listed` discloses a row's
   * started `body` under `{cap, upTo}` and its absent `t1` under none. A follow under that
   * capability answers `body` while nothing past `upTo` moved it; once a `jot` changed `body` and
   * added `t1` after the page ran, it answers no state of `body`, as a device whose access ended
   * reads nothing past its last page, and only a fresh page discloses `t1` and reads them both;
   * docs/spec/fields/feeds.yaml, Tail: a tail under the capability of a device handed no later
   * page, as one whose access ended, reads what was logged to its `upTo` and nothing after. */
  async disclosed(): Promise<Failure | undefined> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          await this.#registry.mutation(App.PUSH, {
            request: { kind: "reset", contract: CURRENT_WIRE_CONTRACT_ID },
          });
          const key = this.#key();
          this.#counter += 1;
          await this.#push([
            this.#sent("insert", { key }, this.#counter, key, false, [], this.#local(), (rows) => {
              rows.set(key, { ...EMPTY, key });
            }),
          ]);
          await this.#settle();
          await this.#push([await this.#jot(key, ["body"], "seen")]);
          await this.#settle();
          const id = this.#ids.get(key);
          if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
          const disclose = async (): Promise<Capped> =>
            await this.#disclosing(id, "listed", {
              paginationOpts: { numItems: 1, cursor: null },
              fail: false,
            });
          const follow = async (caps: Capped, name: string): Promise<string> =>
            await this.#following(id, caps, name);
          const first = await disclose();
          if (first.has("t1"))
            this.#fail("read", "a page handed a capability for t1, absent at its snapshot");
          const before = await follow(first, "body");
          if (before !== "started")
            this.#fail(
              "read",
              `a follow under the page's capability answered body ${before} with nothing past its snapshot`,
            );
          const unwritten = await follow(first, "rich");
          if (unwritten !== "unstarted")
            this.#fail(
              "read",
              `a follow under the page's capability answered rich, never started, ${unwritten}`,
            );
          const written = { marks: [], text: "outside" };
          // An outside patch, as Convex's dashboard or a plain mutation writes it: no fold moves
          // the field's control.
          await this.#store.write(async (ctx) => {
            await ctx.app.patch(App.TABLE, id, { rich: written });
          });
          const modeled = this.#model.get(key);
          if (modeled !== undefined) this.#model.set(key, { ...modeled, rich: written });
          const outside = await follow(first, "rich");
          if (outside !== "renew")
            this.#fail(
              "read",
              `a follow under the capability a page disclosed at its snapshot answered rich ${outside}, after an outside write moved it past that snapshot`,
            );
          await this.#push([await this.#jot(key, ["body", "t1"], "late")]);
          await this.#settle();
          const after = await follow(first, "body");
          if (after !== "renew")
            this.#fail(
              "read",
              `a follow under the capability a page disclosed at its snapshot answered body ${after}, after body changed past that snapshot`,
            );
          const tail = async (
            caps: Capped,
            cursor: Value,
          ): Promise<{ rows: number; upTo: Value; cursor: Value }> => {
            const handed = caps.get("body");
            if (handed === undefined) this.#fail("read", "the page disclosed no body");
            const answer = Registry.value(
              await this.#registry.query("embedded:pull", {
                request: {
                  kind: "tail",
                  follows: [
                    {
                      table: App.TABLE,
                      rowId: id,
                      name: "body",
                      field: Lineage.ref(App.TABLE, id, "body"),
                      ...handed,
                      cursor,
                    },
                  ],
                },
              }),
            );
            const [tailed] = valueItems(valueField(answer, "tails"));
            return {
              rows: valueItems(valueField(tailed ?? null, "rows") ?? []).length,
              upTo: valueField(tailed ?? null, "upTo") ?? null,
              cursor: valueField(tailed ?? null, "cursor") ?? null,
            };
          };
          const fresh = await disclose();
          const renewed = [await follow(fresh, "body"), await follow(fresh, "t1")];
          if (renewed.some((kind) => kind !== "started"))
            this.#fail(
              "read",
              `a follow under a fresh page's capability answered body ${renewed[0]} and t1 ${renewed[1]}`,
            );
          const capped = first.get("body")?.upTo;
          if (capped === undefined) this.#fail("read", "the page disclosed no body");
          const logged = async (counter: number, ts?: bigint): Promise<void> => {
            await this.#store.write(async (ctx) => {
              const empty = closedRow(
                new Logged(Writer.replica(REPLICA), counter, 0, new Frontier(), []),
                undefined,
              );
              await ctx.db.insert("fieldLog", {
                field: Lineage.ref(App.TABLE, id, "body"),
                table: App.TABLE,
                rowId: id,
                ts: ts ?? commitTsPlaceholder,
                seq: counter,
                writer: empty.writer.hex,
                counter,
                row: arrayBuffer(empty.encode()),
                lead: arrayBuffer(empty.lead(undefined)),
                verdict: "rendered",
              });
            });
          };
          await this.#store.write(async (ctx) => {
            await ctx.db.insert("fieldLive", { field: Lineage.ref(App.TABLE, id, "body") });
          });
          await logged(1_000_001, capped);
          await logged(1_000_002);
          const kept = await tail(first, null);
          const rest = await tail(first, kept.cursor);
          const handed = await tail(await disclose(), null);
          if (kept.upTo !== capped || kept.rows !== 1 || rest.rows !== 0 || handed.rows !== 2)
            this.#fail(
              "read",
              `a tail under the capability of a device handed no later page read ${kept.rows} rows to ${typeof kept.upTo === "bigint" ? kept.upTo.toString() : "no upTo"} and ${rest.rows} past them, one under a fresh page's ${handed.rows}: not the 1 logged at its upTo ${capped} and nothing after`,
            );
        });
        return undefined;
      } catch (error) {
        if (error instanceof Stop) return error.failure;
        throw error;
      }
    });
  }

  /** The deployment's `notes` row of `key`. */
  #row(key: string): Doc {
    const [doc] = this.#rows("key", [key]);
    if (doc === undefined) this.#fail("lost", `the row ${key} is gone`);
    return doc;
  }

  /** The deployment's `notes` rows whose `field` is each of `values`, in their order, from one scan
   * of the table. */
  #rows(field: "key" | "_id", values: readonly string[]): Doc[] {
    const docs = new Map(
      this.#store.docs(this.#store.scoped(App.TABLE)).map((doc) => [doc[field], doc]),
    );
    return values.map((value) => {
      const doc = docs.get(value);
      if (doc === undefined) this.#fail("lost", `the row ${value} is gone`);
      return doc;
    });
  }

  /** docs/spec/mutations/admission.yaml, Slot: a push refused with `data` characters, then a push's
   * mark of the writer's newest deployment counter, which its admission row
   * held none of: the row's bytes after each, and what a resend of the refusal answers. */
  async logged(
    data: number,
  ): Promise<{ failure?: Failure; fitted: number; most: number; resent: string }> {
    const out = { fitted: 0, most: 0, resent: "" };
    return await this.#quiet(async () => {
      try {
        await this.#guard(async () => {
          const { key } = await this.#inserted();
          const before = this.#acked;
          const denied = await this.#denied(key, data);
          out.fitted = this.#admission().bytes;
          await this.#store.write(async (ctx) => {
            const admissions: Admissions = Reflect.construct(Admissions, [ctx, undefined]);
            await (await admissions.receipts(WRITER)).hold([]);
            await new Log(admissions).mark({ writer: WRITER, deployed: denied.counter });
            await admissions.file();
            await admissions.close();
          });
          const { row, bytes } = this.#admission();
          if (row.deployed !== denied.counter) this.#fail("threw", "the call marked no counter");
          out.most = bytes;
          this.#acked = before;
          this.#answers.delete(denied.counter);
          await this.#push([denied]);
          out.resent = this.#answers.get(denied.counter) ?? "none";
        });
        return out;
      } catch (error) {
        if (error instanceof Stop) return { failure: error.failure, ...out };
        throw error;
      }
    });
  }

  /** The control of the held text `field`: its stored bytes and its re-key maps'. */
  #control(field: string): { id: string; weight: number; mapped: number; version: number } {
    const doc = this.#store.docs("chunkHeads").find((each) => each.field === field);
    if (doc === undefined || typeof doc.weight !== "number")
      return this.#fail("threw", `the held text ${field} has no control`);
    const mapped = record(doc.mapped)?.weight;
    return {
      id: doc._id,
      weight: doc.weight,
      mapped: typeof mapped === "number" ? mapped : 0,
      version: Number(record(doc.version)?.counter),
    };
  }

  /** `count` re-key maps kept for the held text `field`, each {@link OVER} bytes past its stored
   * bytes. */
  async #outweigh(field: string, count: number, version = 1): Promise<void> {
    const { id, weight, mapped } = this.#control(field);
    await this.#store.write(async (ctx) => {
      for (let inc = -1; inc >= -count; inc -= 1)
        await ctx.db.insert("chunkMaps", {
          field,
          inc,
          version,
          map: new Uint8Array(weight + OVER).buffer,
        });
      await ctx.db.patch("chunkHeads", id, {
        mapped: { weight: mapped + count * (weight + OVER), least: -count },
      });
    });
  }

  /** The held text `field` left with no kept fold, as a re-key leaves a field none followed. */
  async #unkept(field: string): Promise<void> {
    const { id } = this.#control(field);
    await this.#store.write(async (ctx) => {
      await ctx.db.patch("chunkHeads", id, { folds: undefined });
    });
  }

  /** The device's admission row and its bytes as a document. */
  #admission(): { row: Doc; bytes: number } {
    const row = this.#store.docs("admissions").find((each) => each.writer === WRITER);
    if (row === undefined) return this.#fail("threw", "the writer has no admission row");
    const { _id, _creationTime, ...held } = row;
    return { row, bytes: DocumentSize.measure(held, LIMITS.longestId) };
  }

  /** A `denied` record pushed, its receipt holding `data` characters. */
  async #denied(key: string, data: number): Promise<Sent> {
    this.#counter += 1;
    const args = { data: "d".repeat(data) };
    const sent = this.#sent(
      "denied",
      args,
      this.#counter,
      key,
      true,
      [],
      undefined,
      () => undefined,
    );
    await this.#push([sent]);
    return sent;
  }

  /** A row the device inserted, settled: its key and its hosted id. */
  async #inserted(): Promise<{ key: string; id: string }> {
    const key = this.#key();
    const local = this.#local();
    this.#counter += 1;
    await this.#push([
      this.#sent("insert", { key }, this.#counter, key, false, [], local, (rows) => {
        rows.set(key, { ...EMPTY, key });
      }),
    ]);
    await this.#settle();
    const id = this.#ids.get(key);
    if (id === undefined) this.#fail("threw", "the insert answered no hosted id");
    return { key, id };
  }

  /** {@link #inserted}, its held `body` grown to {@link GROWN} characters, settled: its key, its
   * hosted id and the body a view of it renders. */
  async #grown(): Promise<{ key: string; id: string; viewed: string }> {
    const { key, id } = await this.#inserted();
    await this.#push([await this.#jot(key, ["body"], "a".repeat(GROWN))]);
    await this.#settle();
    const viewed = await this.#view(key, "body", new Map(), new Map());
    return { key, id, viewed: valueText(await viewed.field.render()) };
  }

  /** A record setting the plain `label` of `key`'s row, `id`, to `label`: a `label`, or a
   * `relabel` whose nested call writes it. Its answer is its shape's to judge. */
  #labeling(via: "label" | "relabel", key: string, id: string, label: string): Sent {
    this.#counter += 1;
    return {
      ...this.#sent(via, { id, label }, this.#counter, key, false, [], undefined, () => undefined),
      asked: true,
    };
  }

  /** A `lay` of `key`'s logged `refs` as `value`, its row authored on the device's `fold` with
   * ids minted from `clock`, past every id an earlier record minted; and the clock past its own. */
  #lay(
    key: string,
    id: string,
    fold: Fold,
    value: Value,
    clock: number,
    granted: { cap: string; upTo: bigint },
    /** Another device, whose first record this is. */
    replica = REPLICA,
    field = REFS,
  ): [Sent, number] {
    if (replica === REPLICA) this.#counter += 1;
    const counter = replica === REPLICA ? this.#counter : 0;
    const writer = Writer.replica(replica);
    const frontier = fold.frontier();
    const from = Math.max(clock, counter);
    const ops = fold.write(frontier, [writer, counter + 1], [writer, from], value);
    const minted = ops.reduce((sum, op) => sum + opMinted(op), 0);
    const row = new Logged(writer, counter + 1, UNSETTLED, frontier, ops);
    const sent: Sent = {
      ...this.#sent("lay", { id, field, value }, counter, key, false, [], undefined, (rows) => {
        const held = rows.get(key);
        if (held !== undefined) rows.set(key, { ...held, [field]: value });
      }),
      clock: from,
      minted,
      logged: [
        {
          table: App.TABLE,
          rowId: id,
          field,
          row: arrayBuffer(row.encode()),
          argument: "value",
          ...granted,
        },
      ],
    };
    return [sent, from + minted];
  }

  /** A `jot` record appending `typing` to each held text of `key`'s row that `written` names, each
   * viewed as the deployment settled it, and setting its plain `label` where one is given. */
  async #jot(
    key: string,
    written: readonly string[],
    typing: string,
    label?: string,
    name: "jot" | "relayed" = "jot",
  ): Promise<Sent> {
    const id = this.#ids.get(key);
    if (id === undefined) this.#fail("threw", `the device holds no id for ${key}`);
    this.#counter += 1;
    const counter = this.#counter;
    const values: Record<string, string> = {};
    const held: HeldSent[] = [];
    for (const field of written) {
      const kind = [...this.#app.kinds.keys()].find((each) => each === field);
      if (kind === undefined) this.#fail("threw", `jot names no held text ${field}`);
      const viewed = await this.#view(key, kind, new Map(), new Map());
      const value = `${valueText(await viewed.field.render())}${typing}`;
      values[field] = value;
      held.push({ ...(await this.#held(viewed, kind, value, counter)), argument: field });
    }
    const args = { id, ...values, ...(label === undefined ? {} : { label }) };
    return this.#sent(name, args, counter, key, false, held, undefined, (model) => {
      const row = model.get(key);
      if (row !== undefined) model.set(key, { ...row, ...values });
    });
  }

  /** `sent` with every run its one held text's ops name moved to incarnation `inc`. */
  #renumbered(sent: Sent, inc: number): Sent {
    const [held, ...rest] = sent.held;
    if (held === undefined || rest.length > 0) this.#fail("threw", "a record of one held text");
    const tie = writerTie(WRITER);
    const rows = held.rows.map(({ address, row }) => {
      const ops = Chunk.decode(new Uint8Array(row), Chunk.OWN, tie).ops.map((op) => ({
        ...op,
        spans: op.spans.map((span) => ({
          ...span,
          run: span.run.map((each) => (each.kind === "inc" ? { ...each, inc } : each)),
        })),
      }));
      return { address, row: buffer(new Chunk(ops).encode(Chunk.OWN, tie)) };
    });
    return { ...sent, held: [{ ...held, rows }] };
  }

  /** `body` under the entropy its seed starts, what the deployment's functions log kept as its
   * lines under `ORACLE_DEBUG` alone, as Convex keeps a function's logs apart. */
  async #quiet<T>(body: () => Promise<T>): Promise<T> {
    const kept = { log: console.log, error: console.error, warn: console.warn };
    const said = (...args: unknown[]): void => {
      if (process.env.ORACLE_DEBUG !== undefined)
        this.#say(
          `debug log: ${args
            .map((arg) => message(arg))
            .join(" ")
            .slice(0, 300)}`,
        );
    };
    Object.assign(console, { log: said, error: said, warn: said });
    try {
      return await withEntropy(EPOCH, EntropyStream.seeded(`replay:${this.seed}`), body);
    } finally {
      Object.assign(console, kept);
    }
  }

  /** Every red `body` found, the one that stopped it last. */
  async #judged(body: () => Promise<void>): Promise<Failure[]> {
    return await this.#quiet(async () => {
      try {
        await this.#guard(body);
      } catch (error) {
        if (!(error instanceof Stop)) throw error;
        this.#reds.push(error.failure);
      }
      return this.#reds;
    });
  }

  async #guard(body: () => Promise<void>): Promise<void> {
    try {
      await body();
    } catch (error) {
      if (error instanceof Stop) throw error;
      if (process.env.ORACLE_DEBUG !== undefined && error instanceof Error)
        this.#say(`debug stack: ${error.stack ?? ""}`);
      const text = message(error);
      this.#fail(
        text.includes("INVARIANT") || text.includes("Invariant") ? "invariant" : "threw",
        text,
      );
    }
  }

  /** Every scheduled job run until none is left, then every row held to the model. */
  async #settle(most = JOBS): Promise<number> {
    if (process.env.ORACLE_DEBUG !== undefined)
      this.#say(
        `debug before settle: ids ${JSON.stringify([...this.#ids])}; ${["chunkHeads", "chunkBodies", "_scheduled_functions"].map((table) => `${table} ${this.#store.count(table)}`).join(", ")}; rows ${JSON.stringify(this.#store.docs(this.#store.scoped(App.TABLE)).map((doc) => [doc.key, doc.body]))}; jobs ${JSON.stringify([...this.#store.docs("_scheduled_functions")].filter((job) => Reflect.get(Object(job.state), "kind") === "pending").map((job) => job.name))}`,
      );
    const { runs, failed } = await this.#registry.drain(most);
    this.#cost();
    if (runs > 0) this.#say(`settled in ${runs} job(s)`);
    if (process.env.ORACLE_DEBUG !== undefined)
      this.#say(
        `debug after settle: ${["chunkHeads", "chunkBodies"].map((table) => `${table} ${this.#store.count(table)}`).join(", ")}; ran ${JSON.stringify([...this.#registry.ran])}; rows ${JSON.stringify(this.#store.docs(this.#store.scoped(App.TABLE)).map((doc) => [doc.key, doc.items, doc.nodes, doc.embedded]))}`,
      );
    if (failed.length > 0) this.#fail("threw", `a scheduled job failed: ${failed.join("; ")}`);
    this.#settled = true;
    this.#unfolded.clear();
    this.#hold();
    return runs;
  }

  /** {@link principles.NoLoss}: every row as plain Convex's run of the applied records leaves it. */
  #hold(): void {
    const stored = new Map<string, Record<string, unknown>>();
    for (const doc of this.#store.docs(this.#store.scoped(App.TABLE)))
      stored.set(String(doc.key), doc);
    for (const key of new Set([...stored.keys(), ...this.#model.keys()])) {
      const row = stored.get(key);
      const model = this.#model.get(key);
      if (row === undefined || model === undefined) {
        this.#fail(
          "lost",
          row === undefined
            ? `row ${key} plain Convex holds is gone`
            : `row ${key} plain Convex does not hold stands`,
        );
      }
      for (const name of Object.keys(EMPTY)) {
        const named = column(name);
        const kind = named === "n" ? "n" : HELD[named];
        const [at, want] = [shown(kind, Registry.value(row[name])), shown(kind, model[name])];
        if (at !== want)
          this.#fail("lost", `row ${key}'s ${name} holds ${at}, plain Convex ${want}`);
      }
    }
  }

  /** docs/spec/fields/log.yaml, Unstarted: a push answering a field unstarted with the digest of
   * what its row holds makes that value's seed the field's head, and the device keys each record
   * it wrote since again onto it, so the records the push left go keyed on the row's value, under
   * the row's hosted id, never on the seed of the value an insert stored. */
  async #rekey(records: readonly Sent[], unstarted: ReadonlyMap<string, string>): Promise<Sent[]> {
    if (unstarted.size === 0) return [...records];
    const views = new Map<string, Viewed>();
    const out: Sent[] = [];
    for (const record of records) {
      const held: HeldSent[] = [];
      for (const each of record.held) {
        const field = HELDS.find((name) => name === each.name);
        const value = record.args.value;
        if (
          !unstarted.has(each.field) ||
          field === undefined ||
          (value === undefined && record.name !== "type" && record.name !== "mirror")
        ) {
          held.push(each);
          continue;
        }
        const first = !views.has(`${record.key}\u0000${field}`);
        const viewed = await this.#view(record.key, field, new Map(), views);
        if (first && digest(viewed.seed) !== unstarted.get(each.field))
          this.#fail(
            "threw",
            `record #${record.counter}'s ${field} answered unstarted on a value its row does not hold`,
          );
        const retyped =
          value ??
          typed(
            valueText(await viewed.field.render()),
            Number(record.args.pos),
            valueText(record.args.text ?? ""),
          );
        held.push(await this.#held(viewed, field, retyped, record.counter, value === undefined));
      }
      out.push({ ...record, held });
    }
    return out;
  }

  /** A push of `records`, one record a call (docs/spec/sync/push.yaml, Batch) in order, as the
   * device sends them: the records
   * after one whose answer named a field unstarted keyed again onto its row's value. How many their
   * answers cover, and each field answered unstarted, with the digest of what its row holds. */
  async #push(
    queued: readonly Sent[],
    replica = REPLICA,
    at?: number,
  ): Promise<{ answered: number; unstarted: Map<string, string> }> {
    const unstarted = new Map<string, string>();
    let left = [...queued];
    let when = at;
    for (let record = left[0]; record !== undefined; record = left[0]) {
      const one = await this.#send(record, replica, when);
      when = undefined;
      for (const [field, row] of one) unstarted.set(field, row);
      left = await this.#rekey(left.slice(1), one);
    }
    return { answered: queued.length, unstarted };
  }

  /** One `embedded:push` call carrying `record`: each field its answer named unstarted, with the digest of what its row holds. */
  async #send(
    record: Sent,
    replica: string,
    at: number | undefined,
    whole = false,
  ): Promise<Map<string, string>> {
    const held = record.held.length > 0 || this.#read(record).b !== undefined;
    const writer = Hex.encode(Writer.replica(replica).bytes);
    const inserts = record.local === undefined ? [] : [record.local];
    const request = {
      kind: "push",
      contract: CURRENT_WIRE_CONTRACT_ID,
      replicaId: replica,
      partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
      ...(this.#acked >= 0 && replica === REPLICA ? { acked: this.#acked } : {}),
      ...(this.#epoch === undefined ? {} : { epoch: this.#epoch }),
      ...(held ? { held: { writer, members: [], whole } } : {}),
      records: [
        {
          n: `notes:${record.name}`,
          a: record.args,
          c: record.counter,
          k: record.clock ?? record.counter,
          s: "0".repeat(32),
          t: EPOCH + record.counter,
          ...(inserts.length > 0
            ? { i: inserts.join(","), m: record.minted ?? inserts.length }
            : record.minted === undefined
              ? {}
              : { m: record.minted }),
          ...(record.held.length > 0
            ? {
                h: Paged.encode(
                  record.held.map((each) => ({ ...each, rows: Paged.encode(each.rows) })),
                ),
              }
            : {}),
          ...(record.logged === undefined ? {} : { w: Paged.encode([...record.logged]) }),
          ...(record.claims === undefined ? {} : { z: record.claims }),
          ...(record.files === undefined ? {} : { f: record.files }),
          ...(record.prepared === undefined ? {} : { v: true }),
          ...this.#read(record),
        },
      ],
    };
    const pushed = await this.#registry.mutation(App.PUSH, { request }, at).then(
      (answer) => ({ answer }),
      (error: unknown) => {
        if (!whole && Push.unread(error)) return { unread: true as const };
        throw error;
      },
    );
    if ("unread" in pushed) return await this.#send(record, replica, at, true);
    const { answer } = pushed;
    this.#cost([record]);
    const answers = valueItems(valueField(Registry.value(answer), "answers"));
    const [each] = answers;
    if (each === undefined || answers.length !== 1)
      this.#fail("threw", `a push of one record answered ${answers.length}`);
    this.#judge(record, each, replica);
    const unstarted = new Map<string, string>();
    for (const landed of Paged.decode(
      valueItems(valueField(Registry.value(answer), "chunks") ?? []).map((page) =>
        valueItems(page),
      ),
    )) {
      const chunks = valueField(landed, "chunks");
      if (valueField(chunks, "kind") === "unstarted")
        unstarted.set(
          valueText(valueField(landed, "field")),
          valueText(valueField(valueField(chunks, "row") ?? null, "digest")),
        );
    }
    return unstarted;
  }

  /** docs/spec/fields/log.yaml, Reads: the rows of `notes` its device's run read, past the row it
   * inserts, by hosted id, as `crates/remote` sends them (`q`): its own row, and every row a `count`
   * query before or after its write reads. A row a record of the call inserted, which no answer
   * named yet, goes unsent, a superset elsewhere: a row sent it did not read is handed unread.
   * With them each held field of those rows it holds a record of that no fold folded (`b`). */
  #read(record: Sent): {
    q?: string;
    b?: { table: string; rowId: string; name: string; field: string }[][];
  } {
    if (
      record.name === "insert" ||
      record.name === "born" ||
      record.name === "put" ||
      record.name === "twin" ||
      record.name === "jot" ||
      record.name === "strict" ||
      record.name === "doubled" ||
      record.name === "barred" ||
      record.name === "memoing" ||
      record.name === "span" ||
      record.name === "tag" ||
      record.name === "drained" ||
      record.name === "label" ||
      record.name === "relabel" ||
      record.name === "parent" ||
      record.name === "pin" ||
      record.name === "lay"
    )
      return {};
    const split =
      record.name === "split" ||
      record.name === "join" ||
      record.name === "link" ||
      record.name === "relink";
    const table = split ? App.BLOCKS : App.TABLE;
    const keys = split
      ? [record.args.into, record.args.after].flatMap((each) =>
          typeof each === "string" ? [each] : [],
        )
      : record.args.query === undefined
        ? [record.key]
        : [...this.#model.keys()];
    const rows = keys.flatMap((key) => {
      const rowId = this.#ids.get(key);
      return rowId === undefined ? [] : [{ key, table, rowId }];
    });
    const unfolded = rows.flatMap(({ key, rowId }) =>
      [...(this.#unfolded.get(key) ?? [])].flatMap((name) =>
        record.held.some((each) => each.rowId === rowId && each.name === name)
          ? []
          : [
              {
                table,
                rowId,
                name,
                field: Lineage.ref(table, rowId, name),
              },
            ],
      ),
    );
    return {
      ...(rows.length === 0 ? {} : { q: Packed.encode(rows) }),
      ...(unfolded.length === 0 ? {} : { b: Paged.encode(unfolded) }),
    };
  }

  /** A record's answer: the outcome its draw expects, the model moved where it applied. */
  #judge(record: Sent, answer: Value, replica = REPLICA): void {
    const outcome = valueText(valueField(answer, "outcome"));
    const code = valueText(valueField(valueField(answer, "error") ?? null, "code"));
    this.#outcomes[outcome] = (this.#outcomes[outcome] ?? 0) + 1;
    const refusal = valueText(valueField(valueField(answer, "error") ?? null, "refusal"));
    this.#answers.set(
      record.counter,
      [outcome, code, refusal].filter((each) => each !== "").join(" "),
    );
    if (outcome !== "stale") this.#acked = Math.max(this.#acked, record.counter);
    this.#say(
      `#${record.counter} ${record.name} ${record.key} ${JSON.stringify(record.args, int64s).slice(0, 80)}: ${outcome}${code === "" ? "" : ` ${code}`}`,
    );
    if (code.includes("INVARIANT"))
      this.#fail("invariant", `record #${record.counter} answered ${code}`);
    if (["forge", "forgeNested", "drewLate", "enveloped"].includes(record.name))
      this.#forge = valueField(answer, "error");
    if (record.name === "opened") this.#opened = valueField(answer, "error");
    if (record.name === "doubled") this.#doubled = valueField(answer, "error");
    if (record.name === "barred") this.#barred = answer;
    if (record.asked === true) return;
    this.#verdicts.set(
      record.counter,
      Paged.decode(
        valueItems(valueField(answer, "held") ?? []).map((page) => valueItems(page)),
      ).map((held) => valueText(valueField(held, "verdict"))),
    );
    if (record.fails) {
      if (outcome !== "rejected" || !code.startsWith("EMBEDDED_"))
        this.#fail(
          "refused",
          `record #${record.counter} (${record.name}) throws, answered ${outcome} ${code}`,
        );
      return;
    }
    if (outcome !== "merge" && outcome !== "head" && outcome !== "none")
      this.#fail(
        "refused",
        `record #${record.counter} (${record.name} ${record.key}) answered ${outcome} ${code}: ${JSON.stringify(valueField(answer, "error") ?? null).slice(0, 300)}`,
      );
    record.apply(this.#model);
    this.#applied.add(record.counter);
    for (const each of replica === REPLICA ? record.held : []) {
      const fields = this.#unfolded.get(record.key) ?? new Set<string>();
      fields.add(each.name);
      this.#unfolded.set(record.key, fields);
    }
    if (record.local !== undefined) {
      const inserts = valueField(valueField(answer, "effects") ?? null, "inserts");
      const id = Paged.decode(valueItems(inserts).map((page) => valueItems(page)))[0];
      if (typeof id !== "string")
        this.#fail("threw", `record #${record.counter}'s insert answered no hosted id`);
      this.#ids.set(record.key, id);
    }
  }

  #key(): string {
    this.#keys += 1;
    return `k${this.#keys}`;
  }

  #local(table = App.TABLE): string {
    return Replay.#minted(table, REPLICA, this.#counter + 1);
  }

  /** docs/spec/fields/ids.yaml, Prefix: an id `replica` mints, under its writer's prefix. */
  static #minted(table: string, replica: string, low: number, high = 0): string {
    const bits = new Uint8Array(16);
    bits.set(Hex.decode(Writer.replica(replica).prefix) ?? []);
    new DataView(bits.buffer).setUint32(8, high);
    new DataView(bits.buffer).setUint32(12, low);
    return Minted.text(table, bits);
  }

  #sent(
    name: Sent["name"],
    args: Record<string, Value>,
    counter: number,
    key: string,
    fails: boolean,
    held: HeldSent[],
    local: string | undefined,
    apply: Sent["apply"],
  ): Sent {
    return {
      name,
      args,
      counter,
      key,
      fails,
      held,
      ...(local === undefined ? {} : { local }),
      apply,
    };
  }

  /** docs/spec/queries/watches.yaml, Arguments: a mutation whose arguments are all optional, pushed
   * and forwarded a value that is no object, is refused for its arguments and writes nothing, as
   * convex-backend's pinned build refuses it (`Expected to receive an object as the function's
   * argument.`), and one declaring none is handed the value itself. The same calls handed `{}` run
   * and write first, so a refusal is of the arguments. The listed red is a run on `{}` alone: any
   * other answer fails. */
  async #unobjected(): Promise<void> {
    const common = {
      contract: CURRENT_WIRE_CONTRACT_ID,
      replicaId: "e7".repeat(16),
      partition: EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY,
    };
    const asked = async (request: Record<string, Value>): Promise<Value | string> =>
      await this.#registry.mutation(App.PUSH, { request: { ...common, ...request } }).then(
        (answer) => {
          const refusal = Replay.#refusal(Registry.value(answer));
          return refusal === undefined
            ? Registry.value(answer)
            : /"code":"EMBEDDED_INVALID_ARGUMENT"/.test(JSON.stringify(refusal.data)) ||
                refusal.data === undefined
              ? "refused"
              : Registry.value(answer);
        },
        (error: unknown) => {
          const told = error instanceof ConvexError ? JSON.stringify(error.data) : String(error);
          if (/ArgumentValidationError|"code":"EMBEDDED_INVALID_ARGUMENT"/.test(told))
            return "refused";
          throw error;
        },
      );
    const written = () =>
      this.#store.docs(this.#store.scoped(App.PARENTS)).filter(({ key }) => key === "optioned")
        .length;
    const wrong: string[] = [];
    const judge = (what: string, answer: Value | string, right: boolean, ran: boolean): void => {
      if (right) return;
      const told = `${what} answered ${JSON.stringify(answer, int64s).slice(0, 160)}`;
      if (!ran) this.#fail("refused", `${told}, neither Convex's answer nor a run on {}`);
      wrong.push(told);
    };
    for (const [at, args] of [{}, [], null, "x", [1, "b"]].entries()) {
      const object = at === 0;
      const forward = (name: string): Record<string, Value> => ({
        kind: "forward",
        epoch: this.#epoch ?? null,
        crossed: false,
        mutationId: `unobjected-${name}-${at}`,
        functionName: `notes:${name}`,
        args,
      });
      const handed = `handed ${JSON.stringify(args)}`;
      let before = written();
      const pushed = await asked({
        kind: "push",
        records: [
          {
            n: "notes:optioned",
            a: args,
            c: at,
            k: at,
            s: "0".repeat(32),
            t: EPOCH + at,
          },
        ],
      });
      const [answer] = valueItems(valueField(pushed, "answers"));
      const outcome = valueText(valueField(answer ?? null, "outcome"));
      let wrote = written() - before;
      judge(
        `a push of notes:optioned ${handed}`,
        pushed,
        object ? outcome === "none" && wrote === 1 : outcome === "rejected" && wrote === 0,
        !object && outcome === "none" && wrote === 1,
      );
      before = written();
      const forwarded = await asked(forward("optioned"));
      wrote = written() - before;
      judge(
        `a forward of notes:optioned ${handed}`,
        forwarded,
        object
          ? equalValues(forwarded, { value: null }) && wrote === 1
          : forwarded === "refused" && wrote === 0,
        !object && equalValues(forwarded, { value: null }) && wrote === 1,
      );
      const echoed = await asked(forward("echo"));
      judge(
        `a forward of notes:echo ${handed}`,
        echoed,
        equalValues(echoed, { value: args }),
        equalValues(echoed, { value: {} }),
      );
    }
    // docs/spec/mutations/replay.yaml, Argued: a system table's id is held as Convex holds it.
    const file = await this.#store.write(
      async (ctx) => await ctx.db.insert("_storage", { sha256: "", size: 0 }),
    );
    const before = written();
    const filed = await asked({
      kind: "forward",
      epoch: this.#epoch ?? null,
      crossed: false,
      mutationId: "unobjected-file",
      functionName: "notes:optioned",
      args: { file },
    });
    if (!equalValues(filed, { value: null }) || written() - before !== 1)
      this.#fail(
        "refused",
        `a forward of notes:optioned handed a stored file's id answered ${JSON.stringify(filed, int64s).slice(0, 240)}`,
      );
    // docs/spec/storage/ids.md, Spelled: a run asks `normalizeId` once a table, and refuses an
    // older spelling only `normalizeId` still reads.
    const parents = await this.#store.write(async (ctx) => {
      const ids: string[] = [];
      for (let at = 0; at < 100; at += 1)
        ids.push(await ctx.app.insert(App.PARENTS, { key: this.#key(), n: 0 }));
      return ids;
    });
    const normalized = async (count: number): Promise<number> => {
      const from = this.#store.counted.normalized;
      const answered = await asked({
        kind: "forward",
        epoch: this.#epoch ?? null,
        crossed: false,
        mutationId: `unobjected-parents-${count}`,
        functionName: "notes:optioned",
        args: { parents: parents.slice(0, count) },
      });
      if (!equalValues(answered, { value: null }))
        this.#fail(
          "refused",
          `a forward of ${count} parents' ids answered ${JSON.stringify(answered, int64s).slice(0, 160)}`,
        );
      return this.#store.counted.normalized - from;
    };
    const [one, hundred] = [await normalized(1), await normalized(100)];
    if (hundred !== one)
      wrong.push(`a forward of 100 parents' ids asked normalizeId ${hundred} times, of 1 ${one}`);
    const canonical = parents[0] ?? "";
    const older = canonical.toUpperCase();
    if (older === canonical) this.#fail("threw", `parent id ${canonical} spells no letter`);
    const spelt = written();
    const respelled = await asked({
      kind: "forward",
      epoch: this.#epoch ?? null,
      crossed: false,
      mutationId: "unobjected-older",
      functionName: "notes:optioned",
      args: { parents: [older] },
    });
    if (respelled !== "refused" || written() !== spelt)
      wrong.push(
        `a forward of an older spelling ${older} of ${canonical} answered ${JSON.stringify(respelled, int64s).slice(0, 160)}`,
      );
    const listed = Replay.listed(ARGUED) !== undefined;
    if (wrong.length > 0 && !listed) this.#fail("refused", wrong.join("; "));
    if (wrong.length === 0 && listed)
      this.#red(
        "refused",
        `a mutation handed no object answered as Convex does: delete its row ${ARGUED} in bench/oracle/reds/`,
      );
  }

  /** The device's view of `key`'s `field`: the one its call's earlier records left, else the
   * field as the deployment holds it, settled first where a chunk holds it, else seeded from its
   * row (a row a record of this call inserted, from the value that record wrote). */
  async #view(
    key: string,
    field: Viewable,
    born: Map<string, Born>,
    views: Map<string, Viewed>,
    replica = REPLICA,
  ): Promise<Viewed> {
    const writer = Hex.encode(Writer.replica(replica).bytes);
    const at = `${key}\u0000${field}`;
    const held = views.get(at);
    if (held !== undefined) return held;
    const kind = this.#kind(field);
    const local = born.get(key)?.local;
    const rowId = local ?? this.#ids.get(key);
    if (rowId === undefined) this.#fail("threw", `the device holds no id for ${key}`);
    const ref = Lineage.ref(App.TABLE, rowId, field);
    // A field holding a head is the deployment's only once settled; one holding none is its row
    // (docs/spec/fields/log.yaml, Born).
    const documented = async (): Promise<boolean> =>
      local === undefined &&
      (await this.#store.read(
        this.#store.now,
        async (ctx) =>
          await Field.open(queried(ctx), ref, kind, {
            kind: "value",
            value: this.#rowValue(key, field),
          }),
      )) !== undefined;
    if (!this.#settled && (await documented())) await this.#settle();
    // A row the device inserted holds the items its insert's commit named (docs/spec/fields/
    // merge.yaml, Assigned), which its records key on.
    const seed: Value =
      local !== undefined
        ? await Field.named(kind, born.get(key)?.values[field] ?? blank(field))
        : this.#rowValue(key, field);
    const viewed = await this.#store.read(this.#store.now, async (ctx) => {
      const reads = queried(ctx);
      const stored =
        local === undefined
          ? await Field.open(reads, ref, kind, { kind: "value", value: seed })
          : undefined;
      const opened =
        stored ??
        Field.seeded(
          reads,
          Field.first({ field: ref, table: App.TABLE, rowId, name: field }, kind, seed),
          kind,
          seed,
        );
      await opened.adopted(seed);
      await opened.lay();
      await opened.all();
      const last = (await reads.head(ref))?.last;
      const own =
        (last?.writer === writer ? last : await reads.name(ref, writer))?.index ?? PENDING;
      return {
        table: App.TABLE,
        field: opened,
        own,
        stored: stored !== undefined,
        seed,
        ref,
        rowId,
        writer,
      };
    });
    views.set(at, viewed);
    if (process.env.ORACLE_DEBUG !== undefined)
      this.#say(
        `debug view ${key}.${field} (${ref.slice(-12)}): ${viewed.stored ? `stored at ${JSON.stringify(viewed.field.control.version)}` : `seeded ${JSON.stringify(seed, int64s)}`}, renders ${JSON.stringify(await viewed.field.render(), int64s)}`,
      );
    return viewed;
  }

  #rowValue(key: string, field: Viewable): Value {
    const doc = this.#store.docs(this.#store.scoped(App.TABLE)).find((each) => each.key === key);
    if (doc === undefined) this.#fail("threw", `the deployment holds no row ${key}`);
    return Registry.value(doc[field] ?? blank(field));
  }

  #kind(field: Viewable): Kind {
    const kind = this.#app.kinds.get(field);
    if (kind === undefined) throw new EmbeddedInvariantError(`oracle replay: no kind ${field}`);
    return kind;
  }

  /** The held field a record writing `value` over `viewed` sends, its ops then applied to the view
   * as the device applies its own pending records. */
  async #held(
    viewed: Viewed,
    field: string,
    value: Value,
    counter: number,
    bare = false,
  ): Promise<HeldSent> {
    this.#origins.set(
      counter,
      `${field} ${viewed.stored ? "stored" : `seeded ${JSON.stringify(viewed.seed, int64s)}`}`,
    );
    const tie = writerTie(viewed.writer);
    const { field: opened, own } = viewed;
    const pair = viewed.stored
      ? { control: opened.control.version }
      : { seed: digest(viewed.seed) };
    const minted = Field.spell(opened.diff(value, Author.device(own), tie, this.#offs), own);
    const ops: Edited[] = Addressed.decode(Addressed.encode(minted, tie), tie);
    await this.#store.read(this.#store.now, async () => {
      await opened.apply(ops, own, await opened.judge(ops, own));
    });
    return {
      table: viewed.table,
      rowId: viewed.rowId,
      name: field,
      field: viewed.ref,
      counter,
      rows: ops.map((edited) => ({
        address: [...edited.address],
        row: buffer(new Chunk(edited.ops).encode(Chunk.OWN, tie)),
      })),
      ...(bare ? {} : { argument: "value" }),
      pair,
      ...(equalValues(value, emptyValue(opened.kind) ?? null) ? { emptied: true as const } : {}),
    };
  }
}
