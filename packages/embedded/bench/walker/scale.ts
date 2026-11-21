/**
 * The quadratics audit's gates on the TypeScript side: each runs one shape at `n` and `10n` and is
 * flat when what it counts at `10n` is at most twice what it counts at `n`. The hosted append's
 * (C9) are `walker/hosted.ts`'s, the planned write's (C10) `walker/planned.ts`'s. Each gate is one
 * `gate` line, its JSON as `run.ts --race scale` reads it.
 */
import { FilesCost } from "./files";
import { ViewCost } from "./viewed";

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
  static async run(): Promise<{ lines: string[]; flat: boolean }> {
    const gates: Gate[] = [];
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
