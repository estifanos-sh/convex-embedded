import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { v } from "convex/values";
import { expect, test, vi } from "vitest";

import { Edit, type Anchors } from "../../src/component/merge/edit";
import { FieldEngine, groupId } from "../../src/component/merge/engine";
import { Editor } from "../../src/merge/editor";
import { Nested } from "../../src/merge/nested";
import { Structure } from "../../src/merge/structure";
import type { Shape } from "../../src/merge/shape";
import { mapOf } from "../../src/schema/shape";
import { e } from "../../src/schema/values";
import { settings } from "../testkit/merge/history";
import { Scaling } from "../testkit/scaling";

/**
 * Two writers editing one document at once: each patches the value it read, from the same cut,
 * and the groups its write compiles to merge the same whichever arrives first, keeping what
 * each writer meant where the other did not touch it. The groups are the ones a replay admits
 * (the compile is the deployment's), so this is the law the device's byte-identical groups obey.
 */

const shape = mapOf(
  v.object({
    title: v.optional(e.text()),
    content: v.optional(e.text({ marks: true })),
    order: v.optional(e.list(v.string())),
    items: v.optional(e.list(v.object({ label: v.string(), body: v.optional(e.text()) }))),
    blocks: v.optional(e.tree(v.object({ label: v.string() }))),
  }),
);

type Mark = { from: number; to: number; key: string; value: unknown };
type Doc = {
  title?: string;
  content?: { text: string; marks: Mark[] };
  order?: string[];
  items?: { _id?: string; label: string; body?: string }[];
  blocks?: { _id?: string; label: string; children: Doc["blocks"] & object }[];
};

const LINEAGE = new Uint8Array(32).fill(3);
/** The last unit of each container at the cut, as the field's order answers a hosted compile. */
function anchors(
  table: Readonly<Record<string, unknown>>,
  placements: Readonly<Record<string, string>>,
): Anchors {
  return {
    last: (container) => {
      const observed = table[container] as
        | { kind: string; scalars?: string[]; elements?: { id: string }[] }
        | undefined;
      if (observed?.kind === "text") return Promise.resolve(observed.scalars?.at(-1) ?? null);
      const element = observed?.elements?.at(-1)?.id;
      return Promise.resolve(element === undefined ? null : (placements[element] ?? null));
    },
    preceding: () => Promise.reject(new Error("a patch never inserts before a unit")),
  };
}

/** One writer's patch of `field` from `before` to `after`, as the group it compiles to. */
async function patch(field: FieldEngine, actor: Uint8Array, before: unknown, after: unknown) {
  const cut = field.at("doc", undefined, shape);
  if (cut === undefined) throw new Error("the field holds no cut");
  const scope = { lineage: LINEAGE };
  const group = groupId(actor, field.counter(actor));
  const editor = new Editor("doc", {
    open: () => Promise.resolve({ group, scope }),
    read: () => Promise.reject(new Error("the structure answers every read")),
  });
  await new Nested(editor, new Structure(cut.table, cut.placements, scope, cut.carried)).write(
    shape as Extract<Shape, { kind: "map" }>,
    before,
    after,
  );
  if (editor.empty) return undefined;
  const operations = await Edit.compile(
    editor.plan(),
    group,
    "map",
    scope,
    anchors(cut.table, cut.placements),
  );
  return field.authored(actor, operations).bytes.slice().buffer;
}

const word = gs
  .arrays(gs.sampledFrom(["a", "b", "é", "😀"]), { minSize: 1, maxSize: 3 })
  .map((scalars: string[]) => scalars.join(""));

/** A writer's edit of the document it read: text spliced, marks set, rows reordered and dropped. */
function draw(tc: hegel.TestCase, held: Doc, tag: string): Doc {
  const next: Doc = structuredClone(held);
  const title = Array.from(held.title ?? "");
  const at = tc.draw(gs.integers({ minValue: 0, maxValue: title.length }));
  next.title = title.toSpliced(at, 0, ...Array.from(tc.draw(word))).join("");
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

test("two writers patching one document from the same cut converge in either order and keep each other's rows", async () => {
  await hegel.testAsync(async (tc) => {
    const seed = new FieldEngine(LINEAGE);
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
    const seeded = await patch(seed, new Uint8Array(16).fill(1), {}, base);
    if (seeded === undefined) throw new Error("the seed writes the document");
    seed.import(seeded, "doc");
    const read = seed.materialize("doc", shape) as Doc;
    const left = draw(tc, read, "L");
    const right = draw(tc, read, "R");
    const one = await patch(seed, new Uint8Array(16).fill(2), read, left);
    const two = await patch(seed, new Uint8Array(16).fill(4), read, right);
    const merged = [
      [one, two],
      [two, one],
    ].map((order) => {
      const field = new FieldEngine(LINEAGE);
      field.import(seeded, "doc");
      for (const bytes of order) if (bytes !== undefined) field.import(bytes, "doc");
      return field.materialize("doc", shape) as Doc;
    });
    expect(merged[1]).toEqual(merged[0]);
    const value = merged[0] ?? {};
    // Each writer's new row and item survive the other's write; a row either dropped is gone.
    expect(value.order).toEqual(expect.arrayContaining(["Lrow", "Rrow"]));
    for (const row of read.order ?? [])
      expect(value.order?.includes(row)).toBe(
        (left.order?.includes(row) ?? false) && (right.order?.includes(row) ?? false),
      );
    expect(value.items?.map(({ label }) => label)).toEqual(expect.arrayContaining(["L", "R"]));
    // Both writers typed into the title and marked the content: both land.
    for (const tag of ["L", "R"]) {
      const typed = tag === "L" ? left : right;
      expect(Array.from(value.title ?? "").length).toBe(
        Array.from(left.title ?? "").length +
          Array.from(right.title ?? "").length -
          Array.from(read.title ?? "").length,
      );
      if ((typed.content?.marks.length ?? 0) > 0)
        expect(value.content?.marks.some(({ key }) => key === tag)).toBe(true);
    }
  }, settings(60));
}, 300_000);

/**
 * A write's counted work grows with what it changes, not with the document: one keystroke in one
 * item's text, one row moved, one mark set, author the same operations however large the
 * document, and read the base no more than linearly in it.
 */
test("a nested write's operations stay flat and its base reads linear in the document as it scales", async () => {
  const scaling = new Scaling([Scaling.linear("size", 8, 16)], {
    steady: ["operations"],
    slack: { reads: 16 },
  });
  await hegel.testAsync(async (tc) => {
    const where = tc.draw(gs.integers({ minValue: 0, maxValue: 99 })) / 100;
    const cost = async (size: number) => {
      const field = new FieldEngine(LINEAGE);
      const base: Doc = {
        content: { text: "x".repeat(size), marks: [] },
        order: Array.from({ length: size }, (_, index) => `r${index}`),
        items: Array.from({ length: size }, (_, index) => ({ label: `i${index}`, body: "b" })),
      };
      // A group holds at most 256 commands, so the document is written a slice at a time.
      for (let end = 8; end < size + 8; end += 8) {
        const before = field.materialize("doc", shape) as Doc;
        const slice: Doc = {
          content: base.content,
          order: base.order?.slice(0, end),
          items: [...(before.items ?? []), ...(base.items ?? []).slice(end - 8, end)],
        };
        const seeded = await patch(field, new Uint8Array(16).fill(1), before, slice);
        if (seeded !== undefined) field.import(seeded, "doc");
      }
      const read = field.materialize("doc", shape) as Doc;
      const at = Math.floor(where * size);
      const written: Doc = {
        ...read,
        content: {
          text: read.content?.text ?? "",
          marks: [{ from: at, to: at + 1, key: "bold", value: true }],
        },
        order: [...(read.order ?? []).slice(1), ...(read.order ?? []).slice(0, 1)],
        items: (read.items ?? []).map((item, index) =>
          index === at ? { ...item, body: `${item.body ?? ""}!` } : item,
        ),
      };
      const cut = field.at("doc", undefined, shape);
      if (cut === undefined) throw new Error("the field holds no cut");
      const scope = { lineage: LINEAGE };
      const structure = new Structure(cut.table, cut.placements, scope, cut.carried);
      let reads = 0;
      const counted = {
        containers: (target: Parameters<Structure["containers"]>[0]) => {
          reads += 1;
          return structure.containers(target);
        },
        elements: async (target: Parameters<Structure["elements"]>[0]) => {
          const found = await structure.elements(target);
          reads += found.size;
          return found;
        },
        nodes: (target: Parameters<Structure["nodes"]>[0]) => structure.nodes(target),
        locate: (target: Parameters<Structure["locate"]>[0], indexes: readonly number[]) => {
          reads += indexes.length;
          return structure.locate(target, indexes);
        },
        carried: (target: Parameters<Structure["carried"]>[0], indexes: readonly number[]) => {
          reads += indexes.length;
          return structure.carried(target, indexes);
        },
      };
      const editor = new Editor("doc", {
        open: () => Promise.resolve({ group: groupId(new Uint8Array(16).fill(2), 0n), scope }),
        read: () => Promise.reject(new Error("the structure answers every read")),
      });
      await new Nested(editor, counted).write(
        shape as Extract<Shape, { kind: "map" }>,
        read,
        written,
      );
      return { operations: editor.operations, reads };
    };
    await scaling.check(tc, async (drawn) => await cost(drawn["size"] ?? 0));
  }, settings(10));
}, 300_000);

/**
 * A keystroke at the start of a text, plain or marked, spends work linear in the text: the write
 * walks the text once to find what changed and where each character came from, never once per
 * character. Counted as the elements `Array.from` spells, which every scalar walk of a string goes
 * through.
 */
test("a keystroke in a nested text walks the text a bounded number of times as it scales", async () => {
  const scaling = new Scaling([Scaling.linear("scalars", 40, 120)], {
    slack: { title: 64, content: 64 },
  });
  await hegel.testAsync(async (tc) => {
    const typed = tc.draw(gs.sampledFrom(["a", "é", "😀"]));
    await scaling.check(tc, async (drawn) => {
      const size = drawn["scalars"] ?? 0;
      const field = new FieldEngine(LINEAGE);
      const text = "x".repeat(size);
      const seeded = await patch(
        field,
        new Uint8Array(16).fill(1),
        {},
        {
          title: text,
          content: { text, marks: [{ from: 0, to: size, key: "bold", value: true }] },
        },
      );
      if (seeded !== undefined) field.import(seeded, "doc");
      const read = field.materialize("doc", shape) as Doc;
      const walked = async (written: Doc) => {
        let spelled = 0;
        const from = Array.from;
        const spy = vi.spyOn(Array, "from").mockImplementation(((
          ...args: Parameters<typeof from>
        ) => {
          const out = from(...args);
          spelled += out.length;
          return out;
        }) as typeof from);
        try {
          await patch(field, new Uint8Array(16).fill(2), read, written);
        } finally {
          spy.mockRestore();
        }
        return spelled;
      };
      return {
        title: await walked({ ...read, title: `${typed}${read.title ?? ""}` }),
        content: await walked({
          ...read,
          content: {
            text: `${typed}${read.content?.text ?? ""}`,
            marks: (read.content?.marks ?? []).map((mark) => ({
              ...mark,
              from: mark.from + 1,
              to: mark.to + 1,
            })),
          },
        }),
      };
    });
  }, settings(6));
}, 300_000);
