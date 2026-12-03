import { Pass } from "../pass";
import { Collect } from "./collect";
import type { MutationCtx } from "../server";
import type { Fence } from "../../../../../docs/spec/fields/log.yaml";

/** {@link Fence}: the rows one call of the log fences, each once however many of its records wrote it. */
export class Fences {
  readonly #rows = new Map<string, { table: string; rowId: string }>();

  constructor(private readonly ctx: MutationCtx) {}

  /**
   * {@link Fence}: `at` is the transaction's commit timestamp, which convex-backend's
   * `Committer::validate_commit` (`crates/database/src/committer.rs`, main 9516ae40) resolves in
   * every write before it computes the index writes and the pending writes a later commit's reads
   * are checked against, so the fence's `by_row` key is its commit timestamp wherever a conflict
   * is judged.
   */
  async bump(rows: readonly { table: string; rowId: string }[]): Promise<void> {
    for (const { table, rowId } of rows) {
      const key = `${table}\u0000${rowId}`;
      if (this.#rows.has(key)) continue;
      this.#rows.set(key, { table, rowId });
      await this.ctx.db.insert("fieldFences", { table, rowId, at: this.ctx.db.vars.commitTs });
    }
  }

  /** {@link Fence}: the passes that delete the fences the call's own superseded. */
  async close(): Promise<void> {
    await new Collect(this.ctx).fenced(new Pass(this.ctx), [...this.#rows.values()]);
  }
}
