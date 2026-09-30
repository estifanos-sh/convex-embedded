import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { api } from "../../src/component/_generated/api";
import { Fields } from "../../src/component/merge/field";
import { defineEmbedded } from "../../src/server/define";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { Host, type Address } from "../testkit/hosted";
import { branded } from "../testkit/id";
import { Job, jobComponent } from "../testkit/job";
import { settings } from "../testkit/merge/history";
import * as fn from "../testkit/registered";
import { Typist } from "../testkit/typist";

vi.setConfig({ testTimeout: 1_800_000 });

const at: Address = { table: "documents", rowId: "documents:projection", field: "body" };
const DEVICES = ["aabbccddeeff00112233445566778899", "99887766554433221100ffeeddccbbaa"];
/** Scalars a drawn insertion takes from: one byte, two, and four in UTF-8. */
const ALPHABET = ["a", "b", "é", "𝄞"];

const schema = defineEmbeddedSchema({
  documents: replicatedTable({ owner: v.string(), body: e.text() }),
});
const embedded = defineEmbedded({ component: jobComponent, schema });
const row = { _id: at.rowId, _creationTime: 1, owner: "o", body: "" };

/** A job splicing the text as an application does: it reads the text, splices it and patches it. */
const splice = embedded.replicated.internalMutation({
  args: { index: v.number(), remove: v.number(), insert: v.string() },
  handler: async (ctx, args) => {
    const id = branded("documents", at.rowId);
    const document = await ctx.db.get(id);
    if (document === null) throw new Error("missing");
    const body = Array.from(document.body);
    body.splice(args.index, args.remove, ...Array.from(args.insert));
    await ctx.db.patch(id, { body: body.join("") });
    return null;
  },
});

/** The folded field's value. */
async function folded(host: Host) {
  return await host.convex.run(async (ctx) => {
    const field = await ctx.db.get(await host.fieldIdIn(ctx, at));
    if (field === null) return "";
    const value = (await new Fields(ctx).fold(field)).engine.materialize("text");
    if (typeof value !== "string") throw new Error("a text field read as another kind");
    return value;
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
 * renders, and folds cut at drawn points — a job's splice locates and anchors in the text's
 * projection and renders exactly the splice of what the folded field renders, and the hosted value
 * reads as the folded field does. Nothing a projection answers folds the field.
 */
test("a job's splice from the text's projection renders as the folded field's, over drawn histories and fold cuts", async () => {
  const fold = vi.spyOn(Fields.prototype, "fold");
  let jobs = 0;
  let cuts = 0;
  let checkpointed = 0;
  await hegel.testAsync(async (tc) => {
    const host = new Host();
    const typists = DEVICES.map((actor) => new Typist(at, actor));
    let started = false;
    const steps = tc.draw(gs.integers({ minValue: 1, maxValue: 64 }));
    for (let step = 0; step < steps; step += 1) {
      const choice = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
      const insert = tc
        .draw(gs.arrays(gs.sampledFrom(ALPHABET), { minSize: 0, maxSize: 5 }))
        .join("");
      if (choice === 2) {
        if (!started) continue;
        await host.fold(at);
        cuts += 1;
        continue;
      }
      if (choice === 3) {
        if (!started) continue;
        const scalars = Array.from(await folded(host));
        const index = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length }));
        const remove = tc.draw(
          gs.integers({ minValue: 0, maxValue: Math.min(3, scalars.length - index) }),
        );
        if (remove === 0 && insert.length === 0) continue;
        fold.mockClear();
        await host.convex.run((ctx) =>
          fn.invoke(splice, new Job(ctx, [row]).context, { index, remove, insert }),
        );
        expect(fold).not.toHaveBeenCalled();
        scalars.splice(index, remove, ...Array.from(insert));
        expect(await folded(host)).toBe(scalars.join(""));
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
      const edit = await typist.splice(index, remove, insert);
      expect((await host.push([edit.effect])).result.outcome).toBe("applied");
      edit.commit();
      started = true;
    }
    if (!started) return;
    const value = await folded(host);
    fold.mockClear();
    const read = await host.convex.query(api.protocol.materialize, {
      rows: [{ table: at.table, rowId: at.rowId, fields: [at.field] }],
    });
    expect(fold).not.toHaveBeenCalled();
    expect(read).toEqual([{ table: at.table, rowId: at.rowId, values: { body: value } }]);
  }, settings(100));
  console.log(JSON.stringify({ jobs, checkpointed, cuts }));
  expect(checkpointed).toBeGreaterThan(0);
  expect(jobs).toBeGreaterThan(checkpointed);
});
