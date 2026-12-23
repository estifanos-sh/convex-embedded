import { compare } from "../lib/compare";
import { Minted } from "../lib/minted";
import { Reader } from "../lib/reader";
import { TableNumber } from "../lib/table";
import { Writer } from "../lib/writer";
import type { Packed } from "../../../../docs/spec/fields/lineage.yaml";

const ID = 16;
const ENTRY = 2 * ID;

/** {@link Packed} */
interface Block {
  readonly table: string;
  readonly head: Uint8Array;
  readonly entries: Uint8Array;
}

/** {@link Packed} */
export interface Pair {
  readonly table: string;
  readonly id: string;
  readonly lineage: string;
}

/** {@link Packed} */
export interface Located {
  readonly pair: Pair;
  readonly number: number;
  readonly at: number;
}

/** {@link Packed} */
export class Pairs {
  static readonly NONE = new Pairs(new ArrayBuffer(0));
  #blocks: ReadonlyMap<number, Block> | undefined;

  private constructor(readonly bytes: ArrayBuffer) {}

  /** {@link Packed} */
  static decode(this: void, value: unknown): Pairs {
    return value instanceof ArrayBuffer && value.byteLength > 0 ? new Pairs(value) : Pairs.NONE;
  }

  /** {@link Packed} */
  static encode(this: void, pairs: Iterable<Pair>): Pairs {
    const blocks = new Map<string, { number: number; entries: Map<string, Uint8Array> }>();
    for (const { table, id, lineage } of pairs) {
      const hosted = TableNumber.parts(id);
      if (hosted === undefined) continue;
      const entry = new Uint8Array(ENTRY);
      entry.set(hosted.internal);
      const split = Minted.split(lineage);
      if (lineage === id) entry.set(hosted.internal, ID);
      else if (split >= 0) Minted.pack(lineage, split, entry, ID);
      else continue;
      let block = blocks.get(table);
      if (block === undefined) {
        block = { number: hosted.number, entries: new Map() };
        blocks.set(table, block);
      }
      block.entries.set(id, entry);
    }
    if (blocks.size === 0) return Pairs.NONE;
    const bytes = Writer.encode((out) => {
      out.count(blocks.size);
      for (const [table, { number, entries }] of [...blocks].sort(([a], [b]) => compare(a, b))) {
        out.str(table);
        out.u32(number);
        out.count(entries.size);
        for (const entry of [...entries.values()].sort((a, b) => Pairs.#order(a, 0, b)))
          out.raw(entry);
      }
    });
    return new Pairs(bytes.slice().buffer);
  }

  get empty(): boolean {
    return this.blocks.size === 0;
  }

  /** {@link Packed} */
  private get blocks(): ReadonlyMap<number, Block> {
    this.#blocks ??= Pairs.#read(this.bytes);
    return this.#blocks;
  }

  /** {@link Packed} */
  static #read(this: void, bytes: ArrayBuffer): ReadonlyMap<number, Block> {
    if (bytes.byteLength === 0) return new Map();
    try {
      const whole = new Uint8Array(bytes);
      return Reader.whole(whole, (input) => {
        const blocks = new Map<number, Block>();
        for (let left = input.count(); left > 0; left -= 1) {
          const from = input.offset;
          const table = input.str();
          const number = input.u32();
          const head = whole.subarray(from, input.offset);
          if (blocks.has(number)) input.refuse("one block of pairs a table number");
          blocks.set(number, { table, head, entries: input.take(input.count() * ENTRY) });
        }
        return blocks;
      });
    } catch {
      return new Map();
    }
  }

  /** {@link Packed} */
  of(id: string): Pair | undefined {
    return this.located(id)?.pair;
  }

  /** {@link Packed} */
  located(id: string): Located | undefined {
    if (this.empty) return undefined;
    const hosted = TableNumber.parts(id);
    if (hosted === undefined) return undefined;
    const block = this.blocks.get(hosted.number);
    if (block === undefined) return undefined;
    const { table, entries } = block;
    let low = 0;
    let high = entries.length / ENTRY;
    while (low < high) {
      const at = (low + high) >>> 1;
      const order = Pairs.#order(entries, at * ENTRY, hosted.internal);
      if (order === 0)
        return {
          pair: Pairs.#pair(table, id, entries, at * ENTRY),
          number: hosted.number,
          at: at * ENTRY,
        };
      if (order < 0) low = at + 1;
      else high = at;
    }
    return undefined;
  }

  /** {@link Packed} */
  refs(kept: Iterable<Located>): Pairs {
    const chosen = new Map<number, number[]>();
    for (const { number, at } of kept) {
      let ats = chosen.get(number);
      if (ats === undefined) {
        ats = [];
        chosen.set(number, ats);
      }
      ats[ats.length] = at;
    }
    if (chosen.size === 0) return Pairs.NONE;
    let size = Writer.width(chosen.size);
    for (const [number, { head }] of this.blocks) {
      const ats = chosen.get(number);
      if (ats === undefined) continue;
      ats.sort((a, b) => a - b);
      size += head.length + Writer.width(ats.length) + ats.length * ENTRY;
    }
    const out = new Writer(size);
    out.count(chosen.size);
    for (const [number, { head, entries }] of this.blocks) {
      const ats = chosen.get(number);
      if (ats === undefined) continue;
      out.raw(head);
      out.count(ats.length);
      for (const at of ats) out.raw(entries.subarray(at, at + ENTRY));
    }
    return new Pairs(out.finish().buffer);
  }

  /** {@link Packed} */
  *[Symbol.iterator](): Generator<Pair> {
    for (const [number, { table, entries }] of this.blocks)
      for (let at = 0; at < entries.length; at += ENTRY)
        yield Pairs.#pair(
          table,
          TableNumber.encode(number, entries.subarray(at, at + ID)),
          entries,
          at,
        );
  }

  /** {@link Packed} */
  same(other: Pairs): boolean {
    const [left, right] = [new Uint8Array(this.bytes), new Uint8Array(other.bytes)];
    return left.length === right.length && left.every((byte, at) => byte === right[at]);
  }

  static #pair(this: void, table: string, id: string, entries: Uint8Array, at: number): Pair {
    const minted = entries.subarray(at + ID, at + ENTRY);
    const own = Pairs.#order(entries, at, minted) === 0;
    return { table, id, lineage: own ? id : Minted.text(table, minted) };
  }

  static #order(this: void, entries: Uint8Array, at: number, internal: Uint8Array): number {
    for (let index = 0; index < ID; index += 1) {
      const order = (entries[at + index] ?? 0) - (internal[index] ?? 0);
      if (order !== 0) return order;
    }
    return 0;
  }
}
