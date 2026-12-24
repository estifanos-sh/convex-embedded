/**
 * The scale gates' lines, read back: every harness that holds a quadratics audit item or a G-series
 * cost law prints one `gate` line per gate. A measured gate's JSON names the item, the gate, what
 * it counts, the two sizes it ran at, its count at each, its bound and whether it holds; a verdict
 * gate's names the gate and whether it holds, beside the facts its harness reports.
 */

import { Table } from "./table.ts";

type Count = number | boolean | string;

/** What a measured gate counted: its unit, the two sizes, its count at each and its bound. */
interface Measure {
  readonly unit: string;
  readonly n: number;
  readonly m: number;
  readonly at: Count;
  readonly atM: Count;
  readonly bound: string;
}

interface Gate {
  readonly harness: string;
  /** The gate's name in its harness: a measured gate's item and gate, a verdict gate's text. */
  readonly name: string;
  readonly pass: boolean;
  readonly measure: Measure | undefined;
  /** A verdict gate's line, the facts its red is read from. */
  readonly detail: string;
}

interface Broken {
  readonly harness: string;
  readonly why: string;
}

/** The counts a row keeps per operation or per change: what grows between two sizes is red. */
export const PER = /Per(Op|Change)$/;

/** One harness's run: its name, its standard output, its exit code and what it prints: `gates`, or
 * a size `report`, which holds no gate (principle 8: size is reported, never gated). */
export interface Ran {
  readonly harness: string;
  readonly output: string;
  readonly code: number;
  readonly prints: "gates" | "report";
}

export class Scale {
  readonly gates: readonly Gate[];
  /** Harnesses that failed, or that print gates and printed none. */
  readonly broken: readonly Broken[];

  constructor(runs: readonly Ran[]) {
    const gates: Gate[] = [];
    const broken: Broken[] = [];
    for (const { harness, output, code, prints } of runs) {
      const printed = output.split("\n").filter((line) => line.startsWith("gate "));
      const found = printed.flatMap((line) => Scale.decode(harness, line.slice(5)) ?? []);
      gates.push(...found);
      if (found.length < printed.length)
        broken.push({ harness, why: `printed ${printed.length - found.length} malformed gates` });
      // A harness whose gates all printed may exit non-zero for a red one; that is the gate's.
      if (
        (prints === "gates" && found.length === 0) ||
        (code !== 0 && found.every((gate) => gate.pass))
      )
        broken.push({ harness, why: `exited ${code} with ${found.length} gates` });
    }
    this.gates = gates;
    this.broken = broken;
  }

  /** A gate line's JSON, or `undefined` when it lacks a name or a verdict. */
  static decode(harness: string, text: string): Gate | undefined {
    let parsed: unknown;
    try {
      parsed = JSON.parse(text);
    } catch {
      return undefined;
    }
    if (typeof parsed !== "object" || parsed === null) return undefined;
    const field = (name: string): unknown => Reflect.get(parsed, name);
    const [item, gate, pass] = [field("item"), field("gate"), field("pass")];
    if (typeof gate !== "string" || typeof pass !== "boolean") return undefined;
    if (item === undefined) return { harness, name: gate, pass, measure: undefined, detail: text };
    const { unit, bound, n, m } = {
      unit: field("unit"),
      bound: field("bound"),
      n: field("n"),
      m: field("m"),
    };
    const [at, atM] = ["at", "atM"].map((name) => Scale.count(field(name)));
    if (
      typeof item !== "string" ||
      typeof unit !== "string" ||
      typeof bound !== "string" ||
      typeof n !== "number" ||
      typeof m !== "number" ||
      at === undefined ||
      atM === undefined
    )
      return undefined;
    return {
      harness,
      name: item === "" ? gate : `${item} ${gate}`,
      pass,
      measure: { unit, n, m, at, atM, bound },
      detail: "",
    };
  }

  static count(value: unknown): Count | undefined {
    return typeof value === "number" || typeof value === "boolean" || typeof value === "string"
      ? value
      : undefined;
  }

  get failures(): string[] {
    return [
      ...this.broken.map(({ harness, why }) => `${harness} ${why}`),
      ...this.gates
        .filter(({ pass }) => !pass)
        .map(({ harness, name, measure, detail }) =>
          measure === undefined
            ? `${harness}: ${name}: ${detail.slice(0, 600)}`
            : `${harness}: ${name} (${measure.unit}): ${measure.at} -> ${measure.atM}`,
        ),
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
      ["gate", "counts", "N", "at N", "M", "at M", "bound", "verdict", "harness"],
      this.gates.map((gate) => [
        gate.name,
        gate.measure?.unit ?? "",
        gate.measure === undefined ? "" : Table.number(gate.measure.n),
        gate.measure === undefined ? "" : count(gate.measure.at),
        gate.measure === undefined ? "" : Table.number(gate.measure.m),
        gate.measure === undefined ? "" : count(gate.measure.atM),
        gate.measure?.bound ?? "",
        gate.pass ? "pass" : "RED",
        gate.harness,
      ]),
      "Scale gates (each count at N and at M, M = 10N unless the gate's own law names another size; a verdict gate holds or not)",
      [2, 3, 4, 5],
    );
  }
}
