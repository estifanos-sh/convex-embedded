import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 300_000 });

const views: Address = { table: "documents", rowId: "documents:revised", field: "views" };
const row = { table: views.table, rowId: views.rowId };

async function added(host: Host, runs: number) {
  for (let run = 0; run < runs; run += 1) {
    await host.edit(views, "count", (editor) => editor.add({ delta: 1n }));
  }
  await host.folds();
}

describe("revisions", () => {
  test("a savepoint keeps the value it is given and a restore hands it back, flat at 1x and 10x the field's history", async () => {
    await hegel.testAsync(async (tc) => {
      const deltas = tc.draw(
        gs.arrays(gs.integers({ minValue: 1, maxValue: 1_000_000 }), { minSize: 1, maxSize: 8 }),
      );
      const owner = tc.draw(gs.text({ maxSize: 16 }));
      // Each run adds a delta and takes it back, so the field's state is the same at every size
      // and only its history grows.
      const restore = async (runs: number) => {
        const host = new Host();
        for (let run = 0; run < runs; run += 1) {
          const delta = BigInt(deltas[run % deltas.length] ?? 1);
          await host.edit(views, "count", (editor) => editor.add({ delta }));
          await host.edit(views, "count", (editor) => editor.add({ delta: -delta }));
        }
        await host.folds();
        const value = { owner, views: 0 };
        const saved = await host.measure((ctx) =>
          ctx.runMutation(api.rev.create, { ...row, value, deleted: false }),
        );
        await added(host, 3);
        const restored = await host.measure((ctx) =>
          ctx.runMutation(api.rev.restore, { ...row, revId: saved.result.revId }),
        );
        expect(restored.result).toMatchObject({ status: "active", value });
        // The restore writes no field: the application patches the value it hands back.
        const [read] = await host.convex.query(api.protocol.materialize, {
          rows: [{ ...row, fields: ["views"] }],
        });
        expect(Number(read?.values.views)).toBe(3);
        return { create: saved.cost, restore: restored.cost };
      };
      const small = await restore(20);
      const large = await restore(200);
      for (const step of ["create", "restore"] as const)
        for (const key of [
          "queries",
          "documentsRead",
          "bytesRead",
          "documentsWritten",
          "bytesWritten",
        ] as const)
          expect(large[step][key], `${step} ${key}`).toBe(small[step][key]);
    }, settings(3));
  });

  test("a page of a row's refused writes, disclosed, reads the same at 1x and 10x of other rows' revisions", async () => {
    await hegel.testAsync(async (tc) => {
      const drawn = Array.from({ length: 3 }, () => ({
        origin: "rejected" as const,
        owner: tc.draw(gs.text({ maxSize: 16 })),
        views: tc.draw(gs.integers({ minValue: 0, maxValue: 9 })),
      }));
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
      const listed = async (others: number) => {
        const host = new Host();
        const kept = async (rowId: string, index: number) => {
          const entry = drawn[index % drawn.length];
          if (entry === undefined) throw new Error("three drawn revisions");
          const { origin, owner, views } = entry;
          await host.convex.mutation(api.rev.retain, {
            table: row.table,
            rowId,
            value: { owner, views },
            deleted: false,
            origin,
          });
        };
        for (let index = 0; index < drawn.length; index += 1) await kept(row.rowId, index);
        for (let other = 0; other < others; other += 1)
          await kept(`documents:other${other}`, other);
        // A page's run discloses each revision it answers as the row a replica holds it as, its
        // collaborative values in its value, and reads nothing more for it.
        const page = await host.measure((ctx) =>
          ctx.runQuery(api.rev.list, {
            where: row,
            paginationOpts: { numItems, cursor: null },
            disclose: true,
          }),
        );
        expect(page.result.page).toHaveLength(numItems);
        for (const revision of page.result.page) {
          expect(revision.row?.fields).toMatchObject({
            revId: revision.revId,
            rowId: row.rowId,
            value: { views: expect.any(Number) },
          });
        }
        return page.cost;
      };
      const small = await listed(4);
      const large = await listed(40);
      expect(large.queries).toBe(small.queries);
      expect(large.documentsRead).toBe(small.documentsRead);
    }, settings(5));
  });

  test("a row's revisions page, read and remove in work linear in what they return at 1x and 10x of them", async () => {
    await hegel.testAsync(async (tc) => {
      // Revisions replayed from one device can share a creation time; a run of them is a tie.
      const ties = tc.draw(gs.integers({ minValue: 1, maxValue: 400 }));
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 64 }));
      const body = tc.draw(gs.text({ minSize: 1, maxSize: 64 }));
      const walked = async (count: number) => {
        const host = new Host();
        const revIds: string[] = [];
        let retain: Cost | undefined;
        for (let at = 0; at < count; at += 1) {
          const kept = await host.measure((ctx) =>
            ctx.runMutation(api.rev.retain, {
              ...row,
              value: { at, body },
              deleted: false,
              origin: "rejected",
              replay: { mutationId: `m${at}`, ordinal: 0, createdAt: Math.floor(at / ties) },
            }),
          );
          revIds.push(kept.result.revId);
          retain = kept.cost;
        }
        const pages: Cost[] = [];
        const seen = new Set<string>();
        let cursor: string | null = null;
        for (;;) {
          const page = await host.measure((ctx) =>
            ctx.runQuery(api.rev.list, { where: row, paginationOpts: { numItems, cursor } }),
          );
          pages.push(page.cost);
          for (const revision of page.result.page) seen.add(revision.revId);
          if (page.result.isDone) break;
          cursor = page.result.continueCursor;
        }
        expect(seen.size).toBe(count);
        const revId = revIds[Math.floor(count / 2)] ?? "";
        const got = await host.measure((ctx) => ctx.runQuery(api.rev.get, { ...row, revId }));
        const removed = await host.measure((ctx) =>
          ctx.runMutation(api.rev.remove, { ...row, revId }),
        );
        if (retain === undefined) throw new Error("a retained revision");
        return {
          pages: pages.length,
          documentsRead: pages.reduce((sum, cost) => sum + cost.documentsRead, 0),
          page: Math.max(...pages.map((cost) => cost.documentsRead)),
          retain,
          get: got.cost,
          remove: removed.cost,
        };
      };
      const one = await walked(40);
      const ten = await walked(400);
      console.log(JSON.stringify({ ties, numItems, one, ten }));
      expect(ten.pages).toBeLessThanOrEqual(12 * one.pages);
      expect(ten.documentsRead).toBeLessThanOrEqual(12 * one.documentsRead);
      expect(ten.page).toBeLessThanOrEqual(2 * one.page + 4);
      for (const key of ["retain", "get", "remove"] as const) {
        expect(ten[key].queries, key).toBe(one[key].queries);
        expect(ten[key].documentsRead, key).toBe(one[key].documentsRead);
        expect(ten[key].documentsWritten, key).toBe(one[key].documentsWritten);
      }
    }, settings(5));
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
