import { existsSync, readFileSync } from "node:fs";

import { type Json, load, record, records, text } from "./json.ts";
import { Gates, type Gate } from "./gates.ts";
import { Table } from "./table.ts";
import type { Line, Room } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Cost } from "../../../../docs/spec/sync/pages.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";

/** A workload's timed part, in epoch seconds. */
export interface Window {
  name: string;
  first: number;
  last: number;
}

interface Stats {
  count: number;
  /** The completions Convex answered from its query cache, which ran nothing. */
  cached: number;
  occ: number;
  occExhausted: number;
  totalMs: number;
  p50Ms: number;
  p90Ms: number;
  p99Ms: number;
  userP50Ms: number;
  databaseReadDocuments: number;
  databaseReadBytes: number;
  databaseWriteDocuments: number;
  databaseWriteBytes: number;
}

interface Crossings {
  runs: number;
  calls: number;
  /** The most one run made, a push call's contexts ({@link Room}). */
  most: number;
  /** Each target's calls and the argument bytes they carried. */
  targets: Record<string, [number, number]>;
}

interface Conflict {
  writer: string;
  reader: string;
  table: string;
  count: number;
  failed: number;
  attempts: number;
}

interface Limit {
  function: string;
  limit: string;
  runs: number;
  crossed: number;
  peak: number;
  of: number;
  at: string;
}

const USAGE = [
  "databaseReadDocuments",
  "databaseReadBytes",
  "databaseWriteDocuments",
  "databaseWriteBytes",
] as const;
// The backend's warning once a transaction passes a share of a limit, and its refusal past one,
// each naming what it counts, as `convex logs` shows them.
const NEAR = /Many (.+?) in a single function execution \(actual: (\d+), limit: (\d+)\)/;
const CROSSED = /Too many (.+?) in a single function execution \(limit: (\d+)\)/;
const round = (value: number): number => Math.round(value * 10) / 10;
const SETTLE = /_settle:run$/;

/** A function's name: its component's path, when it runs in one, and identifier. */
const named = (event: Json): string => {
  const component = event.componentPath;
  const identifier = text(event.identifier);
  return typeof component === "string" && component !== ""
    ? `${component}/${identifier}`
    : identifier;
};

/**
 * What the backend ran during each workload's timed part, by function, from `convex logs --jsonl
 * --success`: one completion per execution, with its execution time and what it read and wrote.
 * Beside them, the document revisions each workload wrote, by table, and the backend's health as
 * Convex's insights report it for a cloud deployment: write conflicts and the transaction limits
 * functions came near. Reported; {@link Verdicts} gates only the component's, in the checks it names.
 */
export class Functions {
  /** How long the log stream is given to deliver the last executions once a race ends. */
  static readonly SETTLE_MS = 2000;
  readonly events: readonly Json[];
  readonly windows: readonly Window[];
  readonly revisions: Map<string, Record<string, number>>;
  /** The subscription reruns each workload's run caused that answered what their last run did. */
  readonly unchanged: ReadonlyMap<string, number>;

  constructor(
    path: string,
    windows: readonly Window[],
    revisions: Map<string, Record<string, number>>,
    unchanged: ReadonlyMap<string, number>,
  ) {
    const lines = existsSync(path) ? readFileSync(path, "utf8").split("\n") : [];
    this.events = lines.flatMap((line) => {
      try {
        const event: unknown = JSON.parse(line);
        return record(event) && event.kind === "Completion" ? [event] : [];
      } catch {
        return [];
      }
    });
    this.windows = windows;
    this.revisions = revisions;
    this.unchanged = unchanged;
  }

  report(): Json {
    return Object.fromEntries(
      this.windows.map((window) => [
        window.name,
        {
          functions: Object.fromEntries(this.functions(window)),
          revisions: this.revisions.get(window.name) ?? null,
          unchanged: this.unchanged.get(window.name) ?? null,
          conflicts: this.conflicts(window),
          limits: this.limits(window),
          crossings: Object.fromEntries(this.crossings(window)),
        },
      ]),
    );
  }

  /**
   * {@link Seated}: each function's runs within `window` that called the component, the calls they
   * made by target and the argument bytes those carried, as `linear/convex/calls.ts` logs them.
   */
  crossings(window: Window): Map<string, Crossings> {
    const out = new Map<string, Crossings>();
    for (const event of this.within(window)) {
      const marked = records(event.logLines).flatMap((line) => {
        const messages = (Array.isArray(line.messages) ? line.messages : []).map((message) =>
          text(message).replaceAll("'", ""),
        );
        const at = messages.indexOf("embedded-bench-call");
        return at < 0
          ? []
          : [{ target: messages[at + 2] ?? "", bytes: Number(messages[at + 3] ?? 0) }];
      });
      if (marked.length === 0) continue;
      const held = out.get(named(event)) ?? { runs: 0, calls: 0, most: 0, targets: {} };
      held.runs += 1;
      held.calls += marked.length;
      held.most = Math.max(held.most, marked.length);
      for (const { target, bytes } of marked) {
        const name = target.replace(/^.*childComponent\//, "");
        const [calls, carried] = held.targets[name] ?? [0, 0];
        held.targets[name] = [calls + 1, carried + bytes];
      }
      out.set(named(event), held);
    }
    return out;
  }

  within(window: Window): Json[] {
    return this.events.filter(
      (event) =>
        typeof event.timestamp === "number" &&
        window.first <= event.timestamp &&
        event.timestamp <= window.last,
    );
  }

  /** Each function that completed within `window`: count, time and usage, the costliest first. */
  functions(window: Window): Map<string, Stats> {
    const grouped = new Map<string, Json[]>();
    for (const event of this.within(window)) {
      grouped.set(named(event), [...(grouped.get(named(event)) ?? []), event]);
    }
    const stats = [...grouped].map(([name, events]) => [name, Functions.stats(events)] as const);
    return new Map(stats.sort(([, a], [, b]) => b.totalMs - a.totalMs));
  }

  static stats(events: readonly Json[]): Stats {
    const milliseconds = (key: string): number[] =>
      events
        .map((event) => event[key])
        .filter((value) => typeof value === "number")
        .map((value) => value * 1000)
        .sort((a, b) => a - b);
    const middle = (values: readonly number[]): number => values[values.length >> 1] ?? 0;
    const times = milliseconds("executionTime");
    const usage = events.map((event) => (record(event.usageStats) ? event.usageStats : {}));
    const mean = (key: string): number =>
      round(usage.reduce((sum, each) => sum + Number(each[key] ?? 0), 0) / events.length);
    return {
      count: events.length,
      cached: events.filter((event) => event.cachedResult === true).length,
      occ: events.filter((event) => event.occInfo).length,
      occExhausted: events.filter((event) => event.occInfo && !event.willRetry).length,
      totalMs: round(times.reduce((sum, time) => sum + time, 0)),
      p50Ms: round(middle(times)),
      p90Ms: round(times[Math.floor(times.length * 0.9)] ?? 0),
      p99Ms: round(times[Math.floor(times.length * 0.99)] ?? 0),
      userP50Ms: round(middle(milliseconds("userExecutionTime"))),
      databaseReadDocuments: mean(USAGE[0]),
      databaseReadBytes: mean(USAGE[1]),
      databaseWriteDocuments: mean(USAGE[2]),
      databaseWriteBytes: mean(USAGE[3]),
    };
  }

  /** The `embedded:pull` runs in `window` that ran after a settle's commit, the last before them. */
  settled(window: Window): number {
    const events = this.within(window);
    const commits = events
      .filter(
        (event) =>
          event.udfType === "Mutation" &&
          !event.occInfo &&
          !event.error &&
          record(event.usageStats) &&
          Number(event.usageStats.databaseWriteDocuments ?? 0) > 0,
      )
      .map((event) => ({
        at: Number(event.timestamp),
        settle: SETTLE.test(text(event.identifier)),
      }))
      .sort((a, b) => a.at - b.at);
    let settled = 0;
    for (const event of events) {
      if (event.identifier !== "embedded:pull" || event.cachedResult === true) continue;
      const at = Number(event.executionTimestamp);
      let low = 0;
      let high = commits.length;
      while (low < high) {
        const middle = (low + high) >> 1;
        if ((commits[middle]?.at ?? Infinity) <= at) low = middle + 1;
        else high = middle;
      }
      if (commits[low - 1]?.settle === true) settled += 1;
    }
    return settled;
  }

  /**
   * Each pair of functions that conflicted within `window`, most first. An attempt that lost an
   * optimistic concurrency race carries `occInfo` (the log stream's `occ_info`): `writeSource`,
   * the table it wrote, and `retryCount`; one Convex will not retry (`willRetry` false) failed.
   */
  conflicts(window: Window): Conflict[] {
    const pairs = new Map<string, Conflict>();
    for (const event of this.within(window)) {
      const occ = event.occInfo;
      if (!record(occ)) continue;
      const table =
        [occ.componentPath, occ.tableName]
          .filter((part) => part)
          .map(text)
          .join("/") || "-";
      const writer = text(occ.writeSource);
      const reader = named(event);
      const at = `${writer}\0${reader}\0${table}`;
      const pair = pairs.get(at) ?? { writer, reader, table, count: 0, failed: 0, attempts: 0 };
      pairs.set(at, pair);
      pair.count += 1;
      pair.failed += event.willRetry ? 0 : 1;
      pair.attempts = Math.max(pair.attempts, Number(occ.retryCount ?? 0) + 1);
    }
    return [...pairs.values()].sort((a, b) => b.count - a.count);
  }

  /** The `embedded:push` runs within `window`, and those whose last attempt ended in an error or lost its optimistic concurrency race: an attempt Convex retries (`willRetry`) is not a failed push. */
  pushes(window: Window): { runs: number; failed: number } {
    const runs = this.within(window).filter((event) => event.identifier === "embedded:push");
    return {
      runs: runs.length,
      failed: runs.filter((event) => !event.willRetry && (event.error || event.occInfo)).length,
    };
  }

  /** The documents every run within `window` read and wrote, and the conflicts they met. */
  spent(window: Window): { documents: number; conflicts: number; exhausted: number } {
    let documents = 0;
    for (const stat of this.functions(window).values())
      documents += stat.count * (stat.databaseReadDocuments + stat.databaseWriteDocuments);
    const pairs = this.conflicts(window);
    return {
      documents,
      conflicts: pairs.reduce((sum, pair) => sum + pair.count, 0),
      exhausted: pairs.reduce((sum, pair) => sum + pair.failed, 0),
    };
  }

  /** Each limit a function came near or crossed within `window`, the nearest first. */
  limits(window: Window): Limit[] {
    const found = new Map<string, Limit>();
    for (const event of this.within(window)) {
      for (const [kind, [actual, limit, at]] of Functions.peaks(event)) {
        const name = named(event);
        const row = found.get(`${name}\0${kind}`) ?? {
          function: name,
          limit: kind,
          runs: 0,
          crossed: 0,
          peak: 0,
          of: 1,
          at: "",
        };
        found.set(`${name}\0${kind}`, row);
        row.runs += 1;
        row.crossed += actual >= limit ? 1 : 0;
        if (actual / limit > row.peak / row.of) Object.assign(row, { peak: actual, of: limit, at });
      }
    }
    return [...found.values()].sort((a, b) => b.peak / b.of - a.peak / a.of);
  }

  /** The nearest one execution came to each limit: actual, limit, and the call it was in. */
  static peaks(event: Json): Map<string, [number, number, string]> {
    const peaks = new Map<string, [number, number, string]>();
    for (const line of records(event.logLines)) {
      for (const message of Array.isArray(line.messages) ? line.messages : []) {
        const near = NEAR.exec(text(message));
        if (near?.[1] !== undefined && Number(near[2]) > (peaks.get(near[1])?.[0] ?? -1)) {
          peaks.set(near[1], [Number(near[2]), Number(near[3]), text(line.udfPath ?? "")]);
        }
      }
    }
    const crossed = CROSSED.exec(text(event.error ?? ""));
    if (crossed?.[1] !== undefined)
      peaks.set(crossed[1], [Number(crossed[2]), Number(crossed[2]), ""]);
    return peaks;
  }

  table(): Table {
    const rows = this.windows.flatMap((window) =>
      [...this.functions(window)].map(([name, stat]) => [
        window.name,
        name,
        String(stat.count),
        String(stat.cached),
        Table.number(stat.totalMs),
        stat.p50Ms.toFixed(1),
        stat.userP50Ms.toFixed(1),
        stat.databaseReadDocuments.toFixed(0),
        stat.databaseWriteDocuments.toFixed(0),
      ]),
    );
    return new Table(
      [
        "workload",
        "function",
        "runs",
        "cached",
        "total ms",
        "p50 ms",
        "own p50",
        "reads",
        "writes",
      ],
      rows,
      "Backend executions over each timed part (cached: of the runs, answered from Convex's " +
        "query cache; reads and writes: documents per run)",
      [2, 3, 4, 5, 6, 7, 8],
    );
  }

  health(): Table[] {
    const conflicts = this.windows.flatMap((window) =>
      this.conflicts(window).map((pair) => [
        window.name,
        pair.reader,
        pair.writer,
        pair.table,
        String(pair.count),
        String(pair.attempts),
        String(pair.failed),
      ]),
    );
    const limits = this.windows.flatMap((window) =>
      this.limits(window).map((row) => [
        window.name,
        row.function,
        row.limit,
        String(row.runs),
        String(row.crossed),
        `${Table.number(row.peak)}/${Table.number(row.of)} (${((100 * row.peak) / row.of).toFixed(0)}%)`,
        row.at,
      ]),
    );
    return [
      new Table(
        ["workload", "function", "conflicted with", "table", "count", "attempt", "failed"],
        conflicts,
        "Write conflicts over each timed part (attempt: the most a retry reached; failed: " +
          "mutations that failed after their retries)",
        [4, 5, 6],
      ),
      new Table(
        ["workload", "function", "limit", "runs near", "crossed", "peak", "at"],
        limits,
        "Transaction limits approached over each timed part (runs near: warned)",
        [3, 4, 5],
      ),
    ];
  }
}

/**
 * The product checks' verdicts (`bench/checks.ts`), with what each cost the deployment: the calls
 * the devices and the scheduler made and the documents those calls read and wrote over its timed
 * part, per keystroke. A nested call is counted inside the call that made it; a scheduled one, a
 * settle or a component's pass, is a call of its own.
 */
export class Verdicts {
  readonly rows: readonly [string, Json][];
  readonly functions: Functions;
  /** The plain preview's function log, when a workload ran its plain Convex control. */
  readonly plain: Functions | undefined;
  /** The checks whose process failed, by window: each is red whatever its report says. */
  readonly red: ReadonlySet<string>;
  /** The red checks that wrote no report. */
  readonly silent: readonly string[];

  constructor(
    written: readonly string[],
    functions: Functions,
    red: readonly string[],
    plain?: Functions,
  ) {
    const rows: [string, Json][] = [];
    for (const path of written) {
      const report = load(path);
      const [row] = records(report?.rows);
      if (report !== undefined && record(report.check) && row !== undefined) {
        const host =
          row.browser === undefined || row.browser === "node" ? "" : ` ${text(row.browser)}`;
        rows.push([`${text(report.scale ?? row.scale)}${host} ${text(row.workload)}`, report]);
      }
    }
    const named = new Set(rows.map(([name]) => name));
    this.rows = rows;
    this.functions = functions;
    this.plain = plain;
    this.red = new Set(red);
    this.silent = red.filter((name) => !named.has(name));
  }

  /** The checks holding the component's functions under {@link Line}. */
  static readonly #LINED: ReadonlySet<string> = new Set([
    "kinds",
    "kinds-typed",
    "drain-kinds",
    "blocks",
    "reset",
    "hosted-list",
  ]);

  /** The log lines Convex keeps of one run. */
  static readonly #LINES = 256;

  passed(name: string, report: Json): boolean {
    return (
      record(report.check) &&
      report.check.pass === true &&
      !this.red.has(name) &&
      this.lined(name, report).length === 0 &&
      this.counted(report, name).every((gate) => gate.pass)
    );
  }

  counted(report: Json, name?: string): Gate[] {
    return [
      ...this.grown(report),
      ...this.touched(report),
      ...(name === undefined
        ? []
        : new Gates(this.functions, this.rows, this.plain).of(name, report)),
    ];
  }

  /** {@link Cost}: `embedded:pull`'s runs and documents over one change, beside plain Convex's. */
  touched(report: Json): Gate[] {
    const changes = records(report.changes);
    const cost = (shape: unknown, subject: string, pages: number, identifiers: string[]) => {
      const change = changes.find(
        (each) => each.shape === shape && each.subject === subject && each.pages === pages,
      );
      const within =
        change === undefined
          ? []
          : this.functions.within({
              name: "",
              first: Number(change.from),
              last: Number(change.to),
            });
      const runs = within
        .slice(within.findIndex((event) => event.identifier === change?.by) + 1)
        .filter((event) => identifiers.includes(text(event.identifier)) && !event.error);
      return {
        runs: runs.length,
        documents: runs.reduce(
          (sum, event) =>
            sum +
            Number(record(event.usageStats) ? (event.usageStats.databaseReadDocuments ?? 0) : 0),
          0,
        ),
      };
    };
    const held = [...new Set(changes.map((change) => Number(change.pages)))].sort((a, b) => a - b);
    const [n, m] = held;
    if (n === undefined || m === undefined) return [];
    return [...new Set(changes.map((change) => change.shape))].flatMap((shape) => {
      const small = cost(shape, "embedded", n, ["embedded:pull"]);
      const large = cost(shape, "embedded", m, ["embedded:pull"]);
      const plain = cost(shape, "plain", n, ["watch:paged", "watch:window"]);
      const plainM = cost(shape, "plain", m, ["watch:paged", "watch:window"]);
      return [
        {
          item: "touched",
          gate: `${text(shape)}: embedded:pull runs one change costs (plain Convex ${plain.runs} at N, ${plainM.runs} at M)`,
          unit: "runs per change",
          n,
          m,
          at: small.runs,
          atM: large.runs,
          bound: "at M <= at N",
          pass: small.runs > 0 && large.runs <= small.runs,
        },
        {
          item: "touched",
          gate: `${text(shape)}: embedded:pull documents one change reads (plain Convex ${plain.documents} at N, ${plainM.documents} at M)`,
          unit: "documents read per change",
          n,
          m,
          at: small.documents,
          atM: large.documents,
          bound: "<= 1.5x",
          pass: small.documents > 0 && large.documents <= 1.5 * small.documents,
        },
      ];
    });
  }

  /**
   * The most-written push of each call's window: what it read and wrote per record must not grow
   * from the one-record push to the larger ones (a push's fixed part only falls per record).
   */
  grown(report: Json): Gate[] {
    const stats = record(report.stats) ? report.stats : {};
    const committed = records(stats.phases).map((phase) =>
      this.functions
        .within({ name: "", first: Number(phase.from), last: Number(phase.to) })
        .filter((event) => event.identifier === "embedded:push" && !event.error && !event.occInfo),
    );
    const edits = records(stats.phases).map((phase) => Number(phase.edits));
    const calls = committed.map((pushes, at) => {
      const most = pushes
        .map((event) => (record(event.usageStats) ? event.usageStats : {}))
        .map((usage) => ({
          read: Number(usage.databaseReadDocuments ?? 0),
          written: Number(usage.databaseWriteDocuments ?? 0),
        }))
        .reduce((held, push) => (push.written > held.written ? push : held), {
          read: 0,
          written: 0,
        });
      const count = Math.max(1, edits[at] ?? 1);
      const per = (n: number) => Math.round((100 * n) / count) / 100;
      return { read: per(most.read), written: per(most.written), pushed: most.written > 0 };
    });
    const [small, ...larger] = calls;
    const large = larger.at(-1);
    if (small === undefined || large === undefined) return [];
    const [protocol, ...more] = committed.map((pushes) =>
      pushes.reduce(Verdicts.#protocol, { calls: 0, cut: 0 }),
    );
    const protocolM = more.at(-1);
    const records1 = edits[0] ?? 0;
    const recordsM = edits.at(-1) ?? 0;
    const sizes = edits.join("/");
    return [
      ...(["read", "written"] as const).map((metric) => ({
        item: "batched",
        gate: `push call of ${sizes} records, ${calls.map((push) => push[metric]).join("/")} per record (known red: each later record of a push reads more, its own lane)`,
        unit: `documents ${metric} per record`,
        n: records1,
        m: recordsM,
        at: small[metric],
        atM: large[metric],
        bound: "at each larger push <= at N",
        pass:
          calls.every((push) => push.pushed) &&
          larger.every((push) => push[metric] <= small[metric]),
      })),
      {
        item: "batched",
        gate: `component calls of protocol/* or replays/* a record makes (pushes cut at 256 log lines: ${(protocol?.cut ?? 0) + (protocolM?.cut ?? 0)})`,
        unit: "protocol calls per record",
        n: records1,
        m: recordsM,
        at: records1 === 0 ? 0 : (protocol?.calls ?? 0) / records1,
        atM: recordsM === 0 ? 0 : (protocolM?.calls ?? 0) / recordsM,
        bound: "0 at N and M, no log cut",
        pass:
          protocol !== undefined &&
          protocolM !== undefined &&
          records1 > 0 &&
          recordsM > 0 &&
          protocol.calls + protocolM.calls === 0 &&
          protocol.cut + protocolM.cut === 0,
      },
    ];
  }

  /** {@link Seated}: the push `event`'s calls of the component's protocol, and whether its log was cut. */
  static #protocol(
    this: void,
    count: { calls: number; cut: number },
    event: Json,
  ): { calls: number; cut: number } {
    const lines = records(event.logLines);
    let { calls } = count;
    for (const line of lines) {
      const messages = (Array.isArray(line.messages) ? line.messages : []).map((message) =>
        text(message).replaceAll("'", ""),
      );
      const at = messages.indexOf("embedded-bench-call");
      if (at < 0) continue;
      const target = messages[at + 2] ?? "";
      if (target.includes("/protocol/") || target.includes("/replays/")) calls += 1;
    }
    return { calls, cut: count.cut + (lines.length >= Verdicts.#LINES ? 1 : 0) };
  }

  get gates(): string[] {
    return this.rows.flatMap(([name, report]) =>
      this.counted(report, name).map(
        (gate) => `gate ${JSON.stringify({ workload: name, ...gate })}`,
      ),
    );
  }

  lined(name: string, report: Json): string[] {
    const window = this.window(name);
    const workload = text(records(report.rows)[0]?.workload);
    if (window === undefined || !Verdicts.#LINED.has(workload)) return [];
    return this.functions
      .limits(window)
      .filter((row) => /^embedded[:/]/.test(row.function))
      .map(
        (row) =>
          `${row.function} came to ${row.peak}/${row.of} ${row.limit}${row.at ? ` at ${row.at}` : ""}`,
      );
  }

  get failures(): string[] {
    return [
      ...this.rows
        .filter(([name, report]) => !this.passed(name, report))
        .map(([name, report]) => {
          const check = record(report.check) ? report.check : {};
          const failures = [
            ...(Array.isArray(check.failures) ? check.failures.map(text) : []),
            ...this.lined(name, report),
            ...this.counted(report, name)
              .filter((gate) => !gate.pass)
              .map((gate) =>
                gate.item === "kinds"
                  ? `${gate.gate}: ${gate.at} against ${gate.atM}`
                  : `${gate.unit} grew from ${gate.at} at ${gate.n} to ${gate.atM} at ${gate.m}`,
              ),
          ].slice(0, 3);
          return `${name}: ${failures.join(", ") || "its process failed"}`;
        }),
      ...this.silent.map((name) => `${name}: it wrote no report`),
    ];
  }

  /**
   * The cost rows of the typing checks (`bench/checks.ts`), beside plain Convex's control on the
   * plain preview where the check ran one: push runs and those that failed, write conflicts per
   * edit and the edits that lost their last retry, documents read and written per record, bytes
   * the devices received per keystroke, and the latency a keystroke shows at on another device
   * and a write answers at.
   */
  costs(): Table {
    const rows = this.rows.flatMap(([name, report]) => {
      const check = record(report.check) ? report.check : {};
      const devices = records(check.devices);
      if (!devices.some((device) => typeof device.receivedBytes === "number")) return [];
      const window = this.window(name);
      const keystrokes = Number(records(report.rows)[0]?.ops ?? 0);
      const per = (value: number, digits = 2): string =>
        keystrokes === 0 ? "-" : (value / keystrokes).toFixed(digits);
      const ours = window === undefined ? undefined : this.functions.spent(window);
      const pushes = window === undefined ? undefined : this.functions.pushes(window);
      const control = record(report.plain) ? report.plain : undefined;
      const theirs =
        control === undefined || window === undefined || this.plain === undefined
          ? undefined
          : this.plain.spent(window);
      const quantile = (value: unknown, key: string): string => {
        const held = record(value) ? value[key] : undefined;
        return typeof held === "number" ? Table.number(held) : "-";
      };
      const sent = devices.reduce((sum, device) => sum + Number(device.receivedBytes ?? 0), 0);
      return [
        [
          name,
          pushes === undefined ? "-" : `${pushes.failed}/${pushes.runs}`,
          ours === undefined ? "-" : per(ours.conflicts),
          ours === undefined ? "-" : String(ours.exhausted),
          ours === undefined ? "-" : per(ours.documents, 1),
          per(sent, 0),
          quantile(report.visible, "p50"),
          quantile(report.visible, "p99"),
          quantile(report.local, "p50"),
          quantile(report.local, "p99"),
          theirs === undefined ? "-" : per(theirs.conflicts),
          theirs === undefined ? "-" : String(theirs.exhausted),
          theirs === undefined ? "-" : per(theirs.documents, 1),
          quantile(control?.local, "p50"),
          quantile(control?.local, "p99"),
        ],
      ];
    });
    return new Table(
      [
        "check",
        "failed pushes",
        "occ/edit",
        "occ failed",
        "docs/record",
        "bytes/key",
        "visible p50",
        "p99",
        "local p50",
        "p99",
        "plain occ/edit",
        "plain occ failed",
        "plain docs/record",
        "plain p50",
        "plain p99",
      ],
      rows,
      "Typing checks' costs against plain Convex's control (failed pushes: embedded:push runs " +
        "that errored or lost their last retry, of all; occ: write conflicts a keystroke met, " +
        "and the mutations failed after their retries; docs/record: documents read and written " +
        "a keystroke; bytes/key: received by every device; visible: keystroke to shown on " +
        "another device; local: a write's answer on its own device; plain: the same edits as " +
        "plain Convex runs them, the answer's latency of a client's call)",
      Array.from({ length: 14 }, (_, at) => at + 1),
    );
  }

  window(name: string): Window | undefined {
    return this.functions.windows.find((window) => window.name === name);
  }

  table(): Table {
    const ms = (value: unknown): string => (typeof value === "number" ? Table.number(value) : "-");
    const rows = this.rows.map(([name, report]) => {
      const check = record(report.check) ? report.check : {};
      const happened = record(check.happened) ? check.happened : {};
      const intended = record(check.intended) ? check.intended : {};
      const cascade = record(check.cascade) ? check.cascade : {};
      const visible = record(report.visible) ? report.visible : {};
      const devices = records(check.devices);
      const window = this.window(name);
      const keystrokes = Number(records(report.rows)[0]?.ops ?? 0);
      let calls = 0;
      let cached = 0;
      let documents = 0;
      let settled = 0;
      const unchanged = this.functions.unchanged.get(name);
      let conflicts = "-";
      let nearest = "-";
      if (window !== undefined) {
        for (const stat of this.functions.functions(window).values()) {
          calls += stat.count - stat.cached;
          cached += stat.cached;
          documents += stat.count * (stat.databaseReadDocuments + stat.databaseWriteDocuments);
        }
        settled = this.functions.settled(window);
        const pairs = this.functions.conflicts(window);
        conflicts = `${pairs.reduce((sum, pair) => sum + pair.count, 0)}/${pairs.reduce((sum, pair) => sum + pair.failed, 0)}`;
        const limits = this.functions.limits(window);
        if (limits.length > 0) {
          nearest = `${(100 * Math.max(...limits.map((row) => row.peak / row.of))).toFixed(0)}%`;
        }
      }
      return [
        name,
        this.passed(name, report) ? "pass" : "red",
        ms(visible.p50),
        ms(visible.p99),
        (keystrokes ? calls / keystrokes : 0).toFixed(1),
        (keystrokes ? cached / keystrokes : 0).toFixed(1),
        (keystrokes ? documents / keystrokes : 0).toFixed(1),
        (keystrokes ? settled / keystrokes : 0).toFixed(2),
        unchanged === undefined
          ? "-"
          : `${unchanged} (${(keystrokes ? unchanged / keystrokes : 0).toFixed(2)})`,
        conflicts,
        nearest,
        happened.heads === undefined ? "-" : `${text(happened.heads)}/${text(intended.heads)}`,
        happened.rejected === undefined
          ? "-"
          : `${text(happened.rejected)}/${text(intended.rejected)}`,
        cascade.count === undefined
          ? "-"
          : `${text(cascade.count)} (${(100 * Number(cascade.fraction ?? 0)).toFixed(1)}%)`,
        check.lost === undefined ? "-" : text(check.lost),
        devices.some((device) => device.valuesMatch === undefined)
          ? "-"
          : String(devices.filter((device) => !device.valuesMatch).length),
        devices.some((device) => device.idle === undefined)
          ? "-"
          : String(devices.filter((device) => !device.idle).length),
      ];
    });
    for (const name of this.silent) rows.push([name, "red", ...Array<string>(15).fill("-")]);
    return new Table(
      [
        "check",
        "verdict",
        "visible p50",
        "p99",
        "calls/key",
        "cached/key",
        "docs/key",
        "settled/key",
        "unchanged",
        "occ",
        "limit",
        "heads",
        "rejected",
        "cascade",
        "lost",
        "parted",
        "busy",
      ],
      rows,
      "Product checks (calls/key: calls that ran, cached/key: query results Convex's cache " +
        "answered; settled/key: pulls that ran after a settle's commit, not a push's; unchanged: subscription reruns that answered what their last run did, and per key, over the whole run; occ: write conflicts/mutations failed after their retries; limit: the " +
        "nearest a transaction came to one; heads and rejected: happened/intended; cascade: " +
        "unintended Heads and rejections, and their share of records; parted and busy: devices)",
      [2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
    );
  }
}
