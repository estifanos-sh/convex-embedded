/**
 * The quadratics audit's gates on the TypeScript side: each runs one shape at `n` and `10n` and is
 * flat when what it counts at `10n` is at most twice what it counts at `n`. The overrides gate
 * reads the traces `crates/bench/src/merge/parity.rs scale <dir>` writes into `dir`; the hosted
 * append's (C9) are `walker/hosted.ts`'s, the planned write's (C10) `walker/planned.ts`'s. Each gate is one `gate` line, its JSON as
 * `run.ts --race scale` reads it.
 */
import { FilesCost } from "./files";
import { ListCost } from "./lists";
import { OverlapCost } from "./overlaps";
import { SlotsCost } from "./slots";
import { Race } from "./v2";
import { ViewCost } from "./viewed";
import { WriteCost } from "./writes";

interface Gate {
  readonly item: string;
  readonly name: string;
  readonly unit: string;
  readonly n: number;
  /** The size `large` counts at, when not `10n`. */
  readonly m?: number;
  readonly small: number;
  readonly large: number;
  /** What `large` may be, as a multiple of `small`: twice for a flat gate. */
  readonly bound?: number;
}

export class Scale {
  static async run(dir: string): Promise<{ lines: string[]; flat: boolean }> {
    const gates: Gate[] = [];
    const held = [2_000, 20_000].map((events) => {
      const { records, reads } = Race.held(`${dir}/scale-${events}.json`, 5, 8);
      return Math.round(reads / Math.max(records, 1));
    });
    gates.push({
      item: "6",
      name: "overrides",
      unit: "order reads a record",
      n: 2_000,
      small: held[0] ?? 0,
      large: held[1] ?? 0,
    });
    const [filesSmall, filesLarge] = [await FilesCost.run(200), await FilesCost.run(2_000)];
    for (const [name, unit, count] of [
      ["page file urls", "getUrl calls an answer", (cost: typeof filesSmall) => cost.urls],
      ["page file bytes", "bytes an answer", (cost: typeof filesSmall) => cost.bytes],
    ] as const)
      gates.push({
        item: "C6",
        name,
        unit,
        n: 200,
        small: count(filesSmall),
        large: count(filesLarge),
      });
    gates.push({
      item: "20",
      name: "clones",
      unit: "elements stepped",
      n: 100_000,
      small: SlotsCost.run(100_000),
      large: SlotsCost.run(1_000_000),
    });
    gates.push(
      {
        item: "Q6",
        name: "sweeps",
        unit: "order reads and elements stepped",
        n: 600,
        small: ListCost.sweeps(600),
        large: ListCost.sweeps(6_000),
      },
      {
        item: "Q8",
        name: "members",
        unit: "values decoded",
        n: 500,
        small: ListCost.members(500),
        large: ListCost.members(5_000),
      },
      {
        item: "Q15",
        name: "tree clones",
        unit: "elements stepped",
        n: 600,
        small: ListCost.trees(600),
        large: ListCost.trees(6_000),
      },
      {
        item: "Q16",
        name: "containers",
        unit: "sibling slots read a page asked for",
        n: 600,
        small: ListCost.containers(600),
        large: ListCost.containers(6_000),
      },
      {
        item: "Q17",
        name: "plain appends",
        unit: "keys spelled",
        n: 800,
        small: ListCost.appends(800),
        large: ListCost.appends(8_000),
      },
      {
        item: "Q3",
        name: "text write",
        unit: "code units read per 100 scalars",
        n: 20_000,
        small: WriteCost.device(20_000),
        large: WriteCost.device(200_000),
      },
      {
        item: "Q7",
        name: "assigns",
        unit: "key comparisons past the bounds check's",
        n: 100,
        small: WriteCost.assigns(100),
        large: WriteCost.assigns(1_000),
      },
      {
        item: "Q9",
        name: "settle",
        unit: "order reads and elements stepped",
        n: 200,
        small: ListCost.settle(200),
        large: ListCost.settle(2_000),
        bound: 20,
      },
    );
    for (const [name, run] of [
      ["overlaps", OverlapCost.assign],
      ["reopened", OverlapCost.reopened],
    ] as const)
      gates.push({
        item: name === "overlaps" ? "M1" : "M2",
        name,
        unit: "elements, descents and index steps",
        n: 50,
        small: run(50),
        large: run(500),
        bound: 20,
      });
    for (const shape of ViewCost.shapes) {
      const [small, large] = [
        await ViewCost.run(shape, 20, 2, 3, 7),
        await ViewCost.run(shape, 200, 2, 3, 7),
      ];
      gates.push({
        item: "V1",
        name: `view ${shape.name}`,
        unit: "documents a record's fields.view reads",
        n: 20,
        small: Math.round(small.documents),
        large: Math.round(large.documents),
      });
    }
    const pass = ({ small, large, bound = 2 }: Gate): boolean =>
      large <= bound * Math.max(small, 1);
    const lines = gates.map(
      (gate) =>
        `gate ${JSON.stringify({ item: gate.item, gate: `${gate.name} (TS)`, unit: gate.unit, n: gate.n, m: gate.m ?? 10 * gate.n, at: gate.small, atM: gate.large, bound: `<= ${gate.bound ?? 2}x`, pass: pass(gate) })}`,
    );
    return { lines, flat: gates.every(pass) };
  }
}
