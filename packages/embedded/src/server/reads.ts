import { Hex } from "../lib/digest";
import type { Infer, JSONValue } from "convex/values";
import type { GenericDocument } from "convex/server";
import { hostedError } from "../lib/error";

import type { readValidator } from "../component/pages";
import type { Projected } from "../../../../docs/spec/sync/peers.yaml";

import { fieldValue } from "../schema/field";
import { IndexKey } from "./key";
import type { Range } from "./range";
import { Stream } from "./stream";

export type Read = Infer<ReturnType<typeof readValidator>>;

/** The rows a paginated read returned, before projection, and how the read ended. */
export interface Paged {
  order: "asc" | "desc";
  rows: readonly GenericDocument[];
  isDone: boolean;
  filtered: boolean;
}

const EMPTY = new ArrayBuffer(0);
const TOP = Uint8Array.of(0xff).buffer;

/**
 * A page's run's paginated read, each once, in the order first read: what places its page. The
 * run's other reads are its watch's, which Convex runs again when they change.
 */
export class Reads {
  readonly #reads = new Map<string, Read>();
  /** The paginated reads this run made itself, by the key of its read, as its lease names them. */
  readonly #streams = new Map<string, Stream>();

  constructor(private readonly indexes: ReadonlyMap<string, ReadonlyMap<string, string[]>>) {}

  /** The fields of `index` a key past `range`'s equality prefix holds, in key order. */
  fields(table: string, index: string, range: Range): string[] {
    const declared = this.indexes.get(table)?.get(index);
    if (declared === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Unknown index ${table}.${index}.`);
    return IndexKey.fields(declared).slice(range.equal.length);
  }

  /** The part of a range read of `index` bounded by `range` a paginated read covered, and the
   * stream a lease names it by, `filters` as convex-js serializes them. */
  range(
    table: string,
    index: string,
    range: Range,
    paged: Paged,
    filters: readonly JSONValue[] = [],
  ): Stream {
    const declared = this.indexes.get(table)?.get(index);
    if (declared === undefined)
      throw hostedError("EMBEDDED_INVALID_ARGUMENT", `Unknown index ${table}.${index}.`);
    const fields = IndexKey.fields(declared);
    const length = range.equal.length;
    const lower = range.lower;
    const upper = range.upper;
    let lo = lower === undefined ? EMPTY : bytes(IndexKey.encode([lower.value]));
    if (lower !== undefined && !lower.inclusive) lo = bytes(IndexKey.above(new Uint8Array(lo)));
    let hi = upper === undefined ? TOP : bytes(IndexKey.encode([upper.value]));
    if (upper !== undefined && upper.inclusive) hi = bytes(IndexKey.above(new Uint8Array(hi)));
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
      paged.order === "asc" ? { table, lo, hi: far ?? hi } : { table, lo: far ?? lo, hi };
    const added = { ...read, page: { order: paged.order, edge, rows: paged.rows.length } };
    const at = this.#add(added);
    const stream = this.#streams.get(at) ?? new Stream(added, index, filters);
    this.#streams.set(at, stream);
    return stream;
  }

  /** {@link Projected}: each read as its lease names it, a stream where this run made it. */
  streams(): (Stream | Read)[] {
    return [...this.#reads].map(([key, read]) => this.#streams.get(key) ?? read);
  }

  /** The answer is sealed: no stream is touched by what reads it from now on. */
  seal(): void {
    for (const stream of this.#streams.values()) stream.seal();
  }

  add(reads: readonly Read[]): void {
    for (const read of reads) this.#add(read);
  }

  list(): Read[] {
    return [...this.#reads.values()];
  }

  #add(read: Read): string {
    const { encode } = Hex;
    const key = `${read.table}:${encode(read.lo)}:${encode(read.hi)}`;
    if (!this.#reads.has(key)) this.#reads.set(key, read);
    return key;
  }
}

function bytes(key: Uint8Array): ArrayBuffer {
  return key.slice().buffer;
}
