import type { Value } from "convex/values";

import { EmbeddedError, hostedError, hostedFailure } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Path } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Fold } from "../../sequence/fold/field";
import { type Frontier, type Op, Row } from "../../sequence/fold/row";
import type { Doc, Id, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Log, type Logged } from "./log";
import { Marks } from "./marks";
import { type Listed as Carried, Tail } from "./tail";
import { Routes } from "./route";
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

/** {@link Unplaced}: the engine's refusals of a row its fold cannot place. */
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
  readonly held: Map<string, Promise<Stored>>;
  readonly marks: Map<string, Marks>;
  readonly tail: Tail;
}

/** {@link Whole}, {@link Unheld}, {@link Listed} */
export class Lists {
  static async fold(
    this: void,
    db: QueryCtx["db"],
    field: string,
    path: Path,
    kind: Kind,
    rows: readonly Logged[],
    read?: Read,
    after?: View,
  ): Promise<Fold> {
    const held = Lists.#held(path, rows);
    const { fold, tail } = await Lists.#load(db, field, path, kind, held, read, after);
    const closing = View.of(fold.frontier());
    Lists.#stood(
      fold,
      tail.map((doc) => Row.decode(Bytes.of(doc.row))),
      closing,
    );
    Lists.#later(fold, held, closing);
    return fold;
  }

  /** {@link Listed} */
  static async settle(
    this: void,
    db: MutationCtx["db"],
    field: string,
    path: Path,
    kind: Kind,
    rows: readonly Logged[],
    slice: readonly Logged[],
    moves: boolean,
  ): Promise<{ fold: Fold; floor: View | undefined }> {
    const held = Lists.#held(path, rows);
    const { fold, mark, bytes, tail, undercut } = await Lists.#load(db, field, path, kind, held);
    await Promise.all(undercut.map((gone) => Lists.#drop(db, gone)));
    const seeded = View.of(fold.frontier());
    const stored = tail.map((doc) => Row.decode(Bytes.of(doc.row)));
    Lists.#stood(fold, stored, seeded);
    Lists.#later(fold, held, seeded);
    for (const logged of slice) await Lists.store(db, field, path, logged);
    if (!moves) return { fold, floor: undefined };
    const covered = Lists.#covered(seeded, stored, held);
    const last = tail[covered - 1];
    if (last === undefined) return { fold, floor: undefined };
    const seed = Lists.#seed(kind, Lists.#level(path), bytes, stored.slice(0, covered));
    if (seed === undefined) return { fold, floor: undefined };
    const encoded = seed.encode();
    const parts: Id<"fieldSeeds">[] = [];
    for (let part = 0; part * PART < encoded.length || part === 0; part += 1)
      parts.push(
        await db.insert("fieldSeeds", {
          field,
          bytes: Bytes.buffer(encoded.subarray(part * PART, (part + 1) * PART)),
        }),
      );
    const floor = View.of(seed.frontier());
    const slot = Routes.slot(path);
    const passed = (mark?.rows ?? 0) + covered;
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
    });
    await Lists.#spaced(db, field, slot, passed);
    return { fold, floor };
  }

  /** {@link Listed} */
  static async #spaced(
    this: void,
    db: MutationCtx["db"],
    field: string,
    slot: string,
    newest: number,
  ): Promise<void> {
    const marks = await Lists.#marks(db, field, slot).collect();
    let before = 0;
    for (const [at, mark] of marks.entries()) {
      const after = marks[at + 1];
      if (after === undefined) return;
      if (after.rows - before > newest - after.rows) {
        before = mark.rows;
        continue;
      }
      await Lists.#drop(db, mark);
      return;
    }
  }

  static async #drop(
    this: void,
    db: MutationCtx["db"],
    { _id, parts }: Doc<"fieldSeeded">,
  ): Promise<void> {
    await Promise.all(parts.map((part) => db.delete("fieldSeeds", part)));
    await db.delete("fieldSeeded", _id);
  }

  static #marks(this: void, db: QueryCtx["db"], field: string, slot: string) {
    return db
      .query("fieldSeeded")
      .withIndex("by_slot", (q) => q.eq("field", field).eq("slot", slot));
  }

  /** {@link Listed} */
  static async #mark(
    this: void,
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
      if (Lists.#stands(mark, rows, after)) return { mark, undercut };
      undercut.push(mark);
    }
    return { mark: undefined, undercut };
  }

  /** {@link Listed} */
  static #stands(
    this: void,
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
            (!Log.ranged(row) ||
              seed.past(View.of(row.frontier)).every(([writer]) => writer === row.writer.hex))),
      )
    );
  }

  static async #load(
    this: void,
    db: QueryCtx["db"],
    field: string,
    path: Path,
    kind: Kind,
    rows: readonly Row[],
    read?: Read,
    after?: View,
  ): Promise<Loaded> {
    const slot = Routes.slot(path);
    const { mark, undercut } = await Lists.#mark(db, field, slot, rows, read, after);
    const key = mark === undefined ? `${slot}\u0000` : `${slot}\u0000${Tail.key(mark)}`;
    const held = read?.held.get(key) ?? Lists.#stored(db, field, slot, key, mark, read?.tail);
    read?.held.set(key, held);
    const stored = await held;
    try {
      return {
        ...stored,
        undercut,
        fold:
          stored.bytes === undefined
            ? new Fold(kind, Lists.#level(path))
            : Fold.decode(kind, Lists.#level(path), stored.bytes),
      };
    } catch (error) {
      if (error instanceof EmbeddedError) throw hostedFailure(error);
      throw error;
    }
  }

  /** {@link Wedged} */
  static #stood(this: void, fold: Fold, rows: readonly Row[], seeded: View): void {
    try {
      for (const row of rows) Lists.#put(fold, row, seeded);
    } catch (error) {
      if (error instanceof EmbeddedError) throw hostedFailure(error);
      throw error;
    }
  }

  static async #stored(
    this: void,
    db: QueryCtx["db"],
    field: string,
    slot: string,
    key: string,
    mark: Doc<"fieldSeeded"> | undefined,
    carried?: Tail,
  ): Promise<Stored> {
    const parts = await Promise.all((mark?.parts ?? []).map((part) => db.get("fieldSeeds", part)));
    const bytes = mark === undefined ? undefined : Lists.#joined(parts);
    const held = carried?.carried(key);
    if (held !== undefined) return { mark, bytes, tail: held };
    const tail: Carried[] = [];
    for await (const listed of Lists.#past(db, field, slot, mark))
      tail.push({ row: listed.row, ...Log.past(listed) });
    carried?.carry(key, tail);
    return { mark, bytes, tail };
  }

  static async *#past(
    this: void,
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
    // Both ranges' first reads are issued together so Convex fetches them in one batch.
    const [held, opened] = await Promise.all([same?.next(), later.next()]);
    if (same !== undefined && held !== undefined)
      for (let next = held; next.done !== true; next = await same.next()) yield next.value;
    for (let next = opened; next.done !== true; next = await later.next()) yield next.value;
  }

  /** {@link Listed}: a row the seed cannot fold refuses it, and nothing is spent in its place. */
  static #seed(
    this: void,
    kind: Kind,
    level: number,
    bytes: Uint8Array | undefined,
    rows: readonly Row[],
  ): Fold | undefined {
    const seed = bytes === undefined ? new Fold(kind, level) : Fold.decode(kind, level, bytes);
    const seeded = View.of(seed.frontier());
    try {
      for (const row of rows) Lists.#put(seed, row, seeded);
      seed.encode();
    } catch (error) {
      if (error instanceof EmbeddedError) return undefined;
      throw error;
    }
    return seed;
  }

  /** {@link Depth}: a route's path is the keys from its field to the list. */
  static #level(this: void, path: Path): number {
    return Fold.TOP + path.length;
  }

  static #joined(this: void, parts: readonly (Doc<"fieldSeeds"> | null)[]): Uint8Array {
    const held = parts.flatMap((part) => (part === null ? [] : [part.bytes]));
    const out = new Uint8Array(held.reduce((sum, bytes) => sum + bytes.byteLength, 0));
    let at = 0;
    for (const bytes of held) {
      out.set(Bytes.of(bytes), at);
      at += bytes.byteLength;
    }
    return out;
  }

  /** {@link Listed}: a seed folds a row of a writer that joined behind it as naming the seed. */
  static #put(this: void, fold: Fold, row: Row, seeded: View): void {
    for (const [writer, counter] of row.frontier.entries)
      if (writer.hex !== row.writer.hex) fold.spend(writer, counter);
    const stated = View.of(row.frontier);
    const closed = stated.union(seeded);
    fold.apply(
      closed.same(stated)
        ? row
        : new Row(row.writer, row.counter, row.stamp, closed.frontier, row.ops),
    );
  }

  static #held(this: void, path: Path, rows: readonly Logged[]): Row[] {
    return rows.flatMap(({ row }) => {
      const ops = row.ops.flatMap((op) => (Lists.#under(op, path) ? [below(op, path.length)] : []));
      return ops.length === 0
        ? []
        : [new Row(row.writer, row.counter, row.stamp, row.frontier, ops)];
    });
  }

  static #later(this: void, fold: Fold, rows: readonly Row[], seeded: View): void {
    for (const row of rows)
      try {
        Lists.#put(fold, row, seeded);
      } catch (error) {
        if (!(error instanceof EmbeddedError)) throw error;
        throw UNHELD.has(error.message)
          ? hostedError("EMBEDDED_INVALID_ARGUMENT", error.message)
          : hostedFailure(error);
      }
  }

  /** {@link Listed} */
  static #covered(this: void, seeded: View, stored: readonly Row[], later: readonly Row[]): number {
    const writers = new Set(seeded.held.map(([writer]) => writer));
    for (const row of stored) writers.add(row.writer.hex);
    const least = new Map<string, number>();
    let lowest = Infinity;
    const name = (row: Row): void => {
      lowest = Math.min(lowest, row.stamp);
      if (!Log.ranged(row)) return;
      const frontier = View.of(row.frontier);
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

  static #under(this: void, op: Op, path: Path): boolean {
    return (
      op.path.length >= path.length &&
      path.every((step, at) => {
        const held = op.path[at];
        return held !== undefined && "key" in step && "key" in held && step.key === held.key;
      })
    );
  }

  static async store(
    this: void,
    db: MutationCtx["db"],
    field: string,
    path: Path,
    { row, ts, seq }: Logged,
  ): Promise<void> {
    const ops = row.ops.flatMap((op) => (Lists.#under(op, path) ? [below(op, path.length)] : []));
    if (ops.length === 0) return;
    const held = new Row(row.writer, row.counter, row.stamp, row.frontier, ops);
    await db.insert("fieldLists", {
      field,
      slot: Routes.slot(path),
      ts: Log.stamped(db, ts),
      seq,
      row: held.encode().slice().buffer,
    });
  }

  /** {@link Settled} */
  static value(this: void, fold: Fold, frontier: Frontier | undefined): Value {
    try {
      return fold.value(frontier);
    } catch (error) {
      if (error instanceof EmbeddedError) throw hostedFailure(error);
      throw error;
    }
  }
}
