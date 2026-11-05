import type { GenericDataModel, GenericDatabaseReader } from "convex/server";

import { TableNumber } from "../lib/table";
import type { Behind } from "../../../../docs/spec/storage/ids.md";

const INTERNAL = new Uint8Array(16);
/** convex-backend `bootstrap_model/table.rs`: numbers a namespace gives its user tables, above the reserved. */
const RESERVED = 10_000;
const USER_TABLES = 10_000;

/**
 * A deployment table's number, which sizes every id it gives a row ({@link Behind}): the number
 * whose id `normalizeId` takes for the table, tried where Convex numbers user tables first and
 * below them after, for an older or imported table. It reads no document, so it answers the same
 * for an empty table and conflicts with no write.
 */
export class Numbers {
  static of(
    db: Pick<GenericDatabaseReader<GenericDataModel>, "normalizeId">,
    table: string,
  ): number | undefined {
    for (let at = 1; at <= RESERVED + USER_TABLES; at += 1) {
      const number = at <= USER_TABLES ? RESERVED + at : at - USER_TABLES;
      if (db.normalizeId(table, TableNumber.encode(number, INTERNAL)) !== null) return number;
    }
    return undefined;
  }
}
