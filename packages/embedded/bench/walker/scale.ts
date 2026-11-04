/**
 * The quadratics audit's gates on the TypeScript side: each runs one shape at `n` and `10n` and is
 * flat when what it counts at `10n` is at most twice what it counts at `n`. The overrides gate
 * reads the traces `crates/bench/src/merge/parity.rs scale <dir>` writes into `dir`; the hosted
 * append's (C9) are `walker/hosted.ts`'s, the planned write's (C10) `walker/planned.ts`'s. Each gate is one `gate` line, its JSON as
 * `run.ts --race scale` reads it.
 */
import { FilesCost } from "./files";
import { OverlapCost } from "./overlaps";
import { SlotsCost } from "./slots";
import { Race } from "./v2";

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
    const pass = ({ small, large, bound = 2 }: Gate): boolean =>
      large <= bound * Math.max(small, 1);
    const lines = gates.map(
      (gate) =>
        `gate ${JSON.stringify({ item: gate.item, gate: `${gate.name} (TS)`, unit: gate.unit, n: gate.n, m: gate.m ?? 10 * gate.n, at: gate.small, atM: gate.large, bound: `<= ${gate.bound ?? 2}x`, pass: pass(gate) })}`,
    );
    return { lines, flat: gates.every(pass) };
  }
}
