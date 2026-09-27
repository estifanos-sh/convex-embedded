import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { COLLECT_DOCUMENTS } from "../../src/component/collection";
import { App, REPLICA } from "../testkit/app";
import type { Cost } from "../testkit/hosted";

type Held = { _id: string; epoch: number; dirty: boolean };

const OTHER = "fedcba9876543210fedcba9876543210";

/** Team `a`'s issues held by `replicaId` as `pages` pages of `per` rows, each opened after the last. */
async function tiled(app: App, pages: number, per: number, replicaId = REPLICA, epoch = 0) {
  let after: string | undefined;
  let cursor: string | null = null;
  for (let index = 0; index < pages; index += 1) {
    const { answered } = await app.page("u0", {
      kind: "open",
      replicaId,
      epoch,
      functionName: "app:issues",
      args: { team: "a", paginationOpts: { numItems: per, cursor } },
      ...(after === undefined ? {} : { after }),
    });
    const [page] = answered.pages;
    if (page === undefined) throw new Error("no page");
    after = page.pageId;
    cursor = page.continueCursor;
  }
}

async function seed(app: App, rows: number) {
  await app.seed(async (ctx) => {
    for (let row = 0; row < rows; row += 1) {
      await ctx.db.insert("issues", { team: "a", title: `${row}` });
    }
    await ctx.db.insert("members", { team: "a", user: "u0" });
  });
}

/**
 * Counts the clock reads the embedded source makes itself while `body` runs; the scheduler's own
 * reads, which only place a job, are Convex's.
 */
async function clocked<T>(body: () => Promise<T>): Promise<{ value: T; reads: number }> {
  let reads = 0;
  const now = Date.now.bind(Date);
  const spy = vi.spyOn(Date, "now").mockImplementation(() => {
    const caller = new Error().stack?.split("\n")[3] ?? "";
    if (caller.includes("/packages/embedded/src/")) reads += 1;
    return now();
  });
  try {
    return { value: await body(), reads };
  } finally {
    spy.mockRestore();
  }
}

const summed = (costs: readonly Cost[]) => ({
  slices: costs.length,
  documentsRead: costs.reduce((sum, cost) => sum + cost.documentsRead, 0),
  documentsWritten: costs.reduce((sum, cost) => sum + cost.documentsWritten, 0),
});

/** Each slice within its budget: a delete reads the document it deletes, so reads are twice it. */
function bounded(costs: readonly Cost[]) {
  for (const cost of costs) {
    expect(cost.documentsRead).toBeLessThanOrEqual(2 * COLLECT_DOCUMENTS + 2);
    expect(cost.documentsWritten).toBeLessThanOrEqual(COLLECT_DOCUMENTS + 1);
    expect(cost.queries).toBeLessThanOrEqual(4_096);
  }
}

describe("row-sync collection", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  test("removal: a cleared store's replica is removed in bounded slices, linear in 1x and 10x of its pages, with no clock read", async () => {
    const measured = [];
    for (const pages of [30, 300]) {
      const app = new App();
      await seed(app, pages * 10);
      await tiled(app, pages, 10);
      await tiled(app, 2, 10, OTHER);
      const held = await app.inspect<number>("holdersOf", { replicaId: REPLICA });
      const { answered } = await app.page("u0", { kind: "remove" });
      expect(answered.pages).toEqual([]);
      const { value: costs, reads } = await clocked(() => app.drain("rows:collect"));
      expect(reads).toBe(0);
      bounded(costs);
      expect(await app.inspect<Held[]>("pages", { replicaId: REPLICA })).toEqual([]);
      expect(await app.inspect<number>("holdersOf", { replicaId: REPLICA })).toBe(0);
      expect(await app.inspect<Held[]>("pages", { replicaId: OTHER })).toHaveLength(2);
      measured.push({ held: held + pages, ...summed(costs) });
    }
    const [small, large] = measured;
    if (small === undefined || large === undefined) throw new Error("unmeasured");
    // Every page and holder is read and deleted once, and nothing else is.
    expect(small.documentsWritten).toBe(small.held);
    expect(large.documentsWritten).toBe(large.held);
    expect(large.documentsRead / large.held).toBeLessThanOrEqual(
      (small.documentsRead / small.held) * 1.05,
    );
    expect(large.slices).toBeGreaterThan(1);
  }, 600_000);

  test("removal names only the caller's own pages: another identity's pages under the replica id stay", async () => {
    const app = new App();
    await seed(app, 20);
    await tiled(app, 2, 10);
    await app.fill("u1", REPLICA, 5);
    await app.page("u1", { kind: "remove" });
    await app.drain("rows:collect");
    const left = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    expect(left).toHaveLength(2);
  }, 120_000);

  test("rotate: every page of the old epoch is collected in bounded slices, linear in 1x and 10x of the rows held, with no clock read", async () => {
    const measured = [];
    for (const pages of [20, 200]) {
      const app = new App();
      await seed(app, pages * 10);
      await tiled(app, pages / 2, 10);
      await tiled(app, pages / 2, 10, OTHER);
      const held =
        pages +
        (await app.inspect<number>("holdersOf", { replicaId: REPLICA })) +
        (await app.inspect<number>("holdersOf", { replicaId: OTHER }));
      const { value, reads } = await clocked(async () => {
        const rotated = await app.operate<number>("rows/rotate", {});
        return { rotated, costs: await app.drain("rows:collect") };
      });
      expect(reads).toBe(0);
      expect(value.rotated.result).not.toBe(0);
      bounded(value.costs);
      expect(await app.inspect<Held[]>("pages", { replicaId: REPLICA })).toEqual([]);
      expect(await app.inspect<Held[]>("pages", { replicaId: OTHER })).toEqual([]);
      measured.push({ held, ...summed(value.costs) });
    }
    const [small, large] = measured;
    if (small === undefined || large === undefined) throw new Error("unmeasured");
    expect(small.documentsWritten).toBe(small.held);
    expect(large.documentsWritten).toBe(large.held);
    expect(large.documentsRead / large.held).toBeLessThanOrEqual(
      (small.documentsRead / small.held) * 1.05,
    );
  }, 600_000);

  test("rebase: a replica behind the epoch is answered EMBEDDED_REBASE by its inbox and its pages, and opens again at the new one", async () => {
    const app = new App();
    await seed(app, 20);
    await tiled(app, 2, 10);
    const { result: epoch } = await app.operate<number>("rows/rotate", {});
    const listed = await app.listed("u0");
    expect(listed.answered).toEqual({ code: "EMBEDDED_REBASE", epoch });
    const [held] = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    for (const request of [
      { kind: "rerun", pageIds: [held?._id] },
      { kind: "close", pageId: held?._id },
      {
        kind: "open",
        functionName: "app:issues",
        args: { team: "a", paginationOpts: { numItems: 10, cursor: null } },
      },
    ]) {
      const { answered } = await app.answer("u0", request);
      expect(answered).toEqual({ code: "EMBEDDED_REBASE", epoch });
    }
    await tiled(app, 1, 64, REPLICA, epoch);
    const reopened = await app.inbox("u0", REPLICA, epoch);
    expect(reopened.pageIds).toEqual([]);
    await app.write("u0", { op: "add" });
    await app.fan();
    expect((await app.inbox("u0", REPLICA, epoch)).pageIds).toHaveLength(1);
    await app.drain("rows:collect");
    const left = await app.inspect<Held[]>("pages", { replicaId: REPLICA });
    expect(left.map((page) => page.epoch)).toEqual([epoch]);
  }, 120_000);
});
