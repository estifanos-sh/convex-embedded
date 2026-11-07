import type { Value } from "convex/values";

import { EmbeddedError, hostedError, hostedFailure } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import { Writer } from "../../sequence/id";
import type { Path } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Fold } from "../../sequence/fold/field";
import { type Frontier, type Op, Row } from "../../sequence/fold/row";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import { Log, type Logged } from "./log";
import type { Listed as Carried, Tail } from "./tail";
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
  readonly bytes: Uint8Array | undefined;
  readonly parts: readonly Doc<"fieldSeeds">[];
  readonly tail: readonly Carried[];
}

interface Loaded extends Stored {
  readonly fold: Fold;
}

export interface Read {
  readonly held: Map<string, Promise<Stored>>;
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
    const seeded = await Lists.#load(db, field, path, kind, read);
    const { fold, tail } =
      after === undefined || View.of(seeded.fold.frontier()).past(after).length === 0
        ? seeded
        : await Lists.#load(db, field, path, kind, read, true);
    const closing = View.of(fold.frontier());
    Lists.#stood(
      fold,
      tail.map((doc) => Row.decode(Bytes.of(doc.row))),
      closing,
    );
    Lists.#later(fold, path, rows, closing);
    return fold;
  }

  /**
   * {@link Listed}: the fold a settle renders, its slice stored, and the seed moved to the longest
   * prefix of the rows past it that `floor` covers and every later row names, when the slice ends
   * what its snapshot holds of the log; the floor it raised to, if it moved.
   */
  static async settle(
    this: void,
    db: MutationCtx["db"],
    field: string,
    path: Path,
    kind: Kind,
    rows: readonly Logged[],
    slice: readonly Logged[],
    floor: View | undefined,
  ): Promise<{ fold: Fold; floor: View | undefined }> {
    const { fold, bytes, parts, tail } = await Lists.#load(db, field, path, kind);
    const seeded = View.of(fold.frontier());
    const stored = tail.map((doc) => Row.decode(Bytes.of(doc.row)));
    Lists.#stood(fold, stored, seeded);
    const later = Lists.#later(fold, path, rows, seeded);
    for (const logged of slice) await Lists.store(db, field, path, logged);
    if (floor === undefined) return { fold, floor: undefined };
    const covered = Lists.#covered(seeded, stored, later, floor);
    const last = tail[covered - 1];
    if (last === undefined) return { fold, floor: undefined };
    const seed = Lists.#seed(kind, Lists.#level(path), bytes, stored.slice(0, covered));
    if (seed === undefined) return { fold, floor: undefined };
    const encoded = seed.encode();
    await Promise.all(parts.map(({ _id }) => db.delete("fieldSeeds", _id)));
    const slot = Routes.slot(path);
    for (let part = 0; part * PART < encoded.length || part === 0; part += 1)
      await db.insert("fieldSeeds", {
        field,
        slot,
        part,
        ts: last.ts,
        seq: last.seq,
        bytes: Bytes.buffer(encoded.subarray(part * PART, (part + 1) * PART)),
      });
    return { fold, floor: View.of(seed.frontier()) };
  }

  static async #load(
    this: void,
    db: QueryCtx["db"],
    field: string,
    path: Path,
    kind: Kind,
    read?: Read,
    whole = false,
  ): Promise<Loaded> {
    const slot = Routes.slot(path);
    const key = whole ? `${slot}\u0000` : slot;
    const held =
      read?.held.get(key) ??
      (whole
        ? Lists.#whole(db, field, slot, read?.tail)
        : Lists.#stored(db, field, slot, read?.tail));
    read?.held.set(key, held);
    const { bytes, parts, tail } = await held;
    try {
      return {
        fold:
          bytes === undefined
            ? new Fold(kind, Lists.#level(path))
            : Fold.decode(kind, Lists.#level(path), bytes),
        bytes,
        parts,
        tail,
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
    carried?: Tail,
  ): Promise<Stored> {
    const parts = await db
      .query("fieldSeeds")
      .withIndex("by_slot", (q) => q.eq("field", field).eq("slot", slot))
      .collect();
    const first = parts[0];
    const bytes = first === undefined ? undefined : Lists.#joined(parts);
    const held = carried?.carried(slot);
    if (held !== undefined) return { bytes, parts, tail: held };
    const tail: Carried[] = [];
    for await (const listed of db.query("fieldLists").withIndex("by_cursor", (q) =>
      q
        .eq("field", field)
        .eq("slot", slot)
        .gte("ts", first?.ts ?? 0n),
    )) {
      const { ts, seq } = Log.past(listed);
      if (first === undefined || ts > first.ts || seq > first.seq)
        tail.push({ row: listed.row, ts, seq });
    }
    carried?.carry(slot, tail);
    return { bytes, parts, tail };
  }

  /** {@link Listed}: every row of the slot, for a view its seed has passed. */
  static async #whole(
    this: void,
    db: QueryCtx["db"],
    field: string,
    slot: string,
    carried?: Tail,
  ): Promise<Stored> {
    const key = `${slot}\u0000`;
    const held = carried?.carried(key);
    if (held !== undefined) return { bytes: undefined, parts: [], tail: held };
    const tail: Carried[] = [];
    for await (const listed of db
      .query("fieldLists")
      .withIndex("by_cursor", (q) => q.eq("field", field).eq("slot", slot)))
      tail.push({ row: listed.row, ...Log.past(listed) });
    carried?.carry(key, tail);
    return { bytes: undefined, parts: [], tail };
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

  static #joined(this: void, parts: readonly Doc<"fieldSeeds">[]): Uint8Array {
    const out = new Uint8Array(parts.reduce((sum, { bytes }) => sum + bytes.byteLength, 0));
    let at = 0;
    for (const { bytes } of parts) {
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

  static #later(this: void, fold: Fold, path: Path, rows: readonly Logged[], seeded: View): Row[] {
    const out: Row[] = [];
    for (const { row } of rows) {
      const ops = row.ops.flatMap((op) => (Lists.#under(op, path) ? [below(op, path.length)] : []));
      if (ops.length === 0) continue;
      const held = new Row(row.writer, row.counter, row.stamp, row.frontier, ops);
      try {
        Lists.#put(fold, held, seeded);
      } catch (error) {
        if (!(error instanceof EmbeddedError)) throw error;
        throw UNHELD.has(error.message)
          ? hostedError("EMBEDDED_INVALID_ARGUMENT", error.message)
          : hostedFailure(error);
      }
      out.push(held);
    }
    return out;
  }

  /**
   * {@link Listed}: how many of `stored` the seed may take: a prefix `floor` covers whose last
   * counters, with the seed's, every row after it names, its own writer's entry excepted.
   */
  static #covered(
    this: void,
    seeded: View,
    stored: readonly Row[],
    later: readonly Row[],
    floor: View,
  ): number {
    let bound = 0;
    const deployment = Writer.deployment().hex;
    while (bound < stored.length) {
      const row = stored[bound];
      if (row === undefined) break;
      if (row.writer.hex !== deployment && !floor.knows(row.writer.hex, row.counter)) break;
      bound += 1;
    }
    const writers = new Set(seeded.held.map(([writer]) => writer));
    for (const row of stored.slice(0, bound)) writers.add(row.writer.hex);
    const least = new Map<string, number>();
    const named = (row: Row): void => {
      const frontier = View.of(row.frontier);
      for (const writer of writers)
        if (writer !== row.writer.hex)
          least.set(writer, Math.min(least.get(writer) ?? Infinity, frontier.get(writer)));
    };
    let lowest = Infinity;
    const name = (row: Row): void => {
      lowest = Math.min(lowest, row.stamp);
      named(row);
    };
    for (const row of later) name(row);
    for (const row of stored.slice(bound)) name(row);
    const reached = new Map(seeded.held);
    const before: number[] = [];
    const ground: number[] = [];
    for (const row of stored.slice(0, bound)) {
      before.push(reached.get(row.writer.hex) ?? 0);
      reached.set(row.writer.hex, row.counter);
      ground.push(Math.max(ground.at(-1) ?? 0, row.stamp));
    }
    for (let at = bound; at > 0; at -= 1) {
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
