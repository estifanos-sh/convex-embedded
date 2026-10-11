import type { Value as ConvexValue } from "convex/values";

import { commitTsPlaceholder } from "../lib/commit";
import { StoredMark, Value } from "../runtime/value";
import { Reader } from "../lib/reader";
import type { StoredDoc } from "./types";

const ID = "_id";
const CREATION_TIME = "_creationTime";
/** A plan step that places the id or the creation time instead of a shape's field. */
const PLACE_ID = -1;
const PLACE_CREATION_TIME = -2;
/** A native walk's row flag (`crates/mobile/src/rows.rs`): the row holds bytes. */
const BINARY = 1;

/**
 * A page's documents as the artifact hands them over: each one the row its table stores
 * (`Page` in `crates/storage`, `Shape` in `crates/value`), decoded once into a frozen document
 * whose fields sit in ascending name order beside `_id` and `_creationTime`.
 *
 * `cost` is what `Value.freeze` would estimate holding them costs, counted while they decode, so
 * nothing walks them again; a page holding binary has none, since it cannot be shared.
 */
export class Rows {
  private constructor(
    readonly docs: StoredDoc[],
    readonly cost: number | undefined,
  ) {}

  static decode(shape: readonly string[], bytes: Uint8Array): Rows {
    const plan = Rows.plan(shape);
    const width = (shape.length + 7) >> 3;
    const bitmap = new Uint8Array(width);
    const input = new Reader(bytes);
    const docs: StoredDoc[] = [];
    let cost = 0;
    let binary = false;
    while (!input.done) {
      const id = input.str();
      const creationTime = input.f64();
      const end = input.part();
      for (let at = 0; at < width; at++) bitmap[at] = input.byte();
      const unused = width * 8 - shape.length;
      if (width > 0 && bitmap[width - 1] >> (8 - unused) !== 0) {
        input.refuse("a presence bitmap within the shape");
      }
      const doc: Record<string, unknown> = {};
      let size = 48;
      let nested = 0;
      let shareable = true;
      for (const step of plan) {
        if (step === PLACE_ID) {
          doc[ID] = id;
          size += 54 + id.length * 2;
        } else if (step === PLACE_CREATION_TIME) {
          doc[CREATION_TIME] = creationTime;
          size += 58;
        } else if ((bitmap[step >> 3] & (1 << (step & 7))) !== 0) {
          const name = shape[step];
          const value = input.field();
          Value.put(doc, name, value);
          const held = Rows.held(value);
          if (held === undefined) shareable = false;
          else nested = Math.max(nested, held.depth);
          size += 24 + name.length * 2 + (held?.bytes ?? 0);
        }
      }
      const extra = input.count();
      if (extra > 0) {
        let last: string | undefined;
        for (let index = 0; index < extra; index++) {
          const name = input.str();
          if (last !== undefined && last >= name) input.refuse("extra fields in ascending order");
          if (shape.includes(name)) input.refuse("an extra field the shape does not hold");
          last = name;
          const value = input.field();
          Value.put(doc, name, value);
          const held = Rows.held(value);
          if (held === undefined) shareable = false;
          else nested = Math.max(nested, held.depth);
          size += 24 + name.length * 2 + (held?.bytes ?? 0);
        }
      }
      input.reach(end);
      const stored: StoredDoc = Object.assign(extra > 0 ? Rows.ordered(doc) : doc, {
        [ID]: id,
        [CREATION_TIME]: creationTime,
      });
      if (shareable) {
        Object.defineProperty(stored, Value.stored, { value: new StoredMark(nested, size) });
      } else binary = true;
      docs.push(Object.freeze(stored));
      cost += 8 + size;
    }
    Object.freeze(docs);
    return new Rows(docs, binary ? undefined : cost);
  }

  /**
   * The documents a native walk of the rows built (`crates/mobile/src/rows.rs`), with each row's
   * mark as three numbers: how deep its objects nest, what holding it costs, and its flags. The
   * walk counts the cost as `decode` does, so only freezing and marking are left to do here.
   */
  static built(docs: Record<string, unknown>[], marks: readonly number[]): Rows {
    let cost = 0;
    let binary = false;
    for (let index = 0; index < docs.length; index++) {
      const doc = docs[index];
      const depth = marks[3 * index];
      const size = marks[3 * index + 1];
      const flags = marks[3 * index + 2];
      if (depth > 0) for (const name in doc) Rows.frozen(doc[name]);
      if ((flags & BINARY) === 0) {
        Object.defineProperty(doc, Value.stored, { value: new StoredMark(depth, size) });
      } else binary = true;
      Object.freeze(doc);
      cost += 8 + size;
    }
    Object.freeze(docs);
    return new Rows(docs as StoredDoc[], binary ? undefined : cost);
  }

  private static frozen(value: unknown): void {
    if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return;
    if (value === commitTsPlaceholder) return;
    for (const entry of Object.values(value)) Rows.frozen(entry);
    Object.freeze(value);
  }

  /** The order a row's fields are placed in: the shape's, with the id and creation time among them. */
  private static plan(shape: readonly string[]): number[] {
    const plan: number[] = [];
    const system: [string, number][] = [
      [CREATION_TIME, PLACE_CREATION_TIME],
      [ID, PLACE_ID],
    ];
    let next = 0;
    for (let index = 0; index < shape.length; index++) {
      while (next < system.length && system[next][0] < shape[index]) plan.push(system[next++][1]);
      plan.push(index);
    }
    while (next < system.length) plan.push(system[next++][1]);
    return plan;
  }

  /**
   * What holding a field's value costs and how deep its objects nest, freezing it in one walk;
   * `undefined` for binary.
   */
  private static held(value: ConvexValue): { bytes: number; depth: number } | undefined {
    switch (typeof value) {
      case "string":
        return { bytes: 24 + value.length * 2, depth: 0 };
      case "number":
      case "boolean":
        return { bytes: 8, depth: 0 };
      case "bigint":
        return { bytes: 16, depth: 0 };
    }
    if (value === null || value === commitTsPlaceholder) return { bytes: 16, depth: 0 };
    const frozen = Value.freeze(value);
    return frozen.shareable ? { bytes: frozen.bytes, depth: frozen.depth } : undefined;
  }

  /** The document with its fields in ascending name order, as a row with extra fields needs. */
  private static ordered(doc: Record<string, unknown>): Record<string, unknown> {
    const ordered: Record<string, unknown> = {};
    for (const name of Object.keys(doc).sort()) Value.put(ordered, name, doc[name]);
    return ordered;
  }
}
