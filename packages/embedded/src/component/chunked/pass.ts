/**
 * The hosted table pass (build5.md §8): a hosted run schedules one wake a table it logged hosted
 * rows into; that job reads the table's fields with unfolded hosted rows, stale, one `first()` a
 * field by the skip scan of `by_hosted`, and wakes at most the Line's fields a job, then itself
 * for the rest.
 */
import type { Reads } from "./store";

export class Tabled {
  constructor(private readonly reads: Reads) {}

  async fields(table: string, after: string | undefined, limit: number): Promise<string[]> {
    const out: string[] = [];
    let at = after;
    while (out.length < limit) {
      const field = await this.reads.hostedField(table, at);
      if (field === undefined) break;
      out.push(field);
      at = field;
    }
    return out;
  }
}
