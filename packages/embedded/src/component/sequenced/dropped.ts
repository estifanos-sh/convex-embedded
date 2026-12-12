import { record as recordOf } from "../../lib/record";
import type { Dropped } from "./collect";
import type { Collected } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Collected} */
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
