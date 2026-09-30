import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test } from "vitest";

import { App, type PageResult } from "../testkit/app";
import type { Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

const replica = (index: number) => (index + 1).toString(16).padStart(32, "0");

type Held = { _id: string; dirty: boolean; endCursor: string | null };
type Holder = { topic: ArrayBuffer };

/** One device's view of its watched pages of team `a`'s issues: their order, members and rows. */
class Device {
  readonly chain: string[] = [];
  readonly members = new Map<string, string[]>();
  readonly rows = new Map<string, unknown>();

  constructor(
    private readonly app: App,
    readonly index: number,
  ) {}

  get user(): string {
    return `u${this.index}`;
  }

  get replicaId(): string {
    return replica(this.index);
  }

  /** Opens the page after the last, watched, while the chain continues. */
  async open(): Promise<void> {
    const last = this.chain.at(-1);
    const held = await this.app.inspect<Held[]>("pages", { replicaId: this.replicaId });
    const tail = held.find((page) => page._id === last);
    if (last !== undefined && (tail === undefined || tail.endCursor === null)) return;
    const { answered } = await this.app.page(this.user, {
      kind: "open",
      replicaId: this.replicaId,
      functionName: "app:issues",
      args: { team: "a", paginationOpts: { numItems: 8, cursor: tail?.endCursor ?? null } },
      ...(last === undefined ? {} : { after: last }),
      watch: true,
    });
    this.take(answered.pages, this.chain.length - 1);
  }

  /**
   * Reads every held page's watch once, as a subscription answers it now, and re-runs a page
   * whose watch says it no longer fits one page.
   */
  async watch(): Promise<boolean> {
    let moved = false;
    for (const pageId of [...this.chain]) {
      const { answered } = await this.app.watch(this.user, pageId, this.replicaId);
      if ("code" in answered) throw new Error("the epoch moved");
      if (answered.split === true) {
        const rerun = await this.app.page(this.user, {
          kind: "rerun",
          replicaId: this.replicaId,
          pageIds: [pageId],
          watch: true,
        });
        this.take(rerun.answered.pages, this.chain.indexOf(pageId) - 1, pageId);
        moved = true;
        continue;
      }
      const before = JSON.stringify(this.members.get(pageId));
      this.take([answered], this.chain.indexOf(pageId) - 1, pageId);
      moved ||= JSON.stringify(this.members.get(pageId)) !== before;
    }
    return moved;
  }

  private take(pages: readonly PageResult[], after: number, replaced?: string): void {
    let at = after;
    for (const page of pages) {
      if (page.closed === true) {
        this.members.delete(page.pageId);
        this.chain.splice(this.chain.indexOf(page.pageId), 1);
        continue;
      }
      const found = this.chain.indexOf(page.pageId);
      if (found >= 0) at = found;
      else this.chain.splice((at += 1), 0, page.pageId);
      if (page.pageId === replaced) replaced = undefined;
      this.members.set(
        page.pageId,
        (page.members ?? []).filter((m) => m.table === "issues").map((m) => m.rowId),
      );
      for (const change of page.changes ?? []) {
        if ("fields" in change) this.rows.set(change.rowId, change.fields);
      }
    }
  }

  get listed(): string[] {
    return this.chain.flatMap((id) => this.members.get(id) ?? []);
  }
}

async function ordered(app: App): Promise<string[]> {
  return await app.convex.run(async (ctx) =>
    (
      await ctx.db
        .query("issues")
        .withIndex("by_team", (q) => q.eq("team", "a"))
        .collect()
    ).map((issue) => issue._id),
  );
}

async function seed(app: App, rows: number, devices: number): Promise<void> {
  await app.seed(async (ctx) => {
    for (let row = 0; row < rows; row += 1)
      await ctx.db.insert("issues", { team: "a", title: `${row}` });
    for (let index = 0; index < devices; index += 1) {
      await ctx.db.insert("members", { team: "a", user: `u${index}` });
    }
  });
}

describe("watched pages", () => {
  /**
   * Law (Converge): over drawn devices, rows, and interleavings of page opens, watch answers,
   * fan jobs and writes from a drawn head writer (inserts past the range's end, renames, deletes
   * and moves out of it), once writes stop every device's watched pages list exactly the range's
   * rows in order, each as the deployment holds it.
   */
  test("every device's watched pages converge on the range under a drawn head writer", async () => {
    await hegel.testAsync(async (tc) => {
      const app = new App();
      const count = tc.draw(gs.integers({ minValue: 1, maxValue: 4 }));
      await seed(app, tc.draw(gs.integers({ minValue: 0, maxValue: 40 })), count);
      const devices = Array.from({ length: count }, (_, index) => new Device(app, index));
      const steps = tc.draw(
        gs.arrays(gs.sampledFrom(["open", "watch", "write", "fan"] as const), {
          minSize: 1,
          maxSize: 30,
        }),
      );
      for (const step of steps) {
        const device = devices[tc.draw(gs.integers({ minValue: 0, maxValue: count - 1 }))];
        if (device === undefined) continue;
        if (step === "open") await device.open();
        else if (step === "watch") await device.watch();
        else if (step === "fan") {
          const [job] = await app.jobs();
          if (job !== undefined) await app.fanJob(job);
        } else {
          const rows = await ordered(app);
          const op = tc.draw(gs.sampledFrom(["add", "rename", "remove", "move"] as const));
          const id =
            rows[tc.draw(gs.integers({ minValue: 0, maxValue: Math.max(0, rows.length - 1) }))];
          await app.write(device.user, {
            op,
            ...(op === "move" ? { team: "b" } : {}),
            title: `w${steps.length}-${rows.length}`,
            ...(id === undefined ? {} : { id }),
          });
        }
      }
      await app.fan();
      const expected = await ordered(app);
      const current = await app.convex.run(
        async (ctx) => await Promise.all(expected.map(async (id) => await ctx.db.get(id as never))),
      );
      for (const device of devices) {
        for (let round = 0; round < 64; round += 1) {
          await device.open();
          if (!(await device.watch()) && device.listed.length >= expected.length) break;
        }
        expect(device.listed, `device ${device.index}`).toEqual(expected);
        for (const [index, id] of expected.entries()) {
          const held = device.rows.get(id) as { title?: unknown } | undefined;
          expect(held?.title, id).toBe((current[index] as { title?: unknown } | null)?.title);
        }
      }
    }, settings(30));
  }, 1_800_000);

  /**
   * Law (Fan): a watched page registers no holder, so a write costs the fan the same beside 1x
   * and 10x devices watching the page it reaches, and dirties none of their pages.
   */
  test("a write fans to no watched page: its fan costs the same beside 1x and 10x watching devices", async () => {
    const costs: Cost[][] = [];
    for (const count of [1, 10]) {
      const app = new App();
      await seed(app, 10, count);
      const devices = Array.from({ length: count }, (_, index) => new Device(app, index));
      for (const device of devices) await device.open();
      const pages = await Promise.all(
        devices.map(
          async (device) => await app.inspect<Held[]>("pages", { replicaId: device.replicaId }),
        ),
      );
      for (const held of pages.flat()) {
        expect(await app.inspect<Holder[]>("holders", { pageId: held._id })).toEqual([]);
      }
      const fans: Cost[] = [];
      for (let write = 0; write < 5; write += 1) {
        await app.write("u0", { op: "add", title: `hot-${write}` });
        fans.push(...(await app.fan()));
      }
      costs.push(fans);
      const after = await Promise.all(
        devices.map(
          async (device) => await app.inspect<Held[]>("pages", { replicaId: device.replicaId }),
        ),
      );
      expect(after.flat().filter((page) => page.dirty)).toEqual([]);
    }
    const [small, large] = costs;
    expect(large?.map((cost) => cost.documentsRead)).toEqual(
      small?.map((cost) => cost.documentsRead),
    );
    expect(large?.map((cost) => cost.documentsWritten)).toEqual(
      small?.map((cost) => cost.documentsWritten),
    );
  }, 600_000);

  /**
   * Law (Cost): a watch's re-run costs what the page returns: over 1x and 10x rows beyond the
   * page, the same documents read within a log factor, and a bounded number per returned row.
   */
  test("a watch of a head page reads the same beside 1x and 10x rows beyond it", async () => {
    const reads: number[] = [];
    for (const rows of [200, 2_000]) {
      const app = new App();
      await seed(app, rows, 1);
      const device = new Device(app, 0);
      await device.open();
      const [pageId] = device.chain;
      if (pageId === undefined) throw new Error("no page");
      const { cost } = await app.watch(device.user, pageId, device.replicaId);
      reads.push(cost.documentsRead);
    }
    const [small, large] = reads;
    expect(large).toBeLessThanOrEqual(2 * (small ?? 0));
    expect(large).toBeLessThan(32 * 9);
  }, 600_000);
});
