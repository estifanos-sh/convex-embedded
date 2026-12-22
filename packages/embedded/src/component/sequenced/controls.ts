import { Rows } from "../../lib/rows";
import type { Doc, QueryCtx } from "../server";
import { ORIGIN, type Past, logAfter, logPast, pastOrder } from "./log";
import type { Control, Shown, Started, Wedged } from "../../../../../docs/spec/fields/log.yaml";

export type Key = Past;

/** {@link Started} {@link Control} */
export interface Begun {
  readonly fields: ReadonlySet<string>;
  readonly through: Key;
  readonly past: boolean;
}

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

  /** {@link Wedged}, {@link Control} */
  static narrowed(this: void, control: Doc<"rowControls"> | null): boolean {
    return (
      control?.link.kind === "wedged" ||
      (control?.link.kind === "linked" && control.link.narrowed !== undefined)
    );
  }

  async row(table: string, rowId: string): Promise<Doc<"rowControls"> | null> {
    return await this.db
      .query("rowControls")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId))
      .first();
  }

  /** {@link Started} */
  async started(
    owners: readonly ({ table: string; rowId: string } | undefined)[],
  ): Promise<(Begun | undefined)[]> {
    const rows = new Rows<Promise<Begun>>();
    return await Promise.all(
      owners.map(async (owner) => {
        if (owner === undefined) return undefined;
        const { table, rowId } = owner;
        const held = rows.get(table, rowId) ?? this.#begun(table, rowId);
        rows.set(table, rowId, held);
        return await held;
      }),
    );
  }

  /** {@link Shown} */
  async shows(
    { fields, through, past }: Begun,
    field: string,
    writer: string,
    counter: number,
  ): Promise<boolean> {
    if (!fields.has(field)) return false;
    if (!past) return true;
    const last = await this.db
      .query("fieldLog")
      .withIndex("by_dot", (q) => q.eq("field", field).eq("writer", writer).lt("counter", counter))
      .order("desc")
      .first();
    return last === null || last.verdict === "rendered" || pastOrder(logPast(last), through) <= 0;
  }

  async #begun(table: string, rowId: string): Promise<Begun> {
    const [controls, control] = await Promise.all([
      this.db
        .query("fieldControl")
        .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId))
        .collect(),
      this.row(table, rowId),
    ]);
    const through = control === null ? ORIGIN : Controls.through(control);
    return {
      fields: new Set(controls.map(({ field }) => field)),
      through,
      past: control !== null && (await logAfter(this.db, table, rowId, through)) !== null,
    };
  }

  async field(field: string): Promise<Doc<"fieldControl"> | null> {
    return await this.db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }
}
