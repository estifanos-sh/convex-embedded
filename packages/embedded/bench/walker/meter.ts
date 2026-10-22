/**
 * The meter's room, held: the transactions `rows.touch` takes to delete `count` small holders,
 * over the in-memory deployment (`deployment.ts`). A holder is a couple of hundred bytes, so a
 * slice ends at a Convex limit on documents, index ranges or bytes, not at the size of the
 * largest document a table could hold.
 */
import type { Id, MutationCtx } from "../../src/component/server";
import { Ends } from "../../src/component/ends";
import { Fan } from "../../src/component/fan";
import { Deployment } from "./deployment";

export class MeterCost {
  /** The transactions that delete `count` holders of one table, one slice a transaction. */
  static async touch(count: number): Promise<number> {
    const deployment = new Deployment();
    const topic = new Uint8Array(32).fill(7).buffer;
    const bound = new Uint8Array(4).buffer;
    await deployment.run("fill", async (ctx: MutationCtx) => {
      const range = await new Ends(ctx).lower({ topic, lo: bound, hi: bound }, null);
      for (let at = 0; at < count; at++)
        await ctx.db.insert("holders", {
          topic,
          table: "notes",
          replicaId: "0".repeat(32),
          lo: bound,
          hi: bound,
          range,
          pageId: `pages|${at}` as Id<"pages">,
          generation: 0,
          digest: "0".repeat(64),
        });
    });
    let transactions = 0;
    for (;;) {
      transactions += 1;
      const { result } = await deployment.run("touch", (ctx: MutationCtx) =>
        new Fan(ctx).touch("notes"),
      );
      if (!result) return transactions;
    }
  }
}
