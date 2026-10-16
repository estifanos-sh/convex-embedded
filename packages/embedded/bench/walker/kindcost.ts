import type { Value } from "convex/values";

import { LIMITS } from "../../src/lib/limits";
import { DocumentSize } from "../../src/lib/size";
import { Kinds3 } from "./composite";
import { Spent } from "./deployment";
import { named, seeded } from "./kinds";

type Obj = { [key: string]: Value };
type Edit = (value: Value) => Value;

const list = (value: Value): Value[] => (Array.isArray(value) ? value : []);
const obj = (value: Value): Obj =>
  typeof value === "object" && value !== null && !Array.isArray(value) ? (value as Obj) : {};

/** `items` with the one at `at` replaced by `change` of it. */
const at = (items: readonly Value[], index: number, change: (item: Obj) => Obj): Value[] =>
  items.map((item, held) => (held === index ? change(obj(item)) : item));

/** `items` with the one at `from` moved to the end. */
const last = (items: readonly Value[], from: number): Value[] => [
  ...items.slice(0, from),
  ...items.slice(from + 1),
  items[from] ?? null,
];

const middle = (items: readonly Value[]): number => Math.floor(items.length / 2);

/** One write of each shape a kind's field takes, on a field of any size. */
const EDITS: { readonly [kind: string]: { readonly [op: string]: Edit } } = {
  list: {
    count: (v) => at(list(v), middle(list(v)), (item) => ({ ...item, n: Number(item.n) + 1 })),
    set: (v) => at(list(v), middle(list(v)), (item) => ({ ...item, v: 1000 })),
    insert: (v) => list(v).toSpliced(middle(list(v)), 0, { n: 0, v: 7 }),
    move: (v) => last(list(v), 1),
    remove: (v) => list(v).toSpliced(middle(list(v)), 1),
  },
  tree: {
    set: (v) => at(list(v), middle(list(v)), (node) => ({ ...node, v: 1000 })),
    add: (v) =>
      at(list(v), middle(list(v)), (node) => ({
        ...node,
        children: [...list(node.children), { children: [], v: 7 }],
      })),
    move: (v) => {
      const nodes = list(v);
      const leaf = list(obj(nodes[0]).children)[0] ?? null;
      const taken = at(nodes, 0, (node) => ({ ...node, children: list(node.children).slice(1) }));
      return at(taken, middle(taken), (node) => ({
        ...node,
        children: [...list(node.children), leaf],
      }));
    },
    remove: (v) =>
      at(list(v), middle(list(v)), (node) => ({ ...node, children: list(node.children).slice(1) })),
  },
  doc: {
    type: (v) => {
      const blocks = list(obj(v).blocks);
      return {
        ...obj(v),
        blocks: at(blocks, middle(blocks), (block) => {
          const content = obj(block.content);
          const text = String(content.text);
          return {
            ...block,
            content: { ...content, text: `${text.slice(0, 5)}x${text.slice(5)}` },
          };
        }),
      };
    },
    attribute: (v) => {
      const blocks = list(obj(v).blocks);
      return {
        ...obj(v),
        blocks: at(blocks, middle(blocks), (block) => ({ ...block, type: "h1" })),
      };
    },
    add: (v) => {
      const blocks = list(obj(v).blocks);
      return {
        ...obj(v),
        blocks: blocks.toSpliced(middle(blocks), 0, {
          children: [],
          content: { marks: [], text: "hello" },
          type: "p",
        }),
      };
    },
    move: (v) => ({ ...obj(v), blocks: last(list(obj(v).blocks), 1) }),
    remove: (v) => {
      const blocks = list(obj(v).blocks);
      return { ...obj(v), blocks: blocks.toSpliced(middle(blocks), 1) };
    },
  },
};

/** The seeded value of `size` elements, and how many of its top-level items one record appends. */
const SEEDS: {
  readonly [kind: string]: (size: number) => { items: readonly Value[]; chunk: number };
} = {
  list: (size) => ({ items: list(seeded("list", size)), chunk: 64 }),
  tree: (size) => ({ items: list(seeded("tree", size)), chunk: 2 }),
  doc: (size) => ({ items: list(obj(seeded("doc", size * 10)).blocks), chunk: 32 }),
};

/**
 * What one write costs the deployment on a non-text field of a given size (wave 3): the field is
 * seeded a record at a time by one device, then each edit shape is written once on it and its
 * push's `B` (read alone), its push (`B` and the compile), its placement and the collection after
 * it are counted against Convex's transaction limits.
 */
export class KindCost {
  static async run(kind: string, size: number): Promise<Record<string, unknown>[]> {
    const edits = EDITS[kind];
    const seed = SEEDS[kind];
    if (edits === undefined || seed === undefined) throw new Error(`no cost for ${kind}`);
    const schema = named(kind);
    if (schema === undefined) throw new Error(`no kind ${kind}`);
    const simulation = new Kinds3(kind, schema, 1);
    await simulation.start();
    const { items, chunk } = seed(size);
    for (let from = 0; from < items.length; from += chunk) {
      const added = items.slice(from, from + chunk);
      simulation.write(0, (value) =>
        kind === "doc"
          ? {
              title: obj(value).title ?? { marks: [], text: "title" },
              blocks: [...list(obj(value).blocks), ...added],
            }
          : [...list(value), ...added],
      );
      await KindCost.#settle(simulation);
    }
    if (simulation.outcomes.merge !== simulation.devices[0]?.next)
      throw new Error(`a seed record did not merge: ${JSON.stringify(simulation.outcomes)}`);
    const rows: Record<string, unknown>[] = [];
    for (const [op, edit] of Object.entries(edits)) {
      const device = simulation.devices[0];
      if (device === undefined) break;
      const from = device.inflight.length;
      simulation.write(0, edit);
      if (device.inflight.length === from) continue;
      const base = await simulation.base(0, from);
      const push = await simulation.push(0, from);
      const { batches, collects } = await KindCost.#settle(simulation, true);
      const compile = new Spent();
      compile.documentsRead = push.documentsRead - base.documentsRead;
      compile.bytesRead = push.bytesRead - base.bytesRead;
      compile.databaseQueries = push.databaseQueries - base.databaseQueries;
      compile.documentsWritten = push.documentsWritten;
      compile.bytesWritten = push.bytesWritten;
      const place = KindCost.#sum(batches);
      const collect = KindCost.#sum(collects);
      rows.push({
        kind,
        size,
        op,
        B: KindCost.#row(base),
        compile: KindCost.#row(compile),
        place: { ...KindCost.#row(place), batches: batches.length, read: KindCost.#tables(place) },
        collect: { ...KindCost.#row(collect), calls: collects.length },
        worst: KindCost.#worst([base, push, ...batches, ...collects]),
      });
    }
    const head = await simulation.head();
    rows.push({
      kind,
      size,
      valueKb: KindCost.#kb(JSON.stringify(head.value).length),
      held: KindCost.#held(simulation),
    });
    return rows;
  }

  /** Push what device 0 holds unpushed, place it, and let the device learn the head. */
  static async #settle(
    simulation: Kinds3,
    pushed = false,
  ): Promise<{ readonly batches: Spent[]; readonly collects: Spent[] }> {
    const device = simulation.devices[0];
    if (device === undefined) throw new Error("no device");
    if (!pushed) await simulation.push(0, 0);
    const spent = await simulation.sequence();
    simulation.learn(0);
    await simulation.pins();
    return spent;
  }

  static #sum(spents: readonly Spent[]): Spent {
    const sum = new Spent();
    for (const spent of spents) sum.add(spent);
    return sum;
  }

  static #kb(bytes: number): number {
    return +(bytes / 1024).toFixed(1);
  }

  static #row(spent: Spent): Record<string, number> {
    return {
      docsRead: spent.documentsRead,
      kbRead: KindCost.#kb(spent.bytesRead),
      ranges: spent.databaseQueries,
      docsWritten: spent.documentsWritten,
      kbWritten: KindCost.#kb(spent.bytesWritten),
    };
  }

  static #tables(spent: Spent): Record<string, string> {
    return Object.fromEntries(
      [...spent.tables].map(([table, held]) => [
        table,
        `${held.docs}/${KindCost.#kb(held.bytes)}kb`,
      ]),
    );
  }

  /** The largest share of any Convex transaction limit one call spent, in percent. */
  static #worst(spents: readonly Spent[]): number {
    let worst = 0;
    for (const spent of spents)
      worst = Math.max(
        worst,
        spent.documentsRead / LIMITS.documentsRead,
        spent.bytesRead / LIMITS.bytesRead,
        spent.databaseQueries / LIMITS.indexRanges,
        spent.documentsWritten / LIMITS.documentsWritten,
        spent.bytesWritten / LIMITS.bytesWritten,
      );
    return +(worst * 100).toFixed(2);
  }

  /** Each table's documents and its largest, against Convex's document bound. */
  static #held(simulation: Kinds3): Record<string, string> {
    const out: Record<string, string> = {};
    for (const [name, table] of simulation.deployment.tables.tables) {
      if (table.docs.size === 0) continue;
      let largest = 0;
      for (const doc of table.docs.values())
        largest = Math.max(largest, DocumentSize.measure(doc, 32));
      out[name] = `${table.docs.size} docs, largest ${KindCost.#kb(largest)}kb`;
    }
    return out;
  }
}
