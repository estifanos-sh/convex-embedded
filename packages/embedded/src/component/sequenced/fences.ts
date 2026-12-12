import { Pass } from "../pass";
import { Collect } from "./collect";
import type { MutationCtx } from "../server";
import type { Fence } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Fence} */
export class Fences {
  readonly #rows = new Map<string, { table: string; rowId: string }>();

  constructor(private readonly ctx: MutationCtx) {}

  /** {@link Fence} */
  async bump(rows: readonly { table: string; rowId: string }[]): Promise<void> {
    for (const { table, rowId } of rows) {
      const key = `${table}\u0000${rowId}`;
      if (this.#rows.has(key)) continue;
      this.#rows.set(key, { table, rowId });
      await this.ctx.db.insert("fieldFences", { table, rowId, at: this.ctx.db.vars.commitTs });
    }
  }

  /** {@link Fence} */
  async unfenced(
    rows: readonly { table: string; rowId: string }[],
  ): Promise<{ table: string; rowId: string }[]> {
    const out: { table: string; rowId: string }[] = [];
    for (const row of rows) {
      const newest = await this.ctx.db
        .query("fieldFences")
        .withIndex("by_row", (q) => q.eq("table", row.table).eq("rowId", row.rowId))
        .order("desc")
        .first();
      if (newest === null || typeof newest.at === "bigint") out.push(row);
    }
    return out;
  }

  /** {@link Fence} */
  async close(): Promise<void> {
    await new Collect(this.ctx).fenced(new Pass(this.ctx), [...this.#rows.values()]);
  }
}
