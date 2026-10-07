import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

vi.setConfig({ testTimeout: 300_000 });

const views: Address = { table: "documents", rowId: "documents:revised", field: "views" };
const row = { table: views.table, rowId: views.rowId };

async function added(host: Host, runs: number) {
  for (let run = 0; run < runs; run += 1) {
    await host.edit(views, "count", (editor) => editor.add({ delta: 1n }));
  }
  await host.scheduled();
}

describe("revisions", () => {
  test("a savepoint keeps the value it is given and a restore hands it back, whatever the field's history, as it scales", async () => {
    const scaling = new Scaling([Scaling.constant("runs", 10, 20)]);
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
        await host.scheduled();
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
        return {
          ...Scaling.named("create", saved.cost),
          ...Scaling.named("restore", restored.cost),
        };
      };
      await scaling.check(tc, async (shape) => await restore(shape["runs"] ?? 0));
    }, settings(3));
  });

  test("a page of a row's refused writes, disclosed, reads the same whatever other rows' revisions, as it scales", async () => {
    const scaling = new Scaling([Scaling.constant("others", 4, 8)]);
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
        return { queries: page.cost.queries, documentsRead: page.cost.documentsRead };
      };
      await scaling.check(tc, async (shape) => await listed(shape["others"] ?? 0));
    }, settings(5));
  });

  test("a row's revisions page, read and remove in work linear in what they return, as it scales", async () => {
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
      const linear = new Scaling([Scaling.linear("revisions", 20, 40)], { slack: { pages: 2 } });
      const level = new Scaling([Scaling.constant("revisions", 20, 40)], {
        slack: { page: numItems + 4 },
      });
      await linear.check(tc, async (shape) => {
        const { pages, documentsRead } = await walked(shape["revisions"] ?? 0);
        return { pages, documentsRead };
      });
      await level.check(tc, async (shape) => {
        const { page, retain, get, remove } = await walked(shape["revisions"] ?? 0);
        // What each reads and writes; the bytes grow with the drawn value's numbering.
        const counted = ({ queries, documentsRead, documentsWritten }: Cost) => ({
          queries,
          documentsRead,
          documentsWritten,
        });
        return {
          page,
          ...Scaling.named("retain", counted(retain)),
          ...Scaling.named("get", counted(get)),
          ...Scaling.named("remove", counted(remove)),
        };
      });
    }, settings(5));
  });

  test("a page of revisions holds as many as it asks for, past 64, and a count is a positive integer", async () => {
    await hegel.testAsync(async (tc) => {
      const saved = tc.draw(gs.integers({ minValue: 65, maxValue: 160 }));
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 300 }));
      const host = new Host();
      for (let at = 0; at < saved; at += 1)
        await host.convex.mutation(api.rev.create, { ...row, value: { at }, deleted: false });
      const list = (count: number, endCursor?: string) =>
        host.convex.query(api.rev.list, {
          where: row,
          paginationOpts: { numItems: count, cursor: null, endCursor },
        });
      const page = await list(numItems);
      expect(page.page).toHaveLength(Math.min(saved, numItems));
      expect(page.isDone).toBe(numItems >= saved);
      // A page asked to run to a cursor runs there whatever count it names.
      if (!page.isDone) expect(await list(1, page.continueCursor)).toEqual(page);
      for (const count of [0, 1.5, -1, Number.MAX_SAFE_INTEGER + 2])
        await expect(list(count)).rejects.toMatchObject({
          data: { code: "EMBEDDED_INVALID_ARGUMENT" },
        });
    }, settings(6));
  });
});
