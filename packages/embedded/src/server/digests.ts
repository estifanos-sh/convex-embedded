import type { GenericDocument } from "convex/server";
import type { Infer } from "convex/values";

import { Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import { fingerprint, hashDocument, hashValue } from "../lib/hash";
import type { changeValidator } from "../component/model";
import type { Installation } from "./installation";
import type { Answered } from "../../../../docs/spec/sync/push.yaml";

export type Change = Infer<ReturnType<typeof changeValidator>>;

/**
 * {@link Answered}: the digest a record's device sent of each row it wrote, by its place, and the
 * id the device named each row the run inserted by.
 */
export class Digests {
  readonly #at = new Map<string, number>();

  constructor(
    rows: ArrayBuffer | undefined,
    private readonly minted: ReadonlyMap<string, string>,
  ) {
    const bytes = new Uint8Array(rows ?? new ArrayBuffer(0));
    for (let at = 0; at * 8 < bytes.length; at += 1)
      this.#at.set(Hex.encode(bytes.subarray(at * 8, at * 8 + 8)), at);
  }

  /**
   * The plain hash and digest of row `rowId` of `table` as its device names it, `null` once
   * deleted: by the id the device minted where the record inserts it, `merged`'s fields left out.
   */
  digest(
    table: string,
    rowId: string,
    row: GenericDocument | null,
    merged: Iterable<string> = [],
  ): { plain: string; print: Uint8Array } {
    const plain = row === null ? hashValue(Domain.PLAIN, null) : hashDocument(row, merged);
    const named = this.minted.get(`${table}\u0000${rowId}`) ?? rowId;
    return { plain, print: fingerprint(table, named, plain, [], []) };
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
