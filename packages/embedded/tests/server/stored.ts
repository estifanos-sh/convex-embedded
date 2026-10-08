import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { makeFunctionReference } from "convex/server";
import { expect, test, vi } from "vitest";

import { record } from "../../src/lib/record";
import { SYNC_FIELD } from "../../src/schema/sync";
import { App } from "../testkit/app";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

/** The documents a head-of-list open of `rows` wide rows reads, its handler reading `fields`. */
async function open(rows: number, fields: number, edits: number, history: number) {
  const app = new App();
  await app.as("u").run(async (ctx) => {
    await ctx.runMutation(makeFunctionReference<"mutation">("app:widen"), {
      count: rows + history,
    });
  });
  const ids = await app.convex.run(async (ctx) =>
    (await ctx.db.query("wide").withIndex("by_at").take(rows)).map((row) => row._id),
  );
  for (let edit = 0; edit < edits; edit += 1)
    for (const id of ids)
      await app.as("u").run(async (ctx) => {
        await ctx.runMutation(makeFunctionReference<"mutation">("app:touch"), { id, edit });
      });
  const { cost } = await app.page("u", {
    kind: "open",
    functionName: "app:wide",
    args: { paginationOpts: { numItems: rows, cursor: null }, fields },
  });
  return cost.documentsRead;
}

/**
 * Law: a hosted read of a collaborative field reads the row it reads anyway. Every field keeps its
 * rendered value in its app row, written with the group that changes it, so a page open reads its
 * rows and a constant, whatever the number of collaborative fields its handler reads, their kinds,
 * the edits each has had and the rows below the page. It holds whatever actors wrote the fields:
 * a page reads each row's rendered copy, whose size no writer count changes.
 */
test("a page open reads its rows and a constant, whatever its fields hold", async () => {
  await hegel.testAsync(async (tc) => {
    const rows = tc.draw(gs.sampledFrom([8, 32]));
    const base = await open(rows, 1, 1, 0);
    const fields = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
    const edits = tc.draw(gs.integers({ minValue: 1, maxValue: 12 }));
    const history = tc.draw(gs.sampledFrom([0, 64]));
    const drawn = await open(rows, fields, edits, history);
    console.log(JSON.stringify({ rows, fields, edits, history, base, drawn }));
    expect(drawn - rows).toBe(base - rows);
  }, settings(4));
});

/**
 * Law: a row keeps its fields' sync state through every write of the row: a `replace` writing the
 * row back whole, as a restore writes a revision's value, leaves each field's lineage and newest
 * commit as they were, so a device pulling the row still finds every field's history.
 */
test("a replace keeps every collaborative field's sync state", async () => {
  await hegel.testAsync(async (tc) => {
    const app = new App();
    await app.as("u").run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">("app:widen"), { count: 1 });
    });
    const [id] = await app.convex.run(async (ctx) =>
      (await ctx.db.query("wide").withIndex("by_at").take(1)).map((row) => row._id),
    );
    if (id === undefined) throw new Error("no row");
    for (let edit = 0; edit < tc.draw(gs.integers({ minValue: 1, maxValue: 4 })); edit += 1)
      await app.as("u").run(async (ctx) => {
        await ctx.runMutation(makeFunctionReference<"mutation">("app:touch"), { id, edit });
      });
    const sync = async () =>
      await app.convex.run(async (ctx) => record(await ctx.db.get(id))?.[SYNC_FIELD]);
    const before = await sync();
    expect(before).toBeDefined();
    await app.as("u").run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">("app:rewrite"), { id });
    });
    expect(await sync()).toEqual(before);
  }, settings(4));
});
