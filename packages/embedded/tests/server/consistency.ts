import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { App, type PageResult } from "../testkit/app";
import { settings } from "../testkit/merge/history";

type Held = { _id: string; dirty: boolean; endCursor: string | null };

const TEAMS = ["a", "b"] as const;
const USERS = ["u0", "u1"] as const;
const replica = (user: string) => `${user === "u0" ? 1 : 2}`.padStart(32, "0");

/**
 * One replica per user, each holding up to two tilings of each team's issues in each order, so
 * one replica's windows on a topic overlap.
 */
class Device {
  readonly tilings = new Map<string, string[]>();
  /** Whether each page's last answer was a refusal. */
  readonly refused = new Map<string, boolean>();

  constructor(
    private readonly app: App,
    readonly user: string,
  ) {}

  async held(): Promise<Held[]> {
    return await this.app.inspect<Held[]>("pages", { replicaId: replica(this.user) });
  }

  async open(team: string, order: "asc" | "desc", slot: number, numItems: number): Promise<void> {
    const name = `${team}:${order}:${slot}`;
    const tiling = this.tilings.get(name) ?? [];
    const last = tiling.at(-1);
    let cursor: string | null = null;
    if (last !== undefined) {
      const page = (await this.held()).find((each) => each._id === last);
      if (page?.endCursor === null || page === undefined) return;
      cursor = page.endCursor;
    }
    const { answered } = await this.app.page(this.user, {
      kind: "open",
      replicaId: replica(this.user),
      functionName: "app:issues",
      args: { team, order, paginationOpts: { numItems, cursor } },
      ...(last === undefined ? {} : { after: last }),
    });
    for (const page of answered.pages) this.#answered(page);
    this.tilings.set(name, [...tiling, ...answered.pages.map((page) => page.pageId)]);
  }

  async whole(team: string): Promise<void> {
    const { answered } = await this.app.page(this.user, {
      kind: "open",
      replicaId: replica(this.user),
      functionName: "app:everything",
      args: { team },
    });
    for (const page of answered.pages) this.#answered(page);
  }

  async close(pageId: string): Promise<void> {
    await this.app.page(this.user, { kind: "close", replicaId: replica(this.user), pageId });
    for (const [name, tiling] of this.tilings) {
      this.tilings.set(
        name,
        tiling.filter((id) => id !== pageId),
      );
    }
  }

  async rerun(pageIds: readonly string[]): Promise<PageResult[]> {
    const { answered } = await this.app.page(this.user, {
      kind: "rerun",
      replicaId: replica(this.user),
      pageIds,
    });
    for (const page of answered.pages) this.#answered(page);
    return answered.pages;
  }

  #answered(page: PageResult): void {
    if (page.pending !== true && page.closed !== true) {
      this.refused.set(page.pageId, page.refused !== undefined);
    }
  }
}

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

test("at fan quiescence every page whose re-run would differ is dirty, over drawn writes, overlapping paged tilings, whole opens, closes, revocations and fan orders, and once the inbox reads empty every held page is what a full re-run answers", async () => {
  await hegel.testAsync(async (tc) => {
    const app = new App();
    await app.seed(async (ctx) => {
      await ctx.db.insert("members", { team: "a", user: "u0" });
      await ctx.db.insert("members", { team: "a", user: "u1" });
      await ctx.db.insert("members", { team: "b", user: "u1" });
      // Interleaved, so a move lands between a team's rows rather than past them.
      for (let row = 0; row < 6; row += 1) {
        for (const team of TEAMS) await ctx.db.insert("issues", { team, title: `${row}` });
      }
    });
    const devices = USERS.map((user) => new Device(app, user));
    const issues = async () =>
      await app.convex.run(async (ctx) =>
        (await ctx.db.query("issues").collect()).map((issue) => issue._id),
      );
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 32 }));
    for (let step = 0; step < steps; step += 1) {
      const device = tc.draw(gs.sampledFrom(devices));
      const team = tc.draw(gs.sampledFrom([...TEAMS]));
      const op = tc.draw(
        gs.sampledFrom([
          "open",
          "open",
          "whole",
          "close",
          "rerun",
          "fan",
          "add",
          "rename",
          "move",
          "remove",
          "leave",
          "join",
        ] as const),
      );
      if (op === "open") {
        const order = tc.draw(gs.sampledFrom(["asc", "desc"] as const));
        const slot = tc.draw(gs.integers({ minValue: 0, maxValue: 1 }));
        const pages = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
        for (let page = 0; page < pages; page += 1) {
          await device.open(team, order, slot, tc.draw(gs.integers({ minValue: 1, maxValue: 3 })));
        }
      } else if (op === "whole") {
        await device.whole(team);
      } else if (op === "close") {
        const held = await device.held();
        if (held.length > 0) await device.close(tc.draw(gs.sampledFrom(held))._id);
      } else if (op === "rerun") {
        const dirty = (await device.held()).filter((page) => page.dirty);
        if (dirty.length > 0) await device.rerun(dirty.slice(0, 6).map((page) => page._id));
      } else if (op === "fan") {
        const jobs = await app.jobs();
        if (jobs.length > 0) await app.fanJob(tc.draw(gs.sampledFrom(jobs)));
      } else if (op === "add") {
        await app.write(device.user, { op: "add", team });
      } else if (op === "leave" || op === "join") {
        await app.write(device.user, { op, team });
      } else {
        const ids = await issues();
        if (ids.length === 0) continue;
        const id = tc.draw(gs.sampledFrom(ids));
        await app.write(device.user, {
          op,
          id,
          team,
          title: `${op}-${step}`,
        });
      }
    }
    await app.fan();
    const identical = async (device: Device, page: Held) => {
      const refused = device.refused.get(page._id);
      const [rerun] = await device.rerun([page._id]);
      const differs =
        rerun === undefined ||
        (rerun.refused !== undefined) !== refused ||
        (rerun.refused === undefined && (rerun.changes.length > 0 || rerun.removed.length > 0));
      expect(differs, `clean page ${page._id} of ${device.user} re-ran differently`).toBe(false);
    };
    for (const device of devices) {
      for (const page of await device.held()) {
        if (page.dirty) continue;
        await identical(device, page);
      }
    }
    // The pull lane: once the inbox reads empty, every held page is what a full re-run answers.
    for (const device of devices) {
      for (;;) {
        const { pageIds } = await app.inbox(device.user, replica(device.user));
        if (pageIds.length === 0) break;
        for (let start = 0; start < pageIds.length; start += 6) {
          await device.rerun(pageIds.slice(start, start + 6));
        }
      }
      for (const page of await device.held()) {
        expect(page.dirty).toBe(false);
        await identical(device, page);
      }
    }
  }, settings(300));
}, 300_000);
