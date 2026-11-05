import type { GenericDataModel, GenericDatabaseReader } from "convex/server";

import { TableNumber } from "../lib/table";
import type { Behind } from "../../../../docs/spec/storage/ids.md";

/** convex-backend `bootstrap_model/table.rs`: numbers a namespace gives its user tables, above the reserved. */
const RESERVED = 10_000;
/** A table number is a u32 (convex-backend `crates/value/src/id_v6.rs`). */
const HIGHEST = 0xffff_ffff;

/**
 * A deployment table's number, which sizes every id it gives a row ({@link Behind}): the number
 * whose id `normalizeId` takes for the table, tried upward from where Convex numbers user tables
 * and, beside each, upward from 1 for an older table. It reads no document, so it answers the same
 * for an empty table and conflicts with no write.
 */
export class Numbers {
  static of(
    db: Pick<GenericDatabaseReader<GenericDataModel>, "normalizeId">,
    table: string,
  ): number | undefined {
    const internal = new Uint8Array(16);
    for (let at = 1; RESERVED + at <= HIGHEST; at += 1) {
      if (db.normalizeId(table, TableNumber.encode(RESERVED + at, internal)) !== null)
        return RESERVED + at;
      if (at <= RESERVED && db.normalizeId(table, TableNumber.encode(at, internal)) !== null)
        return at;
    }
    return undefined;
  }
}
