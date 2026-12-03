import type { GenericDocument } from "convex/server";
import type { Infer } from "convex/values";

import { Value } from "../client/value";
import { Prints } from "../lib/prints";
import { record } from "../lib/record";
import { Sip } from "../lib/sip";
import type { changeValidator } from "../component/model";
import type { Installation } from "./installation";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";

export type Change = Infer<ReturnType<typeof changeValidator>>;

/**
 * {@link Answered}: the digest a record's device sent of each row it wrote, by its place, and the
 * id the device named each row its call's records inserted so far by.
 */
export class Digests {
  readonly #at = new Map<string, number>();
  readonly #prints = new Prints();
  readonly #sip: Sip;

  /**
   * `minted`, the call's own map, is read in place: copying it for each record is quadratic.
   * `seed` is the record's, which keys its prints.
   */
  constructor(
    rows: ArrayBuffer | undefined,
    private readonly minted: ReadonlyMap<string, string>,
    seed: string,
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
   * The print of row `rowId` as its device names it, `null` once deleted: by the id the
   * device minted where the call inserted it, and over each such id inside it as the device minted
   * it, `merged`'s fields left out.
   */
  digest(rowId: string, row: GenericDocument | null, merged: Iterable<string> = []): Uint8Array {
    const body = row === null || this.minted.size === 0 ? row : this.#local(row);
    return this.#prints.wrote(this.#sip, this.minted.get(rowId) ?? rowId, body, [...merged]);
  }

  /**
   * `value` with each string and field name that is the hosted id of a row the call inserted
   * spelled as the id its device minted, as the device's image holds it until its answer binds it.
   */
  #local(value: unknown): unknown {
    if (typeof value === "string") return this.minted.get(value) ?? value;
    if (Array.isArray(value)) {
      const items = value.map((item) => this.#local(item));
      return items.some((item, at) => item !== value[at]) ? items : value;
    }
    const fields = value instanceof ArrayBuffer ? undefined : record(value);
    if (fields === undefined) return value;
    let local: Record<string, unknown> | undefined;
    for (const name of Object.keys(fields)) {
      const field = fields[name];
      const named = this.minted.get(name) ?? name;
      const held = this.#local(field);
      if (local === undefined && named === name && held === field) continue;
      if (local === undefined) {
        local = {};
        for (const before of Object.keys(fields)) {
          if (before === name) break;
          Value.put(local, before, fields[before]);
        }
      }
      Value.put(local, named, held);
    }
    return local ?? value;
  }

  /**
   * Row `rowId` of `table` as the run left it, `null` once deleted: the device's own where its
   * digest names it, else whole, a row the run inserted without the creation time its device holds
   * it by.
   */
  change(
    { mergeFields }: Installation,
    table: string,
    rowId: string,
    row: GenericDocument | null,
    inserted: boolean,
  ): Change {
    const merged = mergeFields.get(table);
    const at = this.#at.get(Digests.#key(this.digest(rowId, row, merged?.keys()), 0));
    if (at === undefined) {
      if (row === null) return { table, rowId };
      if (!inserted) return { table, rowId, fields: row };
      const { _creationTime: _created, ...made } = row;
      return { table, rowId, fields: made };
    }
    const collaborative =
      row === null
        ? []
        : [...(merged?.keys() ?? [])].flatMap((field) =>
            row[field] === undefined ? [] : [[field, row[field]] as const],
          );
    return {
      at,
      ...(collaborative.length === 0 ? {} : { fields: Object.fromEntries(collaborative) }),
    };
  }
}
