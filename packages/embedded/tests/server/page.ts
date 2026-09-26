import { describe, expect, test } from "vitest";

import { PAGE_BATCH, PAGE_ROWS } from "../../src/server/page";
import { App, REPLICA, type PageResult } from "../testkit/app";
import type { Cost } from "../testkit/hosted";

const hex = (bytes: ArrayBuffer) => Buffer.from(bytes).toString("hex");
const OTHER = "fedcba9876543210fedcba9876543210";

type Holder = { topic: ArrayBuffer; lo: ArrayBuffer; hi: ArrayBuffer; replicaId: string };
type Held = {
  _id: string;
  dirty: boolean;
  cursor: string | null;
  endCursor: string | null;
  lo?: ArrayBuffer;
  hi?: ArrayBuffer;
  members: Array<{ table: string; id: string }>;
};

/** `teams` teams of `rows` issues each, and `user` a member of every one. */
async function seed(app: App, teams: readonly string[], rows: number, user = "u") {
  for (const team of teams) {
    await app.seed(async (ctx) => {
      await ctx.db.insert("members", { team, user });
    });
    for (let start = 0; start < rows; start += 4_000) {
      await app.seed(async (ctx) => {
        for (let row = start; row < Math.min(rows, start + 4_000); row += 1) {
          await ctx.db.insert("issues", { team, title: `${team}-${row}` });
        }
      });
    }
  }
}

function only(pages: PageResult[]): PageResult {
  const [page] = pages;
  if (page === undefined || pages.length !== 1) throw new Error("expected one page");
  return page;
}

async function open(
  app: App,
  team: string,
  cursor: string | null = null,
  after?: string,
  user = "u",
  replicaId = REPLICA,
) {
  const { answered, cost } = await app.page(user, {
    kind: "open",
    replicaId,
    functionName: "app:issues",
    args: { team, paginationOpts: { numItems: PAGE_ROWS, cursor } },
    ...(after === undefined ? {} : { after }),
  });
  return { page: only(answered.pages), cost };
}

/** Every page of a team's issues, each opened after the one it continues. */
async function bootstrap(app: App, team: string, user = "u", replicaId = REPLICA) {
  const opened: Array<{ page: PageResult; cost: Cost }> = [];
  let cursor: string | null = null;
  let after: string | undefined;
  for (;;) {
    const next = await open(app, team, cursor, after, user, replicaId);
    opened.push(next);
    if (next.page.continueCursor === null) return opened;
    const done = await app.inspect<Held[]>("pages", { replicaId });
    if (done.find((page) => page._id === next.page.pageId)?.endCursor === null) return opened;
    cursor = next.page.continueCursor;
    after = next.page.pageId;
  }
}

const issues = (page: PageResult | Held) =>
  page.members.filter((member) => member.table === "issues").length;

const worst = (costs: readonly Cost[]): Cost => ({
  queries: Math.max(...costs.map((cost) => cost.queries)),
  documentsRead: Math.max(...costs.map((cost) => cost.documentsRead)),
  bytesRead: 0,
  documentsWritten: Math.max(...costs.map((cost) => cost.documentsWritten)),
  bytesWritten: 0,
});

describe("embedded:page", () => {
  test("open answers the page's rows and registers one holder per topic it read, in one mutation", async () => {
    const app = new App();
    await seed(app, ["a"], 100);
    const { page } = await open(app, "a");
    expect(issues(page)).toBe(PAGE_ROWS);
    expect(page.changes).toHaveLength(PAGE_ROWS + 1);
    const holders = await app.inspect<Holder[]>("holders", { pageId: page.pageId });
    // The membership range, the issue range, and every row read.
    expect(holders).toHaveLength(2 + PAGE_ROWS + 1);
    const [held] = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    expect(held?.dirty).toBe(false);
    expect(held?.endCursor).toBe(page.continueCursor);
    expect(await app.inspect<unknown[]>("shapes", {})).toHaveLength(2);
  });

  test("rerun sends only the rows whose hash changed and names the ones that left", async () => {
    const app = new App();
    await seed(app, ["a"], 10);
    const { page } = await open(app, "a");
    const rerun = async () =>
      only((await app.page("u", { kind: "rerun", pageIds: [page.pageId] })).answered.pages);
    const unchanged = await rerun();
    expect(unchanged.changes).toEqual([]);
    expect(unchanged.removed).toEqual([]);
    const [first, second] = page.members.filter((member) => member.table === "issues");
    await app.seed(async (ctx) => {
      const id = ctx.db.normalizeId("issues", first?.rowId ?? "");
      if (id !== null) await ctx.db.patch("issues", id, { title: "renamed" });
      const gone = ctx.db.normalizeId("issues", second?.rowId ?? "");
      if (gone !== null) await ctx.db.delete("issues", gone);
    });
    const changed = await rerun();
    expect(changed.changes.map((change) => change.rowId)).toEqual([first?.rowId]);
    expect(changed.removed).toEqual([{ table: "issues", rowId: second?.rowId }]);
    expect(issues(changed)).toBe(9);
  });

  test("a page past the first opens only after the page it continues, and starts where it ended", async () => {
    const app = new App();
    await seed(app, ["a"], 100);
    const { page: first } = await open(app, "a");
    await expect(open(app, "a", first.continueCursor)).rejects.toThrow(/opens after/);
    const { page: second } = await open(app, "a", first.continueCursor, first.pageId);
    const held = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    const one = held.find((page) => page._id === first.pageId);
    const two = held.find((page) => page._id === second.pageId);
    expect(hex(two?.lo ?? new ArrayBuffer(1))).toBe(hex(one?.hi ?? new ArrayBuffer(2)));
    expect(hex(two?.hi ?? new ArrayBuffer(0))).toBe("ff");
    expect(issues(first) + issues(second)).toBe(100);
  });

  test("a handler that throws answers the page refused and keeps the holders it read before the throw", async () => {
    const app = new App();
    await seed(app, ["a"], 5);
    const { answered } = await app.page("v", {
      kind: "open",
      functionName: "app:issues",
      args: { team: "a", paginationOpts: { numItems: PAGE_ROWS, cursor: null } },
    });
    const page = only(answered.pages);
    expect(page.refused).toMatch(/not a member/);
    const holders = await app.inspect<Holder[]>("holders", { pageId: page.pageId });
    expect(holders).toHaveLength(1);
    const [held] = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    expect(held?.members).toEqual([]);
    expect(held?.dirty).toBe(false);
  });

  test("a page belongs to its replica's identity: another identity's rerun or close finds nothing", async () => {
    const app = new App();
    await seed(app, ["a"], 5);
    const { page } = await open(app, "a");
    const foreign = await app.page("v", { kind: "rerun", pageIds: [page.pageId] });
    expect(foreign.answered.pages).toEqual([{ pageId: page.pageId, closed: true }]);
    await app.page("v", { kind: "close", pageId: page.pageId });
    expect(await app.inspect<Held[]>("pages", { replicaId: REPLICA })).toHaveLength(1);
    await app.page("u", { kind: "close", pageId: page.pageId });
    expect(await app.inspect<Held[]>("pages", { replicaId: REPLICA })).toHaveLength(0);
    expect(await app.inspect<Holder[]>("holders", { pageId: page.pageId })).toHaveLength(0);
  });

  test("bootstrap: every page of a 1k and a 10k row query costs the same, under the nested limits", async () => {
    const costs: Cost[] = [];
    for (const rows of [1_000, 10_000]) {
      const app = new App();
      await seed(app, ["a"], rows);
      const opened = await bootstrap(app, "a");
      expect(opened).toHaveLength(Math.ceil(rows / PAGE_ROWS));
      expect(opened.reduce((sum, { page }) => sum + issues(page), 0)).toBe(rows);
      costs.push(worst(opened.map(({ cost }) => cost)));
    }
    expect(costs[1]).toEqual(costs[0]);
    expect(costs[0]?.documentsRead).toBeLessThanOrEqual(2 * PAGE_ROWS + 8);
  }, 120_000);

  test("page open and close cost the same beside 1x and 10x other pages on the same topics", async () => {
    const costs: Array<Record<string, Partial<Cost>>> = [];
    for (const others of [1, 10]) {
      const app = new App();
      await seed(app, ["a"], 200);
      for (let replica = 0; replica < others; replica += 1) {
        const user = `o${replica}`;
        await app.seed(async (ctx) => {
          await ctx.db.insert("members", { team: "a", user });
        });
        await bootstrap(app, "a", user, OTHER);
      }
      const opened = await open(app, "a");
      const closed = await app.page("u", { kind: "close", pageId: opened.page.pageId });
      const counted = ({ queries, documentsRead, documentsWritten }: Cost) => ({
        queries,
        documentsRead,
        documentsWritten,
      });
      costs.push({ open: counted(opened.cost), close: counted(closed.cost) });
    }
    expect(costs[1]).toEqual(costs[0]);
  }, 60_000);

  test("split: a page grown by 1x and 10x 2B re-tiles into pages of at most 2B, each split step O(B)", async () => {
    for (const growth of [1, 10]) {
      const app = new App();
      await seed(app, ["a"], 10);
      const { page } = await open(app, "a");
      await app.seed(async (ctx) => {
        for (let row = 0; row < growth * 2 * PAGE_ROWS; row += 1) {
          await ctx.db.insert("issues", { team: "a", title: `grown-${row}` });
        }
      });
      let pending = [page.pageId];
      const steps: Array<{ pieces: number; cost: Cost }> = [];
      while (pending.length > 0) {
        const { answered, cost } = await app.page("u", { kind: "rerun", pageIds: pending });
        steps.push({ pieces: answered.pages.length, cost });
        pending = answered.pages.flatMap((result) => (result.pending ? [result.pageId] : []));
      }
      const held = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
      expect(held.every((each) => issues(each) <= 2 * PAGE_ROWS && !each.dirty)).toBe(true);
      expect(held.reduce((sum, each) => sum + issues(each), 0)).toBe(10 + growth * 2 * PAGE_ROWS);
      for (const { pieces, cost } of steps) {
        // Each piece reads its B rows twice (the probe of what remains, then its own run).
        expect(cost.documentsRead / pieces).toBeLessThanOrEqual(4 * PAGE_ROWS + 16);
      }
    }
  }, 60_000);

  test("limits: a full re-run batch of pages at 2B rows stays under every transaction limit", async () => {
    const app = new App();
    const teams = Array.from({ length: PAGE_BATCH }, (_, index) => `t${index}`);
    await seed(app, teams, PAGE_ROWS);
    const ids: string[] = [];
    for (const team of teams) ids.push((await open(app, team)).page.pageId);
    await app.seed(async (ctx) => {
      for (const team of teams) {
        for (let row = 0; row < PAGE_ROWS - 1; row += 1) {
          await ctx.db.insert("issues", { team, title: `more-${row}` });
        }
      }
    });
    const { answered, cost } = await app.page("u", { kind: "rerun", pageIds: ids });
    expect(answered.pages.every((result) => issues(result) <= 2 * PAGE_ROWS)).toBe(true);
    expect(cost.documentsRead).toBeLessThanOrEqual(12_288);
    expect(cost.bytesRead).toBeLessThanOrEqual(12 * 1_024 * 1_024);
    expect(cost.queries).toBeLessThanOrEqual(4_096);
    expect(cost.documentsWritten).toBeLessThanOrEqual(16_000);
    await expect(app.page("u", { kind: "rerun", pageIds: [...ids, ids[0] ?? ""] })).rejects.toThrow(
      /at most/,
    );
  });
});
