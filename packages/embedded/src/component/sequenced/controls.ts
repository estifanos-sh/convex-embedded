import type { Doc, QueryCtx } from "../server";
import { ORIGIN, Log, type Past } from "./log";
import type {
  Control,
  Reads,
  Shown,
  Started,
  Wedged,
} from "../../../../../docs/spec/fields/log.yaml";

/** A cut of a row's log fields: every row at or below `(ts, seq)` in the row's log. */
export type Key = Past;

/** {@link Started}, {@link Control}: of an application row, the fields a write started, the key its
 * last fold folded every field through, and whether its log holds a row past that key. */
export interface Begun {
  readonly fields: ReadonlySet<string>;
  readonly through: Key;
  readonly past: boolean;
}

/** {@link Control}: an application row's control document and the field-log fields it settles. */
export class Controls {
  constructor(private readonly db: QueryCtx["db"]) {}

  /** {@link Control}: the key the row's last fold folded every field through. */
  static through(this: void, control: Doc<"rowControls">): Key {
    return control.through === undefined ? ORIGIN : Log.past(control.through);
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

  /** {@link Started}, {@link Reads}: for each owner, its row's {@link Begun}, read once a row: one
   * range for the started fields, its control, and the first log row past the fold's key. */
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

  /** {@link Reads}, {@link Shown}: whether a started field shows every row of `writer` below
   * `counter`, decided by the last of them, which shows those before it by prefix: none, one
   * flagged, or one the row's last fold folded. Read only where the row's log holds a row past the
   * fold: one row, by `by_dot` below `counter`. */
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
    return last === null || last.verdict === "rendered" || Log.order(Log.past(last), through) <= 0;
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
      past: control !== null && (await Log.after(this.db, table, rowId, through)) !== null,
    };
  }

  async field(field: string): Promise<Doc<"fieldControl"> | null> {
    return await this.db
      .query("fieldControl")
      .withIndex("by_field", (q) => q.eq("field", field))
      .first();
  }
}
