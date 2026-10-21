/**
 * The quadratics audit's fifteenth and seventeenth items, held: the documents the fan reads to find
 * the holders a write's key reaches on one topic, and the documents placing a page's range costs,
 * over the in-memory deployment (`deployment.ts`). A topic's ranges are grouped by end key under a
 * balanced tree of those keys holding each subtree's least `lo` (`Holders`, `Ends`), so a stab
 * reads the nodes over the groups it hits and the holders of each range it finds, and a place one
 * path, whatever the pages and replicas holding the topic and however their ranges cross.
 */
import type { Id, MutationCtx } from "../../src/component/server";
import { Holders } from "../../src/component/holders";
import { Deployment } from "./deployment";

/** How the holders on the topic lie. */
type Shape =
  /** `count` replicas, each holding one page the written keys miss. */
  | "replicas"
  /** One replica holding `count` pages, each crossing the next. */
  | "tilings"
  /** `count` replicas, each holding a page from the topic's start to its own end key. */
  | "crossing";

export class FanCost {
  static #key(value: number): ArrayBuffer {
    const out = new Uint8Array(4);
    new DataView(out.buffer).setUint32(0, value);
    return out.buffer;
  }

  /** Places `count` ranges of `shape` on one topic: the documents a place reads and writes. */
  static async #fill(deployment: Deployment, shape: Shape, count: number): Promise<number> {
    const topic = new Uint8Array(32).fill(7).buffer;
    let spent = 0;
    for (let at = 0; at < count; at++) {
      const lo = shape === "crossing" ? new ArrayBuffer(0) : FanCost.#key(at * 10);
      const hi = at * 10 + (shape === "tilings" ? 15 : 5);
      const placed = await deployment.run("place", (ctx: MutationCtx) =>
        new Holders(ctx).place(
          shape === "tilings" ? "r0" : `r${at}`,
          `pages|${at}` as Id<"pages">,
          { topic, table: "notes", lo, hi: FanCost.#key(hi) },
          0,
        ),
      );
      spent += placed.spent.documentsRead + placed.spent.documentsWritten;
    }
    return spent / count;
  }

  /** The documents one write's stab and the holders of each range it finds read, on average. */
  static async run(shape: Shape, count: number): Promise<number> {
    const deployment = new Deployment();
    const topic = new Uint8Array(32).fill(7).buffer;
    await FanCost.#fill(deployment, shape, count);
    const writes = 50;
    let read = 0;
    for (let write = 0; write < writes; write++) {
      const at = shape === "crossing" ? count + write : Math.floor((write * count) / writes);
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

  /** The documents placing one of `count` crossing ranges reads and writes, on average. */
  static async place(count: number): Promise<number> {
    return await FanCost.#fill(new Deployment(), "crossing", count);
  }
}
