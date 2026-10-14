import type { Logged } from "../../sequence/text/push";
import type { Meter } from "../meter";
import type { QueryCtx } from "../server";
import { Fields, type Row } from "./fields";

/** The log's pages: each holds one sequencer batch's entries, in seq order. */
export class Log {
  constructor(
    private readonly db: QueryCtx["db"],
    private readonly field: string,
  ) {}

  /** The pages past seq `after`, oldest first. */
  #pages(after: number) {
    return this.db
      .query("logPages")
      .withIndex("by_field_and_last", (q) => q.eq("field", this.field).gt("last", after));
  }

  /**
   * The entries `(after, through]`: the pages past `after` through the first reaching `through`,
   * which exists before the read, so a page appended meanwhile is never in the range.
   */
  async range(after: number, through: number): Promise<Logged[]> {
    return (await this.rows(after, through)).map(Fields.logged);
  }

  /** The rows `(after, through]`, as `range` reads them, as the log page holds them. */
  async rows(after: number, through: number): Promise<Row[]> {
    const out: Row[] = [];
    if (through <= after) return out;
    for await (const page of this.#pages(after)) {
      for (const row of page.rows) if (row.seq > after && row.seq <= through) out.push(row);
      if (page.last >= through) break;
    }
    return out;
  }

  /** The rows at `seqs` (ascending), each read with the page that holds it, a page once. */
  async at(seqs: readonly number[]): Promise<Row[]> {
    const out: Row[] = [];
    let page: { last: number; rows: Row[] } | null = null;
    for (const seq of seqs) {
      if (page === null || page.last < seq)
        page = await this.db
          .query("logPages")
          .withIndex("by_field_and_last", (q) => q.eq("field", this.field).gte("last", seq))
          .first();
      const row = page?.rows.find((held) => held.seq === seq);
      if (row !== undefined) out.push(row);
    }
    return out;
  }

  /**
   * The entries past `after`, at most `limit`, as the feed answers them: a page at least, and no
   * page once the transaction cannot read a whole document more.
   */
  async after(after: number, limit: number, meter: Meter): Promise<Row[]> {
    const out: Row[] = [];
    for await (const page of this.#pages(after)) {
      for (const row of page.rows) if (row.seq > after && out.length < limit) out.push(row);
      if (out.length >= limit || (await meter.spent())) break;
    }
    return out;
  }
}
