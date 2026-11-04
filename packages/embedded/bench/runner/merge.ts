import { createHash } from "node:crypto";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { basename, join } from "node:path";
import { gunzipSync } from "node:zlib";

import { type Json, load, record, records, text } from "./json.ts";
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

const PORTS = ["native", "wasm", "ts"] as const;
const KEYS = [
  "records",
  "ops",
  "digest",
  "edits",
  "text",
  "root",
  "roots",
  "rootsRead",
  "pages",
  "parted",
  "dropped",
  "purged",
  "ordinals",
  "opsDigest",
  "voided",
  "cuts",
  "overlays",
  "indexed",
  "framed",
  "visits",
  "visitsMost",
  "scanned",
  "scannedMost",
  "ownMost",
] as const;
/** The spike S2 checks (ARCHITECTURE.md §5 a, b, d, e, g) a line fails on when any parted. */
const CHECKS = [
  "cutsParted",
  "forksParted",
  "overlaysParted",
  "dropsParted",
  "indexParted",
] as const;
/** What the same-origin generator's lines must agree on across the ports. */
const ORIGIN = [
  "origin",
  "k",
  "records",
  "text",
  "root",
  "indexed",
  "indexParted",
  "framed",
  "visits",
  "visitsMost",
  "scanned",
  "scannedMost",
  "ownMost",
  "summaries",
  "indexBytes",
  "parted",
  "converged",
] as const;

const lines = (output: string): Json[] =>
  output
    .split("\n")
    .filter((line) => line.trim() !== "")
    .flatMap((line) => {
      const parsed: unknown = JSON.parse(line);
      return record(parsed) ? [parsed] : [];
    });

/**
 * The v2 engine's ports driving the same traces, one JSON line per trace each: Rust native and
 * for `wasm32-wasip1` under Node's WASI (`crates/bench/src/merge/parity.rs v2`) and TypeScript
 * (`bench/walker.ts v2`). A trace agrees when every port placed the same canonical ops and
 * reached the same text and roots, no device parted from the head, every device converged, and
 * the TypeScript head reopened from its pages parted on nothing (`lazy`).
 */
export class Engine {
  readonly config: string;
  readonly traces: readonly (readonly Json[])[];

  constructor(config: string, outputs: readonly string[]) {
    const ports = outputs.map(lines);
    const count = Math.max(...ports.map((port) => port.length));
    if (ports.some((port) => port.length !== count)) {
      throw new Error(
        `the v2 engine's ports printed ${ports.map((port) => port.length).join("/")} lines`,
      );
    }
    this.config = config;
    this.traces = Array.from({ length: count }, (_, index) =>
      ports.map((port) => port[index]).filter((line): line is Json => line !== undefined),
    );
  }

  static agrees(traces: readonly Json[]): boolean {
    const [first] = traces;
    if (first === undefined) return false;
    const converged = `${text(first.writers)}/${text(first.writers)}`;
    return traces.every(
      (line) =>
        KEYS.every((key) => JSON.stringify(line[key]) === JSON.stringify(first[key])) &&
        line.parted === 0 &&
        line.rootsParted === 0 &&
        CHECKS.every((key) => (line[key] ?? 0) === 0) &&
        (line.lazy ?? 0) === 0 &&
        line.converged === converged,
    );
  }

  /** The traces the ports part on, or on which a device parted or did not converge. */
  get failures(): string[] {
    return this.traces.filter((each) => !Engine.agrees(each)).map((each) => text(each[0]?.trace));
  }

  table(generated: string): Table {
    const row = (name: string, traces: readonly (readonly Json[])[]): string[] => {
      const agree = traces.filter((each) => Engine.agrees(each)).length;
      const converged = traces.filter(
        (each) => each[0]?.converged === `${text(each[0]?.writers)}/${text(each[0]?.writers)}`,
      ).length;
      const sum = (read: (each: readonly Json[]) => number): string =>
        Table.number(traces.reduce((total, each) => total + read(each), 0));
      return [
        name,
        sum((each) => Number(each[0]?.records)),
        sum((each) => Number(each[0]?.ops)),
        `${agree}/${traces.length}`,
        `${converged}/${traces.length}`,
        ...PORTS.map((_, port) => sum((each) => Number(each[port]?.ms))),
      ];
    };
    const histories = this.traces.filter((each) => text(each[0]?.trace).includes(generated));
    const rows = this.traces
      .filter((each) => !text(each[0]?.trace).includes(generated))
      .map((each) => row(basename(text(each[0]?.trace), ".json"), [each]));
    if (histories.length > 0) rows.push(row(`${histories.length} generated histories`, histories));
    return new Table(
      ["trace", "records", "ops", "agree", "converged", ...PORTS.map((port) => `${port} ms`)],
      rows,
      `v2 engine parity, ${this.config}: Rust native and wasm and TypeScript`,
      [1, 2, 5, 6, 7],
    );
  }
}

/**
 * The same-origin generator run by each port: `k` devices' records at one left origin. A line
 * agrees when every port printed it alike, the order's descents placed as the scan at every insert
 * and the devices converged. A placement's visits are a fixed number of root-to-leaf descents, so
 * what may grow with `k` is their depth: the most visits past those at `k = 2` stay within
 * `2 log2 k + 2` less its value at 2, where the scan's comparisons grow as `k`.
 */
export class Origin {
  readonly lines: readonly (readonly Json[])[];

  constructor(outputs: readonly string[]) {
    const ports = outputs.map(lines);
    const count = Math.max(...ports.map((port) => port.length));
    this.lines = Array.from({ length: count }, (_, index) =>
      ports.map((port) => port[index]).filter((line): line is Json => line !== undefined),
    );
  }

  /** The most visits of `kind`'s line at `k = 2`, from which a line's growth is counted. */
  #floor(kind: unknown): number {
    const line = this.lines.find((each) => each[0]?.origin === kind && each[0]?.k === 2);
    return Number(line?.[0]?.visitsMost ?? 0);
  }

  #grown(first: Json): number {
    return Number(first.visitsMost) - this.#floor(first.origin);
  }

  agrees(lines: readonly Json[]): boolean {
    const [first] = lines;
    if (first === undefined || lines.length !== PORTS.length) return false;
    return (
      lines.every((line) =>
        ORIGIN.every((key) => JSON.stringify(line[key]) === JSON.stringify(first[key])),
      ) &&
      first.indexParted === 0 &&
      first.parted === 0 &&
      first.converged === `${text(first.k)}/${text(first.k)}` &&
      (Number(first.k) < 2 || this.#grown(first) <= Number(first.bound) - 4)
    );
  }

  get failures(): string[] {
    return this.lines
      .filter((each) => !this.agrees(each))
      .map((each) => `origin ${text(each[0]?.origin)} k=${text(each[0]?.k)}`);
  }

  table(): Table {
    const rows = this.lines.map((each) => {
      const [first] = each;
      return [
        text(first?.origin),
        text(first?.k),
        text(first?.scanned),
        text(first?.scannedMost),
        text(first?.visitsMost),
        first === undefined || Number(first.k) < 2 ? "" : text(this.#grown(first)),
        text(first?.bound),
        text(first?.ownMost),
        text(first?.summaries),
        text(first?.indexBytes),
        this.agrees(each) ? "yes" : "no",
      ];
    });
    return new Table(
      [
        "origin",
        "k",
        "scanned",
        "most scanned",
        "most visits",
        "past k=2",
        "2 log2 k + 2",
        "most own",
        "summaries",
        "earliest bytes",
        "agree",
      ],
      rows,
      "same-origin placement: the scan's comparisons beside the order's descents",
      [1, 2, 3, 4, 5, 6, 7, 8, 9],
    );
  }
}

/**
 * Model A on the v2 field ported twice (`crates/bench/src/merge/kinds.rs`, `bench/walker.ts
 * kinds`), run over the same concurrent histories. Each prints one line per event of a history
 * and ends with whether every device converged and how many checks failed. A history agrees
 * when both ports printed the same lines, it converged, no check failed and every reopen matched.
 */
export class Kinds {
  static readonly SCHEMAS = [
    "count",
    "cell",
    "set",
    "map",
    "text",
    "rich",
    "list",
    "tree",
    "cycle",
    "doc",
    "ids",
    "optional",
  ] as const;
  /** Histories per schema: (seed, steps, writers), two to eight writers. */
  static readonly HISTORIES = Array.from({ length: 14 }, (_, index) => {
    const seed = index + 2;
    return [seed, 250, (seed % 7) + 2] as const;
  });

  readonly histories: readonly [string, readonly string[], readonly string[]][];

  constructor(rust: string, typescript: string) {
    this.histories = Kinds.paired(rust, typescript);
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

  static fields(rust: readonly string[]): Map<string, string> {
    const last = rust.at(-1) ?? "";
    return new Map(
      last
        .split(" ")
        .slice(1)
        .map((field) => {
          const equals = field.indexOf("=");
          return equals < 0 ? [field, ""] : [field.slice(0, equals), field.slice(equals + 1)];
        }),
    );
  }

  static agrees(rust: readonly string[], typescript: readonly string[]): boolean {
    if (rust.length === 0 || rust.length !== typescript.length) return false;
    if (rust.some((line, index) => line !== typescript[index])) return false;
    if (!(rust.at(-1) ?? "").startsWith("end ")) return false;
    const fields = Kinds.fields(rust);
    const [reopened, reopens] = (fields.get("reopens") ?? "0/1").split("/");
    return (
      fields.get("converged") === "true" && fields.get("errors") === "0" && reopened === reopens
    );
  }

  get failures(): string[] {
    return this.histories
      .filter(([, rust, script]) => !Kinds.agrees(rust, script))
      .map(([path]) => path);
  }

  table(): Table {
    const outcomes = ["merge", "head", "archived", "drops", "purges"];
    const rows = Kinds.SCHEMAS.flatMap((schema) => {
      const mine = this.histories.filter(([path]) => basename(path).startsWith(`${schema}-`));
      if (mine.length === 0) return [];
      const agree = mine.filter(([, rust, script]) => Kinds.agrees(rust, script)).length;
      const totals = new Map<string, number>();
      for (const [, rust] of mine) {
        for (const [name, value] of Kinds.fields(rust)) {
          if (/^\d+$/.test(value)) totals.set(name, (totals.get(name) ?? 0) + Number(value));
        }
      }
      return [
        [
          schema,
          `${agree}/${mine.length}`,
          Table.number(mine.reduce((sum, [, rust]) => sum + rust.length, 0)),
          ...outcomes.map((name) => Table.number(totals.get(name) ?? 0)),
        ],
      ];
    });
    return new Table(
      ["schema", "agree", "lines", ...outcomes],
      rows,
      "Kinds parity: Rust and TypeScript, model A on the v2 field, 2-8 writers",
      [1, 2, 3, 4, 5, 6, 7],
    );
  }
}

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
    this.traces = Kinds.paired(rust, typescript);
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
