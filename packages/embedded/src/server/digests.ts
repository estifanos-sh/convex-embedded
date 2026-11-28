import type { GenericDocument } from "convex/server";
import type { Infer } from "convex/values";

import { Value } from "../client/value";
import { Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { fingerprint, hashDocument, hashValue } from "../lib/hash";
import { record } from "../lib/record";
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
  /** The id the device minted for each row the call's records inserted so far, by its hosted id. */
  readonly #named = new Map<string, string>();

  constructor(
    rows: ArrayBuffer | undefined,
    private readonly minted: ReadonlyMap<string, string>,
  ) {
    const bytes = new Uint8Array(rows ?? new ArrayBuffer(0));
    for (let at = 0; at * 8 < bytes.length; at += 1)
      this.#at.set(Hex.encode(bytes.subarray(at * 8, at * 8 + 8)), at);
    for (const [key, local] of minted) this.#named.set(key.slice(key.indexOf("\u0000") + 1), local);
  }

  /**
   * The plain hash and digest of row `rowId` of `table` as its device names it, `null` once
   * deleted: by the id the device minted where the call inserted it, and over each such id inside
   * it as the device minted it, `merged`'s fields left out.
   */
  digest(
    table: string,
    rowId: string,
    row: GenericDocument | null,
    merged: Iterable<string> = [],
  ): { plain: string; print: Uint8Array } {
    const plain =
      row === null
        ? hashValue(Domain.PLAIN, null)
        : hashDocument(this.#named.size === 0 ? row : this.#local(row), merged);
    const named = this.minted.get(`${table}\u0000${rowId}`) ?? rowId;
    return { plain, print: fingerprint(table, named, plain, [], []) };
  }

  /**
   * `value` with each string and field name that is the hosted id of a row the call inserted
   * spelled as the id its device minted, as the device's image holds it until its answer binds it.
   */
  #local(value: unknown): unknown {
    if (typeof value === "string") return this.#named.get(value) ?? value;
    if (Array.isArray(value)) return value.map((item) => this.#local(item));
    const fields = value instanceof ArrayBuffer ? undefined : record(value);
    if (fields === undefined) return value;
    const local: Record<string, unknown> = {};
    for (const [name, field] of Object.entries(fields))
      Value.put(local, this.#named.get(name) ?? name, this.#local(field));
    return local;
  }

  /**
   * Row `rowId` of `table` as the run left it, `null` once deleted: the device's own where its
   * digest names it, else whole.
   */
  change(
    { mergeFields }: Installation,
    table: string,
    rowId: string,
    row: GenericDocument | null,
    inserted: boolean,
  ): Change {
    const merged = mergeFields.get(table);
    const at = this.#at.get(Hex.encode(this.digest(table, rowId, row, merged?.keys()).print));
    if (at === undefined) return row === null ? { table, rowId } : { table, rowId, fields: row };
    const collaborative =
      row === null
        ? []
        : [...(merged?.keys() ?? [])].flatMap((field) =>
            row[field] === undefined ? [] : [[field, row[field]] as const],
          );
    return {
      at,
      ...(inserted && typeof row?._creationTime === "number"
        ? { creationTime: row._creationTime }
        : {}),
      ...(collaborative.length === 0 ? {} : { fields: Object.fromEntries(collaborative) }),
    };
  }
}
