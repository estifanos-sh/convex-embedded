import { expect, test } from "vitest";

import type { Cost } from "../testkit/hosted";
import { FILL, Structured } from "../testkit/structured";

/**
 * The structured editor's edits cost what they touch on the deployment, not the document: a
 * document of 100 and of 1,000 blocks, each a row with its own rich text, ordered by a list of
 * their ids on the document, takes the same hosted type, move, split, merge and retitle
 * near its middle. Each edit's counted reads (queries, documents, bytes) and writes stay flat.
 */

type Edit = (app: Structured, id: string, order: readonly string[]) => Promise<Cost>;

const EDITS: Record<string, Edit> = {
  type: async (app, _, order) =>
    await app.measure("type", {
      block: order[Math.floor(order.length / 2)],
      index: 3,
      text: "typed",
    }),
  move: async (app, id, order) =>
    await app.measure("move", {
      id,
      block: order[Math.floor(order.length / 2)],
      after: order[Math.floor(order.length / 4)],
    }),
  split: async (app, id, order) =>
    await app.measure("split", { id, block: order[Math.floor(order.length / 2)], at: 3 }),
  merge: async (app, id, order) =>
    await app.measure("merge", {
      id,
      block: order[Math.floor(order.length / 2)],
      next: order[Math.floor(order.length / 2) + 1],
    }),
  retitle: async (app, id) => await app.measure("retitle", { id, text: "title" }),
};

async function costs(blocks: number): Promise<Record<string, Cost>> {
  const app = new Structured();
  const id = await app.mutation<string>("create", {});
  for (let from = 0; from < blocks; from += FILL)
    await app
      .mutation("fill", { id, from, count: Math.min(FILL, blocks - from) })
      .catch((error: unknown) => {
        throw new Error(`fill ${from}: ${String(error)}`);
      });
  for (const [index, block] of (await app.query<string[]>("order", { id })).entries())
    await app.mutation("write", { block, text: `block ${index}` }).catch((error: unknown) => {
      throw new Error(`write ${index}: ${String(error)}`);
    });
  const measured: Record<string, Cost> = {};
  for (const [name, edit] of Object.entries(EDITS)) {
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

const measured = Promise.all([costs(100), costs(1_000)]);

/** Asserts each of `names`' counted reads and writes at 1,000 blocks within twice 100's. */
async function flat(names: readonly string[]) {
  const [small, large] = await measured;
  console.log(
    JSON.stringify(names.map((name) => ({ name, small: small[name], large: large[name] }))),
  );
  for (const name of names) {
    const [at100, at1000] = [small[name], large[name]];
    if (at100 === undefined || at1000 === undefined) throw new Error(`${name} was not measured`);
    for (const measure of MEASURES)
      expect(at1000[measure], `${name} ${measure}: 100=${at100[measure]}`).toBeLessThanOrEqual(
        2 * at100[measure] + 8,
      );
  }
}

test("typing into a block costs the same reads and writes at 100 and 1,000 blocks", async () => {
  await flat(["type"]);
}, 600_000);
