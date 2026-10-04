import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import type { Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Structured, minted } from "../testkit/structured";

/**
 * The structured editor's edits on the deployment: a document of 100 and of 1,000 blocks, each a
 * row with its own text, ordered by a list of their ids on the document, takes the same hosted
 * type, move, split, merge and retitle near its middle. Typing reads and writes the same at both
 * sizes. An order edit, and any mutation that reads the document row, builds the order: it reads
 * the arena's order pages, about 32 items a page, and maps the ids a replica minted a range per
 * minting replica, never a read per block.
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

async function costs(blocks: number, minted: boolean): Promise<Record<string, Cost>> {
  const app = new Structured();
  const id = await app.document(blocks, minted);
  const measured: Record<string, Cost> = {};
  for (const [name, edit] of Object.entries(EDITS)) {
    await app.settle();
    const order = await app.query<string[]>("order", { id });
    expect(order.length).toBeGreaterThanOrEqual(blocks - 1);
    measured[name] = await edit(app, id, order).catch((error: unknown) => {
      throw new Error(`${name} at ${blocks} blocks: ${String(error)}`);
    });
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
    const [at100, at1000] = [small?.["type"], large?.["type"]];
    if (at100 === undefined || at1000 === undefined) throw new Error("type was not measured");
    for (const measure of MEASURES)
      expect(at1000[measure], `type ${measure}: 100=${at100[measure]}`).toBeLessThanOrEqual(
        2 * at100[measure] + 8,
      );
  }
}, 600_000);

/**
 * Order pages hold about 32 items: 900 more blocks are about 29 more pages to read. Bytes read are
 * not gated yet: they still grow about 370 a block, since a page encodes about 130 bytes an item
 * and one edit reads the order in more than one component call; a compact page encoding or one
 * build per mutation waits on the component work in flight.
 */
const PAGES = Math.ceil(900 / 32);

test("an order edit or a retitle reads the order a page at a time, never a read per block", async () => {
  const all = await measured;
  console.log(JSON.stringify(all));
  for (const [minted, [small, large]] of [false, true].map(
    (minted, at) => [minted, all[at] ?? []] as const,
  )) {
    for (const name of ["move", "split", "merge", "retitle"]) {
      const [at100, at1000] = [small?.[name], large?.[name]];
      if (at100 === undefined || at1000 === undefined) throw new Error(`${name} was not measured`);
      const label = `${name}${minted ? " (minted ids)" : ""}`;
      expect(
        at1000.queries - at100.queries,
        `${label} queries 100=${at100.queries}`,
      ).toBeLessThanOrEqual(6 * PAGES);
      expect(at1000.documentsRead - at100.documentsRead, `${label} documents`).toBeLessThanOrEqual(
        6 * PAGES,
      );
      for (const measure of ["documentsWritten", "bytesWritten"] as const)
        expect(at1000[measure], `${label} ${measure}`).toBeLessThanOrEqual(2 * at100[measure] + 8);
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
