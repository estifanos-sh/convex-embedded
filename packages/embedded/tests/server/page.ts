import { makeFunctionReference } from "convex/server";
import { describe, expect, test } from "vitest";

import { record } from "../../src/lib/record";
import { PAGE_BATCH, PAGE_ROWS } from "../../src/server/page";
import { App, REPLICA, type PageResult } from "../testkit/app";
import type { Cost } from "../testkit/hosted";

const hex = (bytes: ArrayBuffer) => Buffer.from(bytes).toString("hex");
const OTHER = "fedcba9876543210fedcba9876543210";
/** What one page mutation may read or write, in documents: well inside Convex's per-mutation limits. */
const OPEN_BOUND = 4_096;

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

/**
 * The page of `team`'s issues past `rowId` as a device's local cursor names it: the row's id and
 * the index values it read, without its creation time.
 */
async function boundary(app: App, team: string, rowId: string, numItems: number) {
  const { answered, cost } = await app.page("u", {
    kind: "open",
    functionName: "app:issues",
    args: { team, paginationOpts: { numItems, cursor: null } },
    boundary: {
      rowId,
      values: [
        { field: "team", value: team },
        { field: "_id", value: rowId },
      ],
    },
  });
  const [page] = answered.pages;
  if (page === undefined) throw new Error("expected a page");
  return { page, answered, cost };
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

  test("a page past the first opens after the page it continues, and starts where it ended", async () => {
    const app = new App();
    await seed(app, ["a"], 100);
    const { page: first } = await open(app, "a");
    const { page: second } = await open(app, "a", first.continueCursor, first.pageId);
    const held = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    const one = held.find((page) => page._id === first.pageId);
    const two = held.find((page) => page._id === second.pageId);
    expect(hex(two?.lo ?? new ArrayBuffer(1))).toBe(hex(one?.hi ?? new ArrayBuffer(2)));
    expect(hex(two?.hi ?? new ArrayBuffer(0))).toBe("ff");
    expect(issues(first) + issues(second)).toBe(100);
  });

  test("a lone hosted cursor opens the rows past it, its coverage from the range's start", async () => {
    const app = new App();
    await seed(app, ["a"], 100);
    const { page: first } = await open(app, "a");
    const { page: lone } = await open(app, "a", first.continueCursor);
    const rows = await ordered(app, "a");
    expect(lone.members.filter((member) => member.table === "issues").map((m) => m.rowId)).toEqual(
      rows.slice(PAGE_ROWS),
    );
    const held = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    const page = held.find((each) => each._id === lone.pageId);
    expect(page?.cursor).toBe(first.continueCursor);
    expect(hex(page?.lo ?? new ArrayBuffer(1))).toBe("");
  });

  test("a lone local boundary opens exactly the rows past its row, its coverage from that row", async () => {
    const app = new App();
    await seed(app, ["a", "b"], 100);
    const { page: first } = await open(app, "a");
    const rows = await ordered(app, "a");
    const { page } = await boundary(app, "a", rows[PAGE_ROWS - 1] ?? "", PAGE_ROWS);
    expect(page.members.filter((member) => member.table === "issues").map((m) => m.rowId)).toEqual(
      rows.slice(PAGE_ROWS),
    );
    const held = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    const one = held.find((each) => each._id === first.pageId);
    const two = held.find((each) => each._id === page.pageId);
    expect(two?.cursor).toBeNull();
    expect(hex(two?.lo ?? new ArrayBuffer(1))).toBe(hex(one?.hi ?? new ArrayBuffer(2)));
    await app.write("u", { op: "add", count: 2 });
    await app.fan();
    const chain = [page.pageId];
    await drain(app, chain);
    expect(await tiled(app, chain)).toEqual((await ordered(app, "a")).slice(PAGE_ROWS));
  });

  test("a local boundary whose row left stands before every row holding its values: it repeats, never skips", async () => {
    const app = new App();
    await seed(app, ["a"], 10);
    const rows = await ordered(app, "a");
    await app.write("u", { op: "remove", id: rows[4] });
    const { page } = await boundary(app, "a", rows[4] ?? "", PAGE_ROWS);
    expect(page.members.filter((member) => member.table === "issues").map((m) => m.rowId)).toEqual(
      rows.filter((_, index) => index !== 4),
    );
  });

  /** Law (No cap): a boundary at any depth opens exactly the rows past it. */
  test("a local boundary past 4,096 rows opens exactly the rows past it", async () => {
    const app = new App();
    await seed(app, ["a"], 4_200);
    const rows = await ordered(app, "a");
    const { page } = await boundary(app, "a", rows[4_150] ?? "", PAGE_ROWS);
    expect(page.refused).toBeUndefined();
    expect(page.members.filter((member) => member.table === "issues").map((m) => m.rowId)).toEqual(
      rows.slice(4_151, 4_151 + PAGE_ROWS),
    );
  }, 120_000);

  /**
   * Law (Cost): resolving a local boundary reads the rows that share its index value and the page
   * it opens, never the rows before it: the same at 1x and 10x of them.
   */
  test("opening a local boundary reads the same at 1x and 10x the rows before it", async () => {
    const reads: number[] = [];
    for (const depth of [200, 2_000]) {
      const app = new App();
      await seed(app, ["a"], depth + 2 * PAGE_ROWS);
      const rows = await ordered(app, "a");
      const { page, cost } = await boundary(app, "a", rows[depth - 1] ?? "", 8);
      expect(
        page.members.filter((member) => member.table === "issues").map((m) => m.rowId),
      ).toEqual(rows.slice(depth, depth + 8));
      reads.push(cost.documentsRead);
    }
    expect(reads[1]).toBe(reads[0]);
  }, 120_000);

  test("a local boundary tiles exactly the rows past it: 200 and 2,000 rows read and write the same per row", async () => {
    const perRow: Array<{ read: number; written: number }> = [];
    for (const rows of [200, 2_000]) {
      const app = new App();
      await seed(app, ["a"], 100 + rows);
      const ids = await ordered(app, "a");
      const { answered, cost } = await boundary(app, "a", ids[99] ?? "", rows);
      const chain = answered.pages.map((page) => page.pageId);
      const costs = [cost, ...(await drain(app, chain))];
      expect(await tiled(app, chain)).toEqual(ids.slice(100));
      for (const each of costs) {
        expect(each.documentsRead).toBeLessThanOrEqual(OPEN_BOUND);
        expect(each.documentsWritten).toBeLessThanOrEqual(OPEN_BOUND);
      }
      const read = costs.reduce((sum, each) => sum + each.documentsRead, 0);
      const written = costs.reduce((sum, each) => sum + each.documentsWritten, 0);
      perRow.push({ read: read / rows, written: written / rows });
    }
    const [small, large] = perRow;
    expect(large?.read ?? Infinity).toBeLessThanOrEqual((small?.read ?? 0) + 0.1);
    expect(large?.written ?? Infinity).toBeLessThanOrEqual((small?.written ?? 0) + 0.1);
  }, 600_000);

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

  test("a re-run refused after reading its rows holds none, so the next answer carries every row", async () => {
    const app = new App();
    await seed(app, ["a"], 10);
    const { page } = await open(app, "a");
    const rerun = async () =>
      only((await app.page("u", { kind: "rerun", pageIds: [page.pageId] })).answered.pages);
    const title = async (value: string) =>
      await app.seed(async (ctx) => {
        const [first] = page.members.filter((member) => member.table === "issues");
        const id = ctx.db.normalizeId("issues", first?.rowId ?? "");
        if (id !== null) await ctx.db.patch("issues", id, { title: value });
      });
    await title("refuse");
    expect((await rerun()).refused).toMatch(/refused/);
    const [held] = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    expect(held?.members).toEqual([]);
    await title("kept");
    const answered = await rerun();
    expect(issues(answered)).toBe(10);
    expect(answered.changes.filter((change) => change.table === "issues")).toHaveLength(10);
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

  test("open: a first page past 2B rows answers the pieces a re-run split leaves, tiling the query in order", async () => {
    for (const [rows, numItems, sizes] of [
      [65, 65, [65]],
      [128, 128, [128]],
      [129, 129, [64, 65]],
      [300, 300, [64, 64, 64, 108]],
      [400, 129, [64, 65]],
      [90, 300, [90]],
    ] as const) {
      const app = new App();
      await seed(app, ["a"], rows);
      const { answered } = await app.page("u", {
        kind: "open",
        functionName: "app:issues",
        args: { team: "a", paginationOpts: { numItems, cursor: null } },
      });
      expect(answered.pages.map(issues)).toEqual(sizes);
      const query = await app.capture("u", "app:issues", {
        team: "a",
        paginationOpts: { numItems, cursor: null },
      });
      const ids = (page: PageResult) =>
        page.members.filter((member) => member.table === "issues").map((member) => member.rowId);
      expect(answered.pages.flatMap(ids)).toEqual(
        query.rows.filter((row) => row.table === "issues").map((row) => row.rowId),
      );
      const held = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
      const byId = new Map(held.map((page) => [page._id, page]));
      const chain = answered.pages.map((page) => byId.get(page.pageId));
      expect(chain.every((page) => page !== undefined && !page.dirty)).toBe(true);
      expect(chain[0]?.cursor).toBeNull();
      for (let index = 1; index < chain.length; index += 1) {
        expect(chain[index]?.cursor).toBe(chain[index - 1]?.endCursor);
        expect(hex(chain[index]?.lo ?? new ArrayBuffer(1))).toBe(
          hex(chain[index - 1]?.hi ?? new ArrayBuffer(2)),
        );
      }
      expect(chain.at(-1)?.endCursor).toBe(
        query.result.isDone ? null : query.result.continueCursor,
      );
      const last = answered.pages.at(-1);
      const rerun = await app.page("u", { kind: "rerun", pageIds: [last?.pageId ?? ""] });
      expect(rerun.answered.pages.map(issues)).toEqual([sizes.at(-1)]);
      expect(rerun.answered.pages[0]?.changes).toEqual([]);
    }
  }, 60_000);

  test("open: a done page grown to 300 rows re-runs into pieces no run of which asks more rows than the device did", async () => {
    const grown = new App();
    await seed(grown, ["a"], 10);
    const { page } = await open(grown, "a");
    await grown.seed(async (ctx) => {
      for (let row = 10; row < 300; row += 1) {
        await ctx.db.insert("issues", { team: "a", title: `a-${row}` });
      }
    });
    const rerun = await grown.page("u", { kind: "rerun", pageIds: [page.pageId] });
    expect(rerun.answered.pages.map(issues)).toEqual([64, 64, 64, 64, 44]);
  });

  test("open: a first page of 200 and 2,000 rows reads and writes the same per row, under every limit", async () => {
    const perRow: Array<{ read: number; written: number }> = [];
    for (const rows of [200, 2_000]) {
      const app = new App();
      await seed(app, ["a"], rows);
      const { answered, cost } = await app.page("u", {
        kind: "open",
        functionName: "app:issues",
        args: { team: "a", paginationOpts: { numItems: rows, cursor: null } },
      });
      expect(answered.pages.reduce((sum, page) => sum + issues(page), 0)).toBe(rows);
      // Every row once, the last piece's rows again, and a few documents per piece.
      const pieces = answered.pages.length;
      expect(cost.documentsRead).toBeLessThanOrEqual(rows + 2 * PAGE_ROWS + 8 * pieces);
      expect(cost.documentsWritten).toBeLessThanOrEqual(rows + 8 * pieces);
      expect(cost.documentsRead).toBeLessThanOrEqual(16_000);
      perRow.push({ read: cost.documentsRead / rows, written: cost.documentsWritten / rows });
    }
    const [small, large] = perRow;
    expect(large?.read).toBeLessThanOrEqual(small?.read ?? 0);
    expect(large?.written).toBeLessThanOrEqual(small?.written ?? 0);
  }, 120_000);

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

/** The replica's dirty pages re-run in inbox batches until the inbox reads empty, each answer's pieces put in place of the page they split from. */
async function drain(app: App, chain: string[], user = "u"): Promise<Cost[]> {
  const costs: Cost[] = [];
  for (;;) {
    const { pageIds } = await app.inbox(user);
    if (pageIds.length === 0) return costs;
    for (let start = 0; start < pageIds.length; start += PAGE_BATCH) {
      const { answered, cost } = await app.page(user, {
        kind: "rerun",
        pageIds: pageIds.slice(start, start + PAGE_BATCH),
      });
      costs.push(cost);
      let at = -1;
      for (const page of answered.pages) {
        const index = chain.indexOf(page.pageId);
        if (index >= 0) at = index;
        else chain.splice((at += 1), 0, page.pageId);
      }
    }
  }
}

/** A team's issue ids in `order`, read directly rather than through a capture's row bound. */
async function ordered(app: App, team: string, order: "asc" | "desc" = "asc"): Promise<string[]> {
  return await app.convex.run(async (ctx) =>
    (
      await ctx.db
        .query("issues")
        .withIndex("by_team", (q) => q.eq("team", team))
        .order(order)
        .collect()
    ).map((issue) => issue._id),
  );
}

/** The issue ids the pages of `chain` hold, in chain order. */
async function tiled(app: App, chain: readonly string[]): Promise<string[]> {
  const held = new Map(
    (await app.inspect<Held[]>("pages", { replicaId: REPLICA })).map((page) => [page._id, page]),
  );
  return chain.flatMap((id) =>
    (held.get(id)?.members ?? []).filter((member) => member.table === "issues").map((m) => m.id),
  );
}

/** One scale of the page cost gate: `rows` notes, the `HEAD` newest each edited `count` times. */
async function notes(rows: number, count: number) {
  const app = new App();
  for (let start = 0; start < rows; start += 500) {
    await app.as("u").run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">("app:note"), {
        updatedAt: start,
        count: Math.min(500, rows - start),
      });
    });
  }
  const head = await app.convex.run(async (ctx) =>
    (await ctx.db.query("notes").withIndex("by_updatedAt").order("desc").take(HEAD)).map(
      (note) => note._id,
    ),
  );
  for (let edit = 0; edit < count; edit += 1) {
    for (const id of head) {
      await app.as("u").run(async (ctx) => {
        await ctx.runMutation(makeFunctionReference<"mutation">("app:retitle"), {
          id,
          text: `e${edit}`,
        });
      });
    }
    await app.settle();
  }
  await app.fan();
  return app;
}

const HEAD = 8;
/** Title edits a scale adds: every one applied as it lands, so the gate compares history alone. */
const edits = (scale: number) => 32 * scale + 1;

describe("embedded:page cost", () => {
  /**
   * Law: a page costs what it returns. A head-of-list open, and the re-run a write at the head
   * dirties it into, read about the rows they return and their titles: the same over 1x and 10x
   * the rows below the head and 1x and 10x the edits each title has had, and never a sweep
   * of the table. Only the run a page answers with materializes its titles.
   */
  test("a head-of-list open and re-run cost the same beside 1x and 10x rows and title edits", async () => {
    const costs: Array<{ open: Cost; rerun: Cost }> = [];
    for (const scale of [1, 10]) {
      const app = await notes(300 * scale, edits(scale === 1 ? 1 : 10));
      const request = {
        kind: "open",
        functionName: "app:notes",
        args: { paginationOpts: { numItems: HEAD, cursor: null } },
      };
      const { answered, cost: open } = await app.page("u", request);
      const [page] = answered.pages;
      expect(page?.members.filter((member) => member.table === "notes")).toHaveLength(HEAD);
      await app.as("u").run(async (ctx) => {
        await ctx.runMutation(makeFunctionReference<"mutation">("app:note"), {
          updatedAt: 1_000_000,
          count: 1,
        });
      });
      await app.fan();
      const { pageIds } = await app.inbox("u");
      expect(pageIds).toEqual([page?.pageId]);
      const { cost: rerun } = await app.page("u", { kind: "rerun", pageIds });
      costs.push({ open, rerun });
    }
    console.log(JSON.stringify(costs));
    const [small, large] = costs;
    for (const kind of ["open", "rerun"] as const) {
      const read = (at: typeof small) => at?.[kind].documentsRead ?? Infinity;
      // A decade more history deepens each title's arena by a level or two: a log factor, never
      // a read that grows with the rows below the head or the edits folded away.
      expect(read(large), kind).toBeLessThanOrEqual(2 * read(small));
      expect(read(large), kind).toBeLessThan(32 * (HEAD + 1));
    }
  }, 1_800_000);
});

describe("embedded:page under unfolded history", () => {
  /**
   * Law: a page costs what it returns, whatever its rows' fields hold unfolded. A fold that has
   * not run yet (a deployment whose scheduled folds lag its writes) leaves each title a tail of
   * groups; a head-of-list open reads the same beside 1x and 10x that tail.
   */
  test("a head-of-list open costs the same beside 1x and 10x unfolded title edits", async () => {
    const reads: number[] = [];
    for (const scale of [1, 10]) {
      const app = new App();
      await app.as("u").run(async (ctx) => {
        await ctx.runMutation(makeFunctionReference<"mutation">("app:note"), {
          updatedAt: 0,
          count: 40,
        });
      });
      const head = await app.convex.run(async (ctx) =>
        (await ctx.db.query("notes").withIndex("by_updatedAt").order("desc").take(HEAD)).map(
          (note) => note._id,
        ),
      );
      for (let edit = 0; edit < 3 * scale; edit += 1)
        for (const id of head)
          await app.as("u").run(async (ctx) => {
            await ctx.runMutation(makeFunctionReference<"mutation">("app:retitle"), {
              id,
              text: `e${edit}`,
            });
          });
      const { cost } = await app.page("u", {
        kind: "open",
        functionName: "app:notes",
        args: { paginationOpts: { numItems: HEAD, cursor: null } },
      });
      reads.push(cost.documentsRead);
    }
    console.log(`unfolded head open reads ${JSON.stringify(reads)}`);
    const [small, large] = reads;
    expect(large).toBeLessThanOrEqual(2 * (small ?? 0));
  }, 1_800_000);
});

describe("embedded:page tiling", () => {
  test("a handler that branches on a collaborative value tiles its pages as its answer reads", async () => {
    const app = new App();
    await app.as("u").run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">("app:widen"), { count: 1 });
      await ctx.runMutation(makeFunctionReference<"mutation">("app:note"), {
        updatedAt: 0,
        count: 300,
      });
    });
    const [wide] = await app.convex.run(async (ctx) =>
      (await ctx.db.query("wide").withIndex("by_at").take(1)).map((row) => row._id),
    );
    await app.as("u").run(async (ctx) => {
      await ctx.runMutation(makeFunctionReference<"mutation">("app:touch"), { id: wide, edit: 1 });
    });
    await app.settle();
    const paginationOpts = { numItems: 300, cursor: null };
    const { answered } = await app.page("u", {
      kind: "open",
      functionName: "app:ordered",
      args: { paginationOpts },
    });
    const query = await app.capture("u", "app:ordered", { paginationOpts });
    const notes = (rows: Array<{ table: string; rowId: string }>) =>
      rows.filter((row) => row.table === "notes").map((row) => row.rowId);
    expect(answered.pages.length).toBeGreaterThan(1);
    expect(answered.pages.flatMap((page) => notes(page.members))).toEqual(notes(query.rows));
    // Every field is built for the handler, yet each row discloses only what it read: a field it
    // never read goes as a lazy manifest, never as its content.
    for (const row of query.rows) {
      const fields = record(record(row)?.fields) ?? {};
      const disclosed = record(row)?.disclosedFields;
      if (row.table === "notes") {
        expect(disclosed).toEqual([]);
        expect(fields).not.toHaveProperty("title");
      } else {
        expect(disclosed).toEqual(["f1"]);
        for (const field of ["f0", "f2", "f3", "f4", "f5", "f6", "f7"])
          expect(fields).not.toHaveProperty(field);
      }
    }
  }, 60_000);

  test("a paginated query read page by page holds its rows in order, and stays a full re-run through inserts, deletes and moves at page boundaries", async () => {
    const app = new App();
    await seed(app, ["a", "b"], 150);
    const chain: string[] = [];
    let cursor: string | null = null;
    let after: string | undefined;
    for (const numItems of [40, 40, 200]) {
      const { answered } = await app.page("u", {
        kind: "open",
        functionName: "app:issues",
        args: { team: "a", paginationOpts: { numItems, cursor } },
        ...(after === undefined ? {} : { after }),
      });
      chain.push(...answered.pages.map((page) => page.pageId));
      after = answered.pages.at(-1)?.pageId;
      cursor = answered.pages.at(-1)?.continueCursor ?? null;
    }
    const whole = async () => await ordered(app, "a");
    expect(await tiled(app, chain)).toEqual(await whole());
    const ends = async () => {
      const held = new Map(
        (await app.inspect<Held[]>("pages", { replicaId: REPLICA })).map((page) => [
          page._id,
          page,
        ]),
      );
      return chain.map((id) => held.get(id)?.members.at(-1)?.id ?? "");
    };
    const [first, second] = await ends();
    const [moved] = await ordered(app, "b");
    await app.write("u", { op: "remove", id: first });
    await app.write("u", { op: "move", id: second, team: "b" });
    await app.write("u", { op: "move", id: moved, team: "a" });
    await app.write("u", { op: "add", count: 3 });
    await app.fan();
    await drain(app, chain);
    expect(await tiled(app, chain)).toEqual(await whole());
    const [boundary] = await ends();
    await app.write("u", { op: "rename", id: boundary, title: "renamed" });
    await app.write("u", { op: "move", id: boundary, team: "b" });
    await app.write("u", { op: "add", count: 300 });
    await app.fan();
    await drain(app, chain);
    expect(await tiled(app, chain)).toEqual(await whole());
    const held = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    expect(held.every((page) => !page.dirty && issues(page) <= 2 * PAGE_ROWS)).toBe(true);
  }, 120_000);

  test("open: 2,000 and 20,000 rows open across bounded mutations, reading and writing the same per row", async () => {
    const perRow: Array<{ read: number; written: number }> = [];
    for (const rows of [2_000, 20_000]) {
      const app = new App();
      await seed(app, ["a"], rows);
      const { answered, cost } = await app.page("u", {
        kind: "open",
        functionName: "app:issues",
        args: { team: "a", paginationOpts: { numItems: rows, cursor: null } },
      });
      const chain = answered.pages.map((page) => page.pageId);
      const costs = [cost, ...(await drain(app, chain))];
      expect(await tiled(app, chain)).toEqual(await ordered(app, "a"));
      for (const each of costs) {
        expect(each.documentsRead).toBeLessThanOrEqual(OPEN_BOUND);
        expect(each.documentsWritten).toBeLessThanOrEqual(OPEN_BOUND);
      }
      const read = costs.reduce((sum, each) => sum + each.documentsRead, 0);
      const written = costs.reduce((sum, each) => sum + each.documentsWritten, 0);
      perRow.push({ read: read / rows, written: written / rows });
    }
    const [small, large] = perRow;
    expect(Math.abs((large?.read ?? 0) - (small?.read ?? 0))).toBeLessThanOrEqual(0.1);
    expect(Math.abs((large?.written ?? 0) - (small?.written ?? 0))).toBeLessThanOrEqual(0.1);
  }, 600_000);

  test("split: a pinned page grown by 200 and 2,000 rows re-tiles reading and writing the same per row", async () => {
    const perRow: Array<{ read: number; written: number }> = [];
    for (const growth of [200, 2_000]) {
      const app = new App();
      await seed(app, ["a"], 100);
      const { answered } = await app.page("u", {
        kind: "open",
        functionName: "app:issues",
        args: { team: "a", order: "desc", paginationOpts: { numItems: PAGE_ROWS, cursor: null } },
      });
      const chain = answered.pages.map((page) => page.pageId);
      const [pinned] = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
      expect(pinned?.endCursor).not.toBeNull();
      await app.write("u", { op: "add", count: growth });
      await app.fan();
      const costs = await drain(app, chain);
      for (const each of costs) {
        expect(each.documentsRead).toBeLessThanOrEqual(OPEN_BOUND);
        expect(each.documentsWritten).toBeLessThanOrEqual(OPEN_BOUND);
      }
      expect(await tiled(app, chain)).toEqual(
        (await ordered(app, "a", "desc")).slice(0, PAGE_ROWS + growth),
      );
      const read = costs.reduce((sum, each) => sum + each.documentsRead, 0);
      const written = costs.reduce((sum, each) => sum + each.documentsWritten, 0);
      perRow.push({ read: read / growth, written: written / growth });
    }
    const [small, large] = perRow;
    expect(large?.read ?? Infinity).toBeLessThanOrEqual((small?.read ?? 0) + 0.25);
    expect(large?.written ?? Infinity).toBeLessThanOrEqual((small?.written ?? 0) + 0.25);
  }, 300_000);
});
