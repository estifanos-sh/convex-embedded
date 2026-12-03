import type { GenericDocument } from "convex/server";
import type { Infer } from "convex/values";

import { Value } from "../client/value";
import { Prints } from "../lib/prints";
import { Sip } from "../lib/sip";
import type { changeValidator } from "../component/model";
import type { Installation } from "./installation";
import type { Same } from "./same";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";

export type Change = Infer<ReturnType<typeof changeValidator>>;

/**
 * {@link Answered}: the digest a record's device sent of each row it wrote, by its place, the id
 * the device named each row its call's records inserted so far by, and the place among the
 * record's own inserts of each row they took.
 */
export class Digests {
  readonly #at = new Map<string, number>();
  readonly #places: number[] = [];
  readonly #prints = new Prints();
  readonly #sip: Sip;
  static readonly #NONE: readonly string[] = [];

  /**
   * `minted`, the call's own map, is read in place: copying it for each record is quadratic.
   * `seed` is the record's, which keys its prints; `inserted` the place among its inserts of each
   * row they took, by its hosted id.
   */
  constructor(
    rows: ArrayBuffer | undefined,
    private readonly minted: ReadonlyMap<string, string>,
    seed: string,
    private readonly inserted: ReadonlyMap<string, number>,
  ) {
    this.#sip = new Sip(seed);
    const bytes = new Uint8Array(rows ?? new ArrayBuffer(0));
    for (let at = 0; at * 8 < bytes.length; at += 1) this.#at.set(Digests.#key(bytes, at * 8), at);
  }

  /** The eight bytes of a print at `at` as four UTF-16 units: a map key that costs one call. */
  static #key(this: void, bytes: Uint8Array, at: number): string {
    return String.fromCharCode(
      (bytes[at] ?? 0) | ((bytes[at + 1] ?? 0) << 8),
      (bytes[at + 2] ?? 0) | ((bytes[at + 3] ?? 0) << 8),
      (bytes[at + 4] ?? 0) | ((bytes[at + 5] ?? 0) << 8),
      (bytes[at + 6] ?? 0) | ((bytes[at + 7] ?? 0) << 8),
    );
  }

  /**
   * The print of row `rowId` as its device names it, `null` once deleted: by its place among the
   * record's inserts where the record inserted it, else by the id the device minted where the call
   * inserted it, and over each such id inside it as the device minted it, as the device's image
   * holds it until its answer binds it, `omitted`'s fields left out.
   */
  digest(rowId: string, row: GenericDocument | null, omitted: readonly string[]): Uint8Array {
    const name = this.inserted.get(rowId) ?? this.minted.get(rowId) ?? rowId;
    return this.#prints.wrote(this.#sip, name, row, omitted, this.minted);
  }

  /** The places of the rows {@link change} found as their digests name them, holding no
   * collaborative value, which the answer names as {@link Same} runs, each once. */
  get places(): readonly number[] {
    return this.#places;
  }

  /** Leaves `places`, which rows of the answer already name, to no later {@link change}. */
  claim(places: Iterable<number>): void {
    const claimed = new Set(places);
    for (const [key, at] of this.#at) if (claimed.has(at)) this.#at.delete(key);
  }

  /**
   * Row `rowId` of `table` as the run left it, `null` once deleted: the device's own where its
   * digest names it, by its place with the collaborative values it holds, or kept in
   * {@link places} where it holds none; else whole, a row the run inserted without the creation
   * time its device holds it by, whether or not `row` holds its `_id`. A place names one row of the answer: once a row takes it, a later
   * row with that digest goes whole.
   */
  change(
    { mergeFields }: Installation,
    table: string,
    rowId: string,
    row: GenericDocument | null,
    inserted: boolean,
  ): Change | undefined {
    const merged = mergeFields.get(table);
    const omitted = merged === undefined ? Digests.#NONE : [...merged.keys()];
    const key = Digests.#key(this.digest(rowId, row, omitted), 0);
    const at = this.#at.get(key);
    if (at === undefined) {
      if (row === null) return { table, rowId };
      if (!inserted) return { table, rowId, fields: row };
      const { _creationTime: _created, ...made } = row;
      return { table, rowId, fields: { ...made, _id: rowId } };
    }
    this.#at.delete(key);
    if (row === null) {
      this.#places.push(at);
      return undefined;
    }
    let fields: Record<string, unknown> | undefined;
    for (const field of omitted) {
      const value = row[field];
      if (value === undefined) continue;
      fields ??= {};
      Value.put(fields, field, value);
    }
    if (fields !== undefined) return { at, fields };
    this.#places.push(at);
    return undefined;
  }
}
