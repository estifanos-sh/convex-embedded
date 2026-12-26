import type { Doc, QueryCtx } from "../server";
import { ORIGIN, type Past, logPast } from "./log";
import type { Control, Wedged } from "../../../../../docs/spec/fields/log.yaml";

export type Key = Past;

/** {@link Control} */
export class Controls {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Control} */
  static through(this: void, control: Doc<"rowControls">): Key {
    return control.through === undefined ? ORIGIN : logPast(control.through);
  }

  /** {@link Wedged} */
  static failure(
    this: void,
    control: Doc<"rowControls"> | null,
  ): { code: string; message: string; digest: string } | undefined {
    if (control?.link.kind !== "wedged") return undefined;
    const { code, message, digest } = control.link;
    return { code, message, digest };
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
