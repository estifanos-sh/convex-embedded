import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { getDocumentSize } from "convex/values";
import { expect, test } from "vitest";

import type { Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { branded } from "../testkit/id";
import { Structured, minted } from "../testkit/structured";

/**
 * The structured editor's edits on the deployment: a document of 100 and of 1,000 blocks, each a
 * row with its own text, ordered by a list of their ids on the document, takes the same hosted
 * type, move, split, merge and retitle near its middle. Typing reads and writes the same at both
 * sizes. An order edit, and any mutation that reads the document row, builds the order once for
 * its read and its write: it reads the arena's order pages, about 32 items a page, and maps the ids
 * a replica minted a range per minting replica, never a read per block.
 */

type Edit = (app: Structured, id: string, order: readonly string[]) => Promise<Cost>;

const middle = (order: readonly string[], at = 2) => order[Math.floor(order.length / at)];

const EDITS: Record<string, Edit> = {
  type: async (app, _, order) =>
    await app.measure("type", { block: middle(order), index: 3, text: "typed" }),
  move: async (app, id, order) =>
    await app.measure("move", { id, block: middle(order), after: middle(order, 4) }),
  split: async (app, id, order) => await app.measure("split", { id, block: middle(order), at: 3 }),
  merge: async (app, id, order) =>
    await app.measure("merge", {
      id,
      block: middle(order),
      next: order[Math.floor(order.length / 2) + 1],
    }),
  retitle: async (app, id) => await app.measure("retitle", { id, text: "title" }),
};

/** UTF-8 bytes of each order's ids, by document size: what an order edit's reads are judged by. */
const identities = new Map<number, number>();

/** The document row's own size: what any write of the row writes, its order's copy included. */
async function row(app: Structured, id: string): Promise<number> {
  return await app.convex.run(async (ctx) => {
    const held = await ctx.db.get(branded("documents", id));
    return held === null ? 0 : getDocumentSize(held);
  });
}

/** Each edit's cost on a document of `blocks` blocks, and the document row's size after it. */
async function costs(
  blocks: number,
  minted: boolean,
): Promise<Record<string, { cost: Cost; row: number }>> {
  const measured: Record<string, { cost: Cost; row: number }> = {};
  // Each edit stands on a document no earlier edit has left an unfolded tail on, so what it reads
  // is the order it edits and not the order work of another's.
  for (const [name, edit] of Object.entries(EDITS)) {
    const app = new Structured();
    const id = await app.document(blocks, minted);
    await app.settle();
    const order = await app.query<string[]>("order", { id });
    identities.set(
      blocks,
      order.reduce((total, block) => total + new TextEncoder().encode(block).length, 0),
    );
    expect(order.length).toBeGreaterThanOrEqual(blocks - 1);
    const cost = await edit(app, id, order).catch((error: unknown) => {
      throw new Error(`${name} at ${blocks} blocks: ${String(error)}`);
    });
    measured[name] = { cost, row: await row(app, id) };
  }
  return measured;
}

const MEASURES = [
  "queries",
  "documentsRead",
  "bytesRead",
  "documentsWritten",
  "bytesWritten",
] as const;

const measured = Promise.all(
  [false, true].map(async (minted) => [await costs(100, minted), await costs(1_000, minted)]),
);

test("typing into a block costs the same reads and writes at 100 and 1,000 blocks", async () => {
  for (const [small, large] of await measured) {
    const [at100, at1000] = [small?.["type"]?.cost, large?.["type"]?.cost];
    if (at100 === undefined || at1000 === undefined) throw new Error("type was not measured");
    for (const measure of MEASURES)
      expect(at1000[measure], `type ${measure}: 100=${at100[measure]}`).toBeLessThanOrEqual(
        2 * at100[measure] + 8,
      );
  }
}, 600_000);

/**
 * Order pages hold about 32 items: 900 more blocks are about 29 more pages to read, and the bytes
 * those 900 blocks add to an edit's reads stay within a few times the bytes of their own ids. A
 * page keeps an item's id, height and value with its actor named once a page, and a replica's
 * minted ids are mapped back to their rows beside it. A write diffs, authors, applies and
 * renders the copy its row keeps in one component call, which reads each page once, so the order
 * is built once for the write (measured: 3.9x the ids). Writing that copy patches the row, which
 * reads it again (about 1x), and the handler's read of a copy naming minted ids maps each back to
 * its row (about 2.3x), so a minted document reads about 7.3x.
 */
const PAGES = Math.ceil(900 / 32);
const IDS = { hosted: 4, minted: 7.5 };

test("an order edit or a retitle reads the order a page at a time, never a read per block", async () => {
  const all = await measured;
  console.log(JSON.stringify(all));
  for (const [minted, [small, large]] of [false, true].map(
    (minted, at) => [minted, all[at] ?? []] as const,
  )) {
    for (const name of ["move", "split", "merge", "retitle"]) {
      const [before, after] = [small?.[name], large?.[name]];
      if (before === undefined || after === undefined) throw new Error(`${name} was not measured`);
      const [at100, at1000] = [before.cost, after.cost];
      const label = `${name}${minted ? " (minted ids)" : ""}`;
      expect(
        at1000.queries - at100.queries,
        `${label} queries 100=${at100.queries}`,
      ).toBeLessThanOrEqual(6 * PAGES);
      expect(at1000.documentsRead - at100.documentsRead, `${label} documents`).toBeLessThanOrEqual(
        6 * PAGES,
      );
      expect(at1000.documentsWritten, `${label} documentsWritten`).toBeLessThanOrEqual(
        2 * at100.documentsWritten + 8,
      );
      // A row keeps its fields' rendered values, so an edit reads and writes the document row
      // whole, its order's copy included, as Convex does any row: only what grows past it is gated.
      expect(
        after.cost.bytesWritten - after.row,
        `${label} bytesWritten past the row ${after.row}`,
      ).toBeLessThanOrEqual(2 * (before.cost.bytesWritten - before.row) + 8);
      const ids = (identities.get(1_000) ?? 0) - (identities.get(100) ?? 0);
      expect(
        after.cost.bytesRead - after.row - (before.cost.bytesRead - before.row),
        `${label} bytes read past the row 100=${at100.bytesRead} 1000=${at1000.bytesRead}, ids ${ids}`,
      ).toBeLessThanOrEqual((minted ? IDS.minted : IDS.hosted) * ids);
    }
  }
}, 600_000);

/** Convex refuses a function past 4,096 queries: a document's size must never reach it. */
const QUERIES = 4_096;

test("a 3,000-block document's order edits and retitle each run inside one function", async () => {
  for (const minted of [false, true]) {
    const app = new Structured();
    const id = await app.document(3_000, minted);
    for (const [name, edit] of Object.entries(EDITS)) {
      await app.settle();
      const order = await app.query<string[]>("order", { id });
      const cost = await edit(app, id, order);
      expect(cost.queries, `${name}${minted ? " (minted ids)" : ""}`).toBeLessThan(QUERIES / 8);
    }
  }
}, 1_200_000);

/**
 * A read of an order maps every id a replica minted back to its hosted row, whatever ids name the
 * rows: drawn blocks are hosted, minted by one of up to three replicas with drawn gaps between
 * their counters (some ranges read whole, some too sparse and read one by one). Every block reads
 * back as the row it is.
 */
test("an order read maps every minted id to its row, ranged or one by one", async () => {
  await hegel.testAsync(async (tc) => {
    const app = new Structured();
    const id = await app.mutation<string>("create", {});
    const count = tc.draw(gs.integers({ minValue: 1, maxValue: 40 }));
    const blocks = await app.mutation<string[]>("insert", { id, count });
    const counters = [0, 0, 0];
    const named = blocks.map((block) => {
      const replica = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      if (replica === 3) return { block, lineage: block };
      counters[replica] = (counters[replica] ?? 0) + tc.draw(gs.sampledFrom([1, 2, 400]));
      return { block, lineage: minted(String(replica).repeat(16), counters[replica] ?? 0) };
    });
    const adopted = named.filter(({ block, lineage }) => block !== lineage);
    if (adopted.length > 0)
      await app.mutation("adopt", {
        blocks: adopted.map(({ block }) => block),
        lineages: adopted.map(({ lineage }) => lineage),
      });
    await app.mutation("append", { id, blocks });
    expect(await app.query<string[]>("order", { id })).toEqual(blocks);
  }, settings(12));
}, 600_000);

/**
 * A hosted write of a document renders the copy its row keeps in the same call that authors its
 * group: after drawn moves, splits and merges of drawn blocks, the copy is what the field renders.
 */
test("a hosted document write keeps the copy its row holds what the field renders", async () => {
  await hegel.testAsync(async (tc) => {
    const app = new Structured();
    const id = await app.document(tc.draw(gs.integers({ minValue: 2, maxValue: 24 })), false);
    for (let step = 0; step < tc.draw(gs.integers({ minValue: 1, maxValue: 6 })); step += 1) {
      const order = await app.query<string[]>("order", { id });
      const at = (index: number) => order[index % order.length];
      const block = at(tc.draw(gs.integers({ minValue: 0, maxValue: order.length - 1 })));
      const other = at(tc.draw(gs.integers({ minValue: 0, maxValue: order.length - 1 })));
      const edit = tc.draw(gs.sampledFrom(["move", "split", "merge"] as const));
      if (edit === "move" && block !== other)
        await app.mutation("move", { id, block, after: other });
      if (edit === "split") await app.mutation("split", { id, block, at: 1 });
      if (edit === "merge" && block !== other && order.length > 1)
        await app.mutation("merge", { id, block, next: other });
      const { kept, rendered } = await app.query<{ kept: unknown; rendered: unknown }>("copies", {
        id,
      });
      expect(kept).toEqual(rendered);
    }
  }, settings(8));
}, 1_200_000);
