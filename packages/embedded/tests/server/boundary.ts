import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { App, type PageResult } from "../testkit/app";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

/**
 * A page a device opens past its own cursor's boundary row holds the rows past that row in the
 * query's order (Start), whatever the depth (No cap); every later run and the pages chained after
 * it read the one query the first run did (One query); and a boundary whose row left stands
 * before every row holding the values it named (Moved row). The notes list is ordered by an
 * `updatedAt` many rows share, so a boundary falls among rows equal on the field it is bounded by.
 */

type Note = { id: string; updatedAt: number };

async function notes(app: App): Promise<Note[]> {
  return await app.convex.run(async (ctx) =>
    (await ctx.db.query("notes").withIndex("by_updatedAt").order("desc").collect()).map((note) => ({
      id: note._id,
      updatedAt: note.updatedAt,
    })),
  );
}

const held = (page: PageResult) =>
  page.members.filter((member) => member.table === "notes").map((member) => member.rowId);

function only(pages: PageResult[]): PageResult {
  const [page] = pages;
  if (page === undefined) throw new Error("expected a page");
  return page;
}

test("pages from a drawn boundary among equal index values hold the rows past it, chained and re-run on one query", async () => {
  await hegel.testAsync(async (tc) => {
    const times = tc.draw(
      gs.arrays(gs.integers({ minValue: 0, maxValue: 3 }), { minSize: 2, maxSize: 40 }),
    );
    const app = new App();
    await app.seed(async (ctx) => {
      for (const updatedAt of times) await ctx.db.insert("notes", { updatedAt });
    });
    const rows = await notes(app);
    const at = tc.draw(gs.integers({ minValue: 0, maxValue: rows.length - 1 }));
    const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
    const gone = tc.draw(gs.booleans());
    const named = rows[at];
    if (named === undefined) throw new Error("no boundary row");
    if (gone) {
      await app.seed(async (ctx) => {
        const id = ctx.db.normalizeId("notes", named.id);
        if (id !== null) await ctx.db.delete("notes", id);
      });
    }
    const left = await notes(app);
    // A row that left stands before every row holding its `updatedAt`.
    const past = gone ? left.filter((row) => row.updatedAt < named.updatedAt) : left.slice(at + 1);
    const request = (cursor: string | null, extra: Record<string, unknown>) => ({
      kind: "open",
      functionName: "app:notes",
      args: { paginationOpts: { numItems, cursor } },
      ...extra,
    });
    const { answered } = await app.page(
      "u",
      request(null, {
        boundary: {
          rowId: named.id,
          values: [
            { field: "updatedAt", value: named.updatedAt },
            { field: "_id", value: named.id },
          ],
        },
      }),
    );
    const first = only(answered.pages);
    expect(first.refused).toBeUndefined();
    const expected = gone
      ? [...left.filter((row) => row.updatedAt === named.updatedAt), ...past]
      : past;
    expect(held(first)).toEqual(expected.slice(0, numItems).map((row) => row.id));
    const chained = [...held(first)];
    let page = first;
    while (page.continueCursor !== null && chained.length < expected.length) {
      const { answered: next } = await app.page(
        "u",
        request(page.continueCursor, { after: page.pageId }),
      );
      page = only(next.pages);
      expect(page.refused).toBeUndefined();
      chained.push(...held(page));
    }
    expect(chained).toEqual(expected.map((row) => row.id));
    const { answered: rerun } = await app.page("u", { kind: "rerun", pageIds: [first.pageId] });
    expect(held(only(rerun.pages))).toEqual(held(first));
  }, settings(40));
}, 300_000);

/**
 * A page opened past a boundary among rows tied on the field its index is bounded by reads the
 * rows it returns and a bounded number of range starts, never the ties before the boundary: what
 * its transaction reads is constant in them.
 */
test("a page past a boundary reads what it returns, not the rows tied before it, as it scales", async () => {
  await new Scaling([Scaling.constant("ties", 10, 30)]).run(2, async (shape) => {
    const app = new App();
    let boundary = "";
    let created = 0;
    await app.seed(async (ctx) => {
      for (let at = 0; at < 3; at += 1) await ctx.db.insert("notes", { updatedAt: 5 });
      const id = await ctx.db.insert("notes", { updatedAt: 5 });
      boundary = String(id);
      const time = (await ctx.db.get("notes", id))?._creationTime;
      created = typeof time === "number" ? time : 0;
      for (let at = 0; at < (shape["ties"] ?? 0); at += 1)
        await ctx.db.insert("notes", { updatedAt: 5 });
      for (let at = 0; at < 3; at += 1) await ctx.db.insert("notes", { updatedAt: 4 });
    });
    const { answered, cost } = await app.page("u", {
      kind: "open",
      functionName: "app:notes",
      args: { paginationOpts: { numItems: 4, cursor: null } },
      boundary: {
        rowId: boundary,
        values: [
          { field: "updatedAt", value: 5 },
          { field: "_creationTime", value: created },
          { field: "_id", value: boundary },
        ],
      },
    });
    expect(held(only(answered.pages))).toHaveLength(4);
    return { documentsRead: cost.documentsRead, bytesRead: cost.bytesRead };
  });
}, 600_000);
