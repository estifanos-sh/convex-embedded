import type { Reads } from "../../../../docs/spec/fields/log.yaml";

export interface Row {
  readonly table: string;
  readonly rowId: string;
}

/** {@link Reads} */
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
