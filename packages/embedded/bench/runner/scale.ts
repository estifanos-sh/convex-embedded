/**
 * The scale gates' lines, read back: every harness that holds a quadratics audit item or a G-series
 * cost law prints one `gate` line per gate, its JSON naming the item, the gate, what it counts,
 * the two sizes it ran at, its count at each, its bound and whether it holds.
 */
import { Table } from "./table.ts";

interface Gate {
  readonly harness: string;
  readonly item: string;
  readonly gate: string;
  readonly unit: string;
  readonly n: number;
  readonly m: number;
  readonly at: number;
  readonly atM: number;
  readonly bound: string;
  readonly pass: boolean;
}

/** One harness's run: its name, its standard output and its exit code. */
export interface Ran {
  readonly harness: string;
  readonly output: string;
  readonly code: number;
}

export class Scale {
  readonly gates: readonly Gate[];
  /** Harnesses that failed, or printed no gate. */
  readonly broken: readonly string[];

  constructor(runs: readonly Ran[]) {
    const gates: Gate[] = [];
    const broken: string[] = [];
    for (const { harness, output, code } of runs) {
      const found = output
        .split("\n")
        .filter((line) => line.startsWith("gate "))
        .map((line) => ({ harness, ...(JSON.parse(line.slice(5)) as Omit<Gate, "harness">) }));
      gates.push(...found);
      // A harness whose gates all printed may exit non-zero for a red one; that is the gate's.
      if (found.length === 0 || (code !== 0 && found.every((gate) => gate.pass)))
        broken.push(`${harness} exited ${code} with ${found.length} gates`);
    }
    this.gates = gates;
    this.broken = broken;
  }

  get failures(): string[] {
    return [
      ...this.broken,
      ...this.gates
        .filter((gate) => !gate.pass)
        .map((gate) => `${gate.item} ${gate.gate} (${gate.unit}): ${gate.at} -> ${gate.atM}`),
    ];
  }

  get table(): Table {
    const count = (value: number): string =>
      Number.isInteger(value) ? Table.number(value) : Table.number(value, 1);
    return new Table(
      ["item", "gate", "counts", "N", "at N", "M", "at M", "bound", "verdict", "harness"],
      this.gates.map((gate) => [
        gate.item,
        gate.gate,
        gate.unit,
        Table.number(gate.n),
        count(gate.at),
        Table.number(gate.m),
        count(gate.atM),
        gate.bound,
        gate.pass ? "pass" : "RED",
        gate.harness,
      ]),
      "Scale gates (each count at N and at M, M = 10N unless the gate's own law names another size)",
      [3, 4, 5, 6],
    );
  }
}
