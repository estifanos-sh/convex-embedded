/**
 * The quadratics audit's gates on the TypeScript side: each runs one shape at `n` and `10n` and is
 * flat when what it counts at `10n` is at most twice what it counts at `n`. The overrides gate
 * reads the traces `crates/sequence/examples/parity.rs scale <dir>` writes into `dir`.
 */
import { Simulation } from "./component";
import { FanCost } from "./fan";
import { SlotsCost } from "./slots";
import { StagedCost } from "./staged";
import { Race } from "./v2";

interface Gate {
  readonly name: string;
  readonly small: number;
  readonly large: number;
}

export class Scale {
  static async run(dir: string): Promise<{ lines: string[]; flat: boolean }> {
    const gates: Gate[] = [];
    const receipts = [await Simulation.receipts(200, 20), await Simulation.receipts(200, 200)];
    gates.push({
      name: "receipts written",
      small: receipts[0]?.written ?? 0,
      large: receipts[1]?.written ?? 0,
    });
    gates.push({
      name: "receipts read",
      small: receipts[0]?.read ?? 0,
      large: receipts[1]?.read ?? 0,
    });
    gates.push({
      name: "tombstones",
      small: await Simulation.tombstones(2_000),
      large: await Simulation.tombstones(20_000),
    });
    const held = [2_000, 20_000].map((events) => {
      const { records, reads } = Race.held(`${dir}/scale-${events}.json`, 5, 8);
      return Math.round(reads / Math.max(records, 1));
    });
    gates.push({ name: "overrides", small: held[0] ?? 0, large: held[1] ?? 0 });
    for (const shape of ["replicas", "tilings"] as const)
      gates.push({
        name: `fan ${shape}`,
        small: await FanCost.run(shape, 100),
        large: await FanCost.run(shape, 1_000),
      });
    for (const shape of ["inserts", "patches"] as const)
      gates.push({
        name: `staged ${shape}`,
        small: await StagedCost.run(shape, 1_000),
        large: await StagedCost.run(shape, 10_000),
      });
    gates.push({ name: "clones", small: SlotsCost.run(100_000), large: SlotsCost.run(1_000_000) });
    const lines = gates.map(
      ({ name, small, large }) =>
        `scale ${name}: n=${small} 10n=${large} flat=${large <= 2 * Math.max(small, 1)}`,
    );
    return { lines, flat: gates.every(({ small, large }) => large <= 2 * Math.max(small, 1)) };
  }
}
