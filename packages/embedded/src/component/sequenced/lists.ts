import { Rows } from "../../lib/rows";
import type { Value } from "convex/values";

import { EmbeddedError, hostedError, hostedFailure } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { checkFits } from "../../sequence/fits";
import type { Path } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Fold } from "./fold";
import { type Op, Row } from "../../sequence/fold/row";
import { type Frontier } from "../../sequence/fold/frontier";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { arrayBuffer } from "./bytes";
import { type Logged, logPast, logRanged, logStamped } from "./log";
import { Marks } from "./marks";
import { type Listed as Carried, Tail } from "./tail";
import { pathSlot } from "./route";
import { View } from "./view";
import type {
  Listed,
  Settled,
  Unplaced,
  Wedged,
  Whole,
} from "../../../../../docs/spec/fields/log.yaml";
import type { Unheld } from "../../../../../docs/spec/fields/merge.yaml";
import type { Depth } from "../../../../../docs/spec/runtime/limits/fields.yaml";

const below = (op: Op, depth: number): Op => ({ ...op, path: op.path.slice(depth) });
const PART = LIMITS.documentBytes / 2;

/** {@link Unplaced} */
const UNHELD = new Set([
  "sequence: an item its list does not hold",
  "sequence: an op whose ids or kind the field does not hold",
  "sequence: a frontier or stamp below its snapshot's floor",
]);

export interface Stored {
  readonly mark: Doc<"fieldSeeded"> | undefined;
  readonly bytes: Uint8Array | undefined;
  readonly tail: readonly Carried[];
}

interface Loaded extends Stored {
  readonly fold: Fold;
  readonly undercut: readonly Doc<"fieldSeeded">[];
}

export interface Read {
  readonly held: Rows<Promise<Stored>>;
  readonly marks: Map<string, Marks>;
  readonly tail: Tail;
}

/** {@link Whole}, {@link Unheld}, {@link Listed} */
export async function foldList(
  db: QueryCtx["db"],
  field: string,
  path: Path,
  kind: Kind,
  rows: readonly Logged[],
  read?: Read,
  after?: View,
): Promise<Fold> {
  const held = heldRows(path, rows);
  const { fold, tail } = await loadList(db, field, path, kind, held, read, after);
  const closing = new View(fold.frontier());
  standSeeded(
    fold,
    tail.map((doc) => Row.decode(new Uint8Array(doc.row))),
    closing,
  );
  foldLater(fold, held, closing);
  return fold;
}

/** {@link Listed} */
export async function settleList(
  db: MutationCtx["db"],
  field: string,
  path: Path,
  kind: Kind,
  rows: readonly Logged[],
  slice: readonly Logged[],
  moves: boolean,
): Promise<{ fold: Fold; floor: View | undefined }> {
  const held = heldRows(path, rows);
  const { fold, mark, bytes, tail, undercut } = await loadList(db, field, path, kind, held);
  await Promise.all(undercut.map((gone) => dropSeeded(db, gone)));
  const seeded = new View(fold.frontier());
  const stored = tail.map((doc) => Row.decode(new Uint8Array(doc.row)));
  standSeeded(fold, stored, seeded);
  foldLater(fold, held, seeded);
  for (const logged of slice) await storeList(db, field, path, logged);
  if (!moves) return { fold, floor: undefined };
  const covered = coveredRows(seeded, stored, held);
  const last = tail[covered - 1];
  if (last === undefined) return { fold, floor: undefined };
  const seed = seedFold(kind, pathLevel(path), bytes, stored.slice(0, covered));
  if (seed === undefined) return { fold, floor: undefined };
  const encoded = seed.encode();
  const parts: Id<"fieldSeeds">[] = [];
  for (let part = 0; part * PART < encoded.length || part === 0; part += 1)
    parts.push(
      await db.insert("fieldSeeds", {
        field,
        bytes: arrayBuffer(encoded.subarray(part * PART, (part + 1) * PART)),
      }),
    );
  const floor = new View(seed.frontier());
  const slot = pathSlot(path);
  const passed = (mark?.rows ?? 0) + covered;
  const kept = await respace(
    db,
    mark === undefined ? [] : [...mark.kept, { mark: mark._id, rows: mark.rows }],
    passed,
  );
  await db.insert("fieldSeeded", {
    field,
    slot,
    ts: last.ts,
    seq: last.seq,
    rows: passed,
    frontier: floor.bytes,
    stamp: stored
      .slice(0, covered)
      .reduce((high, { stamp }) => Math.max(high, stamp), mark?.stamp ?? 0),
    parts,
    kept,
  });
  return { fold, floor };
}

/** {@link Listed} */
async function respace(
  db: MutationCtx["db"],
  marks: Doc<"fieldSeeded">["kept"],
  newest: number,
): Promise<Doc<"fieldSeeded">["kept"]> {
  let before = 0;
  for (const [at, { mark, rows }] of marks.entries()) {
    const after = marks[at + 1]?.rows ?? newest;
    if (after - before > newest - after) {
      before = rows;
      continue;
    }
    const held = await db.get("fieldSeeded", mark);
    if (held !== null) await dropSeeded(db, held);
    return marks.filter((_, index) => index !== at);
  }
  return marks;
}

async function dropSeeded(
  db: MutationCtx["db"],
  { _id, parts }: Doc<"fieldSeeded">,
): Promise<void> {
  await Promise.all(parts.map((part) => db.delete("fieldSeeds", part)));
  await db.delete("fieldSeeded", _id);
}

/** {@link Listed} */
async function seededMark(
  db: QueryCtx["db"],
  field: string,
  slot: string,
  rows: readonly Row[],
  read?: Read,
  after?: View,
): Promise<{ mark: Doc<"fieldSeeded"> | undefined; undercut: Doc<"fieldSeeded">[] }> {
  const marks = read?.marks.get(slot) ?? new Marks(db, field, slot);
  read?.marks.set(slot, marks);
  const undercut: Doc<"fieldSeeded">[] = [];
  for await (const mark of marks.walk()) {
    if (markStands(mark, rows, after)) return { mark, undercut };
    undercut.push(mark);
  }
  return { mark: undefined, undercut };
}

/** {@link Listed} */
function markStands(
  { frontier, stamp }: Doc<"fieldSeeded">,
  rows: readonly Row[],
  after: View | undefined,
): boolean {
  const seed = View.decode(frontier);
  return (
    (after === undefined || seed.past(after).length === 0) &&
    rows.every(
      (row) =>
        seed.knows(row.writer.hex, row.counter) ||
        (row.stamp > stamp &&
          (!logRanged(row) ||
            seed.past(new View(row.frontier)).every(([writer]) => writer === row.writer.hex))),
    )
  );
}

async function loadList(
  db: QueryCtx["db"],
  field: string,
  path: Path,
  kind: Kind,
  rows: readonly Row[],
  read?: Read,
  after?: View,
): Promise<Loaded> {
  const slot = pathSlot(path);
  const { mark, undercut } = await seededMark(db, field, slot, rows, read, after);
  const key = mark === undefined ? "" : Tail.key(mark);
  const held = read?.held.get(slot, key) ?? storedList(db, field, slot, key, mark, read?.tail);
  read?.held.set(slot, key, held);
  const stored = await held;
  try {
    return {
      ...stored,
      undercut,
      fold:
        stored.bytes === undefined
          ? new Fold(kind, pathLevel(path))
          : Fold.decode(kind, pathLevel(path), stored.bytes),
    };
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedFailure(error);
    throw error;
  }
}

/** {@link Wedged} */
function standSeeded(fold: Fold, rows: readonly Row[], seeded: View): void {
  try {
    for (const row of rows) putRow(fold, row, seeded);
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedFailure(error);
    throw error;
  }
}

async function storedList(
  db: QueryCtx["db"],
  field: string,
  slot: string,
  key: string,
  mark: Doc<"fieldSeeded"> | undefined,
  carried?: Tail,
): Promise<Stored> {
  const parts = await Promise.all((mark?.parts ?? []).map((part) => db.get("fieldSeeds", part)));
  const bytes = mark === undefined ? undefined : joinedParts(parts);
  const held = carried?.carried(slot, key);
  if (held !== undefined) return { mark, bytes, tail: held };
  const tail: Carried[] = [];
  for await (const listed of pastLists(db, field, slot, mark))
    tail.push({ row: listed.row, ...logPast(listed) });
  carried?.carry(slot, key, tail);
  return { mark, bytes, tail };
}

async function* pastLists(
  db: QueryCtx["db"],
  field: string,
  slot: string,
  mark: Doc<"fieldSeeded"> | undefined,
): AsyncGenerator<Doc<"fieldLists">> {
  const ts = mark?.ts ?? 0n;
  const same =
    mark === undefined
      ? undefined
      : db
          .query("fieldLists")
          .withIndex("by_cursor", (q) =>
            q.eq("field", field).eq("slot", slot).eq("ts", ts).gt("seq", mark.seq),
          )
          [Symbol.asyncIterator]();
  const later = db
    .query("fieldLists")
    .withIndex("by_cursor", (q) => q.eq("field", field).eq("slot", slot).gt("ts", ts))
    [Symbol.asyncIterator]();
  const [held, opened] = await Promise.all([same?.next(), later.next()]);
  if (same !== undefined && held !== undefined)
    for (let next = held; next.done !== true; next = await same.next()) yield next.value;
  for (let next = opened; next.done !== true; next = await later.next()) yield next.value;
}

/** {@link Listed} */
function seedFold(
  kind: Kind,
  level: number,
  bytes: Uint8Array | undefined,
  rows: readonly Row[],
): Fold | undefined {
  const seed = bytes === undefined ? new Fold(kind, level) : Fold.decode(kind, level, bytes);
  const seeded = new View(seed.frontier());
  try {
    for (const row of rows) putRow(seed, row, seeded);
    seed.encode();
  } catch (error) {
    if (error instanceof EmbeddedError) return undefined;
    throw error;
  }
  return seed;
}

/** {@link Depth} */
function pathLevel(path: Path): number {
  return Fold.TOP + path.length;
}

function joinedParts(parts: readonly (Doc<"fieldSeeds"> | null)[]): Uint8Array {
  const held = parts.flatMap((part) => (part === null ? [] : [part.bytes]));
  const out = new Uint8Array(held.reduce((sum, bytes) => sum + bytes.byteLength, 0));
  let at = 0;
  for (const bytes of held) {
    out.set(new Uint8Array(bytes), at);
    at += bytes.byteLength;
  }
  return out;
}

/** {@link Listed} */
function putRow(fold: Fold, row: Row, seeded: View): void {
  for (const [writer, counter] of row.frontier.entries)
    if (writer.hex !== row.writer.hex) fold.spend(writer, counter);
  const stated = new View(row.frontier);
  const closed = stated.union(seeded);
  fold.apply(
    closed.same(stated)
      ? row
      : new Row(row.writer, row.counter, row.stamp, closed.frontier, row.ops),
  );
}

function heldRows(path: Path, rows: readonly Logged[]): Row[] {
  return rows.flatMap(({ row }) => {
    const ops = row.ops.flatMap((op) => (opUnder(op, path) ? [below(op, path.length)] : []));
    return ops.length === 0 ? [] : [new Row(row.writer, row.counter, row.stamp, row.frontier, ops)];
  });
}

function foldLater(fold: Fold, rows: readonly Row[], seeded: View): void {
  for (const row of rows)
    try {
      putRow(fold, row, seeded);
    } catch (error) {
      if (!(error instanceof EmbeddedError)) throw error;
      throw UNHELD.has(error.message.split(", in row ")[0] ?? "")
        ? hostedError("EMBEDDED_INVALID_ARGUMENT", error.message)
        : hostedFailure(error);
    }
}

/** {@link Listed} */
function coveredRows(seeded: View, stored: readonly Row[], later: readonly Row[]): number {
  const writers = new Set(seeded.held.map(([writer]) => writer));
  for (const row of stored) writers.add(row.writer.hex);
  const least = new Map<string, number>();
  let lowest = Infinity;
  const name = (row: Row): void => {
    lowest = Math.min(lowest, row.stamp);
    if (!logRanged(row)) return;
    const frontier = new View(row.frontier);
    for (const writer of writers)
      if (writer !== row.writer.hex)
        least.set(writer, Math.min(least.get(writer) ?? Infinity, frontier.get(writer)));
  };
  for (const row of later) name(row);
  const reached = new Map(seeded.held);
  const before: number[] = [];
  const ground: number[] = [];
  for (const row of stored) {
    before.push(reached.get(row.writer.hex) ?? 0);
    reached.set(row.writer.hex, row.counter);
    ground.push(Math.max(ground.at(-1) ?? 0, row.stamp));
  }
  for (let at = stored.length; at > 0; at -= 1) {
    if (
      (ground[at - 1] ?? 0) < lowest &&
      [...reached].every(([writer, counter]) => counter <= (least.get(writer) ?? Infinity))
    )
      return at;
    const row = stored[at - 1];
    if (row === undefined) return 0;
    reached.set(row.writer.hex, before[at - 1] ?? 0);
    name(row);
  }
  return 0;
}

function opUnder(op: Op, path: Path): boolean {
  return (
    op.path.length >= path.length &&
    path.every((step, at) => {
      const held = op.path[at];
      return held !== undefined && "key" in step && "key" in held && step.key === held.key;
    })
  );
}

export async function storeList(
  db: MutationCtx["db"],
  field: string,
  path: Path,
  { row, ts, seq }: Logged,
): Promise<void> {
  const ops = row.ops.flatMap((op) => (opUnder(op, path) ? [below(op, path.length)] : []));
  if (ops.length === 0) return;
  const held = new Row(row.writer, row.counter, row.stamp, row.frontier, ops);
  await db.insert("fieldLists", {
    field,
    slot: pathSlot(path),
    ts: logStamped(db, ts),
    seq,
    row: held.encode().slice().buffer,
  });
}

/** {@link Settled} */
export function listValue(fold: Fold, frontier: Frontier | undefined, settling?: Kind): Value {
  try {
    const value = fold.value(frontier);
    if (settling !== undefined) checkFits(settling, value);
    return value;
  } catch (error) {
    if (error instanceof EmbeddedError) throw hostedFailure(error);
    throw error;
  }
}
