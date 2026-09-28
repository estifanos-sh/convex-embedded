import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Host, type Address } from "../testkit/hosted";

vi.setConfig({ testTimeout: 120_000 });

const views: Address = { table: "documents", rowId: "documents:typed", field: "views" };

describe("the component answers every failure with a typed code", () => {
  test("an argument the component does not accept is EMBEDDED_INVALID_ARGUMENT", async () => {
    const host = new Host();
    await expect(
      host.convex.mutation(api.protocol.orphans, { cursor: null, limit: 0 }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
    await expect(
      host.convex.mutation(api.protocol.orphans, { cursor: "not a cursor", limit: 1 }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
  });

  test("stored state that breaks the component's assumptions is EMBEDDED_INVARIANT", async () => {
    const host = new Host();
    for (let run = 0; run < 64; run += 1) {
      await host.convex.mutation(api.protocol.author, {
        ...views,
        kind: "count",
        action: `run:${run}`,
        intent: { op: "add", delta: 1 },
      });
    }
    await host.folds();
    await host.convex.run(async (ctx) => {
      for (const chunk of await ctx.db.query("chunks").collect()) {
        await ctx.db.patch(chunk._id, { ordinal: chunk.ordinal + 1 });
      }
      // The arena's view reads no chunk, so without its arena the read folds them.
      for (const checkpoint of await ctx.db.query("checkpoints").collect()) {
        await ctx.db.patch(checkpoint._id, { arena: undefined });
      }
    });
    await expect(
      host.convex.query(api.protocol.materialize, {
        rows: [{ table: views.table, rowId: views.rowId, fields: [views.field] }],
      }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVARIANT" } });
  });
});
