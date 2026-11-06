import { number, record, text } from "../../src/lib/record";
import type { Control, Exit, Idle } from "../../../../docs/spec/fields/log.yaml";

const SETTLE = "_embedded/transport/_settle:run";
const PUSH = "embedded:push";
const CALL = "childComponent/embedded/";

export interface Completion {
  readonly id: string;
  readonly at: number;
  readonly start: number;
  readonly reads: number;
  readonly writes: number;
  readonly failed: boolean;
  readonly occ?: { readonly table: string; readonly source: string };
  readonly calls: readonly string[];
}

export function decodeCompletion(event: Record<string, unknown>): Completion | undefined {
  const identifier = text(event.identifier);
  const at = number(event.timestamp);
  if (identifier === undefined || at === undefined) return undefined;
  const path = text(event.componentPath) ?? "";
  const usage = record(event.usageStats);
  const occ = record(event.occInfo);
  const calls: string[] = [];
  for (const line of Array.isArray(event.logLines) ? event.logLines : []) {
    const messages = record(line)?.messages;
    for (const message of Array.isArray(messages) ? messages : []) {
      const called = text(message) ?? "";
      const from = called.indexOf(CALL);
      if (from >= 0) calls.push(called.slice(from + CALL.length).replaceAll("'", ""));
    }
  }
  const owner = occ === undefined ? "" : (text(occ.componentPath) ?? "");
  return {
    id: `${path === "" ? "" : `${path}/`}${identifier.replace(/\.js:/, ":")}`,
    at,
    start: number(event.executionTimestamp) ?? at,
    reads: number(usage?.databaseReadDocuments) ?? 0,
    writes: number(usage?.databaseWriteDocuments) ?? 0,
    failed: event.error !== null && event.error !== undefined,
    ...(occ === undefined
      ? {}
      : {
          occ: {
            table: `${owner === "" ? "" : `${owner}/`}${text(occ.tableName) ?? "null"}`,
            source: text(occ.writeSource) ?? "?",
          },
        }),
    calls,
  };
}

const mean = (values: readonly number[]): number =>
  values.length === 0 ? 0 : values.reduce((sum, value) => sum + value, 0) / values.length;

const after = (sorted: readonly number[], value: number): number => {
  let low = 0;
  let high = sorted.length;
  while (low < high) {
    const middle = (low + high) >> 1;
    if ((sorted[middle] ?? 0) <= value) low = middle + 1;
    else high = middle;
  }
  return low;
};

/** One window of the function log's pushes and settles ({@link Control}, {@link Idle}, {@link Exit}). */
export class Settles {
  readonly #all: readonly Completion[];

  constructor(events: readonly Record<string, unknown>[]) {
    this.#all = events
      .flatMap((event) => decodeCompletion(event) ?? [])
      .sort((a, b) => a.at - b.at);
  }

  committed(id: string): Completion[] {
    return this.#all.filter((run) => run.id === id && run.occ === undefined && !run.failed);
  }

  ends(id: string, count: number): { first: number; last: number; ratio: number } {
    const runs = this.committed(id).map(({ reads }) => reads);
    const first = mean(runs.slice(0, count));
    const last = mean(runs.slice(-count));
    return { first, last, ratio: first === 0 ? 0 : last / first };
  }

  get retried(): Completion[] {
    return this.#all.filter(({ id, occ }) => id === SETTLE && occ !== undefined);
  }

  get empty(): number | undefined {
    const empty = this.committed(SETTLE).filter(
      ({ writes, calls }) => writes <= 1 && calls.length === 1 && calls[0] === "fields/fold",
    );
    return empty.length === 0 ? undefined : Math.max(...empty.map(({ reads }) => reads));
  }

  get looped(): Completion[] {
    const empty = this.empty ?? 0;
    return this.retried.filter(
      ({ occ, reads }) => occ?.table.endsWith("/fieldLog") === true && reads > empty,
    );
  }

  get conflicts(): string {
    const by = new Map<string, number[]>();
    for (const { occ, reads } of this.retried) {
      if (occ === undefined) continue;
      const key = `${occ.table} by ${occ.source}`;
      by.set(key, [...(by.get(key) ?? []), reads]);
    }
    return (
      [...by]
        .sort(([, a], [, b]) => b.length - a.length)
        .map(([key, reads]) => `${key} ${reads.length} at ${mean(reads).toFixed(1)} docs`)
        .join("; ") || "none"
    );
  }

  get backlog(): number {
    let waiting = 0;
    let peak = 0;
    for (const run of this.#all) {
      if (run.occ !== undefined) continue;
      if (run.id === PUSH && !run.failed) waiting += 1;
      if (run.id === SETTLE) waiting += !run.failed && run.calls.includes("fields/hand") ? 0 : -1;
      peak = Math.max(peak, waiting);
    }
    return peak;
  }

  get tail(): { mean: number; last: number; max: number } {
    const ats = this.committed(PUSH).map(({ at }) => at);
    const folds = this.committed(SETTLE).filter(({ writes }) => writes >= 2);
    const folded = folds.map(({ at }) => at);
    const tails = this.committed(PUSH).map(
      ({ start }) => after(ats, start) - after(ats, folds[after(folded, start) - 1]?.start ?? 0),
    );
    return { mean: mean(tails), last: mean(tails.slice(-200)), max: Math.max(0, ...tails) };
  }
}
