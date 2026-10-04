import { expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { MAX_SOURCE_BYTES, MAX_SOURCE_EFFECTS } from "../../src/component/bounds";
import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";

import { BACKLOG_EFFECTS } from "../../src/component/merge/field";
import { encoder, equivalent, flat, Writer } from "../testkit/fold";
import { Host, type Address } from "../testkit/hosted";
import { settings } from "../testkit/merge/history";

vi.setConfig({ testTimeout: 1_800_000 });

/** How many effects the field's log holds past its newest checkpoint, and their bytes. */
async function tail(host: Host, at: Address): Promise<{ effects: number; bytes: number }> {
  const fieldId = await host.fieldId(at);
  return await host.convex.run(async (ctx) => {
    const [checkpoint] = await ctx.db
      .query("checkpoints")
      .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
      .order("desc")
      .take(1);
    let effects = 0;
    let bytes = 0;
    const after = checkpoint?.throughCursor;
    for await (const effect of ctx.db
      .query("effects")
      .withIndex("by_fieldid_and_appendcursor", (q) =>
        after === undefined
          ? q.eq("fieldId", fieldId)
          : q.eq("fieldId", fieldId).gt("appendCursor", after),
      )) {
      effects += 1;
      bytes += effect.bytes.byteLength;
    }
    return { effects, bytes };
  });
}

/** Every read a device's write or a page leans on, answered from the field as it stands. */
async function reads(host: Host, at: Address): Promise<void> {
  await host.convex.run(async (ctx) => {
    await ctx.runQuery(api.protocol.materialize, {
      rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
    });
    await ctx.runQuery(api.protocol.cut, { ...at, kind: "doc", indexes: [] });
  });
}

/**
 * A burst of pushes to one field with every scheduled fold held back never carries its unfolded
 * tail past the bounded source (`MAX_SOURCE_EFFECTS` effects, `MAX_SOURCE_BYTES` bytes): a push
 * that finds the tail near either folds one slice in its own transaction first, so every read,
 * cut and replay of the field keeps answering, however far the scheduled folds fall behind.
 */
test.each([
  ["effects", MAX_SOURCE_EFFECTS + 64, 1],
  ["bytes", Math.ceil(MAX_SOURCE_BYTES / 120_000) + 8, 120_000],
] as const)(
  "a burst past the source's %s with folds held back keeps every read answering",
  async (_, pushes, size) => {
    // Scheduled folds run only when a test runs them: none does here.
    vi.useFakeTimers();
    const at: Address = { table: "documents", rowId: "documents:burst", field: "body" };
    const host = new Host();
    const writer = new Writer(at, "doc");
    let widest = 0;
    for (let push = 0; push < pushes; push += 1) {
      await writer.push(host, () => [
        {
          type: "mapAssign",
          address: null,
          key: encoder.encode(`k${push % 4}`),
          value: { kind: "string", value: "v".repeat(size) },
        },
      ]);
      if (push % 256 === 0 || push === pushes - 1) {
        const held = await tail(host, at);
        console.log(JSON.stringify({ push, held }));
        widest = Math.max(widest, held.effects);
        expect(held.effects).toBeLessThanOrEqual(MAX_SOURCE_EFFECTS);
        expect(held.bytes).toBeLessThanOrEqual(MAX_SOURCE_BYTES);
        await reads(host, at);
      }
    }
    console.log(JSON.stringify({ pushes, size, widest }));
    vi.useRealTimers();
  },
);

/** The field's backlog as its `tails` row keeps it: appended less what its newest fold folded. */
async function counted(host: Host, at: Address): Promise<{ effects: number; bytes: number }> {
  const fieldId = await host.fieldId(at);
  return await host.convex.run(async (ctx) => {
    const tail = await ctx.db
      .query("tails")
      .withIndex("by_fieldid", (q) => q.eq("fieldId", fieldId))
      .unique();
    return {
      effects: (tail?.effects ?? 0) - (tail?.foldedEffects ?? 0),
      bytes: (tail?.bytes ?? 0) - (tail?.foldedBytes ?? 0),
    };
  });
}

/** How many checkpoints the field holds: a push writes at most one, its slice's. */
async function checkpoints(host: Host, at: Address): Promise<number> {
  const fieldId = await host.fieldId(at);
  return await host.convex.run(
    async (ctx) =>
      (
        await ctx.db
          .query("checkpoints")
          .withIndex("by_fieldid_and_throughcursor", (q) => q.eq("fieldId", fieldId))
          .collect()
      ).length,
  );
}

/**
 * A scheduled fold read before a push's inline slice and written after it finds its checkpoint
 * superseded and writes nothing, so no slice of the log folds twice; the counters' backlog equals
 * the tail the log holds after every push, slice and fold, however they interleave; and a push
 * pays at most one slice: one checkpoint written, within one fold execution's flat bounds.
 */
test("an inline slice and a scheduled fold racing on one field never both apply", async () => {
  vi.useFakeTimers();
  await hegel.testAsync(async (tc) => {
    const at: Address = { table: "documents", rowId: "documents:race", field: "body" };
    const host = new Host();
    const writer = new Writer(at, "doc");
    let pushed = 0;
    const push = async () => {
      const before = await checkpoints(host, at).catch(() => 0);
      const { cost } = await writer.push(host, () => [
        {
          type: "mapAssign",
          address: null,
          key: encoder.encode(`k${pushed % 16}`),
          value: { kind: "string", value: `v${pushed}` },
        },
      ]);
      pushed += 1;
      flat([cost]);
      expect(await checkpoints(host, at)).toBeLessThanOrEqual(before + 1);
      if (pushed % 64 === 0) expect(await counted(host, at)).toEqual(await tail(host, at));
    };
    let raced = 0;
    for (let round = tc.draw(gs.integers({ minValue: 2, maxValue: 3 })); round > 0; round -= 1) {
      const lead = tc.draw(gs.integers({ minValue: 1, maxValue: BACKLOG_EFFECTS + 64 }));
      for (let index = 0; index < lead; index += 1) await push();
      const scheduled = await host.next(at);
      const behind = tc.draw(gs.integers({ minValue: 0, maxValue: BACKLOG_EFFECTS }));
      for (let index = 0; index < behind; index += 1) await push();
      if (scheduled === undefined) continue;
      const tables = await host.tables();
      const sliced = (await host.next(at))?.supersedes !== scheduled.supersedes;
      const wrote = await host.write(scheduled);
      expect(wrote).toBe(!sliced);
      if (sliced) {
        raced += 1;
        expect(await host.tables()).toEqual(tables);
      }
      expect(await counted(host, at)).toEqual(await tail(host, at));
    }
    await host.fold(at);
    expect(await counted(host, at)).toEqual(await tail(host, at));
    await equivalent(host, at);
    console.log(JSON.stringify({ pushed, raced }));
  }, settings(4));
  vi.useRealTimers();
});

/**
 * A read of the unfolded tail reads it in ranges, never a lookup per effect: a cut and a
 * materialize over 512 unfolded effects spend at most twice the index ranges they spend over 64
 * (with folds held back), so what reads afford, and with it the backlog, does not fall as the tail
 * grows.
 */
test("a read of the unfolded tail spends index ranges sub-linear in it", async () => {
  vi.useFakeTimers();
  const ranges = async (effects: number) => {
    const at: Address = { table: "documents", rowId: `documents:ranges-${effects}`, field: "body" };
    const host = new Host();
    const writer = new Writer(at, "doc");
    for (let push = 0; push < effects; push += 1)
      await writer.push(host, () => [
        {
          type: "mapAssign",
          address: null,
          key: encoder.encode(`k${push % 16}`),
          value: { kind: "string", value: `v${push}` },
        },
      ]);
    expect((await tail(host, at)).effects).toBe(effects);
    const cut = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.cut, { ...at, kind: "doc", indexes: [] }),
    );
    const read = await host.measure((ctx) =>
      ctx.runQuery(api.protocol.materialize, {
        rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
      }),
    );
    return { cut: cut.cost.queries, materialize: read.cost.queries };
  };
  const few = await ranges(64);
  const many = await ranges(BACKLOG_EFFECTS);
  console.log(JSON.stringify({ few, many }));
  expect(many.cut).toBeLessThanOrEqual(2 * few.cut);
  expect(many.materialize).toBeLessThanOrEqual(2 * few.materialize);
  vi.useRealTimers();
});
