/**
 * {@link Spliced}: what `Cuts.spliced` spends and places between two renderings of a list of `n`
 * and `10n` items: one item replaced, every item replaced, the items reversed, one item moved,
 * repeated keys edited at scattered places and rewritten, and a tree with a leaf rewritten, a child
 * moved and one added. Each cut is applied to the first rendering and must give the second.
 */
import type { Value } from "convex/values";

import { type Cut, Cuts } from "../../src/component/sequenced/cut";
import { Kept } from "../../src/component/sequenced/kept";
import { EmbeddedInvariantError } from "../../src/lib/error";
import type { Spliced } from "../../../../docs/spec/fields/log.yaml";

interface Counts {
  /** The items of both renderings, nested ones among them. */
  items: number;
  bytes: number;
  /** `Kept.work` over the top list's keys; a tree's lists below it are not counted. */
  work: number;
  splices: number;
  moved: number;
}

type Case = (n: number, draw: () => number) => readonly [Value[], Value[]];

const row = (id: string, children?: Value): Value =>
  children === undefined
    ? { _id: id, text: `text of ${id}` }
    : { _id: id, text: `text of ${id}`, children };
const rows = (n: number, tag: string, children?: Value): Value[] =>
  Array.from({ length: n }, (_, at) => row(`${tag}${at}`, children));
const letters = (n: number, draw: () => number): Value[] =>
  Array.from({ length: n }, () => `k${Math.floor(draw() * 16)}`);

type Node = { _id: string; text: string; children: Node[] };

const leaf = (id: string): Node => ({ _id: id, text: "node", children: [] });

const tree = (n: number, tag: string): Node[] => {
  const nodes = Array.from({ length: n }, (_, at) => leaf(`${tag}${at}`));
  const roots: Node[] = [];
  nodes.forEach((node, at) =>
    (at < 4 ? roots : (nodes[(at >> 2) - 1]?.children ?? roots)).push(node),
  );
  return roots;
};

const cases: readonly (readonly [string, Case])[] = [
  [
    "one replaced",
    (n) => {
      const before = rows(n, "a");
      return [before, before.map((item, at) => (at === n >> 1 ? row("new") : item))];
    },
  ],
  ["children gained", (n) => [rows(n, "a"), rows(n, "a", [])]],
  ["children changed", (n) => [rows(n, "a", 1), rows(n, "a", [1])]],
  ["all replaced", (n) => [rows(n, "a"), rows(n, "b")]],
  ["reversed", (n) => [rows(n, "a"), rows(n, "a").reverse()]],
  [
    "one moved",
    (n) => {
      const before = rows(n, "a");
      return [before, [...before.slice(-1), ...before.slice(0, -1)]];
    },
  ],
  [
    "repeated keys edited",
    (n, draw) => {
      const before = letters(n, draw);
      const after = before.flatMap((item) => {
        const drawn = draw();
        return drawn < 0.015 ? [] : drawn < 0.03 ? [`k${Math.floor(draw() * 16)}`, item] : [item];
      });
      return [before, after];
    },
  ],
  ["repeated keys rewritten", (n, draw) => [letters(n, draw), letters(n, draw)]],
  [
    "nested children",
    (n) => {
      const after = tree(n, "a");
      let node = after[0];
      for (let next = node?.children[0]; node !== undefined && next !== undefined;) {
        node = next;
        next = node.children[0];
      }
      if (node !== undefined) node.text = "rewritten";
      const held = after[1]?.children ?? [];
      held.push(...held.splice(0, 1), leaf("added"));
      return [tree(n, "a"), after];
    },
  ],
];

export class CutCost {
  static #bytes = 0;

  static #measure<T>(run: () => T): T {
    const plain = globalThis.Int32Array;
    const slice = plain.prototype.slice;
    globalThis.Int32Array = new Proxy(plain, {
      construct(target, args, made) {
        const array: Int32Array = Reflect.construct(target, args, made);
        CutCost.#bytes += array.byteLength;
        return array;
      },
    });
    plain.prototype.slice = function (this: Int32Array, ...args) {
      const array = slice.apply(this, args);
      CutCost.#bytes += array.byteLength;
      return array;
    };
    try {
      return run();
    } finally {
      globalThis.Int32Array = plain;
      plain.prototype.slice = slice;
    }
  }

  static #items(this: void, value: Value): number {
    if (!Array.isArray(value)) return 0;
    let items = value.length;
    for (const item of value)
      if (typeof item === "object" && item !== null && "children" in item)
        items += CutCost.#items(item.children ?? null);
    return items;
  }

  static run(n: number, build: Case): Counts {
    let seed = 7;
    const draw = (): number => (seed = (seed * 1103515245 + 12345) & 0x7fffffff) / 0x80000000;
    const [before, after] = build(n, draw);
    CutCost.#bytes = 0;
    const cuts: Cut[] = CutCost.#measure(() => Cuts.spliced([], before, after));
    const bytes = CutCost.#bytes;
    if (JSON.stringify(Cuts.apply(before, cuts)) !== JSON.stringify(after))
      throw new EmbeddedInvariantError("cuts: a cut applied to the first rendering differs");
    const keys = (list: Value[]): string[] => list.map((item) => JSON.stringify(item));
    const { work } = new Kept(keys(before), keys(after));
    let moved = 0;
    for (const cut of cuts)
      if (cut.kind === "splice") moved += cut.removed + CutCost.#items(cut.placed);
    return {
      items: CutCost.#items(before) + CutCost.#items(after),
      bytes,
      work,
      splices: cuts.length,
      moved,
    };
  }

  /** {@link Spliced} */
  static lines(n: number): { lines: string[]; flat: boolean } {
    const lines: string[] = [];
    for (const [name, build] of cases) {
      const [small, large] = [CutCost.run(n, build), CutCost.run(10 * n, build)];
      const repeated = name.startsWith("repeated");
      const gates = [
        ["bytes", "typed-array bytes one cut allocates", (c: Counts) => 16 * c.items + 64],
        [
          "work",
          "keys read, diagonals advanced and items compared",
          (c: Counts) => 3 * c.items * (Math.log2(c.items) + (repeated ? c.moved : 0)),
        ],
        ["moved", "items its splices remove and place", () => Infinity],
        ["splices", "splices", () => Infinity],
      ] as const;
      for (const [gate, unit, most] of gates) {
        if (gate === "work" && name === "nested children") continue;
        const [at, atM] = [small[gate], large[gate]];
        const pass = at <= most(small) && atM <= most(large);
        const bound =
          gate === "bytes"
            ? "<= 16 bytes an item"
            : gate !== "work"
              ? "reported"
              : repeated
                ? "<= 3 (N + M) (log2(N + M) + D)"
                : "<= 3 (N + M) log2(N + M)";
        lines.push(
          `gate ${JSON.stringify({ item: "Spliced", gate: `cut ${name} ${gate} (TS)`, unit, n, m: 10 * n, at, atM, bound, pass })}`,
        );
      }
    }
    return { lines, flat: lines.every((line) => line.includes('"pass":true')) };
  }
}
