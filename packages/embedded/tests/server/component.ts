import { describe, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { Host, type Address } from "../testkit/hosted";

vi.setConfig({ testTimeout: 120_000 });

const views: Address = { table: "documents", rowId: "documents:typed", field: "views" };

describe("the component answers every failure with a typed code", () => {
  test("an argument the component does not accept is EMBEDDED_INVALID_ARGUMENT", async () => {
    const host = new Host();
    await expect(
      host.convex.mutation(internal.protocol.orphans, { cursor: null, limit: 0 }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
    await expect(
      host.convex.mutation(internal.protocol.orphans, { cursor: "not a cursor", limit: 1 }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVALID_ARGUMENT" } });
  });

  test("stored state that breaks the component's assumptions is EMBEDDED_INVARIANT", async () => {
    const host = new Host();
    for (let run = 0; run < 64; run += 1) {
      await host.edit(views, "count", (editor) => editor.add({ delta: 1n }));
    }
    await host.scheduled();
    // A read renders from the arena alone, so a page that no longer digests to its name breaks it.
    await host.convex.run(async (ctx) => {
      for (const page of await ctx.db.query("arenaPages").collect()) {
        if (page.until !== undefined) continue;
        const bytes = new Uint8Array(page.bytes.slice(0));
        bytes[3] = (bytes[3] ?? 0) ^ 1;
        await ctx.db.patch(page._id, { bytes: bytes.buffer });
      }
    });
    await expect(
      host.convex.query(api.protocol.materialize, {
        rows: [{ table: views.table, rowId: views.rowId, fields: [views.field] }],
      }),
    ).rejects.toMatchObject({ data: { code: "EMBEDDED_INVARIANT" } });
  });
});
