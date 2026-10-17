import { type Json, load, median, record, records, text } from "./json.ts";
import { Table } from "./table.ts";

const MIB = 1024 * 1024;
const READS = new Set(["hydrate", "list", "filter", "point", "detail"]);
const FEATURES = new Set([
  "text",
  "items",
  "items-bound",
  "page",
  "file-store",
  "file-get-all",
  "file-get",
  "file-url",
]);
const RANKED = new Set(["product", "engine"]);
// A lead smaller than this share of the runner-up is a tie, whatever the spreads.
const TIE = 0.05;

type Value = (row: Json) => number;

/** One cell: the median of a value across trials, and its spread. */
class Stat {
  readonly median: number;
  readonly low: number;
  readonly high: number;
  readonly trials: number;
  /** Whether any trial behind it ran on a quiet machine. */
  readonly valid: boolean;

  constructor(rows: readonly Json[], value: Value) {
    const quiet = rows.filter((row) => row.valid !== false);
    const values = (quiet.length > 0 ? quiet : rows).map(value);
    this.median = median(values);
    this.low = Math.min(...values);
    this.high = Math.max(...values);
    this.trials = values.length;
    this.valid = quiet.length > 0;
  }

  get text(): string {
    const digits = this.median < 10 ? 1 : 0;
    const spread =
      this.trials > 1
        ? ` [${Table.number(this.low, digits)}..${Table.number(this.high, digits)}]`
        : "";
    return `${Table.number(this.median, digits)}${spread}${this.valid ? "" : " !"}`;
  }

  /** Whether this lower value leads `other` past the tie threshold and both spreads. */
  beats(other: Stat): boolean {
    return this.high < other.low && other.median - this.median > TIE * other.median;
  }
}

const key = (row: Json): string =>
  `${Number(row.scale)}\0${text(row.workload)}\0${text(row.phase)}`;
const mib = (value: unknown): string =>
  typeof value === "number" ? (value / MIB).toFixed(1) : "-";
const perOp = (row: Json): number => (record(row.perOp) ? Number(row.perOp.median) : 0);

/**
 * One host's Linear bench report: every run's rows, checks and the subjects' certificates. A
 * browser report gathers every trial's runs; each comparison shows the median across the quiet
 * trials with the trials' range beside it, `!` marking a cell with no quiet trial behind it. A
 * Node or mobile report is one run. Memory is reported, never gated.
 */
export class Linear {
  readonly browser: string;
  readonly rows: readonly Json[];
  readonly checks: readonly Json[];
  readonly certificates: Json;
  readonly runs: readonly Json[];

  private constructor(loaded: Json) {
    this.browser = text(loaded.browser);
    this.rows = records(loaded.rows);
    this.checks = records(loaded.checks);
    this.certificates = record(loaded.certificates) ? loaded.certificates : {};
    this.runs = records(loaded.runs);
  }

  /** The report at `path`, or `undefined` when the bench wrote none or another shape. */
  static open(path: string): Linear | undefined {
    const loaded = load(path);
    if (loaded === undefined || !Array.isArray(loaded.rows)) return undefined;
    return new Linear(loaded);
  }

  /** Each row that wrote past a bound on purpose, with the refusal it was answered. */
  refusals(): string[] {
    return [
      ...new Set(
        this.rows
          .filter((row) => typeof row.refusal === "string")
          .map(
            (row) =>
              `${text(row.subject)} ${text(row.workload)} at ${Table.number(Number(row.scale))}: ${text(row.refusal)}`,
          ),
      ),
    ];
  }

  /** A line for each run the machine was not quiet through. */
  noise(): string[] {
    return this.runs.flatMap((run) => {
      const machine = record(run.machine) ? run.machine : {};
      if (machine.quiet !== false) return [];
      const heavy = Array.isArray(machine.heavy)
        ? machine.heavy.map((each) => `; ${text(each)}`)
        : [];
      return [
        `not quiet: trial ${text(run.trial)} ${text(run.subject)} ${text(run.mode)}: other work at ` +
          `${text(machine.medianCpu)}% of a core (max ${text(machine.maxCpu)}%)${heavy.join("")}`,
      ];
    });
  }

  /** Each failed correctness check and each run that did not finish. */
  failures(): string[] {
    return [
      ...this.checks
        .filter((check) => check.pass !== true)
        .map(
          (check) =>
            `${text(check.subject)} at ${Table.number(Number(check.scale))} failed ${text(check.check)}: ${text(check.detail)}`,
        ),
      ...this.runs
        .filter((run) => (run.code ?? 0) !== 0)
        .map(
          (run) =>
            `${text(run.subject)} ${text(run.mode)} (trial ${text(run.trial)}) exited ${text(run.code)}`,
        ),
    ];
  }

  get subjects(): string[] {
    return [...new Set(this.rows.map((row) => text(row.subject)))];
  }

  certificate(subject: string): Json {
    const found = this.certificates[subject];
    return record(found) ? found : {};
  }

  /** Whether a subject competes: a product, or the engine labelled engine-level. */
  ranked(subject: string): boolean {
    return RANKED.has(text(this.certificate(subject).role ?? "product"));
  }

  label(subject: string): string {
    const certificate = this.certificate(subject);
    const tags = [
      certificate.role === "engine" ? "engine-level" : "",
      certificate.thread === "main" ? "main thread" : "",
    ].filter(Boolean);
    return tags.length > 0 ? `${subject} (${tags.join(", ")})` : subject;
  }

  get contenders(): string[] {
    return this.subjects.filter((subject) => this.ranked(subject));
  }

  get contending(): Json[] {
    const ranked = new Set(this.contenders);
    return this.rows.filter((row) => ranked.has(text(row.subject)));
  }

  /** Every table of a browser report: correctness, the ranked comparisons, diagnostics. */
  tables(): Table[] {
    const b = this.browser;
    const made = [
      this.correctness(),
      this.compare(
        (row) => row.workload === "startup",
        (row) => Number(row.ms),
        `Startup, ${b} (ms from before the module's import through its first list, with ` +
          "import/open/query; cold: a fresh profile and an empty store; storage-cold: a new " +
          "browser process on the store)",
        ["import", "open", "query"],
      ),
      this.compare(
        (row) => ["load", "stored-bytes", "logical-bytes"].includes(text(row.workload)),
        (row) => (text(row.workload).endsWith("-bytes") ? Number(row.ms) / MIB : Number(row.ms)),
        `Load, ${b} (ms for every transaction and the durable close, with the close; stored and ` +
          "logical bytes in MiB)",
        ["close"],
        (row) => row.workload === "load",
      ),
      this.compare(
        (row) => row.workload === "write" && row.phase === "strict",
        perOp,
        `Writes, strict, ${b} (µs a write, its median: each acknowledged only once a ` +
          "persistence fence covers it)",
      ),
      this.compare(
        (row) => row.workload === "write" && row.phase === "grouped",
        (row) => (Number(row.ms) * 1000) / Math.max(1, Number(row.ops)),
        `Writes, grouped, ${b} (µs a write over the run: the same transactions and one fence in ` +
          "the timer, with the fence's ms)",
        ["fence"],
      ),
      this.compare(
        (row) => READS.has(text(row.workload)),
        (row) => (row.workload === "hydrate" ? Number(row.ms) : perOp(row)),
        `Reads, ${b} (µs an operation, its median; hydrate: ms for every issue)`,
      ),
      this.thread(),
      this.memory(),
      this.diagnostics(),
      this.features(),
    ];
    return made.filter((table): table is Table => table !== undefined && table.rows.length > 0);
  }

  correctness(): Table {
    const grouped = new Map<string, Json[]>();
    for (const check of this.checks) {
      const at = `${text(check.subject)}\0${Number(check.scale)}`;
      grouped.set(at, [...(grouped.get(at) ?? []), check]);
    }
    const rows = [...grouped].map(([at, checks]) => {
      const [subject = "", scale = "0"] = at.split("\0");
      const failed = checks.find((check) => check.pass !== true);
      return [
        subject,
        Table.number(Number(scale)),
        `${checks.filter((check) => check.pass === true).length}/${checks.length}`,
        failed === undefined
          ? "pass"
          : `FAIL ${text(failed.check)}: ${text(failed.detail).slice(0, 80)}`,
      ];
    });
    return new Table(
      ["subject", "scale", "passed", "verdict"],
      rows,
      `Correctness, ${this.browser}: every answer against the oracle's, by digest`,
      [1, 2],
    );
  }

  compare(
    chosen: (row: Json) => boolean,
    value: Value,
    title: string,
    parts: readonly string[] = [],
    ranks: (row: Json) => boolean = () => true,
  ): Table | undefined {
    const grouped = new Map<string, Map<string, Json[]>>();
    for (const row of this.contending.filter(chosen)) {
      const cells = grouped.get(key(row)) ?? new Map<string, Json[]>();
      grouped.set(key(row), cells);
      cells.set(text(row.subject), [...(cells.get(text(row.subject)) ?? []), row]);
    }
    if (grouped.size === 0) return undefined;
    const subjects = this.contenders;
    const rows = [...grouped].map(([at, measured]) => {
      const [scale = "0", workload = "", phase = ""] = at.split("\0");
      const first = [...measured.values()][0]?.[0] ?? {};
      return [
        Table.number(Number(scale)),
        workload,
        phase,
        ...Linear.cells(measured, subjects, value, parts, ranks(first)),
      ];
    });
    return new Table(
      ["scale", "workload", "phase", ...subjects.map((subject) => this.label(subject))],
      rows,
      title,
      [0, ...subjects.map((_, index) => 3 + index)],
      `the median across trials [the trials' range]; * leads every other range and by over ` +
        `${TIE * 100}%; ! no quiet trial; n/c the subject cannot certify this tier`,
    );
  }

  static cells(
    measured: Map<string, Json[]>,
    subjects: readonly string[],
    value: Value,
    parts: readonly string[],
    ranks: boolean,
  ): string[] {
    const stats = new Map<string, Stat>();
    for (const [subject, rows] of measured) {
      if (!rows.some((row) => typeof row.rejected === "string")) {
        stats.set(subject, new Stat(rows, value));
      }
    }
    const leader = ranks ? Linear.leader(stats) : undefined;
    return subjects.map((subject) => {
      const rows = measured.get(subject);
      const stat = stats.get(subject);
      if (rows === undefined) return "-";
      if (stat === undefined) return "n/c";
      const cell = stat.text + Linear.parted(rows, parts);
      return subject === leader ? `${cell} *` : cell;
    });
  }

  /** The median of each named part across the trials, as ` (a/b/c)`. */
  static parted(rows: readonly Json[], parts: readonly string[]): string {
    const of = (row: Json): Json => (record(row.parts) ? row.parts : {});
    if (!rows.some((row) => parts.some((part) => part in of(row)))) return "";
    const medians = parts.map((part) => median(rows.map((row) => Number(of(row)[part] ?? 0))));
    return ` (${medians.map((each) => Table.number(each)).join("/")})`;
  }

  /** The subject whose value beats every other's, or `undefined` when any two tie. */
  static leader(stats: Map<string, Stat>): string | undefined {
    if (stats.size < 2) return undefined;
    const [best] = [...stats].sort(([, a], [, b]) => a.median - b.median)[0] ?? [];
    const top = best === undefined ? undefined : stats.get(best);
    if (top === undefined) return undefined;
    return [...stats].every(([subject, stat]) => subject === best || top.beats(stat))
      ? best
      : undefined;
  }

  thread(): Table | undefined {
    const cells = new Map<string, Map<string, string>>();
    for (const row of this.contending) {
      const cost = row.mainThread;
      if (record(cost) && (row.trial ?? 0) === 0) {
        const share = (100 * Number(cost.busyMs)) / Math.max(1e-9, Number(cost.wallMs));
        const tasks = cost.longTasks;
        const long =
          tasks === undefined || tasks === null
            ? ""
            : ` lt ${text(tasks)}/${Table.number(Number(cost.longTaskMs))}ms`;
        Linear.put(
          cells,
          row,
          `${Table.number(Number(cost.busyMs))}ms ${share.toFixed(0)}% max ` +
            `${Table.number(Number(cost.maxGapMs))}ms${long}`,
        );
      }
    }
    return this.textTable(
      cells,
      this.contenders,
      `Main-thread cost, ${this.browser} (the first trial's probe pass: busy ms and share of the ` +
        "pass, the longest wait an input would have had, long tasks where reported)",
    );
  }

  memory(): Table | undefined {
    const cells = new Map<string, Map<string, string>>();
    for (const row of this.contending) {
      const peak = Linear.peak(row.memory);
      if (peak !== undefined && (row.trial ?? 0) === 0) Linear.put(cells, row, peak);
    }
    return this.textTable(cells, this.contenders, `Memory, ${this.browser} (${this.measured})`);
  }

  diagnostics(): Table | undefined {
    const subjects = this.subjects.filter((subject) => !this.ranked(subject));
    const cells = new Map<string, Map<string, string>>();
    for (const row of this.rows) {
      if (subjects.includes(text(row.subject)) && !FEATURES.has(text(row.workload))) {
        Linear.put(cells, row, Linear.plain(row));
      }
    }
    return this.textTable(
      cells,
      subjects,
      `Diagnostics, ${this.browser} (never ranked; ms, a median µs an operation in brackets, ` +
        "bytes in MiB; each trial's value, the last shown)",
    );
  }

  features(): Table | undefined {
    const cells = new Map<string, Map<string, string>>();
    for (const row of this.rows) {
      if (FEATURES.has(text(row.workload))) {
        Linear.put(cells, row, `${Table.number(Number(row.ops))} ops ${Linear.plain(row)}`);
      }
    }
    const subjects = this.subjects.filter((subject) =>
      [...cells.values()].some((measured) => measured.has(subject)),
    );
    return this.textTable(
      cells,
      subjects,
      `Feature diagnostics, ${this.browser} (embedded only, never ranked; ms, a median µs an ` +
        "operation in brackets)",
    );
  }

  static put(cells: Map<string, Map<string, string>>, row: Json, cell: string): void {
    const measured = cells.get(key(row)) ?? new Map<string, string>();
    cells.set(key(row), measured);
    measured.set(text(row.subject), cell);
  }

  static plain(row: Json): string {
    if (typeof row.rejected === "string") return "n/c";
    if (text(row.workload).endsWith("-bytes")) return (Number(row.ms) / MIB).toFixed(1);
    const each = record(row.perOp) ? ` [${Table.number(Number(row.perOp.median))}µs]` : "";
    return `${Table.number(Number(row.ms), 1)}${each}`;
  }

  textTable(
    cells: Map<string, Map<string, string>>,
    subjects: readonly string[],
    title: string,
  ): Table | undefined {
    if (cells.size === 0 || subjects.length === 0) return undefined;
    const rows = [...cells].map(([at, measured]) => {
      const [scale = "0", workload = "", phase = ""] = at.split("\0");
      return [
        Table.number(Number(scale)),
        workload,
        phase,
        ...subjects.map((subject) => measured.get(subject) ?? "-"),
      ];
    });
    return new Table(
      ["scale", "workload", "phase", ...subjects.map((subject) => this.label(subject))],
      rows,
      title,
      [0, ...subjects.map((_, index) => 3 + index)],
    );
  }

  get measured(): string {
    if (this.browser === "ios" || this.browser === "android") {
      return "MiB: the app's footprint (iOS) or resident set (Android), then its peak";
    }
    if (this.browser === "node" || this.browser === "bun") {
      return (
        "MiB: physical footprint / its peak (Linux: PSS / USS), V8 heapUsed / heapTotal, " +
        "the addon's heap peak, rss / maxRSS"
      );
    }
    return (
      "MiB, the first trial: a worker's WASM memory, the page's (a main-thread engine), the " +
      "module's heap peak, and the page's JS above the harness's own (Chromium)"
    );
  }

  /** A row's memory in MiB as a cell's text, or `undefined` when it read none. */
  static peak(memory: unknown): string | undefined {
    if (!record(memory)) return undefined;
    if (record(memory.device)) {
      return `${mib(memory.device.current)} / peak ${mib(memory.device.peak)}`;
    }
    const heap = record(memory.heap) ? `heap ${mib(memory.heap.peak)}` : undefined;
    if (record(memory.process)) {
      const process = memory.process;
      const physical = "pss" in process ? ["pss", "uss"] : ["footprint", "footprintPeak"];
      return [
        physical.map((name) => mib(process[name])).join(" / "),
        `v8 ${mib(process.heapUsed)} / ${mib(process.heapTotal)}`,
        ...(heap === undefined ? [] : [heap]),
        `rss ${mib(process.rss)} / ${mib(process.maxRss)}`,
      ].join(" ");
    }
    const parts: string[] = [];
    if (typeof memory.wasmBytes === "number") parts.push(`wasm ${mib(memory.wasmBytes)}`);
    if (typeof memory.pageWasmBytes === "number") {
      parts.push(`page wasm ${mib(memory.pageWasmBytes)}`);
    }
    if (heap !== undefined) parts.push(heap);
    if (typeof memory.jsBytes === "number") {
      parts.push(`js +${mib(memory.jsBytes - Number(memory.jsBaseline ?? 0))}`);
    }
    return parts.length > 0 ? parts.join(" ") : undefined;
  }

  /** Every table, refusal, noise line and failure of the report, printed; returns the failures. */
  show(tables = this.tables()): string[] {
    for (const table of tables) console.log(table.text);
    for (const refusal of this.refusals()) console.log(`refused on purpose: ${refusal}`);
    for (const noise of this.noise()) console.warn(noise);
    return this.failures();
  }
}
