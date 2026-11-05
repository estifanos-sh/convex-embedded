import type { Value } from "convex/values";

import { EmbeddedError, hostedError, hostedFailure } from "../../lib/error";
import { LIMITS } from "../../lib/limits";
import type { Path } from "../../sequence/op";
import type { Kind } from "../../sequence/schema";
import { Fold } from "../../sequence/fold/field";
import { type Frontier, type Op, Row } from "../../sequence/fold/row";
import type { Doc, MutationCtx, QueryCtx } from "../server";
import { Bytes } from "./bytes";
import type { Logged } from "./log";
import { Routes } from "./route";
import { View } from "./view";
import type { Listed, Unplaced, Whole } from "../../../../../docs/spec/fields/log.yaml";
import type { Unheld } from "../../../../../docs/spec/fields/merge.yaml";

const below = (op: Op, depth: number): Op => ({ ...op, path: op.path.slice(depth) });
const PART = LIMITS.documentBytes / 2;

/** {@link Unplaced}: the engine's refusals of an op naming an id its fold does not hold. */
const UNHELD = new Set([
  "sequence: an item its list does not hold",
  "sequence: an op whose ids or kind the field does not hold",
]);

interface Loaded {
  readonly fold: Fold;
  readonly bytes: Uint8Array | undefined;
  readonly parts: readonly Doc<"fieldSeeds">[];
  readonly tail: readonly Doc<"fieldLists">[];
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
  ): Promise<Fold> {
    const { fold, tail } = await Lists.#load(db, field, path, kind);
    for (const doc of tail) Lists.#put(fold, Row.decode(Bytes.of(doc.row)));
    Lists.#later(fold, path, rows);
    return fold;
  }

  /**
   * {@link Listed}: the fold a settle renders, its slice stored, and the seed moved to the longest
   * prefix of the rows past it that `floor` covers and every later row names; the floor it raised
   * to, if it moved.
   */
  static async settle(
    this: void,
    db: MutationCtx["db"],
    field: string,
    path: Path,
    kind: Kind,
    rows: readonly Logged[],
    slice: readonly Logged[],
    floor: View,
  ): Promise<{ fold: Fold; floor: View | undefined }> {
    const { fold, bytes, parts, tail } = await Lists.#load(db, field, path, kind);
    const seeded = View.of(fold.frontier());
    const stored = tail.map((doc) => Row.decode(Bytes.of(doc.row)));
    for (const row of stored) Lists.#put(fold, row);
    const later = Lists.#later(fold, path, rows);
    for (const { row, seq } of slice) await Lists.store(db, field, path, row, seq);
    const committed = tail.findIndex(({ ts }) => typeof ts !== "bigint");
    const covered = Lists.#covered(
      seeded,
      stored,
      committed < 0 ? stored.length : committed,
      later,
      floor,
    );
    const last = tail[covered - 1];
    if (last === undefined || typeof last.ts !== "bigint") return { fold, floor: undefined };
    const seed = Lists.#seed(kind, bytes, stored.slice(0, covered));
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
  ): Promise<Loaded> {
    const slot = Routes.slot(path);
    const parts = await db
      .query("fieldSeeds")
      .withIndex("by_slot", (q) => q.eq("field", field).eq("slot", slot))
      .collect();
    const first = parts[0];
    const bytes = first === undefined ? undefined : Lists.#joined(parts);
    const tail: Doc<"fieldLists">[] = [];
    for await (const doc of db.query("fieldLists").withIndex("by_cursor", (q) =>
      q
        .eq("field", field)
        .eq("slot", slot)
        .gte("ts", first?.ts ?? 0n),
    ))
      if (
        first === undefined ||
        typeof doc.ts !== "bigint" ||
        doc.ts > first.ts ||
        doc.seq > first.seq
      )
        tail.push(doc);
    return {
      fold: bytes === undefined ? new Fold(kind) : Fold.decode(kind, bytes),
      bytes,
      parts,
      tail,
    };
  }

  /** {@link Listed}: a row the seed cannot fold refuses it, and nothing is spent in its place. */
  static #seed(
    this: void,
    kind: Kind,
    bytes: Uint8Array | undefined,
    rows: readonly Row[],
  ): Fold | undefined {
    const seed = bytes === undefined ? new Fold(kind) : Fold.decode(kind, bytes);
    try {
      for (const row of rows) Lists.#put(seed, row);
      seed.encode();
    } catch (error) {
      if (error instanceof EmbeddedError) return undefined;
      throw error;
    }
    return seed;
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

  static #put(this: void, fold: Fold, row: Row): void {
    for (const [writer, counter] of row.frontier.entries)
      if (writer.hex !== row.writer.hex) fold.spend(writer, counter);
    fold.apply(row);
  }

  static #later(this: void, fold: Fold, path: Path, rows: readonly Logged[]): Row[] {
    const out: Row[] = [];
    for (const { row } of rows) {
      const ops = row.ops.flatMap((op) => (Lists.#under(op, path) ? [below(op, path.length)] : []));
      if (ops.length === 0) continue;
      const held = new Row(row.writer, row.counter, row.stamp, row.frontier, ops);
      try {
        Lists.#put(fold, held);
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
    committed: number,
    later: readonly Row[],
    floor: View,
  ): number {
    let bound = 0;
    while (bound < committed) {
      const row = stored[bound];
      if (row === undefined || !floor.knows(row.writer.hex, row.counter)) break;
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
    row: Row,
    seq: number,
  ): Promise<void> {
    const ops = row.ops.flatMap((op) => (Lists.#under(op, path) ? [below(op, path.length)] : []));
    if (ops.length === 0) return;
    const held = new Row(row.writer, row.counter, row.stamp, row.frontier, ops);
    await db.insert("fieldLists", {
      field,
      slot: Routes.slot(path),
      ts: db.vars.commitTs,
      seq,
      row: held.encode().slice().buffer,
    });
  }

  static value(this: void, fold: Fold, frontier: Frontier | undefined): Value {
    return fold.value(frontier);
  }
}
