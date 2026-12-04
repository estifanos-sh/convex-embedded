import type { Doc, QueryCtx } from "../server";
import { ORIGIN, Log, type Past } from "./log";
import type { Control } from "../../../../../docs/spec/fields/log.yaml";

/** A cut of a row's log fields: every row at or below `(ts, seq)` in the row's log. */
export type Key = Past;

/** {@link Control}: an application row's control document and the field-log fields it settles. */
export class Controls {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Control}: the key the row's last fold folded every field through. */
  static through(this: void, control: Doc<"rowControls">): Key {
    return control.through === undefined ? ORIGIN : Log.past(control.through);
  }

  async row(table: string, rowId: string): Promise<Doc<"rowControls"> | null> {
    return await this.db
      .query("rowControls")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId))
      .first();
  }

  async field(field: string): Promise<Doc<"fieldControl"> | null> {
    return await this.db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }
}
