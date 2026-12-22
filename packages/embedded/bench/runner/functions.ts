import { existsSync, readFileSync } from "node:fs";

import { type Json, record, records, text } from "./json.ts";
import type { Started } from "../../../../docs/spec/runtime/limits/transactions.yaml";
import type { Seated } from "../../../../docs/spec/mutations/nested.yaml";

/** A workload's timed part, in epoch seconds: from `first`, up to but not including `last`. */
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
  /** The most one run made, a push call's contexts ({@link Started}). */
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
        event.timestamp < window.last,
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
}
