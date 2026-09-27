import { describe, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import type { Id } from "../../src/component/_generated/dataModel";
import { Blobs } from "../../src/component/blob";
import { Fields } from "../../src/component/merge/field";
import { bytesHash } from "../../src/lib/hash";
import { Retention } from "../../src/component/retention";
import { Host, type Address } from "../testkit/hosted";

vi.setConfig({ testTimeout: 120_000 });

const views: Address = { table: "documents", rowId: "documents:retained", field: "views" };

type Reason = "restore" | "export" | "read";

async function add(host: Host, run: number) {
  await host.convex.mutation(api.protocol.author, {
    ...views,
    kind: "count",
    action: `run:${run}`,
    intent: { op: "add", delta: 1 },
  });
}

/** A field folded twice, so it holds a superseded checkpoint beside its latest. */
async function folded(host: Host) {
  for (let run = 0; run < 64; run += 1) await add(host, run);
  await host.folds();
}

async function checkpoints(host: Host, epoch?: number) {
  return await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, views);
    const rows = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_epoch_and_throughcursor", (q) =>
        epoch === undefined
          ? q.eq("fieldId", fieldId)
          : q.eq("fieldId", fieldId).eq("epoch", epoch),
      )
      .collect();
    return rows.map((row) => ({ id: row._id, epoch: row.epoch, through: row.throughCursor }));
  });
}

/** Bump the field to a new epoch as a restore does, leaving the epoch's history behind it. */
async function rotate(host: Host) {
  await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, views);
    const field = await ctx.db.get(fieldId);
    if (field === null) throw new Error("field missing");
    await ctx.db.patch(fieldId, { epoch: field.epoch + 1 });
    await new Retention(ctx).retire(fieldId, field.epoch);
  });
}

async function rows(host: Host, table: "effects" | "groups", epoch: number) {
  return await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, views);
    const found =
      table === "effects"
        ? await ctx.db
            .query("effects")
            .withIndex("by_fieldid_and_epoch_and_appendcursor", (q) =>
              q.eq("fieldId", fieldId).eq("epoch", epoch),
            )
            .collect()
        : await ctx.db
            .query("groups")
            .withIndex("by_fieldid_and_epoch_and_groupid", (q) =>
              q.eq("fieldId", fieldId).eq("epoch", epoch),
            )
            .collect();
    return found.length;
  });
}

async function hold(
  host: Host,
  reason: Reason,
  epoch: number,
  checkpointId?: Id<"checkpoints">,
  ttlMs = 60_000,
) {
  const fieldId = await host.fieldId(views);
  return await host.convex.mutation(api.protocol.hold, {
    fieldId,
    epoch,
    reason,
    ...(checkpointId === undefined ? {} : { checkpointId }),
    ttlMs,
  });
}

async function collect(host: Host, limit = 1024) {
  const fieldId = await host.fieldId(views);
  return await host.convex.mutation(api.protocol.collect, { fieldId, limit });
}

describe("history retention", () => {
  test("a fold keeps the checkpoint it supersedes while a read holds it, and collection takes it after", async () => {
    const host = new Host();
    for (let run = 0; run < 32; run += 1) await add(host, run);
    await host.folds();
    const [first] = await checkpoints(host, 0);
    if (first === undefined) throw new Error("no first checkpoint");
    const held = await hold(host, "read", 0, first.id);
    for (let run = 32; run < 64; run += 1) await add(host, run);
    await host.folds();
    expect((await checkpoints(host, 0)).map((row) => row.id)).toContain(first.id);
    // The fold shared the held checkpoint's blob rather than rewrite it under its reader.
    const intact = await host.convex.run(async (ctx) => {
      const held = await ctx.db.get(first.id);
      if (held === null) throw new Error("held checkpoint missing");
      return (await bytesHash(await new Blobs(ctx).read(held.blobId))) === held.hash;
    });
    expect(intact).toBe(true);

    const refused = await collect(host);
    expect(refused.deleted).toBe(0);
    expect(refused.held).toEqual([{ epoch: 0, reason: "read", checkpointId: first.id }]);

    expect(refused.invalidated).toEqual([]);
    await host.convex.mutation(api.protocol.release, { holdId: held });
    const collected = await collect(host);
    expect(collected.isDone).toBe(true);
    expect(collected.invalidated).toEqual([first.id]);
    expect(collected.held).toEqual([]);
    const left = await checkpoints(host, 0);
    expect(left).toHaveLength(1);
    expect(left[0]?.id).not.toBe(first.id);
  });

  test.each(["restore", "export", "read"] as const)(
    "an old epoch held for %s is never collected, and is collected once released",
    async (reason) => {
      const host = new Host();
      await folded(host);
      const before = {
        effects: await rows(host, "effects", 0),
        groups: await rows(host, "groups", 0),
      };
      expect(before.effects).toBe(64);
      await rotate(host);
      const held = await hold(host, reason, 0);

      const refused = await collect(host);
      expect(refused.held).toEqual([{ epoch: 0, reason }]);
      expect(await rows(host, "effects", 0)).toBe(before.effects);
      expect(await rows(host, "groups", 0)).toBe(before.groups);
      expect(await checkpoints(host, 0)).not.toHaveLength(0);

      await host.convex.mutation(api.protocol.release, { holdId: held });
      let collected = await collect(host);
      while (!collected.isDone) collected = await collect(host);
      expect(await rows(host, "effects", 0)).toBe(0);
      expect(await rows(host, "groups", 0)).toBe(0);
      expect(await checkpoints(host, 0)).toHaveLength(0);
    },
  );

  test("collection is bounded per call and resumes where it stopped", async () => {
    const host = new Host();
    await folded(host);
    await rotate(host);
    const calls: number[] = [];
    let collected = await collect(host, 10);
    calls.push(collected.deleted);
    while (!collected.isDone) {
      collected = await collect(host, 10);
      calls.push(collected.deleted);
    }
    expect(calls.every((deleted) => deleted <= 10)).toBe(true);
    expect(calls.length).toBeGreaterThan(10);
    expect(await rows(host, "effects", 0)).toBe(0);
    expect(await collect(host, 10)).toEqual({
      deleted: 0,
      isDone: true,
      held: [],
      invalidated: [],
    });
  });

  test("the current epoch's history and latest checkpoint are never collected", async () => {
    const host = new Host();
    await folded(host);
    await collect(host);
    expect(await rows(host, "effects", 0)).toBe(64);
    expect(await rows(host, "groups", 0)).toBe(64);
    expect(await checkpoints(host, 0)).toHaveLength(1);
  });

  test("an expired hold protects nothing, so an abandoned reader cannot pin history forever", async () => {
    const host = new Host();
    await folded(host);
    await rotate(host);
    await hold(host, "export", 0, undefined, -1);
    let collected = await collect(host);
    expect(collected.held).toEqual([]);
    while (!collected.isDone) collected = await collect(host);
    expect(await rows(host, "effects", 0)).toBe(0);
  });

  test("a device reading a collected checkpoint is told stale, deterministically", async () => {
    const host = new Host();
    for (let run = 0; run < 32; run += 1) await add(host, run);
    await host.folds();
    const [first] = await checkpoints(host, 0);
    if (first === undefined) throw new Error("no first checkpoint");
    for (let run = 32; run < 64; run += 1) await add(host, run);
    await host.folds();
    const read = () =>
      host.convex.query(api.protocol.checkpointRead, {
        ...views,
        epoch: 0,
        checkpointId: first.id,
        cursor: null,
      });
    const answers = await Promise.all([read(), read()]);
    expect(answers[0]).toEqual({ kind: "stale" });
    expect(answers[1]).toEqual(answers[0]);
  });
});

async function value(host: Host): Promise<unknown> {
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, views));
    if (field === null) throw new Error("field missing");
    return (await new Fields(ctx).fold(field)).engine.materialize("count");
  });
}

async function scheduled(host: Host) {
  return await host.convex.run(
    async (ctx) => (await ctx.db.system.query("_scheduled_functions").collect()).length,
  );
}

async function passes(host: Host) {
  return await host.convex.run(async (ctx) => (await ctx.db.query("passes").collect()).length);
}

async function blobs(host: Host) {
  return await host.convex.run(async (ctx) => ({
    blobs: (await ctx.db.query("blobs").collect()).length,
    chunks: (await ctx.db.query("chunks").collect()).length,
  }));
}

describe("scheduled collection and orphan blobs", () => {
  test("a restore keeps its new epoch and snapshot through the collection it schedules", async () => {
    const host = new Host();
    await folded(host);
    const saved = await host.convex.mutation(api.rev.create, {
      table: views.table,
      rowId: views.rowId,
      value: {},
      deleted: false,
    });
    for (let run = 64; run < 70; run += 1) await add(host, run);
    await host.convex.mutation(api.rev.create, {
      table: views.table,
      rowId: views.rowId,
      value: {},
      deleted: false,
    });
    await host.convex.mutation(api.rev.restore, {
      table: views.table,
      rowId: views.rowId,
      revId: saved.revId,
    });
    await host.folds();
    expect(await rows(host, "effects", 0)).toBe(0);
    expect(await rows(host, "groups", 0)).toBeGreaterThan(0);
    expect(await checkpoints(host, 0)).toHaveLength(0);
    expect(await checkpoints(host, 1)).toHaveLength(1);
    expect(await rows(host, "groups", 1)).toBeGreaterThan(0);
    expect(Number(await value(host))).toBe(64);
    const snapshots = await host.convex.run(async (ctx) => {
      const all = await ctx.db.query("snapshots").collect();
      return await Promise.all(all.map(async (row) => await ctx.db.get(row.blobId)));
    });
    expect(snapshots.length).toBeGreaterThan(0);
    expect(snapshots.every((blob) => blob !== null)).toBe(true);
  });

  test("a retained revision keeps the groups its restore proves against until it is removed", async () => {
    const host = new Host();
    await folded(host);
    const row = { table: views.table, rowId: views.rowId };
    const first = await host.convex.mutation(api.rev.create, { ...row, value: {}, deleted: false });
    for (let run = 64; run < 70; run += 1) await add(host, run);
    const second = await host.convex.mutation(api.rev.create, {
      ...row,
      value: {},
      deleted: false,
    });
    await host.convex.mutation(api.rev.restore, { ...row, revId: first.revId });
    await host.folds();
    expect(await rows(host, "groups", 0)).toBeGreaterThan(0);
    await host.convex.mutation(api.rev.restore, { ...row, revId: second.revId });
    await host.folds();
    expect(Number(await value(host))).toBe(70);
    const third = await host.convex.mutation(api.rev.create, { ...row, value: {}, deleted: false });
    await host.convex.mutation(api.rev.restore, { ...row, revId: third.revId });
    for (const revId of [first.revId, second.revId]) {
      let removed = { isDone: false };
      while (!removed.isDone)
        removed = await host.convex.mutation(api.rev.remove, { ...row, revId, numItems: 64 });
    }
    await host.folds();
    expect(await rows(host, "groups", 0)).toBe(0);
  });

  test("a scheduled pass empties an old epoch across reschedules and leaves no marker", async () => {
    const host = new Host();
    await folded(host);
    await rotate(host);
    const fieldId = await host.fieldId(views);
    await host.convex.mutation(api.protocol.schedule, { fieldId, limit: 16 });
    expect(await passes(host)).toBe(1);
    await host.folds();
    expect(await rows(host, "effects", 0)).toBe(0);
    expect(await rows(host, "groups", 0)).toBe(0);
    expect(await checkpoints(host, 0)).toHaveLength(0);
    expect(await passes(host)).toBe(0);
  });

  test("scheduling a field already being collected starts no second pass", async () => {
    const host = new Host();
    await folded(host);
    await rotate(host);
    const fieldId = await host.fieldId(views);
    const before = await scheduled(host);
    await host.convex.mutation(api.protocol.schedule, { fieldId, limit: 16 });
    await host.convex.mutation(api.protocol.schedule, { fieldId, limit: 16 });
    expect((await scheduled(host)) - before).toBe(1);
    await host.folds();
    expect(await rows(host, "effects", 0)).toBe(0);
    expect(await passes(host)).toBe(0);
  });

  test("releasing the last hold on a field schedules its collection", async () => {
    const host = new Host();
    await folded(host);
    await rotate(host);
    const held = await hold(host, "export", 0);
    await host.convex.mutation(api.protocol.release, { holdId: held });
    await host.folds();
    expect(await rows(host, "effects", 0)).toBe(0);
  });

  test("orphan blobs and their chunks go, and blobs a checkpoint holds stay", async () => {
    const host = new Host();
    await folded(host);
    const orphan = await host.convex.run(async (ctx) => {
      const blob = await ctx.db.insert("blobs", {
        hash: "orphan",
        bytes: 6,
        chunks: 3,
        createdAt: 0,
        updatedAt: 0,
      });
      for (let ordinal = 0; ordinal < 3; ordinal += 1) {
        await ctx.db.insert("chunks", {
          blobId: blob,
          ordinal,
          bytes: new ArrayBuffer(2),
          hash: `c${ordinal}`,
        });
      }
      const lost = await ctx.db.insert("blobs", {
        hash: "lost",
        bytes: 2,
        chunks: 1,
        createdAt: 0,
        updatedAt: 0,
      });
      await ctx.db.insert("chunks", {
        blobId: lost,
        ordinal: 0,
        bytes: new ArrayBuffer(2),
        hash: "l",
      });
      await ctx.db.delete(lost);
      return blob;
    });
    const before = await blobs(host);
    let cursor: string | null = null;
    let swept;
    do {
      swept = await host.convex.mutation(api.protocol.orphans, { cursor, limit: 2 });
      expect(swept.deleted).toBeLessThanOrEqual(2);
      cursor = swept.cursor;
    } while (!swept.isDone);
    const after = await blobs(host);
    expect(after.blobs).toBe(before.blobs - 1);
    expect(after.chunks).toBe(before.chunks - 4);
    expect(await host.convex.run(async (ctx) => await ctx.db.get(orphan))).toBeNull();
    const [kept] = await checkpoints(host, 0);
    if (kept === undefined) throw new Error("no checkpoint");
    const blobId = await host.convex.run(async (ctx) => (await ctx.db.get(kept.id))?.blobId);
    expect(
      await host.convex.run(async (ctx) => (blobId ? await ctx.db.get(blobId) : null)),
    ).not.toBeNull();
  });

  test("collection and a fold's hold check read the unexpired holds, beside 1x and 10x expired ones", async () => {
    const expired = async (count: number) => {
      const host = new Host();
      await folded(host);
      const fieldId = await host.fieldId(views);
      const [latest] = await checkpoints(host, 0);
      if (latest === undefined) throw new Error("no checkpoint");
      await host.convex.run(async (ctx) => {
        for (let at = 0; at < count; at += 1) {
          await ctx.db.insert("holds", { fieldId, epoch: 0, reason: "read", expiresAt: at });
        }
      });
      await hold(host, "read", 0, latest.id);
      const collected = await host.measure((ctx) =>
        ctx.runMutation(api.protocol.collect, { fieldId, limit: 1024 }),
      );
      expect(collected.result.held).toEqual([
        { epoch: 0, reason: "read", checkpointId: latest.id },
      ]);
      const protects = await host.measure(async (ctx) => {
        const checkpoint = await ctx.db.get(latest.id);
        if (checkpoint === null) throw new Error("checkpoint missing");
        return await new Retention(ctx).protects(checkpoint);
      });
      expect(protects.result).toBe(true);
      return { collect: collected.cost.documentsRead, protects: protects.cost.documentsRead };
    };
    const small = await expired(20);
    const large = await expired(200);
    expect(large.collect).toBe(small.collect);
    expect(large.protects).toBe(small.protects);
  });

  test("a collection pass reads what is left to collect, not every epoch the field ever opened", async () => {
    const opened = async (epochs: number) => {
      const host = new Host();
      await folded(host);
      for (let epoch = 0; epoch < epochs; epoch += 1) {
        await rotate(host);
        let collected = await collect(host);
        while (!collected.isDone) collected = await collect(host);
      }
      await add(host, 1_000);
      await rotate(host);
      const fieldId = await host.fieldId(views);
      const pass = await host.measure((ctx) =>
        ctx.runMutation(api.protocol.collect, { fieldId, limit: 1024 }),
      );
      expect(pass.result.isDone).toBe(true);
      expect(await rows(host, "effects", epochs)).toBe(0);
      return pass.cost;
    };
    const small = await opened(4);
    const large = await opened(40);
    expect(large.queries).toBe(small.queries);
    expect(large.documentsRead).toBe(small.documentsRead);
  });
});
