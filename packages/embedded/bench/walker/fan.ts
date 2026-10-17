/**
 * The quadratics audit's fifteenth and seventeenth items, held: the documents the fan reads to find
 * the holders a write's key reaches on one topic, over the in-memory deployment (`deployment.ts`).
 * A topic's ranges are filed in layers of disjoint ranges (`Holders`), so a stab reads one range a
 * layer and the holders of each it finds, whatever the pages and replicas holding the topic.
 */
import type { Id, MutationCtx } from "../../src/component/server";
import { Holders } from "../../src/component/holders";
import { Deployment } from "./deployment";

/** How the holders on the topic lie. */
type Shape =
  /** `count` replicas, each holding one page the written keys miss. */
  | "replicas"
  /** One replica holding `count` pages, each crossing the next. */
  | "tilings";

export class FanCost {
  static #key(value: number): ArrayBuffer {
    const out = new Uint8Array(4);
    new DataView(out.buffer).setUint32(0, value);
    return out.buffer;
  }

  /** The documents one write's stab and the holders of each range it finds read, on average. */
  static async run(shape: Shape, count: number): Promise<number> {
    const deployment = new Deployment();
    const topic = new Uint8Array(32).fill(7).buffer;
    for (let at = 0; at < count; at++) {
      const lo = at * 10;
      const hi = shape === "replicas" ? lo + 5 : lo + 15;
      await deployment.run("place", (ctx: MutationCtx) =>
        new Holders(ctx).place(
          shape === "replicas" ? `r${at}` : "r0",
          `pages|${at}` as Id<"pages">,
          { topic, table: "notes", lo: FanCost.#key(lo), hi: FanCost.#key(hi) },
          0,
        ),
      );
    }
    const writes = 50;
    let read = 0;
    for (let write = 0; write < writes; write++) {
      const at = Math.floor((write * count) / writes);
      const key = FanCost.#key(at * 10 + 7);
      const { spent } = await deployment.run("stab", async (ctx: MutationCtx) => {
        for (const range of await new Holders(ctx).stab(topic, key))
          await ctx.db
            .query("holders")
            .withIndex("by_range", (q) => q.eq("range", range._id))
            .collect();
      });
      read += spent.documentsRead;
    }
    return read / writes;
  }
}
