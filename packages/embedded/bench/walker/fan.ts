/**
 * The quadratics audit's fifteenth and seventeenth items, held: the documents the fan reads to find
 * the holders a write's key reaches on one topic, and the documents placing a page's range costs,
 * over the in-memory deployment (`deployment.ts`). A topic's ranges are grouped by end key under a
 * balanced tree of those keys holding each subtree's least `lo` (`Holders`, `Ends`), so a stab
 * reads the nodes over the groups it hits and the holders of each range it finds, and a place one
 * path, whatever the pages and replicas holding the topic and however their ranges cross.
 */
import type { Id, MutationCtx } from "../../src/component/server";
import { Fan } from "../../src/component/fan";
import { Holders } from "../../src/component/holders";
import { Hasher } from "../../src/lib/digest";
import { Domain } from "../../src/lib/domain";
import { LIMITS } from "../../src/lib/limits";
import { IndexKey } from "../../src/server/key";
import { Deployment, type Spent } from "./deployment";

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
        for await (const range of new Holders(ctx).stab(topic, key))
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

  /**
   * The largest document placing `count` ranges from the topic's start writes, each ending at its
   * own key of 300 KiB, the keys alike but for their last bytes: past the bytes a node keeps of a
   * key. Every range is found by a stab below them all.
   */
  static async long(count: number): Promise<number> {
    const deployment = new Deployment();
    const topic = new Uint8Array(32).fill(7).buffer;
    let largest = 0;
    for (let at = 0; at < count; at++) {
      const hi = new Uint8Array(300 * 1024).fill(0x40);
      new DataView(hi.buffer).setUint32(hi.length - 4, at);
      const { spent } = await deployment.run("place", (ctx: MutationCtx) =>
        new Holders(ctx).place(
          `r${at}`,
          `pages|${at}` as Id<"pages">,
          { topic, table: "notes", lo: new ArrayBuffer(0), hi: hi.buffer },
          0,
        ),
      );
      largest = Math.max(largest, spent.largest);
    }
    const { result } = await deployment.run("stab", async (ctx: MutationCtx) => {
      let found = 0;
      for await (const _ of new Holders(ctx).stab(topic, FanCost.#key(1))) found += 1;
      return found;
    });
    if (result !== count) throw new Error(`a stab found ${result} of ${count} long ranges`);
    return largest;
  }

  /**
   * The fan of one write below `count` ranges from the topic's start, each ending at its own key,
   * job by job until it is done: each job's spend, every one within Convex's limits.
   */
  static async slices(count: number): Promise<Spent[]> {
    const deployment = new Deployment();
    const shape = { table: "notes", index: "by_x", fields: ["x"], length: 0 };
    const topic = new Hasher(Domain.INDEX_TOPIC)
      .fixed(IndexKey.join([IndexKey.encode([shape.table, shape.index])]))
      .finish()
      .slice().buffer;
    await deployment.run("shape", (ctx: MutationCtx) => ctx.db.insert("shapes", shape));
    for (let at = 0; at < count; at++)
      await deployment.run("place", (ctx: MutationCtx) =>
        new Holders(ctx).place(
          `r${at}`,
          `pages|${at}` as Id<"pages">,
          { topic, table: "notes", lo: new ArrayBuffer(0), hi: FanCost.#key(10 + at) },
          0,
        ),
      );
    const rows = [{ table: "notes", id: "notes|0", keys: [{ field: "x", key: FanCost.#key(5) }] }];
    const jobs: Spent[] = [];
    for (let cursor: Parameters<Fan["run"]>[1]; ;) {
      const { result, spent } = await deployment.run("fan", (ctx: MutationCtx) =>
        new Fan(ctx).run(rows, cursor),
      );
      if (spent.databaseQueries > LIMITS.indexRanges || spent.documentsRead > LIMITS.documentsRead)
        throw new Error(`a fan job read past Convex's limits`);
      jobs.push(spent);
      if (result === null) break;
      cursor = result;
    }
    const left = deployment.tables.counts();
    if ((left.ranges ?? 0) + (left.holders ?? 0) + (left.ends ?? 0) > 0)
      throw new Error(`a fan left ${JSON.stringify(left)}`);
    return jobs;
  }
}
