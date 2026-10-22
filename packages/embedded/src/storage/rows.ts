import { Value } from "../client/value";
import { Stored, StoredMark } from "../lib/stored";
import { Reader } from "../lib/reader";
import { DocumentSize } from "../lib/size";
import type { StoredDoc } from "./types";

const ID = "_id";
const CREATION_TIME = "_creationTime";
/** A plan step that places the id or the creation time instead of a shape's field. */
const PLACE_ID = -1;
const PLACE_CREATION_TIME = -2;
/** A native walk's row flag (`crates/binding/src/rows.rs`): the row holds bytes. */
const BINARY = 1;
/**
 * What a document adds to its Convex size beside its fields (`DocumentSize`): the object, the
 * `_id` key and its string's marker, and `_creationTime` and its float.
 */
const SYSTEM_SIZE = 2 + (ID.length + 1 + 2) + (CREATION_TIME.length + 1 + 9);

/**
 * The names a table's rows carry their fields under (`Shape` in `crates/value`), with what reading
 * a row under them needs, built once for every page that names it: the order a row's fields are
 * placed in (the shape's, with the id and creation time among them), each name's part of a
 * document's Convex size, and the names joined by NULs as a native walk takes them.
 */
export class RowShape {
  readonly plan: readonly number[];
  readonly sizes: readonly number[];
  readonly joined: string;
  readonly held: ReadonlySet<string>;

  constructor(readonly names: readonly string[]) {
    const plan: number[] = [];
    const system: [string, number][] = [
      [CREATION_TIME, PLACE_CREATION_TIME],
      [ID, PLACE_ID],
    ];
    let next = 0;
    for (let index = 0; index < names.length; index++) {
      while (next < system.length && system[next][0] < names[index]) plan.push(system[next++][1]);
      plan.push(index);
    }
    while (next < system.length) plan.push(system[next++][1]);
    this.plan = plan;
    const size = new DocumentSize();
    this.sizes = names.map((name) => size.utf8(name) + 1);
    this.joined = names.join("\0");
    this.held = new Set(names);
  }
}

/**
 * A page's documents as the artifact hands them over: each one the row its table stores
 * (`Page` in `crates/storage`, `Shape` in `crates/value`), its strings gathered in the page's
 * text, which decodes in one call (`data::Records`), decoded once into a frozen document whose
 * fields sit in ascending name order beside `_id` and `_creationTime`.
 *
 * `cost` is what `Value.freeze` would estimate holding them costs, counted while they decode, so
 * nothing walks them again; a page holding binary has none, since it cannot be shared.
 */
export class Rows {
  private constructor(
    readonly docs: StoredDoc[],
    readonly cost: number | undefined,
  ) {}

  static decode({ names, plan, sizes, held: shaped }: RowShape, bytes: Uint8Array): Rows {
    const width = (names.length + 7) >> 3;
    const bitmap = new Uint8Array(width);
    const input = new Reader(bytes);
    input.records();
    const docs: StoredDoc[] = [];
    let cost = 0;
    let binary = false;
    while (!input.done) {
      const id = input.string();
      let measured = SYSTEM_SIZE + input.measured;
      const creationTime = input.f64();
      const end = input.framed();
      for (let at = 0; at < width; at++) bitmap[at] = input.byte();
      const unused = width * 8 - names.length;
      if (width > 0 && bitmap[width - 1] >> (8 - unused) !== 0) {
        input.refuse("a presence bitmap within the shape");
      }
      let doc: Record<string, unknown> = {};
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
          const name = names[step];
          const held = input.held();
          Value.put(doc, name, held.value);
          if (held.binary) shareable = false;
          else nested = Math.max(nested, held.depth);
          size += 24 + name.length * 2 + (held.binary ? 0 : held.bytes);
          measured += sizes[step] + held.size;
        }
      }
      const extra = input.count();
      if (extra > 0) {
        const added: [string, unknown][] = [];
        let last: string | undefined;
        for (let index = 0; index < extra; index++) {
          const name = input.str();
          measured += input.measured + 1;
          if (last !== undefined && last >= name) input.refuse("extra fields in ascending order");
          if (shaped.has(name)) input.refuse("an extra field the shape does not hold");
          last = name;
          const held = input.held();
          added.push([name, held.value]);
          if (held.binary) shareable = false;
          else nested = Math.max(nested, held.depth);
          size += 24 + name.length * 2 + (held.binary ? 0 : held.bytes);
          measured += held.size;
        }
        doc = Rows.merged(doc, added);
      }
      input.reach(end);
      const stored = Rows.stored(doc);
      if (shareable) {
        Stored.write(stored, new StoredMark(nested, size, measured));
      } else binary = true;
      docs.push(Object.freeze(stored));
      cost += 8 + size;
    }
    input.recorded();
    Object.freeze(docs);
    return new Rows(docs, binary ? undefined : cost);
  }

  /**
   * The documents a native walk of `bytes` built (`crates/binding/src/rows.rs`), with each row's
   * mark as four numbers: how deep its objects nest, what holding it costs, its flags, and its
   * Convex size; then every array and object inside them with its own mark, as `decode` marks
   * each one it builds, as eight: those four, then where `bytes` hold its records and its text.
   * The walk counts them as `decode` does, so only freezing and marking are left.
   */
  static built(
    bytes: Uint8Array,
    docs: Record<string, unknown>[],
    marks: Float64Array,
    nested: readonly object[],
    nestedMarks: Float64Array,
  ): Rows {
    for (let index = 0; index < nested.length; index++) {
      const value = nested[index];
      const at = 8 * index;
      if ((nestedMarks[at + 2] & BINARY) === 0)
        Stored.write(
          value,
          new StoredMark(
            nestedMarks[at],
            nestedMarks[at + 1],
            nestedMarks[at + 3],
            bytes,
            nestedMarks[at + 4],
            nestedMarks[at + 5],
            nestedMarks[at + 6],
            nestedMarks[at + 7],
          ),
        );
      Object.freeze(value);
    }
    let cost = 0;
    let binary = false;
    for (let index = 0; index < docs.length; index++) {
      const doc = docs[index];
      const depth = marks[4 * index];
      const size = marks[4 * index + 1];
      const flags = marks[4 * index + 2];
      const measured = marks[4 * index + 3];
      if ((flags & BINARY) === 0) {
        Stored.write(doc, new StoredMark(depth, size, measured));
      } else binary = true;
      Object.freeze(doc);
      cost += 8 + size;
    }
    Object.freeze(docs);
    return new Rows(docs as StoredDoc[], binary ? undefined : cost);
  }

  // The plan places `_id` and `_creationTime` among a row's fields, so every row it builds is one.
  private static stored(doc: Record<string, unknown>): StoredDoc;
  private static stored(doc: Record<string, unknown>): unknown {
    return doc;
  }

  /** `doc`, whose fields are in ascending name order, with the ascending `added` merged in. */
  private static merged(
    doc: Record<string, unknown>,
    added: readonly [string, unknown][],
  ): Record<string, unknown> {
    const merged: Record<string, unknown> = {};
    let next = 0;
    for (const name of Object.keys(doc)) {
      while (next < added.length && added[next][0] < name) {
        Value.put(merged, added[next][0], added[next][1]);
        next++;
      }
      Value.put(merged, name, doc[name]);
    }
    for (; next < added.length; next++) Value.put(merged, added[next][0], added[next][1]);
    return merged;
  }
}
