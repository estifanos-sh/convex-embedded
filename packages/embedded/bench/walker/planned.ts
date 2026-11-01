/**
 * What one planned write of a field of another kind costs the deployment at its page's size
 * (C10): a page of `n` tree nodes, each a map holding a rich text, placed again by its hosted
 * writer's plan (`Plan.of`, `Hosted.place`) as a reset places a kept value, over the in-memory
 * deployment (`deployment.ts`). The plan's first write places the nodes and the first texts, its
 * second the last `TEXTS`, every text spread evenly over the page, so the second write reaches more
 * pages of a larger page. Counted for the second write are the digests it takes (`Hasher.finish`)
 * and the bytes V8 allocates while it runs, each per document it writes, the times it runs work on
 * the field (`Reach`), and the documents and bytes it reads. A write that runs its work again for
 * each page it reads takes more runs, and more digests a page written, the more pages it reads. A
 * write reads the path of its write (`docs/spec/storage/component/trees.md`, Cost): the pages it
 * rewrites and those above them, so what it reads a document it writes holds at `10n`, where a
 * read of a whole tree grows with the page.
 */
import { getHeapStatistics } from "node:v8";

import type { Value } from "convex/values";

import { Hasher } from "../../src/lib/digest";
import { Plan, type Planned } from "../../src/component/plan";
import { Hosted } from "../../src/component/sequenced/hosted";
import { Reach } from "../../src/component/sequenced/reach";
import { Writes } from "../../src/component/sequenced/writes";
import type { MutationCtx } from "../../src/component/server";
import type { Kind } from "../../src/sequence/schema";
import { Deployment, type Spent } from "./deployment";

/** What the second write spent. */
export interface Placed {
  /** Digests taken per document written. */
  readonly hashes: number;
  /** Bytes allocated per document written. */
  readonly bytes: number;
  /** Times it ran work on the field, a run cut by a page it read counted again. */
  readonly runs: number;
  readonly documents: number;
  readonly read: number;
  readonly written: number;
}

const KIND: Kind = {
  kind: "map",
  fields: [
    ["title", { kind: "rich" }],
    ["blocks", { kind: "tree", item: { kind: "map", fields: [["content", { kind: "rich" }]] } }],
  ],
};
const FIELD = "kinds|k1|page";
const PLACE = { table: "kinds", rowId: "k1", field: "page" };
/** The texts a plan's first write places beside the page's nodes: its record's other commands. */
const FIRST = 255;
const TEXTS = 25;
const VERBS = ["run", "trial", "read", "fit"] as const;

/** V8's bytes allocated since the process started. */
function allocated(): number {
  const stats: object = getHeapStatistics();
  if (!("total_allocated_bytes" in stats) || typeof stats.total_allocated_bytes !== "number")
    throw new Error("this Node counts no allocated bytes");
  return stats.total_allocated_bytes;
}

/** A tree of nodes that hold only their children. */
const BARE: Kind = {
  kind: "map",
  fields: [["blocks", { kind: "tree", item: { kind: "map", fields: [] } }]],
};
const FANOUT = 4;

/** The costliest write of a plan: the nodes it places, the digests it takes and its runs. */
export interface Largest {
  readonly nodes: number;
  readonly hashes: number;
  readonly runs: number;
}

const LIST: Kind = {
  kind: "map",
  fields: [
    ["items", { kind: "list", item: { kind: "map", fields: [["text", { kind: "text" }]] } }],
  ],
};

export class PlannedCost {
  /**
   * The writes of a plan of `n` items each holding a text of 6,000 characters (the first write
   * ends inside a text, the placement before it) that the deployment's log page refuses: a write
   * the plan packed to its measure of the log row places or is refused whole, and the next finds
   * its containers missing.
   */
  static async refused(this: void, n: number): Promise<number> {
    const deployment = new Deployment();
    const hosted = new Hosted(FIELD, LIST);
    await deployment.run("start", (ctx: MutationCtx) =>
      new Writes(ctx.db).start(FIELD, LIST, PLACE),
    );
    const items = Array.from({ length: n }, (_, at) => ({ text: "y".repeat(6_000) + at }));
    let refused = 0;
    for (const write of Plan.of({ items }, LIST, hosted.writer, 0)) {
      try {
        await deployment.run("place", async (ctx: MutationCtx) => {
          const doc = await ctx.db
            .query("heads")
            .withIndex("by_field", (q) => q.eq("field", FIELD))
            .unique();
          if (doc === null) throw new Error("no head");
          await hosted.place(ctx, doc, write.changes, write.clock, write.minted, undefined);
        });
      } catch {
        refused += 1;
        break;
      }
    }
    return refused;
  }

  static async place(this: void, n: number): Promise<Placed> {
    const deployment = new Deployment();
    const hosted = new Hosted(FIELD, KIND);
    await deployment.run("start", (ctx: MutationCtx) =>
      new Writes(ctx.db).start(FIELD, KIND, PLACE),
    );
    const writes = PlannedCost.#texts(n, hosted);
    const second = writes.pop();
    if (second === undefined) throw new Error("the plan writes nothing");
    const place = async (write: Planned): Promise<Spent> =>
      (
        await deployment.run("place", async (ctx: MutationCtx) => {
          const doc = await ctx.db
            .query("heads")
            .withIndex("by_field", (q) => q.eq("field", FIELD))
            .unique();
          if (doc === null) throw new Error("no head");
          await hosted.place(ctx, doc, write.changes, write.clock, write.minted, undefined);
        })
      ).spent;
    for (const write of writes) await place(write);
    const before = allocated();
    const { out: spent, hashes, runs } = await PlannedCost.#counted(() => place(second));
    const pages = Math.max(spent.documentsWritten, 1);
    return {
      hashes: Math.round(hashes / pages),
      bytes: Math.round((allocated() - before) / pages),
      runs,
      documents: spent.documentsRead,
      read: spent.bytesRead,
      written: spent.documentsWritten,
    };
  }

  /** The plan of `n` nodes whose last write places `TEXTS` texts alone (`Kept.ROOM`). */
  static #texts(this: void, n: number, hosted: Hosted): Planned[] {
    let first = FIRST;
    for (let tries = 0; tries < 4; tries += 1) {
      const stride = Math.floor(n / (first + TEXTS));
      const blocks = Array.from({ length: n }, (_, at) => ({
        type: `p${at}`,
        content: { text: at % stride === 0 && at / stride < first + TEXTS ? "b" : "", marks: [] },
        children: [],
      }));
      const writes = Plan.of({ blocks }, KIND, hosted.writer, 0);
      const last = writes.at(-1);
      if (last?.minted === TEXTS && last.edits === TEXTS) return writes;
      const nodes = writes.findLast((write) => write.minted > write.edits);
      first = (nodes?.edits ?? 1) - 1;
    }
    throw new Error(`no plan of ${n} nodes writes ${TEXTS} texts alone last`);
  }

  /**
   * The costliest write of the plan that places a tree of `n` nodes again, each node holding only
   * its children and every node four, so its records are its placements, bounded by
   * `recordCommands` and the log row (`Plan`), and its pages the field's directory and sibling
   * lists. Counted for each write are the digests it takes and the times it runs work on the field;
   * the write taking the most digests is the costliest. Its work a node it places holds at `10n`
   * when what a write does is what it places, and grows where a write's work grows with the field
   * it lands on.
   */
  static async largest(this: void, n: number): Promise<Largest> {
    const deployment = new Deployment();
    const hosted = new Hosted(FIELD, BARE);
    await deployment.run("start", (ctx: MutationCtx) =>
      new Writes(ctx.db).start(FIELD, BARE, PLACE),
    );
    const nodes = Array.from({ length: n }, () => ({ children: new Array<Value>() }));
    for (const [at, node] of nodes.entries())
      if (at > 0) nodes[Math.floor((at - 1) / FANOUT)]?.children.push(node);
    let out: Largest = { nodes: 0, hashes: 0, runs: 0 };
    for (const write of Plan.of({ blocks: nodes.slice(0, 1) }, BARE, hosted.writer, 0)) {
      const { hashes, runs } = await PlannedCost.#counted(
        async () =>
          await deployment.run("place", async (ctx: MutationCtx) => {
            const doc = await ctx.db
              .query("heads")
              .withIndex("by_field", (q) => q.eq("field", FIELD))
              .unique();
            if (doc === null) throw new Error("no head");
            await hosted.place(ctx, doc, write.changes, write.clock, write.minted, undefined);
          }),
      );
      if (hashes > out.hashes) out = { nodes: write.minted, hashes, runs };
    }
    return out;
  }

  /** What `work` spends in digests taken and runs of work on a field, and what it answers. */
  static async #counted<T>(
    this: void,
    work: () => Promise<T>,
  ): Promise<{ readonly out: T; readonly hashes: number; readonly runs: number }> {
    const finish = Hasher.prototype.finish;
    let hashes = 0;
    Hasher.prototype.finish = function (this: Hasher): Uint8Array {
      hashes += 1;
      return finish.call(this);
    };
    let runs = 0;
    const verbs = VERBS.map((verb) => [verb, Reach.prototype[verb]] as const);
    for (const [verb, held] of verbs)
      Object.defineProperty(Reach.prototype, verb, {
        configurable: true,
        writable: true,
        value(this: Reach, work: (field: never) => unknown, ...rest: never[]) {
          return Reflect.apply(held, this, [
            (field: never) => {
              runs += 1;
              return work(field);
            },
            ...rest,
          ]);
        },
      });
    try {
      const out = await work();
      return { out, hashes, runs };
    } finally {
      Hasher.prototype.finish = finish;
      for (const [verb, held] of verbs)
        Object.defineProperty(Reach.prototype, verb, {
          configurable: true,
          writable: true,
          value: held,
        });
    }
  }
}
