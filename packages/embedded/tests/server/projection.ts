import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { ConvexError } from "convex/values";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Fields } from "../../src/component/merge/field";
import { hex, hostedWriter, unhex } from "../../src/merge/identity";
import { Host, type Address, type MergeEffect } from "../testkit/hosted";
import { finalLineage, relineage } from "../testkit/merge/lineage";
import { settings } from "../testkit/merge/history";
import { Typist } from "../testkit/typist";

vi.setConfig({ testTimeout: 1_800_000 });

const at: Address = { table: "documents", rowId: "documents:projection", field: "body" };
const DEVICES = ["aabbccddeeff00112233445566778899", "99887766554433221100ffeeddccbbaa"];
/** Scalars a drawn insertion takes from: one byte, two, and four in UTF-8. */
const ALPHABET = ["a", "b", "é", "𝄞"];

/** The folded field's value, and the group it authors for `intent` under the hosted writer. */
async function folded(host: Host, intent?: Record<string, unknown>) {
  const hosted = unhex(await hostedWriter(at, 0));
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
    if (field === null) return { value: "", authored: undefined };
    const { engine } = await new Fields(ctx).fold(field);
    const value = engine.materialize("text");
    if (typeof value !== "string") throw new Error("a text field read as another kind");
    const authored = intent === undefined ? undefined : await engine.author("text", hosted, intent);
    return { value, authored: authored === undefined ? undefined : hex(authored.bytes) };
  });
}

/** The folded field's verdict on a device's splice effect, as the fold path would judge it. */
async function verdict(host: Host, effect: MergeEffect) {
  const lineage = await finalLineage(at.table, at.rowId, at.field);
  const payload = relineage(new Uint8Array(effect.payload), lineage).slice().buffer;
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
    if (field === null) throw new Error("field missing");
    const { engine } = await new Fields(ctx).fold(field);
    return await engine.verify(
      { kind: "text", actorId: effect.actorId, intent: effect.intent },
      payload,
    );
  });
}

/** Whether the field has a checkpoint, so a projection reads its arena beneath the tail. */
async function checkpoint(host: Host): Promise<boolean> {
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
    return field !== null && (await new Fields(ctx).checkpoint(field)) !== undefined;
  });
}

beforeEach(() => {
  // Folds run only at the cuts a case draws: the scheduler's are held by fake timers.
  vi.useFakeTimers();
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
});

/**
 * Over drawn histories — two devices typing concurrently, hosted jobs splicing what the whole field
 * renders, device splice intents, and folds cut at drawn points — a job's splice read from the
 * text's projection is, byte for byte, the group the folded field authors, a device's splice intent
 * gets the verdict the folded field gives it, and the hosted value reads as the folded field does.
 * Nothing a projection answers folds the field.
 */
test("a splice from the text's projection is the folded field's, byte for byte, over drawn histories and fold cuts", async () => {
  const fold = vi.spyOn(Fields.prototype, "fold");
  let jobs = 0;
  let intents = 0;
  let admitted = 0;
  let cuts = 0;
  let checkpointed = 0;
  await hegel.testAsync(async (tc) => {
    const host = new Host();
    const typists = DEVICES.map((actor) => new Typist(at, actor));
    let started = false;
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 64 }));
    for (let step = 0; step < steps; step += 1) {
      const choice = tc.draw(gs.integers({ minValue: 0, maxValue: 5 }));
      const insert = tc
        .draw(gs.arrays(gs.sampledFrom(ALPHABET), { minSize: 0, maxSize: 5 }))
        .join("");
      if (choice === 4) {
        if (!started) continue;
        await host.fold(at);
        cuts += 1;
        continue;
      }
      if (choice === 5) {
        if (!started) continue;
        const { value } = await folded(host);
        const length = Array.from(value).length;
        const index = tc.draw(gs.integers({ minValue: 0, maxValue: length }));
        const remove = tc.draw(gs.integers({ minValue: 0, maxValue: Math.min(3, length - index) }));
        if (remove === 0 && insert.length === 0) continue;
        const intent = { op: "splice", index, delete: remove, insert } as const;
        const { authored } = await folded(host, intent);
        fold.mockClear();
        const result = await host.convex.mutation(api.protocol.author, {
          ...at,
          kind: "text",
          action: `job:${step}`,
          intent,
        });
        expect(result.applied).toBe(true);
        expect(fold).not.toHaveBeenCalled();
        const bytes = await host.convex.run(async (ctx) => {
          const effect = await ctx.db
            .query("effects")
            .withIndex("by_actorid", (q) => q.eq("actorId", result.actorId))
            .order("desc")
            .first();
          return hex(new Uint8Array(effect?.bytes ?? new ArrayBuffer(0)));
        });
        expect(bytes).toBe(authored);
        started = true;
        jobs += 1;
        if (await checkpoint(host)) checkpointed += 1;
        continue;
      }
      const typist = typists[choice % typists.length];
      if (typist === undefined) throw new Error("no typist");
      const index = tc.draw(gs.integers({ minValue: 0, maxValue: typist.length }));
      const remove = tc.draw(
        gs.integers({ minValue: 0, maxValue: Math.min(3, typist.length - index) }),
      );
      if (remove === 0 && insert.length === 0) continue;
      const as = choice < 2 ? "merge" : "splice";
      const edit = await typist.splice(index, remove, insert, as);
      if (as === "merge") {
        expect((await host.push([edit.effect])).result.outcome).toBe("applied");
        edit.commit();
        started = true;
        continue;
      }
      if (!started) continue;
      const expected = await verdict(host, edit.effect);
      fold.mockClear();
      const pushed = await host.push([edit.effect]).then(
        ({ result }) => result.outcome,
        (error: unknown) =>
          error instanceof ConvexError ? `${error.data.code}:${error.data.refusal}` : error,
      );
      intents += 1;
      if (expected === "admitted") {
        expect(pushed).toBe("applied");
        expect(fold).not.toHaveBeenCalled();
        edit.commit();
        admitted += 1;
      } else {
        expect(expected).toBe("refused");
        expect(pushed).toBe("EMBEDDED_INADMISSIBLE:intentMismatch");
      }
    }
    if (!started) return;
    const { value } = await folded(host);
    fold.mockClear();
    const read = await host.convex.query(api.protocol.materialize, {
      rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
    });
    expect(fold).not.toHaveBeenCalled();
    expect(read).toEqual([{ table: at.table, rowId: at.rowId, values: { body: value } }]);
  }, settings(100));
  console.log(JSON.stringify({ jobs, checkpointed, intents, admitted, cuts }));
  expect(checkpointed).toBeGreaterThan(0);
  expect(jobs).toBeGreaterThan(checkpointed);
  expect(admitted).toBeGreaterThan(0);
  expect(intents).toBeGreaterThan(admitted);
});
