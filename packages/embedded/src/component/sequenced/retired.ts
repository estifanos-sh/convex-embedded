import { Writer } from "../../sequence/id";
import type { MutationCtx, QueryCtx } from "../server";
import type { Retired as RetiredLaw } from "../../../../../docs/spec/fields/pins.yaml";

/** The writers of the replicas cleared stores left, each marked for good ({@link RetiredLaw}). */
export class Retired {
  constructor(private readonly db: QueryCtx["db"]) {}

  static writer(this: void, replicaId: string): string {
    return Writer.replica(replicaId).hex;
  }

  async has(writer: string): Promise<boolean> {
    const mark = await this.db
      .query("retired")
      .withIndex("by_writer", (q) => q.eq("writer", writer))
      .unique();
    return mark !== null;
  }

  static async write(this: void, db: MutationCtx["db"], writer: string): Promise<void> {
    if (!(await new Retired(db).has(writer))) await db.insert("retired", { writer });
  }
}
