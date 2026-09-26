import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { FAN_RANGES } from "../../src/component/fan";
import { App, type PageResult } from "../testkit/app";
import type { Cost } from "../testkit/hosted";

type Held = { _id: string; dirty: boolean; members: Array<{ table: string; id: string }> };

const replica = (index: number) => (index + 1).toString(16).padStart(32, "0");

const total = (costs: readonly Cost[]) => ({
  jobs: costs.length,
  queries: costs.reduce((sum, cost) => sum + cost.queries, 0),
  documentsRead: costs.reduce((sum, cost) => sum + cost.documentsRead, 0),
  documentsWritten: costs.reduce((sum, cost) => sum + cost.documentsWritten, 0),
});

/** Team `a` with `rows` issues, and `replicas` members each holding its one page of them. */
async function held(app: App, replicas: number, rows = 10) {
  await app.seed(async (ctx) => {
    for (let row = 0; row < rows; row += 1)
      await ctx.db.insert("issues", { team: "a", title: `${row}` });
    for (let index = 0; index < replicas; index += 1) {
      await ctx.db.insert("members", { team: "a", user: `o${index}` });
    }
  });
  const pages: PageResult[] = [];
  for (let index = 0; index < replicas; index += 1) {
    const { answered } = await app.page(`o${index}`, {
      kind: "open",
      replicaId: replica(index),
      functionName: "app:issues",
      args: { team: "a", paginationOpts: { numItems: 64, cursor: null } },
    });
    pages.push(...answered.pages);
  }
  return pages;
}

async function dirty(app: App, replicas: number) {
  let count = 0;
  for (let index = 0; index < replicas; index += 1) {
    const pages = await app.inspect<Held[]>("pages", { replicaId: replica(index) });
    count += pages.filter((page) => page.dirty).length;
  }
  return count;
}

describe("rows.changed and rows.fan", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  test("write: the write transaction reads and writes no component document, and schedules one fan job per 1,024 rows", async () => {
    const costs: Record<string, Cost> = {};
    for (const replicas of [1, 10]) {
      for (const rows of [1, 10]) {
        const app = new App();
        await held(app, replicas);
        const cost = await app.write("o0", { op: "add", count: rows });
        // Each inserted row is read back once, in the app's own table, for its index keys.
        expect(cost.documentsWritten).toBe(rows);
        expect(cost.documentsRead).toBe(rows);
        expect(await app.jobs()).toHaveLength(1);
        costs[`${replicas}:${rows}`] = cost;
      }
    }
    expect(costs["10:1"]).toEqual(costs["1:1"]);
    expect(costs["10:10"]).toEqual(costs["1:10"]);
    const app = new App();
    await app.write("o0", { op: "add", count: 1_025 });
    expect(await app.jobs()).toHaveLength(2);
  }, 60_000);

  test("fan: work grows by the same amount per live replica on the topic, and each replica's page is dirtied", async () => {
    const work: Record<number, ReturnType<typeof total>> = {};
    for (const replicas of [1, 2, 10]) {
      const app = new App();
      await held(app, replicas);
      await app.write("o0", { op: "add" });
      work[replicas] = total(await app.fan());
      expect(await dirty(app, replicas)).toBe(replicas);
    }
    const one = work[1];
    const two = work[2];
    const ten = work[10];
    if (one === undefined || two === undefined || ten === undefined) throw new Error("unmeasured");
    for (const measure of ["queries", "documentsRead", "documentsWritten"] as const) {
      expect(ten[measure] - one[measure]).toBe(9 * (two[measure] - one[measure]));
      expect(ten[measure]).toBeLessThanOrEqual(10.5 * one[measure]);
    }
    expect(ten.jobs).toBe(1);
  }, 60_000);

  test("abandoned: after each topic's first hit, a write costs the same beside 1x and 10x offline replicas", async () => {
    const after: Record<number, Array<ReturnType<typeof total>>> = {};
    for (const replicas of [1, 10]) {
      const app = new App();
      await held(app, replicas);
      const writes: Array<ReturnType<typeof total>> = [];
      for (let write = 0; write < 100; write += 1) {
        await app.write("o0", { op: "add", title: `hot-${write}` });
        writes.push(total(await app.fan()));
      }
      expect(await dirty(app, replicas)).toBe(replicas);
      after[replicas] = writes.slice(1);
    }
    expect(after[10]).toEqual(after[1]);
  }, 120_000);

  test("limits: a fan past its budget hands the rest to the jobs it schedules, each under Convex's limits", async () => {
    const app = new App();
    const [page] = await held(app, 1);
    if (page === undefined) throw new Error("no page");
    const replicas = 2_500;
    await app.clone(page.pageId, 1, replicas - 1);
    await app.write("o0", { op: "add" });
    const costs = await app.fan();
    expect(costs.length).toBe(4);
    for (const cost of costs) {
      expect(cost.queries).toBeLessThanOrEqual(FAN_RANGES + 16);
      expect(cost.documentsRead).toBeLessThanOrEqual(4_000);
      expect(cost.documentsWritten).toBeLessThanOrEqual(2_000);
    }
    expect(await dirty(app, replicas)).toBe(replicas);
  }, 300_000);

  test("echo: a page open, re-run and close, and a fan job, schedule no fan job", async () => {
    const app = new App();
    const [page] = await held(app, 1);
    expect(await app.jobs()).toHaveLength(0);
    await app.write("o0", { op: "add" });
    const [job] = await app.jobs();
    if (job === undefined || page === undefined) throw new Error("no fan job");
    await app.fanJob(job);
    expect(await app.jobs()).toHaveLength(0);
    await app.page("o0", { kind: "rerun", replicaId: replica(0), pageIds: [page.pageId] });
    await app.page("o0", { kind: "close", replicaId: replica(0), pageId: page.pageId });
    expect(await app.jobs()).toHaveLength(0);
  }, 60_000);

  test("hot page: one row changed 1 or 10 times while its replica is offline marks its page dirty once", async () => {
    const work: Array<ReturnType<typeof total>> = [];
    for (const changes of [1, 10]) {
      const app = new App();
      const [page] = await held(app, 1);
      const issue = page?.members.find((member) => member.table === "issues")?.rowId;
      const costs: Cost[] = [];
      for (let change = 0; change < changes; change += 1) {
        await app.write("o0", { op: "rename", id: issue, title: `renamed-${change}` });
        costs.push(...(await app.fan()));
      }
      expect(await dirty(app, 1)).toBe(1);
      work.push({ ...total(costs.slice(0, 1)), jobs: 1 });
      // Every later change finds nothing left to delete or mark.
      expect(total(costs.slice(1)).documentsWritten).toBe(0);
    }
    expect(work[1]).toEqual(work[0]);
    // The row's own holder and the range holder containing it are deleted; the page is marked once.
    expect(work[0]?.documentsWritten).toBe(3);
  }, 60_000);

  test("a read of a whole prefix is found beside the same replica's paged windows below the key", async () => {
    const app = new App();
    await held(app, 1);
    const open = async (functionName: string, args: Record<string, unknown>, after?: string) =>
      (
        await app.page("o0", {
          kind: "open",
          replicaId: replica(0),
          functionName,
          args,
          ...(after === undefined ? {} : { after }),
        })
      ).answered.pages[0];
    const first = await open("app:issues", {
      team: "a",
      paginationOpts: { numItems: 3, cursor: null },
    });
    const second = await open(
      "app:issues",
      { team: "a", paginationOpts: { numItems: 3, cursor: first?.continueCursor ?? null } },
      first?.pageId,
    );
    const whole = await open("app:everything", { team: "a" });
    const pages = await app.inspect<Held[]>("pages", { replicaId: replica(0) });
    for (const page of pages) {
      if (page.dirty) continue;
      await app.page("o0", { kind: "rerun", replicaId: replica(0), pageIds: [page._id] });
    }
    await app.write("o0", { op: "add" });
    await app.fan();
    const dirtied = (await app.inspect<Held[]>("pages", { replicaId: replica(0) }))
      .filter((page) => page.dirty)
      .map((page) => page._id);
    // The new row sorts past both windows; only the whole read and the open-ended page cover it.
    expect(dirtied).toContain(whole?.pageId);
    expect(dirtied).not.toContain(first?.pageId);
    expect(dirtied).not.toContain(second?.pageId);
  }, 60_000);

  test("revocation: a removed membership makes the page refused, keeping what it read; a later grant dirties it again", async () => {
    const app = new App();
    const [page] = await held(app, 1);
    if (page === undefined) throw new Error("no page");
    const rerun = async () =>
      (await app.page("o0", { kind: "rerun", replicaId: replica(0), pageIds: [page.pageId] }))
        .answered.pages;
    await app.write("o0", { op: "leave" });
    await app.fan();
    expect(await dirty(app, 1)).toBe(1);
    const [refused] = await rerun();
    expect(refused?.refused).toMatch(/not a member/);
    expect(refused?.removed).toHaveLength(11);
    const holders = await app.inspect<unknown[]>("holders", { pageId: page.pageId });
    // Only the membership range read before the throw.
    expect(holders).toHaveLength(1);
    expect(await dirty(app, 1)).toBe(0);
    await app.write("o0", { op: "join" });
    await app.fan();
    expect(await dirty(app, 1)).toBe(1);
    const [granted] = await rerun();
    expect(granted?.refused).toBeUndefined();
    expect(granted?.members.filter((member) => member.table === "issues")).toHaveLength(10);
  }, 60_000);
});
