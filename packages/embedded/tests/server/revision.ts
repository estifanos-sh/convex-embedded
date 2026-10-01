import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { describe, expect, test, vi } from "vitest";

import { api, internal } from "../../src/component/_generated/api";
import { WIRE_BLOB_CHUNK_BYTES } from "../../src/contract/generated";
import { bytesHash } from "../../src/lib/hash";
import { Recovery } from "../../src/merge/recovery";
import { Host, type Address, type Cost } from "../testkit/hosted";
import { ACTOR, frame } from "../testkit/merge/requirement";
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
  test("a restore proves its snapshot in the same queries, and documents and bytes linear in its groups, at 1x and 10x", async () => {
    await hegel.testAsync(async (tc) => {
      const deltas = tc.draw(
        gs.arrays(gs.integers({ minValue: 1, maxValue: 1_000_000 }), { minSize: 1, maxSize: 8 }),
      );
      const restore = async (groups: number) => {
        const host = new Host();
        for (let run = 0; run < groups; run += 1) {
          const delta = BigInt(deltas[run % deltas.length] ?? 1);
          await host.edit(views, "count", (editor) => editor.add({ delta }));
        }
        await host.folds();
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
      console.log(JSON.stringify({ deltas, small, large }));
      expect(large.queries).toBe(small.queries);
      for (const key of ["documentsRead", "bytesRead", "documentsWritten", "bytesWritten"] as const)
        expect(large[key], key).toBeLessThanOrEqual(12 * small[key]);
    }, settings(3));
  });

  test("a page of a row's refused writes, disclosed, reads the same at 1x and 10x of other rows' revisions", async () => {
    await hegel.testAsync(async (tc) => {
      const drawn = Array.from({ length: 3 }, () => ({
        origin: tc.draw(gs.sampledFrom(["conflict", "rejected"] as const)),
        owner: tc.draw(gs.text({ maxSize: 16 })),
        group: new TextEncoder().encode(tc.draw(gs.text({ minSize: 1, maxSize: 64 }))).slice()
          .buffer,
      }));
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
      const listed = async (others: number) => {
        const host = new Host();
        const kept = async (rowId: string, index: number) => {
          const entry = drawn[index % drawn.length];
          if (entry === undefined) throw new Error("three drawn revisions");
          const { origin, owner, group } = entry;
          await host.convex.mutation(api.rev.retain, {
            table: row.table,
            rowId,
            value: { owner },
            deleted: false,
            origin,
            snapshots: [
              { field: "views", kind: "count", bytes: group, hash: await bytesHash(group) },
            ],
          });
        };
        for (let index = 0; index < drawn.length; index += 1) await kept(row.rowId, index);
        for (let other = 0; other < others; other += 1)
          await kept(`documents:other${other}`, other);
        // A page's run discloses each revision it answers as the row a replica holds it as,
        // with its groups' bytes, and reads nothing more for it.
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
            groups: [{ field: "views", kind: "count" }],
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

  test("a savepoint of an empty or absent field restores the fields it names, and they fold and edit after it", async () => {
    await hegel.testAsync(async (tc) => {
      const before = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      const after = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      const later = tc.draw(gs.integers({ minValue: 0, maxValue: 2 }));
      // A device's savepoint names every declared field, an empty one with empty bytes.
      const device = tc.draw(gs.booleans());
      const host = new Host();
      await added(host, before);
      const empty = new ArrayBuffer(0);
      const saved =
        device && before === 0
          ? await host.convex.mutation(api.rev.retain, {
              ...row,
              value: {},
              deleted: false,
              origin: "savepoint",
              snapshots: [
                { field: "views", kind: "count", bytes: empty, hash: await bytesHash(empty) },
              ],
            })
          : await host.convex.mutation(api.rev.create, { ...row, deleted: false });
      await added(host, after);
      const restored = await host.convex.mutation(api.rev.restore, { ...row, revId: saved.revId });
      expect(restored.status).toBe("active");
      await added(host, later);
      const [read] = await host.convex.query(api.protocol.materialize, {
        rows: [{ ...row, fields: ["views"] }],
      });
      // A restore writes the fields its savepoint names; one taken before the field existed on
      // the deployment names none, and a device's names it empty.
      const named = device || before > 0;
      expect(Number(read?.values.views ?? 0)).toBe((named ? before : after) + later);
      expect(await host.failed()).toEqual([]);
    }, settings(20));
  });

  test("a refused write's groups are authored again on the epoch they were written at, and refused foreignEpoch once a restore moved it", async () => {
    await hegel.testAsync(async (tc) => {
      const moved = tc.draw(gs.booleans());
      const deltas = tc.draw(
        gs.arrays(gs.integers({ minValue: 1, maxValue: 5 }), { minSize: 1, maxSize: 3 }),
      );
      const host = new Host();
      await added(host, 1);
      if (moved) {
        const saved = await host.convex.mutation(api.rev.create, { ...row, deleted: false });
        await host.convex.mutation(api.rev.restore, { ...row, revId: saved.revId });
      }
      const kept = frame(
        ACTOR,
        0n,
        [],
        deltas.map((delta) => ({ type: "countAdd" as const, address: null, delta: BigInt(delta) })),
      ).bytes.slice().buffer;
      const [before] = await host.convex.query(api.protocol.materialize, {
        rows: [{ ...row, fields: ["views"] }],
      });
      const authored = host.edit(views, "count", (editor) => new Recovery(editor).author(kept));
      if (moved) {
        await expect(authored).rejects.toMatchObject({
          data: { code: "EMBEDDED_INADMISSIBLE", refusal: "foreignEpoch" },
        });
      } else await authored;
      await host.folds();
      const [read] = await host.convex.query(api.protocol.materialize, {
        rows: [{ ...row, fields: ["views"] }],
      });
      const sum = deltas.reduce((total, delta) => total + delta, 0);
      expect(Number(read?.values.views ?? 0)).toBe(
        moved ? Number(before?.values.views ?? 0) : 1 + sum,
      );
    }, settings(10));
  });

  test("a row's revisions page and read in work linear in what they return at 1x and 10x of them, and a removal's passes linear in its snapshot", async () => {
    await hegel.testAsync(async (tc) => {
      // Revisions replayed from one device can share a creation time; a run of them is a tie.
      const ties = tc.draw(gs.integers({ minValue: 1, maxValue: 400 }));
      const numItems = tc.draw(gs.integers({ minValue: 1, maxValue: 64 }));
      const chunks = tc.draw(gs.integers({ minValue: 1, maxValue: 3 }));
      const limit = tc.draw(gs.integers({ minValue: 1, maxValue: 8 }));
      const fill = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
      const group = new TextEncoder()
        .encode(tc.draw(gs.text({ minSize: 1, maxSize: 64 })))
        .slice().buffer;
      const hash = await bytesHash(group);
      const walked = async (count: number) => {
        const host = new Host();
        const revIds: string[] = [];
        let retain: Cost | undefined;
        for (let at = 0; at < count; at += 1) {
          const kept = await host.measure((ctx) =>
            ctx.runMutation(api.rev.retain, {
              ...row,
              value: { at },
              deleted: false,
              origin: "rejected",
              replay: { mutationId: `m${at}`, ordinal: 0, createdAt: Math.floor(at / ties) },
              snapshots: [{ field: "views", kind: "count", bytes: group, hash }],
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
        const read = await host.measure((ctx) =>
          ctx.runQuery(api.rev.restoreRead, { ...row, revId }),
        );
        // A savepoint's snapshot is a blob of chunks a decade apart in number; its removal
        // deletes the row at once and the snapshot in the passes it schedules.
        const bytes = new Uint8Array((count / 40) * chunks * WIRE_BLOB_CHUNK_BYTES).fill(fill);
        const saved = await host.convex.mutation(api.rev.retain, {
          ...row,
          value: { saved: true },
          deleted: false,
          origin: "savepoint",
          snapshots: [
            {
              field: "views",
              kind: "count",
              bytes: bytes.buffer,
              hash: await bytesHash(bytes.buffer),
            },
          ],
        });
        // The removal's own reschedules stay queued, so each pass is measured as it runs here.
        vi.useFakeTimers();
        const passes: Cost[] = [];
        let removed: Cost | undefined;
        try {
          removed = (
            await host.measure((ctx) =>
              ctx.runMutation(api.rev.remove, { ...row, revId: saved.revId }),
            )
          ).cost;
          const held = () =>
            host.convex.run(async (ctx) => ({
              snapshots: (
                await ctx.db
                  .query("snapshots")
                  .withIndex("by_revid", (q) => q.eq("revId", saved.revId))
                  .collect()
              ).length,
              chunks: (await ctx.db.query("chunks").collect()).length,
            }));
          for (let left = await held(); left.snapshots > 0; left = await held()) {
            const pass = await host.measure((ctx) =>
              ctx.runMutation(internal.rev.removePass, { revId: saved.revId, limit }),
            );
            passes.push(pass.cost);
            expect(pass.cost.documentsWritten).toBeLessThanOrEqual(limit + 2);
          }
          expect(await held()).toEqual({ snapshots: 0, chunks: 0 });
        } finally {
          vi.useRealTimers();
        }
        if (retain === undefined) throw new Error("a retained revision");
        return {
          pages: pages.length,
          documentsRead: pages.reduce((sum, cost) => sum + cost.documentsRead, 0),
          page: Math.max(...pages.map((cost) => cost.documentsRead)),
          retain,
          get: got.cost,
          read: read.cost,
          remove: removed,
          passes: passes.length,
          removal: {
            documentsRead: passes.reduce((sum, cost) => sum + cost.documentsRead, 0),
            documentsWritten: passes.reduce((sum, cost) => sum + cost.documentsWritten, 0),
          },
        };
      };
      const one = await walked(40);
      const ten = await walked(400);
      console.log(JSON.stringify({ ties, numItems, chunks, limit, one, ten }));
      expect(ten.pages).toBeLessThanOrEqual(12 * one.pages);
      expect(ten.documentsRead).toBeLessThanOrEqual(12 * one.documentsRead);
      expect(ten.page).toBeLessThanOrEqual(2 * one.page + 4);
      expect(ten.passes).toBeLessThanOrEqual(12 * one.passes);
      expect(ten.removal.documentsRead).toBeLessThanOrEqual(12 * one.removal.documentsRead);
      expect(ten.removal.documentsWritten).toBeLessThanOrEqual(12 * one.removal.documentsWritten);
      for (const key of ["retain", "get", "read", "remove"] as const) {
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
