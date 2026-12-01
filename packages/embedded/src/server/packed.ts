import type { Reads } from "../../../../docs/spec/fields/log.yaml";

/** A row of a table, by its id. */
export interface Row {
  readonly table: string;
  readonly rowId: string;
}

/**
 * {@link Reads}: a list of rows as one string, each run of rows of one table its name and then
 * each row's id, joined by `,`, the runs joined by `;`. Convex bounds an array at 8,192 items and
 * a string only by the call's bytes, so a list this way bounds no count of rows; neither separator
 * is in a table's name, a hosted id or a minted one, and neither needs escaping in JSON. A string
 * that names a table with no row, or a row with no id, decodes to none: a device's is its refused
 * argument, the deployment's own a broken invariant.
 */
export class Packed {
  static encode(this: void, rows: Iterable<Row>): string {
    let text = "";
    let table: string | undefined;
    for (const row of rows) {
      if (row.table !== table) {
        text += table === undefined ? row.table : `;${row.table}`;
        table = row.table;
      }
      text += `,${row.rowId}`;
    }
    return text;
  }

  static decode(this: void, text: string): Row[] | undefined {
    const rows: Row[] = [];
    if (text.length === 0) return rows;
    for (const run of text.split(";")) {
      const [table, ...ids] = run.split(",");
      if (table === undefined || table.length === 0 || ids.length === 0 || ids.includes(""))
        return undefined;
      for (const rowId of ids) rows.push({ table, rowId });
    }
    return rows;
  }
}
