import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Host, type Address } from "../testkit/hosted";

vi.setConfig({ testTimeout: 300_000 });

const views: Address = { table: "documents", rowId: "documents:revised", field: "views" };
const row = { table: views.table, rowId: views.rowId };

async function added(host: Host, runs: number) {
  for (let run = 0; run < runs; run += 1) {
    await host.convex.mutation(api.protocol.author, {
      ...views,
      kind: "count",
      action: `run:${run}`,
      intent: { op: "add", delta: 1 },
    });
  }
  await host.folds();
}

describe("revisions", () => {
  test("a restore proves its snapshot in the same queries at 1x and 10x its groups", async () => {
    const restore = async (groups: number) => {
      const host = new Host();
      await added(host, groups);
      const saved = await host.convex.mutation(api.rev.create, { ...row, deleted: false });
      await added(host, 3);
      const restored = await host.measure((ctx) =>
        ctx.runMutation(api.rev.restore, { ...row, revId: saved.revId }),
      );
      expect(restored.result.status).toBe("active");
      return restored.cost;
    };
    const small = await restore(40);
    const large = await restore(400);
    expect(large.queries).toBe(small.queries);
  });

  test("a page of revisions asks for 1 to 64 of them", async () => {
    const host = new Host();
    for (let saved = 0; saved < 3; saved += 1) {
      await host.convex.mutation(api.rev.create, { ...row, value: { saved }, deleted: false });
    }
    const list = (numItems: number) =>
      host.convex.query(api.rev.list, { where: row, paginationOpts: { numItems, cursor: null } });
    expect((await list(64)).page).toHaveLength(3);
    expect((await list(1)).page).toHaveLength(1);
    for (const numItems of [0, 65, 1.5, -1, Number.MAX_SAFE_INTEGER + 2]) {
      await expect(list(numItems)).rejects.toMatchObject({
        data: { code: "EMBEDDED_INVALID_ARGUMENT" },
      });
    }
  });
});
