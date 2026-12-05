import type { Doc, QueryCtx } from "../server";
import { ORIGIN, Log, type Past } from "./log";
import type { Control, Reads, Shown, Started } from "../../../../../docs/spec/fields/log.yaml";

/** A cut of a row's log fields: every row at or below `(ts, seq)` in the row's log. */
export type Key = Past;

/** {@link Started}, {@link Reads}: of an application row, the fields a write started, and for each
 * field and writer the least counter of a row past the row's fold that is not flagged shown. */
export interface Begun {
  readonly fields: ReadonlySet<string>;
  readonly unshown: ReadonlyMap<string, number>;
}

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

  /** {@link Started}, {@link Reads}: for each owner, its row's {@link Started} fields, read in one
   * range for every owner of the row, and the rows past the row's fold, in one more. */
  async started(
    owners: readonly ({ table: string; rowId: string } | undefined)[],
  ): Promise<(Begun | undefined)[]> {
    const rows = new Map<string, Promise<Begun>>();
    return await Promise.all(
      owners.map(async (owner) => {
        if (owner === undefined) return undefined;
        const { table, rowId } = owner;
        const at = `${table}\u0000${rowId}`;
        const held = rows.get(at) ?? this.#begun(table, rowId);
        rows.set(at, held);
        return await held;
      }),
    );
  }

  /** {@link Reads}, {@link Shown}: whether the field shows every row of `writer` below `counter`:
   * one started whose rows of the writer past the row's fold are all flagged or above it. */
  static shows(
    this: void,
    { fields, unshown }: Begun,
    field: string,
    writer: string,
    counter: number,
  ): boolean {
    return fields.has(field) && (unshown.get(`${field}\u0000${writer}`) ?? counter) >= counter;
  }

  async #begun(table: string, rowId: string): Promise<Begun> {
    const [controls, control] = await Promise.all([
      this.db
        .query("fieldControl")
        .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId))
        .collect(),
      this.row(table, rowId),
    ]);
    const unshown = new Map<string, number>();
    if (control === null) return { fields: new Set(), unshown };
    const through = Controls.through(control);
    const past = await this.db
      .query("fieldLog")
      .withIndex("by_row", (q) => q.eq("table", table).eq("rowId", rowId).gte("ts", through.ts))
      .collect();
    for (const { field, writer, counter, rendered, ts, seq } of past) {
      if (rendered === true || (ts === through.ts && seq <= through.seq)) continue;
      const at = `${field}\u0000${writer}`;
      unshown.set(at, Math.min(unshown.get(at) ?? counter, counter));
    }
    return { fields: new Set(controls.map(({ field }) => field)), unshown };
  }

  async field(field: string): Promise<Doc<"fieldControl"> | null> {
    return await this.db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }
}
