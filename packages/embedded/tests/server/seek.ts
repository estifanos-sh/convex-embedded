import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { makeFunctionReference } from "convex/server";
import { expect, test } from "vitest";

import { PAGE_BATCH } from "../../src/server/page";
import { App, REPLICA, type PageResult } from "../testkit/app";
import { settings } from "../testkit/merge/history";

/**
 * A page a device opens past its boundary on an index of two fields seeks the three ranges past
 * the boundary's key: whatever bounds the read puts on its first field, in either order, it and
 * the pages chained after it hold exactly the rows past the boundary, pinned to a drawn end or
 * not, and rows written among them or past them land in the pages that tile them.
 */

type Member = { id: string; team: string; user: string; created: number };
type Edge = { team: string; open: boolean };

const TEAMS = ["a", "b", "c"];
const USERS = ["x", "y"];

async function members(app: App, order: "asc" | "desc"): Promise<Member[]> {
  return await app.convex.run(async (ctx) =>
    (await ctx.db.query("members").withIndex("by_team_and_user").order(order).collect()).map(
      (row) => ({
        id: row._id,
        team: String(row["team"]),
        user: String(row["user"]),
        created: row._creationTime,
      }),
    ),
  );
}

/** Where `row` stands against `at` in the index's ascending order. */
function compared(row: Member, at: Member): number {
  for (const [left, right] of [
    [row.team, at.team],
    [row.user, at.user],
  ] as const)
    if (left !== right) return left < right ? -1 : 1;
  if (row.created !== at.created) return row.created < at.created ? -1 : 1;
  return row.id === at.id ? 0 : row.id < at.id ? -1 : 1;
}

const done = (page: PageResult) =>
  typeof page.result === "object" &&
  page.result !== null &&
  "isDone" in page.result &&
  page.result.isDone === true;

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
      for (const page of answered.pages) {
        const index = chain.indexOf(page.pageId);
        if (index >= 0) at = index;
        else chain.splice((at += 1), 0, page.pageId);
      }
    }
  }
}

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
    (pages.get(id)?.members ?? []).filter((member) => member.table === "members").map((m) => m.id),
  );
}

/** A boundary at `row` naming its first `named` index fields and its id, as a device's does. */
const boundary = (row: Member, named = 3) => ({
  rowId: row.id,
  values: [
    ...[
      { field: "team", value: row.team },
      { field: "user", value: row.user },
      { field: "_creationTime", value: row.created },
    ].slice(0, named),
    { field: "_id", value: row.id },
  ],
});

/** Where `row` stands against the first `named` index values of `at`, the rest not compared. */
function prefixed(row: Member, at: Member, named: number): number {
  const parts: [string | number, string | number][] = [
    [row.team, at.team],
    [row.user, at.user],
    [row.created, at.created],
  ];
  for (const [left, right] of parts.slice(0, named))
    if (left !== right) return left < right ? -1 : 1;
  return named === 3 ? compared(row, at) : 0;
}

test("pages past a drawn boundary on a two-field index hold the rows past it, chained, pinned and written", async () => {
  await hegel.testAsync(async (tc) => {
    const app = new App();
    const drawn = (from: readonly string[]) => tc.draw(gs.sampledFrom(from));
    const count = tc.draw(gs.integers({ minValue: 1, maxValue: 24 }));
    await app.seed(async (ctx) => {
      for (let row = 0; row < count; row += 1)
        await ctx.db.insert("members", { team: drawn(TEAMS), user: drawn(USERS) });
    });
    const order = tc.draw(gs.sampledFrom(["asc", "desc"] as const));
    const edge = (): Edge | undefined =>
      tc.draw(gs.booleans()) ? { team: drawn(TEAMS), open: tc.draw(gs.booleans()) } : undefined;
    const lower = edge();
    const upper = edge();
    const inside = (row: Member) =>
      (lower === undefined || (lower.open ? row.team > lower.team : row.team >= lower.team)) &&
      (upper === undefined || (upper.open ? row.team < upper.team : row.team <= upper.team));
    const rows = await members(app, order);
    const start = rows[tc.draw(gs.integers({ minValue: 0, maxValue: rows.length - 1 }))];
    if (start === undefined) throw new Error("no boundary row");
    const sign = order === "asc" ? 1 : -1;
    // A boundary whose row left stands before every row holding the values it named.
    const gone = tc.draw(gs.booleans());
    const named = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
    const past = (row: Member) =>
      gone
        ? sign * prefixed(row, start, named) >= 0 && row.id !== start.id
        : sign * compared(row, start) > 0;
    const listed = rows.filter((row) => inside(row) && past(row));
    const pinned = tc.draw(gs.booleans()) && listed.length > 0;
    const end = pinned
      ? listed[tc.draw(gs.integers({ minValue: 0, maxValue: listed.length - 1 }))]
      : undefined;
    const through = (row: Member) => end === undefined || sign * compared(row, end) <= 0;
    if (gone) {
      await app.seed(async (ctx) => {
        const id = ctx.db.normalizeId("members", start.id);
        if (id !== null) await ctx.db.delete("members", id);
      });
    }
    const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
    const request = (cursor: string | null, extra: Record<string, unknown>) => ({
      kind: "open",
      functionName: "app:ranked",
      args: {
        paginationOpts: { numItems, cursor },
        order,
        ...(lower === undefined ? {} : { lower }),
        ...(upper === undefined ? {} : { upper }),
      },
      ...extra,
    });
    const expected = async () =>
      (await members(app, order)).filter((row) => inside(row) && past(row) && through(row));
    const { answered } = await app.page(
      "u",
      request(null, {
        boundary: boundary(start, named),
        ...(end === undefined ? {} : { end: boundary(end) }),
      }),
    );
    const chain = answered.pages.map((page) => page.pageId);
    for (const page of answered.pages) expect(page.refused).toBeUndefined();
    let last = answered.pages.at(-1);
    // A page pinned through a row is not the end of its range, however few rows follow.
    if (end !== undefined && last !== undefined) expect(done(last)).toBe(false);
    while (end === undefined && last !== undefined && !done(last)) {
      if (last.continueCursor === null) break;
      const { answered: next } = await app.page(
        "u",
        request(last.continueCursor, { after: last.pageId }),
      );
      for (const page of next.pages) expect(page.refused).toBeUndefined();
      chain.push(...next.pages.map((page) => page.pageId));
      last = next.pages.at(-1);
    }
    expect(await tiled(app, chain)).toEqual((await expected()).map((row) => row.id));
    const tail = (await tiled(app, chain)).at(-1);
    const writes = tc.draw(gs.integers({ minValue: 0, maxValue: 4 }));
    for (let write = 0; write < writes; write += 1) {
      await app.as("u").run(async (ctx) => {
        await ctx.runMutation(makeFunctionReference<"mutation">("app:enroll"), {
          team: drawn(TEAMS),
          user: drawn(USERS),
        });
      });
      await app.fan();
      await drain(app, chain);
      expect(await tiled(app, chain)).toEqual((await expected()).map((row) => row.id));
    }
    // A page chained from the done page's end holds what was written past its last row since.
    if (end === undefined && last !== undefined && last.continueCursor !== null) {
      const current = await members(app, order);
      const from = current.find((row) => row.id === tail);
      const after = current.filter(
        (row) => inside(row) && (from === undefined ? past(row) : sign * compared(row, from) > 0),
      );
      const { answered: more } = await app.page(
        "u",
        request(last.continueCursor, { after: last.pageId }),
      );
      expect(
        await tiled(
          app,
          more.pages.map((page) => page.pageId),
        ),
      ).toEqual(after.slice(0, numItems).map((row) => row.id));
    }
  }, settings(150));
}, 600_000);

/**
 * A filtered page past a boundary reads as Convex's `queryPage` does: `maximumRowsRead` counts the
 * rows the index yields before the filter, so a page that finds nothing within them ends there,
 * not done, `SplitRequired`, past the last row it read (convex-backend `index_range.rs`).
 */
test("a filtered page past a boundary stops at maximumRowsRead, split required", async () => {
  await hegel.testAsync(async (tc) => {
    const app = new App();
    const misses = tc.draw(gs.integers({ minValue: 2, maxValue: 12 }));
    const maximumRowsRead = tc.draw(gs.integers({ minValue: 1, maxValue: misses - 1 }));
    await app.seed(async (ctx) => {
      for (let row = 0; row <= misses; row += 1)
        await ctx.db.insert("members", { team: "a", user: "x" });
      await ctx.db.insert("members", { team: "b", user: "z" });
    });
    const [start] = await members(app, "asc");
    if (start === undefined) throw new Error("no boundary row");
    const { answered } = await app.page("u", {
      kind: "open",
      functionName: "app:enrolled",
      args: { paginationOpts: { numItems: 1, cursor: null, maximumRowsRead }, user: "z" },
      boundary: boundary(start),
    });
    const [page] = answered.pages;
    expect(page?.refused).toBeUndefined();
    expect(page?.result).toMatchObject({ page: [], isDone: false, pageStatus: "SplitRequired" });
  }, settings(20));
}, 120_000);
