import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test } from "vitest";

import { App, type PageResult, type Snapshot } from "../testkit/app";
import type { Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Scaling, type Shape } from "../testkit/scaling";

const replica = (index: number) => (index + 1).toString(16).padStart(32, "0");

type Held = { _id: string; dirty: boolean; endCursor: string | null };
type Holder = { topic: ArrayBuffer };

/** One device's view of its watched pages of team `a`'s issues: their order, members and rows. */
class Device {
  readonly chain: string[] = [];
  readonly members = new Map<string, string[]>();
  readonly rows = new Map<string, unknown>();
  /** A read taken at one snapshot and not yet held: what it read after, and what it answered. */
  inflight: { after: number; replaced?: string; read: Snapshot } | undefined;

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

  /** Reads the page after the last at this snapshot, while the chain continues. */
  async open(): Promise<void> {
    if (this.inflight !== undefined) return;
    const last = this.chain.at(-1);
    const held = await this.app.inspect<Held[]>("pages", { replicaId: this.replicaId });
    const tail = held.find((page) => page._id === last);
    if (last !== undefined && (tail === undefined || tail.endCursor === null)) return;
    const { answered } = await this.app.read(this.user, {
      kind: "open",
      replicaId: this.replicaId,
      functionName: "app:issues",
      args: { team: "a", paginationOpts: { numItems: 8, cursor: tail?.endCursor ?? null } },
      ...(last === undefined ? {} : { after: last }),
    });
    if (!("code" in answered)) this.inflight = { after: this.chain.length - 1, read: answered };
  }

  /** Holds the read in flight, and takes its answers up under the pages the hold named. */
  async hold(): Promise<void> {
    const inflight = this.inflight;
    if (inflight === undefined) return;
    this.inflight = undefined;
    const { answered } = await this.app.hold(this.user, inflight.read);
    if ("code" in answered) throw new Error("the epoch moved");
    const pages = inflight.read.pages.map((page, index) => {
      const slot = answered.held[index];
      return slot?.closed === true ? { ...page, ...slot } : { ...page, pageId: slot?.pageId ?? "" };
    });
    const after =
      inflight.replaced === undefined ? inflight.after : this.chain.indexOf(inflight.replaced) - 1;
    this.take(pages, after, inflight.replaced);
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
        if (this.inflight === undefined) {
          const { answered: read } = await this.app.read(this.user, {
            kind: "rerun",
            replicaId: this.replicaId,
            pageIds: [pageId],
          });
          if (!("code" in read)) this.inflight = { after: -1, replaced: pageId, read };
          await this.hold();
        }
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
        gs.arrays(gs.sampledFrom(["open", "hold", "watch", "write", "fan"] as const), {
          minSize: 1,
          maxSize: 30,
        }),
      );
      for (const step of steps) {
        const device = devices[tc.draw(gs.integers({ minValue: 0, maxValue: count - 1 }))];
        if (device === undefined) continue;
        if (step === "open") await device.open();
        else if (step === "hold") await device.hold();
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
          await device.hold();
          await device.open();
          await device.hold();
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
   * Law (Fan): a watched page registers no holder, so a write costs the fan the same however many
   * devices watch the page it reaches, and dirties none of their pages.
   */
  test("a write fans to no watched page: its fan costs the same whatever devices watch, as it scales", async () => {
    await new Scaling([Scaling.constant("devices", 1, 2)]).run(2, async (shape: Shape) => {
      const count = shape["devices"] ?? 0;
      const app = new App();
      await seed(app, 10, count);
      const devices = Array.from({ length: count }, (_, index) => new Device(app, index));
      for (const device of devices) {
        await device.open();
        await device.hold();
      }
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
      const after = await Promise.all(
        devices.map(
          async (device) => await app.inspect<Held[]>("pages", { replicaId: device.replicaId }),
        ),
      );
      expect(after.flat().filter((page) => page.dirty)).toEqual([]);
      return Object.fromEntries(
        fans.flatMap((cost, at) => [
          [`fan ${at} read`, cost.documentsRead],
          [`fan ${at} written`, cost.documentsWritten],
        ]),
      );
    });
  }, 600_000);

  /**
   * Law (Cost): a watch's re-run costs what the page returns: the documents it reads grow by a
   * log factor at most however many rows lie beyond the page, and a bounded number per returned
   * row.
   */
  test("a watch of a head page reads what it returns, whatever rows lie beyond it, as it scales", async () => {
    await new Scaling([Scaling.flat("rows", 100, 200)]).run(2, async (shape: Shape) => {
      const app = new App();
      await seed(app, shape["rows"] ?? 0, 1);
      const device = new Device(app, 0);
      await device.open();
      await device.hold();
      const [pageId] = device.chain;
      if (pageId === undefined) return expect.unreachable("a held page");
      const { cost } = await app.watch(device.user, pageId, device.replicaId);
      expect(cost.documentsRead).toBeLessThan(32 * 9);
      return { read: cost.documentsRead };
    });
  }, 600_000);

  /**
   * Law (Race): an open is a query and its hold writes only page records, so no mutation of the
   * page path reads the range a writer writes: the hold's reads stay the same however many rows
   * the range holds, and a write that lands between the read and the hold never makes the hold
   * retry.
   */
  test("a hold reads only page records, whatever rows the range holds, as it scales", async () => {
    await new Scaling([Scaling.constant("rows", 100, 200)]).run(2, async (shape: Shape) => {
      const app = new App();
      await seed(app, shape["rows"] ?? 0, 1);
      const { answered } = await app.read("u0", {
        kind: "open",
        replicaId: replica(0),
        functionName: "app:issues",
        args: { team: "a", paginationOpts: { numItems: 8, cursor: null } },
      });
      if ("code" in answered) return expect.unreachable("an open answers");
      await app.write("u0", { op: "add", title: "between" });
      const { cost } = await app.hold("u0", answered);
      expect(cost.documentsRead).toBeLessThan(16);
      return { read: cost.documentsRead };
    });
  }, 600_000);
});
