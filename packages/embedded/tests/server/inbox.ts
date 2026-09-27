import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { App, REPLICA } from "../testkit/app";
import type { Cost } from "../testkit/hosted";

type Held = { _id: string; _creationTime: number; dirty: boolean };

const BATCH = 6;

/**
 * The inbox subscription as Convex keeps it: its read set is the replica's dirty range up to the
 * last page it returned, and a transaction that changes a document there re-runs it once.
 */
class Subscription {
  reruns = 0;
  #seen = "";

  constructor(private readonly app: App) {}

  async open(): Promise<void> {
    this.#seen = await this.#read();
  }

  async observe(): Promise<void> {
    const read = await this.#read();
    if (read !== this.#seen) this.reruns += 1;
    this.#seen = read;
  }

  async #read(): Promise<string> {
    const pages = await this.app.inspect<Held[]>("pages", { replicaId: REPLICA });
    return JSON.stringify(pages.filter((page) => page.dirty).slice(0, 64));
  }
}

/** Team `a`'s issues held by the replica as `pages` pages of `per` rows, each opened after the last. */
async function tiled(app: App, pages: number, per: number, others = 0) {
  const ids = await app.convex.run(async (ctx) => {
    const issues: string[] = [];
    for (let row = 0; row < pages * per; row += 1) {
      issues.push(await ctx.db.insert("issues", { team: "a", title: `${row}` }));
    }
    const elsewhere: string[] = [];
    for (let row = 0; row < others; row += 1) {
      elsewhere.push(await ctx.db.insert("issues", { team: "b", title: `${row}` }));
    }
    await ctx.db.insert("members", { team: "a", user: "u0" });
    return { issues, elsewhere };
  });
  let after: string | undefined;
  let cursor: string | null = null;
  for (let index = 0; index < pages; index += 1) {
    const { answered } = await app.page("u0", {
      kind: "open",
      functionName: "app:issues",
      args: { team: "a", paginationOpts: { numItems: per, cursor } },
      ...(after === undefined ? {} : { after }),
    });
    const [page] = answered.pages;
    if (page === undefined) throw new Error("no page");
    after = page.pageId;
    cursor = page.continueCursor;
  }
  return ids;
}

/** The device's pull lane: read the inbox, re-run what it lists in batches, until it is empty. */
async function drain(app: App, subscription: Subscription) {
  const reruns: Cost[] = [];
  let pages = 0;
  for (;;) {
    const { pageIds } = await app.inbox("u0");
    if (pageIds.length === 0) break;
    for (let start = 0; start < pageIds.length; start += BATCH) {
      const batch = pageIds.slice(start, start + BATCH);
      const { cost } = await app.page("u0", { kind: "rerun", pageIds: batch });
      reruns.push(cost);
      pages += batch.length;
      await subscription.observe();
    }
  }
  return {
    calls: reruns.length,
    pages,
    queries: reruns.reduce((sum, cost) => sum + cost.queries, 0),
    documentsRead: reruns.reduce((sum, cost) => sum + cost.documentsRead, 0),
    bytesRead: reruns.reduce((sum, cost) => sum + cost.bytesRead, 0),
  };
}

describe("the inbox", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  test("tail: one change re-runs one page, and the inbox re-runs twice, beside 1x and 10x held data", async () => {
    const measured = [];
    for (const scale of [1, 10]) {
      const app = new App();
      const { issues } = await tiled(app, 10 * scale, 10);
      const subscription = new Subscription(app);
      await subscription.open();
      await app.write("u0", { op: "rename", id: issues[25], title: "renamed" });
      await app.fan();
      await subscription.observe();
      const drained = await drain(app, subscription);
      measured.push({ ...drained, inbox: subscription.reruns });
    }
    expect(measured[0]).toMatchObject({ calls: 1, pages: 1, inbox: 2 });
    expect(measured[1]).toEqual(measured[0]);
  }, 120_000);

  test("subscriptions: beside 1k and 10k held pages the inbox reads one range and the epoch, and each change re-runs it once", async () => {
    const measured = [];
    for (const held of [1_000, 10_000]) {
      const app = new App();
      const { issues } = await tiled(app, 1, 10);
      await app.fill("u0", REPLICA, held - 1);
      const subscription = new Subscription(app);
      await subscription.open();
      const quiet = await app.inbox("u0");
      await app.write("u0", { op: "rename", id: issues[3], title: "renamed" });
      await app.fan();
      await subscription.observe();
      const dirty = await app.inbox("u0");
      measured.push({ quiet: quiet.cost, dirty: dirty.cost, listed: dirty.pageIds.length });
      expect(subscription.reruns).toBe(1);
    }
    expect(measured[0]?.quiet.queries).toBe(2);
    expect(measured[0]?.listed).toBe(1);
    expect(measured[1]).toEqual(measured[0]);
  }, 300_000);

  test("crowding: the replica id's dirty pages under 1x and 10x of another identity leave its own dirty page listed at one read", async () => {
    const measured = [];
    for (const others of [100, 1_000]) {
      const app = new App();
      await app.fill("u1", REPLICA, others, true);
      const { issues } = await tiled(app, 2, 5);
      await app.write("u0", { op: "rename", id: issues[7], title: "renamed" });
      await app.fan();
      const dirty = await app.inbox("u0");
      measured.push({ listed: dirty.pageIds.length, cost: dirty.cost });
    }
    expect(measured[0]).toMatchObject({ listed: 1, cost: { documentsRead: 1 } });
    expect(measured[1]).toEqual(measured[0]);
  }, 300_000);

  test("reconnect: offline across 10^3 and 10^4 commits that leave the same 8 pages dirty, the re-runs read the same", async () => {
    const DIRTY = 8;
    const measured = [];
    for (const commits of [1_000, 10_000]) {
      const app = new App();
      const { issues, elsewhere } = await tiled(app, 20, 5, 10);
      for (let commit = 0; commit < commits; commit += 1) {
        const id =
          commit % 2 === 0
            ? issues[((commit / 2) % DIRTY) * 5]
            : elsewhere[Math.floor(commit / 2) % elsewhere.length];
        await app.write("u1", { op: "rename", id, title: "renamed" });
        await app.fanRecent();
      }
      const subscription = new Subscription(app);
      await subscription.open();
      measured.push(await drain(app, subscription));
    }
    expect(measured[0]).toMatchObject({ calls: Math.ceil(DIRTY / BATCH), pages: DIRTY });
    expect(measured[1]).toEqual(measured[0]);
  }, 600_000);
});
