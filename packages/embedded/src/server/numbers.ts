import type { GenericDataModel, GenericDatabaseReader } from "convex/server";

import { TableNumber } from "../lib/table";

/**
 * A deployment table's number, which sizes every id it gives a row, read off the `_id` of its
 * first row: one document read, current whatever became of the table. An empty table has none.
 */
export class Numbers {
  static async of(
    db: Pick<GenericDatabaseReader<GenericDataModel>, "query">,
    table: string,
  ): Promise<number | undefined> {
    const row = await db.query(table).first();
    const id = row?._id;
    return typeof id === "string" ? TableNumber.decode(id) : undefined;
  }
}
