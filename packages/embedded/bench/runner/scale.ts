/**
 * The scale gates' lines, read back: every harness that holds a quadratics audit item or a G-series
 * cost law prints one `gate` line per gate, its JSON naming the item, the gate, what it counts,
 * the two sizes it ran at, its count at each, its bound and whether it holds.
 */
import { Table } from "./table.ts";

type Count = number | boolean | string;

interface Gate {
  readonly harness: string;
  readonly item: string;
  readonly gate: string;
  readonly unit: string;
  readonly n: number;
  readonly m: number;
  readonly at: Count;
  readonly atM: Count;
  readonly bound: string;
  readonly pass: boolean;
  /** The listed row a red stands within (`bench/oracle/reds.json`): its owner and listed growth. */
  readonly listed: string | undefined;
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
      const printed = output.split("\n").filter((line) => line.startsWith("gate "));
      const found = printed.flatMap((line) => Scale.decode(harness, line.slice(5)) ?? []);
      gates.push(...found);
      if (found.length < printed.length)
        broken.push(`${harness} printed ${printed.length - found.length} malformed gates`);
      // A harness whose gates all printed may exit non-zero for a red one; that is the gate's.
      if (found.length === 0 || (code !== 0 && found.every((gate) => gate.pass)))
        broken.push(`${harness} exited ${code} with ${found.length} gates`);
    }
    this.gates = gates;
    this.broken = broken;
  }

  /** A gate line's JSON, or `undefined` when it lacks a name, a count or a verdict. */
  static decode(harness: string, text: string): Gate | undefined {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      return undefined;
    }
    if (typeof parsed !== "object" || parsed === null) return undefined;
    const field = (name: string): unknown => Reflect.get(parsed, name);
    const { item, gate, unit, bound } = {
      item: field("item"),
      gate: field("gate"),
      unit: field("unit"),
      bound: field("bound"),
    };
    const [n, m] = ["n", "m"].map(field);
    const [at, atM] = ["at", "atM"].map((name) => Scale.count(field(name)));
    const pass = field("pass");
    const listed = field("listed");
    if (
      typeof item !== "string" ||
      typeof gate !== "string" ||
      typeof unit !== "string" ||
      typeof bound !== "string" ||
      typeof n !== "number" ||
      typeof m !== "number" ||
      at === undefined ||
      atM === undefined ||
      typeof pass !== "boolean" ||
      (listed !== undefined && typeof listed !== "string")
    )
      return undefined;
    return { harness, item, gate, unit, n, m, at, atM, bound, pass, listed };
  }

  static count(value: unknown): Count | undefined {
    return typeof value === "number" || typeof value === "boolean" || typeof value === "string"
      ? value
      : undefined;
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
    const count = (value: Count): string =>
      typeof value !== "number"
        ? String(value)
        : Number.isInteger(value)
          ? Table.number(value)
          : Table.number(value, 1);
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
        !gate.pass ? "RED" : gate.listed === undefined ? "pass" : `listed (${gate.listed})`,
        gate.harness,
      ]),
      "Scale gates (each count at N and at M, M = 10N unless the gate's own law names another size)",
      [3, 4, 5, 6],
    );
  }
}
