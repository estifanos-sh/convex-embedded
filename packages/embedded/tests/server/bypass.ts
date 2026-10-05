import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";

import { TOUCH_HOLDERS } from "../../src/component/fan";
import { App, REPLICA } from "../testkit/app";
import type { Cost } from "../testkit/hosted";
import { Scaling } from "../testkit/scaling";

const replica = (index: number) => (index + 1).toString(16).padStart(32, "0");

/**
 * Team `a` with `rows` issues and `replicas` members, each holding one page of them; the first
 * replica is `REPLICA`.
 */
async function held(app: App, replicas: number, rows: number) {
  const ids = await app.convex.run(async (ctx) => {
    const issues: string[] = [];
    for (let row = 0; row < rows; row += 1) {
      issues.push(await ctx.db.insert("issues", { team: "a", title: `${row}` }));
    }
    for (let index = 0; index < replicas; index += 1) {
      await ctx.db.insert("members", { team: "a", user: `o${index}` });
    }
    return issues;
  });
  for (let index = 0; index < replicas; index += 1) {
    await app.page(`o${index}`, {
      kind: "open",
      replicaId: index === 0 ? REPLICA : replica(index),
      functionName: "app:issues",
      args: { team: "a", paginationOpts: { numItems: 64, cursor: null } },
    });
  }
  return ids;
}

describe("writes that bypass the replicated builders", () => {
  beforeEach(() => {
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  test("bypass: a raw write is not delivered before rows.touch of its table, and is delivered after it", async () => {
    const app = new App();
    const issues = await held(app, 1, 10);
    const renamed = issues[3];
    if (renamed === undefined) throw new Error("no issue");
    await app.seed(async (ctx) => {
      await ctx.db.patch("issues", renamed as never, { title: "bypassed" });
    });
    await app.fan();
    expect((await app.inbox("o0")).pageIds).toEqual([]);
    await app.operate("rows/touch", { table: "issues" });
    await app.drain("rows:touch");
    const touched = await app.inbox("o0");
    expect(touched.pageIds).toHaveLength(1);
    const rerun = await app.page("o0", { kind: "rerun", pageIds: touched.pageIds });
    expect(rerun.answered.pages[0]?.changes.map((change) => change.rowId)).toEqual([renamed]);
    expect(await app.inbox("o0")).toMatchObject({ pageIds: [] });
  }, 120_000);

  test("touch dirties every holder of the table in bounded slices, linear in its holders, as it scales", async () => {
    const scaling = new Scaling([Scaling.linear("replicas", 2, 4)], {
      steady: ["replica"],
      slack: { slices: 1 },
    });
    await scaling.run(2, async (shape) => {
      const replicas = shape["replicas"] ?? 0;
      const app = new App();
      await held(app, replicas, 30);
      const touched: Cost[] = [(await app.operate("rows/touch", { table: "issues" })).cost];
      touched.push(...(await app.drain("rows:touch")));
      for (const cost of touched) {
        expect(cost.documentsRead).toBeLessThanOrEqual(4 * TOUCH_HOLDERS);
        expect(cost.documentsWritten).toBeLessThanOrEqual(2 * TOUCH_HOLDERS + 1);
      }
      let dirty = 0;
      for (let index = 0; index < replicas; index += 1) {
        dirty += (await app.inbox(`o${index}`, index === 0 ? REPLICA : replica(index))).pageIds
          .length;
      }
      expect(dirty).toBe(replicas);
      const written = touched.reduce((sum, cost) => sum + cost.documentsWritten, 0);
      return {
        slices: touched.length,
        documentsWritten: written,
        "written per replica": Math.round((1_000 * written) / replicas),
      };
    });
  }, 600_000);
});
