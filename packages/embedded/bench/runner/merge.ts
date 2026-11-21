import { createHash } from "node:crypto";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { gunzipSync } from "node:zlib";

import { type Json, load, records, text } from "./json.ts";
import { Table } from "./table.ts";

const SEQUENTIAL =
  "https://raw.githubusercontent.com/josephg/editing-traces/762fa6c51605c88a05ebe5c4b9d4540caca30b97/sequential_traces/";
const CONCURRENT =
  "https://raw.githubusercontent.com/josephg/egwalker-paper/4d9bef55e4f2e3b3b8b0efe8f91cd35d34ed35a8/datasets/";

/**
 * The editing traces the merge race replays, fetched once at a pinned commit and verified by
 * sha256. The sequential traces are `josephg/editing-traces`': `automerge-paper` is Martin
 * Kleppmann's from `automerge/automerge-perf` (MIT), and `rustcode`, `sveltecomponent` and
 * `seph-blog1` are Joseph Gentle's (CC BY 4.0). The concurrent ones are Eg-walker's evaluation
 * traces (`josephg/egwalker-paper` `datasets/`, Gentle & Kleppmann, EuroSys 2025): `C1` and `C2`
 * are `friendsforever` and `clownschool` (CC BY 4.0) repeated, and `A1` and `A2` the histories
 * `dt git-import` made of a Node.js and a Git source file. None is redistributed: each is kept
 * decompressed in the checkout's own `target/bench/traces`.
 */
export const TRACES: Readonly<Record<string, readonly [string, string]>> = {
  "automerge-paper": [
    `${SEQUENTIAL}automerge-paper.json.gz`,
    "42c0ff1720c0cad77077e190e36135c9cab9f7bbc266351c0a7fe4981c6a1546",
  ],
  "seph-blog1": [
    `${SEQUENTIAL}seph-blog1.json.gz`,
    "43b5d326ca8c9094cd94e28ab66cd2f3073ce2893db959a0388c53f0aed8156d",
  ],
  rustcode: [
    `${SEQUENTIAL}rustcode.json.gz`,
    "a13d472b5641dcad18d52882eff8c2d68ecbc27aa0f1e5a17eeb42f0f3130f38",
  ],
  sveltecomponent: [
    `${SEQUENTIAL}sveltecomponent.json.gz`,
    "0393353a1ff0281f4a2adad080b0843bffa7988f9a4869ed04faf0984f78a234",
  ],
  C1: [`${CONCURRENT}C1.json`, "24379137d793e9860f5252e0a513732ff222292c7c2b77d22d7816f62b5c01de"],
  C2: [`${CONCURRENT}C2.json`, "130f86013d72b558571d0a41edd9d56024a04b47311210dabeca99217b608154"],
  A1: [`${CONCURRENT}A1.json`, "de81b07d1a15cd8f8be32ca5ae78d308969b37f29db688b1746cc0561333bf19"],
  A2: [`${CONCURRENT}A2.json`, "d81efb97c3316c0b8d9555f26be2fcbe57e70f36b2e5fd38256e636a747bfba0"],
};

/** The named traces decompressed in `directory`, fetching and verifying those it lacks. */
export const traces = async (directory: string, names: readonly string[]): Promise<string[]> => {
  const unknown = names.filter((name) => !(name in TRACES));
  if (unknown.length > 0) {
    throw new Error(
      `unknown traces ${unknown.join(", ")}; one of ${Object.keys(TRACES).join(", ")}`,
    );
  }
  mkdirSync(directory, { recursive: true });
  const paths: string[] = [];
  for (const name of names) {
    const path = join(directory, `${name}.json`);
    paths.push(path);
    const source = TRACES[name];
    if (existsSync(path) || source === undefined) continue;
    const [url, digest] = source;
    const response = await fetch(url);
    if (!response.ok) throw new Error(`fetching the ${name} trace: ${response.status}`);
    const fetched = Buffer.from(await response.arrayBuffer());
    const found = createHash("sha256").update(fetched).digest("hex");
    if (found !== digest) {
      throw new Error(`the ${name} trace's sha256 is ${found}, not the pinned ${digest}`);
    }
    writeFileSync(path, url.endsWith(".gz") ? gunzipSync(fetched) : fetched);
  }
  return paths;
};

const KIB = 1024;
const MIB = 1024 * 1024;
// Each measure a row shows: its label, and how a row reads it (`undefined` where it measured none).
const MEASURES: readonly [string, (row: Json) => number | undefined][] = [
  ["µs / op", (row) => (Number(row.applyMs) * 1000) / Math.max(Number(row.patches), 1)],
  [
    "µs / op, with update",
    (row) => (Number(row.updateMs) * 1000) / Math.max(Number(row.patches), 1),
  ],
  ["wire B / op", (row) => Number(row.updateBytes) / Math.max(Number(row.patches), 1)],
  [
    "resident MiB",
    (row) => (typeof row.residentBytes === "number" ? row.residentBytes / MIB : undefined),
  ],
  ["save ms", (row) => Number(row.saveMs)],
  ["save KiB", (row) => Number(row.saveBytes) / KIB],
  ["load ms", (row) => Number(row.loadMs)],
];

/**
 * One host's merge trace race report (`crates/bench/src/merge/race.rs` natively, `bench/merge.ts`
 * in a browser): a row per engine and trace, each patch replayed as its own transaction, then
 * replayed again encoding each update, the memory the document held, and a save and a load.
 */
export const mergeTable = (path: string): Table | undefined => {
  const report = load(path);
  if (report === undefined || !Array.isArray(report.rows)) return undefined;
  const rows = records(report.rows);
  const engines = [...new Set(rows.map((row) => text(row.engine)))];
  const byTrace = new Map<string, Map<string, Json>>();
  for (const row of rows) {
    const measured = byTrace.get(text(row.trace)) ?? new Map<string, Json>();
    byTrace.set(text(row.trace), measured);
    measured.set(text(row.engine), row);
  }
  const out: string[][] = [];
  for (const [trace, measured] of byTrace) {
    const patches = Number([...measured.values()][0]?.patches ?? 0);
    MEASURES.forEach(([label, read], index) => {
      const values = new Map([...measured].map(([engine, row]) => [engine, read(row)]));
      const known = [...values.values()].filter((value) => value !== undefined);
      const best = known.length > 1 ? Math.min(...known) : undefined;
      out.push([
        index === 0 ? `${trace} (${Table.number(patches)} ops)` : "",
        label,
        ...engines.map((engine) => {
          const value = values.get(engine);
          if (value === undefined) return "-  ";
          const cell = Table.number(value, value < 10 ? 3 : 1);
          return value === best ? `${cell} *` : `${cell}  `;
        }),
      ]);
    });
  }
  return new Table(
    ["trace", "measure", ...engines],
    out,
    `Merge trace race, ${text(report.host)} (one transaction per patch; * least)`,
    engines.map((_, index) => 2 + index),
  );
};

/**
 * The order-independent fold ported twice (`crates/bench/src/merge/fold.rs replay`, `bench/walker.ts
 * fold replay`), run over the same traces of rows, held rows, authored records, settlements,
 * removals and filtered reads. A trace agrees when both ports printed the same lines through its
 * `end` line: every outcome, value, shape and work counter.
 */
export class Folds {
  /** Traces: (seed, steps, writers, purged at a quarter, a half and three quarters). */
  static readonly TRACES = [
    [3, 300, 2, false],
    [4, 300, 3, false],
    [5, 300, 10, false],
    [6, 600, 10, false],
    [7, 300, 2, true],
    [8, 300, 3, true],
    [9, 600, 10, true],
  ] as const;

  readonly traces: readonly [string, readonly string[], readonly string[]][];

  constructor(rust: string, typescript: string) {
    this.traces = Folds.paired(rust, typescript);
  }

  /** Each path's lines from both ports, `<path> <line>` per line of their outputs. */
  static paired(
    rust: string,
    typescript: string,
  ): readonly [string, readonly string[], readonly string[]][] {
    const [rusts, scripts] = [rust, typescript].map((output) => {
      const found = new Map<string, string[]>();
      for (const line of output.split("\n")) {
        const space = line.indexOf(" ");
        if (space < 0 || space === line.length - 1) continue;
        const path = line.slice(0, space);
        const held = found.get(path);
        if (held === undefined) found.set(path, [line.slice(space + 1)]);
        else held.push(line.slice(space + 1));
      }
      return found;
    });
    const paths = [...new Set([...(rusts?.keys() ?? []), ...(scripts?.keys() ?? [])])].sort();
    return paths.map((path) => [path, rusts?.get(path) ?? [], scripts?.get(path) ?? []]);
  }

  static agrees(rust: readonly string[], typescript: readonly string[]): boolean {
    return (
      rust.length > 0 &&
      rust.length === typescript.length &&
      rust.every((line, index) => line === typescript[index]) &&
      (rust.at(-1) ?? "").startsWith("end ")
    );
  }

  get failures(): string[] {
    return this.traces
      .filter(([, rust, script]) => !Folds.agrees(rust, script))
      .map(([path, rust, script]) => {
        const at = rust.findIndex((line, index) => line !== script[index]);
        return `${path}: line ${at < 0 ? rust.length : at}: ${rust[at] ?? "(none)"} | ${script[at] ?? "(none)"}`;
      });
  }

  table(): Table {
    const rows = this.traces.map(([path, rust, script]) => [
      basename(path),
      Folds.agrees(rust, script) ? "yes" : "no",
      Table.number(rust.length),
      Table.number(rust.filter((line) => line.endsWith(" refused")).length),
    ]);
    return new Table(
      ["trace", "agree", "lines", "refused"],
      rows,
      "Fold parity: Rust and TypeScript, the order-independent fold, 2, 3 and 10 writers",
      [2, 3],
    );
  }
}
