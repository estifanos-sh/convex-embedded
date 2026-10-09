import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { afterEach, beforeEach, expect, test, vi } from "vitest";

import { FieldEngine } from "../../src/component/merge/engine";
import type { Frame } from "../../src/merge/frame";
import { LocalRunner } from "../../src/runtime/runner";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { documentShape } from "../../src/schema/shape";
import { e } from "../../src/schema/values";
import { defineEmbedded } from "../../src/server/define";
import { Carried, DEVICES, Device, schema as carried } from "../testkit/carried";
import { child, component, protocol } from "../testkit/component";
import { settings } from "../testkit/merge/history";
import { nativeModule, openNativeStore } from "../testkit/native";
import { canonicalMarks, type Rich } from "../testkit/rich";
import { temporaryPath } from "../testkit/runtime";
import { Saves } from "../testkit/saves";
import { forged, text } from "../testkit/value";

vi.setConfig({ testTimeout: 600_000 });

beforeEach(() => {
  vi.useFakeTimers();
});
afterEach(() => {
  vi.useRealTimers();
});

const schema = defineEmbeddedSchema({
  docs: replicatedTable({
    content: e.text({ marks: true }),
    plan: e.doc(v.object({ content: v.optional(e.text({ marks: true })) })),
  }),
});

const { mutation, query } = defineEmbedded({
  component: component({
    protocol: { commit: protocol("commit") },
    rows: { changed: child("rows/changed") },
  }),
  schema,
}).replicated;

const docs = {
  create: mutation({
    args: {},
    handler: async (ctx) =>
      await ctx.db.insert("docs", { content: { text: "", marks: [] }, plan: {} }),
  }),
  write: mutation({
    args: { id: v.id("docs"), content: v.any() },
    handler: async (ctx, { id, content }) => {
      await ctx.db.patch(id, { content, plan: { content } });
      return null;
    },
  }),
  get: query({
    args: { id: v.id("docs") },
    handler: async (ctx, { id }) => await ctx.db.get(id),
  }),
};

const SHAPE = documentShape(
  {
    mergeFields:
      carried.analysis.storeSchema.tables.find((table) => table.name === "docs")?.mergeFields ?? [],
  },
  "plan",
);

const EMPTY: Rich = { text: "", marks: [] };

const word = gs
  .arrays(gs.sampledFrom(["a", "b", " ", "é", "😀"]), { maxSize: 6 })
  .map((scalars: string[]) => scalars.join(""));

/**
 * A rich text as an application may write it: the held text spliced, and marks drawn afresh over
 * any of its characters, so a write may leave unmarked what it inserts inside a mark it drops.
 */
function drawWritten(tc: hegel.TestCase, held: Rich): Rich {
  const scalars = Array.from(held.text);
  const index = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length }));
  const remove = tc.draw(gs.integers({ minValue: 0, maxValue: scalars.length - index }));
  const text = scalars.toSpliced(index, remove, ...Array.from(tc.draw(word))).join("");
  const length = Array.from(text).length;
  const marks = tc.draw(gs.arrays(gs.just(null), { maxSize: length === 0 ? 0 : 3 })).map(() => {
    const from = tc.draw(gs.integers({ minValue: 0, maxValue: length - 1 }));
    const to = tc.draw(gs.integers({ minValue: from + 1, maxValue: length }));
    const key = tc.draw(gs.sampledFrom(["bold", "link"]));
    return { from, to, key, value: key === "bold" ? true : tc.draw(word) };
  });
  return canonicalMarks({ text, marks });
}

/**
 * Read-your-writes for a rich text: after any write of `{ text, marks }`, its field reads exactly
 * what was written, whatever marks the text held before and wherever the write inserts. On the
 * device, at a root rich text and one nested in a document; on the deployment, a replay compiled
 * from the cut the device's group names, and a hosted write. The deployment's cut carries the
 * same mark keys as the engine materializing the same groups.
 */
test("a rich text reads back exactly as each write wrote it, on the device and on the deployment", async () => {
  await hegel.testAsync(async (tc) => {
    const store = await openNativeStore(nativeModule().Store, temporaryPath("rich.db"));
    await store.setup(schema.analysis.storeSchema);
    const runner = new LocalRunner({ docs }, store, schema.analysis.storeSchema);
    const local = text(await runner.mutation("docs:create", {}));
    const app = new Carried();
    const { id, lineage } = await app.document();
    const [actor] = DEVICES;
    const device = new Device(actor, lineage);
    const placed: Frame[] = [];
    const saves = new Saves();
    const hosted = await saves.mutation<string>("create", {});
    let held = EMPTY;
    for (let step = tc.draw(gs.integers({ minValue: 1, maxValue: 6 })); step > 0; step -= 1) {
      const content = drawWritten(tc, held);

      await runner.mutation("docs:write", { id: local, content });
      const row = forged<{ content: Rich; plan: { content?: Rich } }>(
        await runner.query("docs:get", { id: local }),
      );
      expect(row.content).toEqual(content);
      expect(row.plan.content ?? EMPTY).toEqual(content);

      const probe = device.probe();
      const { cut } = await app.cut(id, probe);
      const engine = new FieldEngine(lineage);
      for (const frame of placed) engine.import(frame.bytes.slice().buffer, "doc");
      expect(forged<{ carried?: unknown }>(cut.structure).carried ?? {}).toEqual(
        engine.at("doc", undefined, SHAPE)?.carried ?? {},
      );
      const written = { content };
      const operations = await app.author(probe, cut, written);
      if (operations.length > 0) {
        const frame = device.frame(operations);
        await app.replay(id, written, frame);
        device.placed(frame);
        placed.push(frame);
      }
      const replayed = forged<{ content?: Rich } | undefined>(await app.value(id));
      expect(replayed?.content ?? EMPTY).toEqual(content);

      await saves.mutation("write", { id: hosted, value: { plan: { content } } });
      const read = await saves.mutation<{ plan: { content?: Rich } }>("get", { id: hosted });
      expect(read.plan.content ?? EMPTY).toEqual(content);
      held = content;
    }
  }, settings(60));
});
