import { record as recordOf } from "../../lib/record";
import type { Dropped } from "./collect";

/**
 * The rows a run dropped as the bytes the component's `collect` takes: one value however many
 * rows, for Convex bounds an array at `arrayItems` elements and a run may drop as many rows as it
 * may write.
 */
export class Rows {
  static encode(this: void, rows: readonly Dropped[]): ArrayBuffer {
    return new TextEncoder().encode(JSON.stringify(rows)).buffer;
  }

  static decode(this: void, bytes: ArrayBuffer): Dropped[] | undefined {
    let parsed: unknown;
    try {
      parsed = JSON.parse(new TextDecoder().decode(bytes));
    } catch {
      return undefined;
    }
    if (!Array.isArray(parsed)) return undefined;
    const rows: Dropped[] = [];
    for (const item of parsed) {
      const row = recordOf(item);
      if (row === undefined) return undefined;
      const { table, rowId, fields } = row;
      if (
        typeof table !== "string" ||
        typeof rowId !== "string" ||
        !Array.isArray(fields) ||
        !fields.every((field): field is string => typeof field === "string")
      )
        return undefined;
      rows.push({ table, rowId, fields });
    }
    return rows;
  }
}
