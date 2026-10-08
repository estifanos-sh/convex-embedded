import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { makeFunctionReference } from "convex/server";

import { PAGE_BATCH } from "../../src/server/page";
import { App, REPLICA, type PageResult } from "../testkit/app";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

/**
 * A page a device opens past its own cursor's boundary row holds the rows past that row in the
 * query's order (Start), whatever the depth (No cap); every later run and the pages chained after
 * it seek the index ranges the first run's key fixed (One seek), and rows written among and past
 * them land in the pages that tile them; and a boundary whose row left stands before every row
 * holding the values it named (Moved row). The notes list is ordered by an
 * `updatedAt` many rows share, so a boundary falls among rows equal on the field it is bounded by.
 */

type Note = { id: string; updatedAt: number; created: number };

async function notes(app: App): Promise<Note[]> {
  return await app.convex.run(async (ctx) =>
    (await ctx.db.query("notes").withIndex("by_updatedAt").order("desc").collect()).map((note) => ({
      id: note._id,
      updatedAt: note.updatedAt,
      created: note._creationTime,
    })),
  );
}

const held = (page: PageResult) =>
  page.members.filter((member) => member.table === "notes").map((member) => member.rowId);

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

/** The note ids the pages of `chain` hold, in chain order. */
async function tiled(app: App, chain: readonly string[]): Promise<string[]> {
  const pages = new Map(
    (
      await app.inspect<Array<{ _id: string; members: Array<{ table: string; id: string }> }>>(
        "pages",
        { replicaId: REPLICA },
      )
    ).map((page) => [page._id, page]),
  );
  return chain.flatMap((id) =>
    (pages.get(id)?.members ?? []).filter((member) => member.table === "notes").map((m) => m.id),
  );
}

/** Whether a page's query answered the end of its range. */
const done = (page: PageResult) =>
  typeof page.result === "object" &&
  page.result !== null &&
  "isDone" in page.result &&
  page.result.isDone === true;

function only(pages: PageResult[]): PageResult {
  const [page] = pages;
  if (page === undefined) throw new Error("expected a page");
  return page;
}

test("pages from a drawn boundary among equal index values hold the rows past it, chained, re-run and written on one seek", async () => {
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
    // A device's boundary names every index field; one naming fewer stands before them all.
    const timed = tc.draw(gs.booleans());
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
    const past =
      gone && !timed
        ? left.filter((row) => row.updatedAt < named.updatedAt)
        : rows.slice(at + 1).filter((row) => left.some((kept) => kept.id === row.id));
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
            ...(timed ? [{ field: "_creationTime", value: named.created }] : []),
            { field: "_id", value: named.id },
          ],
        },
      }),
    );
    const first = only(answered.pages);
    expect(first.refused).toBeUndefined();
    const expected =
      gone && !timed ? [...left.filter((row) => row.updatedAt === named.updatedAt), ...past] : past;
    expect(held(first)).toEqual(expected.slice(0, numItems).map((row) => row.id));
    const chained = [...held(first)];
    const chain = [first.pageId];
    let page = first;
    while (page.continueCursor !== null && !done(page)) {
      const { answered: next } = await app.page(
        "u",
        request(page.continueCursor, { after: page.pageId }),
      );
      page = only(next.pages);
      expect(page.refused).toBeUndefined();
      chained.push(...held(page));
      chain.push(page.pageId);
    }
    expect(chained).toEqual(expected.map((row) => row.id));
    const { answered: rerun } = await app.page("u", { kind: "rerun", pageIds: [first.pageId] });
    expect(held(only(rerun.pages))).toEqual(held(first));
    // Rows written among the chain's rows and past them land in the pages that tile it.
    const writes = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
    for (let write = 0; write < writes; write += 1) {
      const updatedAt = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      await app.as("u").run(async (ctx) => {
        await ctx.runMutation(makeFunctionReference<"mutation">("app:note"), {
          updatedAt,
          count: 1,
        });
      });
      await app.fan();
      await drain(app, chain);
      const current = await notes(app);
      const after =
        gone && !timed
          ? current.filter((row) => row.updatedAt <= named.updatedAt)
          : current.filter(
              (row) =>
                row.updatedAt < named.updatedAt ||
                (row.updatedAt === named.updatedAt && row.created < named.created),
            );
      expect(await tiled(app, chain)).toEqual(after.map((row) => row.id));
    }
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
