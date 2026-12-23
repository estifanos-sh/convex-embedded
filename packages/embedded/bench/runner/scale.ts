/**
 * The scale gates' lines, read back: every harness that holds a quadratics audit item or a G-series
 * cost law prints one `gate` line per gate. A measured gate's JSON names the item, the gate, what
 * it counts, the two sizes it ran at, its count at each, its bound and whether it holds; a verdict
 * gate's names the gate and whether it holds, beside the facts its harness reports.
 */
import { readFileSync } from "node:fs";

import { records } from "./json.ts";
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
  /** The listed row a red stands within (`bench/oracle/reds.json`): its owner and listed growth. */
  readonly listed: string | undefined;
  /** A verdict gate's line, the facts its red is read from. */
  readonly detail: string;
}

/**
 * A red the integrator listed in `bench/oracle/reds.json` (side `scale`): a harness's red gate,
 * or with no `gate` the harness's own failure, with its owner and counted cause. A listed red is
 * reported, not failed; one measured green fails, so its owner's fix deletes it, and one its
 * harness ran without measuring fails as unmeasured.
 */
interface Known {
  readonly harness: string;
  readonly gate: string | undefined;
  readonly owner: string;
  readonly cause: string;
}

interface Broken {
  readonly harness: string;
  readonly why: string;
}

/** What a run found of a listed row: `unasked` where its harness, or the row's axis of it, did not
 * run, or ran at the one size a growth cannot be measured from, and `unmeasured` where it ran and
 * printed no such gate. */
type Found = "red" | "green" | "unmeasured" | "unasked";

/** The counts a row keeps per operation or per change: what grows between two sizes is red. */
export const PER = /Per(Op|Change)$/;

/** One harness's run: its name, its standard output, its exit code and what it prints: `gates`, or
 * a size `report`, which holds no gate (principle 8: size is reported, never gated). A harness run
 * by axis names those it runs, each with how many sizes it runs at, in a `scale axes A:2,B:1` line,
 * each gate's first word its axis. */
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
  readonly known: readonly Known[];
  /** Each harness that ran, with the axes it named and the sizes each ran at. */
  readonly #ran: ReadonlyMap<string, ReadonlyMap<string, number> | undefined>;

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
    this.known = records(
      JSON.parse(readFileSync(new URL("../oracle/reds.json", import.meta.url), "utf8")),
    ).flatMap((row) => Scale.known(row) ?? []);
    this.#ran = new Map(
      runs.map(({ harness, output }) => {
        const axes = /^scale axes (.+)$/m.exec(output)?.[1];
        const sized = axes?.split(",").map((axis): [string, number] => {
          const [name = "", sizes] = axis.split(":");
          return [name, Number(sizes)];
        });
        return [harness, sized === undefined ? undefined : new Map(sized)];
      }),
    );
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
    if (item === undefined)
      return { harness, name: gate, pass, measure: undefined, listed: undefined, detail: text };
    const { unit, bound, n, m, listed } = {
      unit: field("unit"),
      bound: field("bound"),
      n: field("n"),
      m: field("m"),
      listed: field("listed"),
    };
    const [at, atM] = ["at", "atM"].map((name) => Scale.count(field(name)));
    if (
      typeof item !== "string" ||
      typeof unit !== "string" ||
      typeof bound !== "string" ||
      typeof n !== "number" ||
      typeof m !== "number" ||
      at === undefined ||
      atM === undefined ||
      (listed !== undefined && typeof listed !== "string")
    )
      return undefined;
    return {
      harness,
      name: item === "" ? gate : `${item} ${gate}`,
      pass,
      measure: { unit, n, m, at, atM, bound },
      listed,
      detail: "",
    };
  }

  static count(value: unknown): Count | undefined {
    return typeof value === "number" || typeof value === "boolean" || typeof value === "string"
      ? value
      : undefined;
  }

  /** A `reds.json` row of side `scale` naming a harness, or `undefined` for any other row. */
  static known(row: object): Known | undefined {
    const field = (name: string): unknown => Reflect.get(row, name);
    const [side, harness, gate, owner, cause] = ["side", "harness", "gate", "owner", "cause"].map(
      field,
    );
    return side === "scale" &&
      typeof harness === "string" &&
      (gate === undefined || typeof gate === "string") &&
      typeof owner === "string" &&
      typeof cause === "string"
      ? { harness, gate, owner, cause }
      : undefined;
  }

  /** The listed row `harness`'s red `gate` (or, `undefined`, its own failure) stands within. */
  #within(harness: string, gate: string | undefined): Known | undefined {
    return this.known.find((row) => row.harness === harness && row.gate === gate);
  }

  #found(row: Known): Found {
    if (!this.#ran.has(row.harness)) return "unasked";
    if (row.gate === undefined)
      return this.broken.some(({ harness }) => harness === row.harness) ? "red" : "green";
    const gates = this.gates.filter(
      ({ harness, name }) => harness === row.harness && name === row.gate,
    );
    if (gates.length > 0) return gates.every(({ pass }) => pass) ? "green" : "red";
    const axes = this.#ran.get(row.harness);
    if (axes === undefined) return "unmeasured";
    const sizes = axes.get(row.gate.split(" ", 1)[0] ?? "") ?? 0;
    return sizes < (PER.test(row.gate) ? 2 : 1) ? "unasked" : "unmeasured";
  }

  get failures(): string[] {
    return [
      ...this.broken
        .filter(({ harness }) => this.#within(harness, undefined) === undefined)
        .map(({ harness, why }) => `${harness} ${why}`),
      ...this.gates
        .filter(({ harness, name, pass }) => !pass && this.#within(harness, name) === undefined)
        .map(({ harness, name, measure, detail }) =>
          measure === undefined
            ? `${harness}: ${name}: ${detail.slice(0, 600)}`
            : `${harness}: ${name} (${measure.unit}): ${measure.at} -> ${measure.atM}`,
        ),
      ...this.known.flatMap((row) => {
        const found = this.#found(row);
        if (found === "green")
          return [
            `${Scale.line(row)} is no longer red: delete its row (owner ${row.owner}) in bench/oracle/reds.json`,
          ];
        return found === "unmeasured"
          ? [`${Scale.line(row)} was not measured: its harness printed no such gate`]
          : [];
      }),
    ];
  }

  /** The listed reds this run stood within, each with its owner and cause. */
  get listed(): string[] {
    return this.known
      .filter((row) => this.#found(row) === "red")
      .map((row) => `${Scale.line(row)} (owner ${row.owner}): ${row.cause}`);
  }

  static line(row: Known): string {
    return row.gate === undefined ? row.harness : `${row.harness}: ${row.gate}`;
  }

  get table(): Table {
    const count = (value: Count): string =>
      typeof value !== "number"
        ? String(value)
        : Number.isInteger(value)
          ? Table.number(value)
          : Table.number(value, 1);
    const verdict = (gate: Gate): string =>
      gate.pass
        ? gate.listed === undefined
          ? "pass"
          : `listed (${gate.listed})`
        : this.#within(gate.harness, gate.name) === undefined
          ? "RED"
          : "listed red";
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
        verdict(gate),
        gate.harness,
      ]),
      "Scale gates (each count at N and at M, M = 10N unless the gate's own law names another size; a verdict gate holds or not)",
      [2, 3, 4, 5],
    );
  }
}
