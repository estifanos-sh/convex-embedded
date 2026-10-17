import { Hex } from "../lib/digest";
import type { Infer } from "convex/values";
import { hostedError } from "../lib/error";

import type { readValidator } from "../component/pages";

import { fieldValue } from "../schema/field";
import { IndexKey } from "./key";
import type { Range } from "./range";

export type Read = Infer<typeof readValidator>;

/** The rows a paginated read returned, before projection, and how the read ended. */
export interface Paged {
  order: "asc" | "desc";
  rows: readonly Record<string, unknown>[];
  isDone: boolean;
  filtered: boolean;
}

const EMPTY = new ArrayBuffer(0);
const TOP = Uint8Array.of(0xff).buffer;

/**
 * The topics a replicated query's reads depend on, each once, in the order first read; for a run
 * that registers nothing (a page's watch), its paginated read alone, which places its page.
 */
export class Reads {
  readonly #reads = new Map<string, Read>();

  constructor(
    private readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>,
    private readonly paged = false,
  ) {}

  row(table: string, id: string): void {
    if (this.paged) return;
    this.#add({ topic: bytes(IndexKey.topic([table, null, id])), table, lo: EMPTY, hi: EMPTY });
  }

  /** The fields of `index` a key past `range`'s equality prefix holds, in key order. */
  fields(table: string, index: string, range: Range): string[] {
    const declared = this.indexes.get(table)?.get(index);
    if (declared === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Unknown index ${table}.${index}.`);
    return IndexKey.fields(declared).slice(range.equal.length);
  }

  /** A range read of `index` bounded by `range`, or the part of it a paginated read covered. */
  range(table: string, index: string, range: Range, paged?: Paged): void {
    const declared = this.indexes.get(table)?.get(index);
    if (declared === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Unknown index ${table}.${index}.`);
    if (this.paged && paged === undefined) return;
    const fields = IndexKey.fields(declared);
    const length = range.equal.length;
    const shape = { table, index, fields, length };
    const topic = bytes(IndexKey.topic([table, index, ...range.equal]));
    const lower = range.lower;
    const upper = range.upper;
    let lo = lower === undefined ? EMPTY : bytes(IndexKey.encode([lower.value]));
    if (lower !== undefined && !lower.inclusive) lo = bytes(IndexKey.above(new Uint8Array(lo)));
    let hi = upper === undefined ? TOP : bytes(IndexKey.encode([upper.value]));
    if (upper !== undefined && upper.inclusive) hi = bytes(IndexKey.above(new Uint8Array(hi)));
    if (paged === undefined) {
      this.#add({ topic, table, lo, hi, shape });
      return;
    }
    const last = paged.rows.at(-1);
    const key =
      last === undefined
        ? undefined
        : IndexKey.encode(fields.slice(length).map((field) => fieldValue(last, field)));
    const done = paged.isDone || key === undefined;
    const edge = done ? null : bytes(paged.order === "asc" ? key : IndexKey.below(key));
    // A filter may have read past the last row it returned, up to where the next page starts;
    // the page then covers the rest of the range, and its successor still starts at `edge`.
    const far = done || paged.filtered ? undefined : edge;
    const read =
      paged.order === "asc"
        ? { topic, table, lo, hi: far ?? hi, shape }
        : { topic, table, lo: far ?? lo, hi, shape };
    this.#add({ ...read, page: { order: paged.order, edge, rows: paged.rows.length } });
  }

  add(reads: readonly Read[]): void {
    for (const read of reads) if (!this.paged || read.page !== undefined) this.#add(read);
  }

  list(): Read[] {
    return [...this.#reads.values()];
  }

  #add(read: Read): void {
    const { encode } = Hex;
    const key = `${encode(read.topic)}:${encode(read.lo)}:${encode(read.hi)}${read.page ? ":page" : ""}`;
    if (!this.#reads.has(key)) this.#reads.set(key, read);
  }
}

function bytes(key: Uint8Array): ArrayBuffer {
  return key.slice().buffer;
}
