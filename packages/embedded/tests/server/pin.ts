import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { PAGE_BATCH } from "../../src/server/page";
import { App, REPLICA, type PageResult } from "../testkit/app";
import type { Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

/**
 * A page a device opens with the end it pinned holds exactly the rows from its start through that
 * end, and keeps that end through every re-run: past the pinned row, however many rows are written
 * before or after it, or at the end of the range, growing with every row written past its start.
 * The device's page and the deployment's then always end at the same place.
 */

type Held = { _id: string; members: Array<{ table: string; id: string }> };
type Row = { id: string; time: number };

async function rows(app: App, order: "asc" | "desc"): Promise<Row[]> {
  return await app.convex.run(async (ctx) =>
    (
      await ctx.db
        .query("issues")
        .withIndex("by_team", (q) => q.eq("team", "a"))
        .order(order)
        .collect()
    ).map((issue) => ({ id: issue._id, time: issue._creationTime })),
  );
}

const boundary = (id: string) => ({
  rowId: id,
  values: [
    { field: "team", value: "a" },
    { field: "_id", value: id },
  ],
});

/** Re-runs every page the inbox lists, keeping `chain` in page order as pieces split off. */
async function drain(app: App, chain: string[]): Promise<void> {
  for (;;) {
    const { pageIds } = await app.inbox("u");
    if (pageIds.length === 0) return;
    for (let start = 0; start < pageIds.length; start += PAGE_BATCH) {
      const { answered } = await app.page("u", {
        kind: "rerun",
        pageIds: pageIds.slice(start, start + PAGE_BATCH),
      });
      let at = -1;
      for (const page of answered.pages as PageResult[]) {
        const index = chain.indexOf(page.pageId);
        if (index >= 0) at = index;
        else chain.splice((at += 1), 0, page.pageId);
      }
    }
  }
}

async function held(app: App, chain: readonly string[]): Promise<string[]> {
  const pages = new Map(
    (await app.inspect<Held[]>("pages", { replicaId: REPLICA })).map((page) => [page._id, page]),
  );
  return chain.flatMap((id) =>
    (pages.get(id)?.members ?? []).filter((member) => member.table === "issues").map((m) => m.id),
  );
}

/** Opens team `a`'s page past `start` (or from the range's start), pinned at `end`. */
async function open(
  app: App,
  order: "asc" | "desc",
  numItems: number,
  start: string | undefined,
  end: string | null,
): Promise<{ chain: string[]; cost: Cost }> {
  const { answered, cost } = await app.page("u", {
    kind: "open",
    functionName: "app:issues",
    args: { team: "a", order, paginationOpts: { numItems, cursor: null } },
    ...(start === undefined ? {} : { boundary: boundary(start) }),
    end: end === null ? null : boundary(end),
  });
  return { chain: (answered.pages as PageResult[]).map((page) => page.pageId), cost };
}

async function seeded(size: number): Promise<App> {
  const app = new App();
  await app.seed(async (ctx) => {
    await ctx.db.insert("members", { team: "a", user: "u" });
    for (let row = 0; row < size; row += 1) {
      await ctx.db.insert("issues", { team: "a", title: `a-${row}` });
    }
  });
  return app;
}

test("a page opened with a drawn pinned end holds its start through that end, through drawn writes before, inside and past it", async () => {
  await hegel.testAsync(async (tc) => {
    const draw = (least: number, most: number) =>
      tc.draw(gs.integers({ minValue: least, maxValue: most }));
    const order = tc.draw(gs.sampledFrom(["asc", "desc"] as const));
    const size = draw(1, 30);
    const app = await seeded(size);
    const before = await rows(app, order);
    const from = draw(-1, size - 2);
    const through = tc.draw(gs.booleans()) ? null : draw(from + 1, size - 1);
    const startRow = from < 0 ? undefined : before[from];
    const endRow = through === null ? undefined : before[through];
    const { chain } = await open(app, order, draw(1, 8), startRow?.id, endRow?.id ?? null);
    const asc = order === "asc";
    const after = (row: Row, bound: Row) => (asc ? row.time > bound.time : row.time < bound.time);
    const expected = (current: Row[]) =>
      current
        .filter((row) => startRow === undefined || after(row, startRow))
        .filter((row) => endRow === undefined || !after(row, endRow))
        .map((row) => row.id);
    // What one open leaves pending, the inbox lists and a re-run takes up.
    await drain(app, chain);
    expect(await held(app, chain)).toEqual(expected(before));
    const writes = draw(1, 4);
    for (let at = 0; at < writes; at += 1) {
      const current = await rows(app, order);
      const victim = current[draw(0, Math.max(current.length - 1, 0))]?.id;
      if (tc.draw(gs.booleans()) || victim === undefined)
        await app.write("u", { op: "add", count: draw(1, 3) });
      else await app.write("u", { op: "remove", id: victim });
      await app.fan();
      await drain(app, chain);
      expect(await held(app, chain)).toEqual(expected(await rows(app, order)));
    }
  }, settings(40));
}, 600_000);

test("opening a page pinned at a drawn row reads the same whatever the rows past it, as it scales", async () => {
  const scaling = new Scaling([Scaling.constant("rows", 100, 200)]);
  await hegel.testAsync(async (tc) => {
    const through = tc.draw(gs.integers({ minValue: 0, maxValue: 60 }));
    await scaling.check(tc, async (shape) => {
      const app = await seeded(shape["rows"] ?? 0);
      const end = (await rows(app, "asc"))[through]?.id ?? null;
      return { documentsRead: (await open(app, "asc", 8, undefined, end)).cost.documentsRead };
    });
  }, settings(5));
}, 600_000);

test("opening a page pinned at the end of a drawn range reads what one re-run does, whatever the range, as it scales", async () => {
  const scaling = new Scaling([Scaling.constant("rows", 300, 600)]);
  await hegel.testAsync(async (tc) => {
    const numItems = tc.draw(gs.integers({ minValue: 16, maxValue: 64 }));
    await scaling.check(tc, async (shape) => {
      const app = await seeded(shape["rows"] ?? 0);
      return {
        documentsRead: (await open(app, "asc", numItems, undefined, null)).cost.documentsRead,
      };
    });
  }, settings(3));
}, 600_000);
