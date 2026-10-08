import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import type { GenericDataModel } from "convex/server";
import { v } from "convex/values";
import { expect, test, vi } from "vitest";

import { tables, Writer } from "../../src/runtime/database";
import { Ids } from "../../src/runtime/doc";
import { Staged } from "../../src/runtime/transaction";
import { Value } from "../../src/runtime/value";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { e } from "../../src/schema/values";
import type { NativeStore } from "../../src/storage/native";
import type { Store } from "../../src/storage/store";
import { branded } from "../testkit/id";
import { settings } from "../testkit/merge/history";
import { authored, land, nativeModule, openNativeStore } from "../testkit/native";
import { temporaryPath as tmp } from "../testkit/runtime";

vi.setConfig({ testTimeout: 600_000 });

/**
 * Two native devices editing one document at once: each patches the value it reads, the store
 * authors the group the write diffs to, and each lands the other's group. Both render the same
 * document, and each keeps what the other did not touch: both writers' typing, marks, new list
 * items and tree nodes, and the order rows both kept.
 */

const schema = defineEmbeddedSchema({
  docs: replicatedTable({
    doc: e.doc(
      v.object({
        title: v.optional(e.text()),
        content: v.optional(e.text({ marks: true })),
        order: v.optional(e.list(v.string())),
        items: v.optional(e.list(v.object({ label: v.string(), body: v.optional(e.text()) }))),
        blocks: v.optional(e.tree(v.object({ label: v.string() }))),
      }),
    ),
  }),
});
const store = schema.analysis.storeSchema;
const layout = tables(store);
const rowId = "docs|00000000000040008000000000000001";
const row = branded("docs", rowId);
const at = { table: "docs", rowId, field: "doc" };

type Mark = { from: number; to: number; key: string; value: unknown };
type Item = { _id?: string; label: string; body?: string };
type Block = { _id?: string; label: string; children: Block[] };
type Doc = {
  title?: string;
  content?: { text: string; marks: Mark[] };
  order?: string[];
  items?: Item[];
  blocks?: Block[];
};

class Device {
  private readonly seen = new Set<string>();

  private constructor(readonly store: Store<NativeStore>) {}

  static async open(name: string): Promise<Device> {
    const opened = await openNativeStore(nativeModule().Store, tmp(name));
    await opened.setup(store);
    await opened.commit({
      deletes: [],
      docWrites: [{ table: "docs", id: rowId, data: { doc: {} }, cols: {}, creationTime: 1 }],
      freshIds: [{ table: "docs", id: rowId }],
      idMappings: [
        {
          table: "docs",
          localId: rowId,
          convexId: "docs:converge",
          mapping: "mapped",
          createdTime: 1,
          updatedTime: 1,
        },
      ],
    });
    return new Device(opened);
  }

  /** The document as the field renders it; a landed group is not projected into the row. */
  async read(): Promise<Doc> {
    return ((await this.store.merge.value.read(at)) ?? {}) as Doc;
  }

  /** Patches the document to `next` and answers the groups the commit authored. */
  async write(next: Doc): Promise<Uint8Array[]> {
    const staged = new Staged();
    const writer = new Writer<GenericDataModel>(this.store, layout, new Ids(), staged);
    await writer.patch("docs", row, { doc: Value.check(next) });
    await writer.settle();
    const batch = staged.batch();
    await this.store.commit(batch);
    return authored(this.store, batch, this.seen).map((op) => op.payload);
  }

  /**
   * Lands another device's groups as a pull delivers them, then gives the row the projection a
   * pull's row write carries, which the device's next write diffs against.
   */
  async land(updates: readonly Uint8Array[]): Promise<void> {
    for (const update of updates) land(this.store, at, "doc", update);
    const doc = Value.check((await this.store.merge.value.read(at)) ?? {});
    await this.store.commit(
      {
        deletes: [],
        docWrites: [{ table: "docs", id: rowId, data: { doc }, cols: {}, creationTime: 1 }],
      },
      { source: "remote", changes: "omit" },
    );
  }

  async close(): Promise<void> {
    await this.store.close();
  }
}

const word = gs
  .arrays(gs.sampledFrom(["a", "b", "é", "😀"]), { minSize: 1, maxSize: 3 })
  .map((scalars: string[]) => scalars.join(""));

/** A writer's edit of the document it read: text spliced, a mark set, rows reordered and dropped. */
function draw(tc: hegel.TestCase, held: Doc, tag: string): Doc {
  const next: Doc = structuredClone(held);
  const title = Array.from(held.title ?? "");
  const cut = tc.draw(gs.integers({ minValue: 0, maxValue: title.length }));
  next.title = title.toSpliced(cut, 0, ...Array.from(tc.draw(word))).join("");
  const content = held.content ?? { text: "", marks: [] };
  const length = Array.from(content.text).length;
  if (length > 0) {
    const from = tc.draw(gs.integers({ minValue: 0, maxValue: length - 1 }));
    next.content = {
      text: content.text,
      marks: [...content.marks, { from, to: length, key: tag, value: true }],
    };
  }
  const order = [...(held.order ?? [])].filter(() => tc.draw(gs.booleans()));
  order.splice(tc.draw(gs.integers({ minValue: 0, maxValue: order.length })), 0, `${tag}row`);
  next.order = order.toReversed();
  const items = [...(held.items ?? [])].filter(() => tc.draw(gs.booleans()));
  items.push({ label: tag, body: tag });
  next.items = items.map((item) => ({ ...item, body: `${item.body ?? ""}${tag}` }));
  const blocks = [...(held.blocks ?? [])];
  const first = blocks.shift();
  next.blocks =
    first === undefined
      ? [{ label: tag, children: [] }]
      : [...blocks, { ...first, children: [...first.children, { label: tag, children: [] }] }];
  return next;
}

test("two native devices patching one document at once converge and keep each other's edits", async () => {
  let run = 0;
  await hegel.testAsync(async (tc) => {
    run += 1;
    const left = await Device.open(`converge_left_${run}`);
    const right = await Device.open(`converge_right_${run}`);
    try {
      const base: Doc = {
        title: tc.draw(word),
        content: { text: tc.draw(word), marks: [] },
        order: ["r1", "r2", "r3"],
        items: [{ label: "i1" }, { label: "i2" }],
        blocks: [
          { label: "b1", children: [] },
          { label: "b2", children: [] },
        ],
      };
      await right.land(await left.write(base));
      const read = await left.read();
      expect(await right.read()).toEqual(read);
      const one = draw(tc, read, "L");
      const two = draw(tc, read, "R");
      const fromLeft = await left.write(one);
      const fromRight = await right.write(two);
      await right.land(fromLeft);
      await left.land(fromRight);
      const value = await left.read();
      expect(await right.read()).toEqual(value);
      expect(value.order).toEqual(expect.arrayContaining(["Lrow", "Rrow"]));
      for (const kept of read.order ?? [])
        expect(value.order?.includes(kept)).toBe(
          (one.order?.includes(kept) ?? false) && (two.order?.includes(kept) ?? false),
        );
      expect(value.items?.map(({ label }) => label)).toEqual(expect.arrayContaining(["L", "R"]));
      expect(Array.from(value.title ?? "").length).toBe(
        Array.from(one.title ?? "").length +
          Array.from(two.title ?? "").length -
          Array.from(read.title ?? "").length,
      );
      for (const [tag, written] of [
        ["L", one],
        ["R", two],
      ] as const)
        if ((written.content?.marks.length ?? 0) > 0)
          expect(value.content?.marks.some(({ key }) => key === tag)).toBe(true);
    } finally {
      await left.close();
      await right.close();
    }
  }, settings(20));
});
