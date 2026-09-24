import { describe, expect, test } from "vitest";

import { api } from "../../src/component/_generated/api";
import type { Id } from "../../src/component/_generated/dataModel";
import { Host, type Address } from "../testkit/hosted";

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

/** Bump the field to a new epoch, leaving epoch 0's history behind it. */
async function rotate(host: Host) {
  await host.convex.run(async (ctx) => {
    const fieldId = await host.fieldIdIn(ctx, views);
    const field = await ctx.db.get(fieldId);
    if (field === null) throw new Error("field missing");
    await ctx.db.patch(fieldId, { epoch: field.epoch + 1 });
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
