import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { App, REPLICA } from "../testkit/app";
import type { Cost } from "../testkit/hosted";
import { Scaling } from "../testkit/scaling";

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

  test("tail: one change re-runs one page, and the inbox re-runs twice, whatever the held data, as it scales", async () => {
    await new Scaling([Scaling.constant("scale", 1, 2)]).run(2, async (shape) => {
      const app = new App();
      const { issues } = await tiled(app, 10 * (shape["scale"] ?? 0), 10);
      const subscription = new Subscription(app);
      await subscription.open();
      await app.write("u0", { op: "rename", id: issues[25], title: "renamed" });
      await app.fan();
      await subscription.observe();
      const drained = { ...(await drain(app, subscription)), inbox: subscription.reruns };
      expect(drained).toMatchObject({ calls: 1, pages: 1, inbox: 2 });
      return drained;
    });
  }, 240_000);

  test("subscriptions: whatever the pages held, the inbox reads one range and the epoch, and each change re-runs it once, as it scales", async () => {
    await new Scaling([Scaling.constant("held", 500, 1_000)]).run(2, async (shape) => {
      const app = new App();
      const { issues } = await tiled(app, 1, 10);
      await app.fill("u0", REPLICA, (shape["held"] ?? 0) - 1);
      const subscription = new Subscription(app);
      await subscription.open();
      const quiet = await app.inbox("u0");
      await app.write("u0", { op: "rename", id: issues[3], title: "renamed" });
      await app.fan();
      await subscription.observe();
      const dirty = await app.inbox("u0");
      expect(subscription.reruns).toBe(1);
      expect(quiet.cost.queries).toBe(2);
      expect(dirty.pageIds).toHaveLength(1);
      return {
        ...Scaling.named("quiet", quiet.cost),
        ...Scaling.named("dirty", dirty.cost),
        listed: dirty.pageIds.length,
      };
    });
  }, 600_000);

  test("crowding: another identity's dirty pages leave the replica id's own dirty page listed at one read, as it scales", async () => {
    await new Scaling([Scaling.constant("others", 50, 100)]).run(2, async (shape) => {
      const app = new App();
      await app.fill("u1", REPLICA, shape["others"] ?? 0, true);
      const { issues } = await tiled(app, 2, 5);
      await app.write("u0", { op: "rename", id: issues[7], title: "renamed" });
      await app.fan();
      const dirty = await app.inbox("u0");
      expect({ listed: dirty.pageIds.length, read: dirty.cost.documentsRead }).toEqual({
        listed: 1,
        read: 1,
      });
      return { listed: dirty.pageIds.length, ...Scaling.named("dirty", dirty.cost) };
    });
  }, 600_000);

  test("reconnect: offline across commits that leave the same 8 pages dirty, the re-runs read the same, as it scales", async () => {
    const DIRTY = 8;
    await new Scaling([Scaling.constant("commits", 500, 1_000)]).run(2, async (shape) => {
      const app = new App();
      const { issues, elsewhere } = await tiled(app, 20, 5, 10);
      for (let commit = 0; commit < (shape["commits"] ?? 0); commit += 1) {
        const id =
          commit % 2 === 0
            ? issues[((commit / 2) % DIRTY) * 5]
            : elsewhere[Math.floor(commit / 2) % elsewhere.length];
        await app.write("u1", { op: "rename", id, title: "renamed" });
        await app.fanRecent();
      }
      const subscription = new Subscription(app);
      await subscription.open();
      const drained = await drain(app, subscription);
      expect(drained).toMatchObject({ calls: Math.ceil(DIRTY / BATCH), pages: DIRTY });
      return drained;
    });
  }, 1_200_000);
});
