import { LIMITS } from "../../lib/limits";
import { DocumentSize } from "../../lib/size";
import type { Meter } from "../meter";
import type { QueryCtx } from "../server";
import type { Row } from "./fields";
import type { Named } from "./lineage";
import type { Marked } from "../../../../../docs/spec/sync/drift.yaml";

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
   * The rows `(after, through]`: the pages past `after` through the first reaching `through`, which
   * exists before the read, so a page appended meanwhile is never in the range.
   */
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
   * The entries past `after` as the feed answers them, whole pages so an answer ends at a batch's
   * last entry: the first page always, and each next one while the answer holds at most `limit`
   * entries and twice its page's bytes (its entries, and a Head's record form beside each) stay
   * within a function's answer, and the transaction can read a whole document more. `named` looks
   * up the pairs a page's rows introduce, inside the loop, so the meter sees what it reads and the
   * answer's bytes hold the pairs it carries.
   */
  async after(
    after: number,
    limit: number,
    meter: Meter,
    named: (rows: readonly Row[]) => Promise<Named[]>,
  ): Promise<{ rows: Row[]; named: Named[]; at?: ArrayBuffer; mark?: ArrayBuffer }> {
    const out: Row[] = [];
    const pairs = new Map<string, Named>();
    let bytes = 0;
    let at: ArrayBuffer | undefined;
    let mark: ArrayBuffer | undefined;
    for await (const page of this.#pages(after)) {
      if (out.length === 0)
        at = page.first <= after ? page.mark : page.first === after + 1 ? page.prev : undefined;
      const rows = page.rows.filter((row) => row.seq > after);
      const size = 2 * DocumentSize.measure(page, LIMITS.longestId);
      if (
        out.length > 0 &&
        (out.length + rows.length > limit || bytes + size > LIMITS.functionResultBytes)
      )
        break;
      out.push(...rows);
      mark = page.mark;
      const found = await named(rows);
      for (const pair of found) pairs.set(pair.lineage, pair);
      bytes += size + DocumentSize.value(found);
      if (await meter.spent()) break;
    }
    return {
      rows: out,
      named: [...pairs.values()],
      ...(at === undefined ? {} : { at }),
      ...(mark === undefined ? {} : { mark }),
    };
  }

  /**
   * What a log page of `field` holding no rows weighs as a document, with the root its last entry
   * carries.
   */
  static page(this: void, field: string): number {
    const mark = new ArrayBuffer(Log.MARK);
    return (
      DocumentSize.measure(
        { field, first: 0, last: 0, mark, prev: mark, rows: [] },
        LIMITS.longestId,
      ) + 32
    );
  }

  static readonly MARK = 16;

  /** {@link Marked} */
  static mark(this: void): ArrayBuffer {
    return crypto.getRandomValues(new Uint8Array(Log.MARK)).buffer;
  }

  /** What `row` adds to its log page's document. */
  static row(this: void, row: Row): number {
    return DocumentSize.value(row);
  }
}
