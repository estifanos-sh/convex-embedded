import { number, record, text } from "../../src/lib/record";
import type {
  Control,
  Exit,
  Idle,
  Slice,
  Tail as TailLaw,
} from "../../../../docs/spec/fields/log.yaml";

const SETTLE = "_embedded/transport/_settle:run";
const PUSH = "embedded:push";
const CALL = "childComponent/embedded/";
const SHOWN = "embedded-bench-shown";
/** {@link Slice} */
export const FOLDS = 2;

export interface Completion {
  readonly id: string;
  readonly at: number;
  readonly start: number;
  readonly reads: number;
  readonly writes: number;
  readonly failed: boolean;
  readonly occ?: { readonly table: string; readonly source: string };
  readonly calls: readonly string[];
  readonly viewed: number;
  readonly logged: number;
}

/** {@link TailLaw}: the rows `call`'s answers carried, each tail a `field=shown/covered/fixed:rows`. */
const carried = (messages: readonly unknown[], call: string): number => {
  if (text(messages[0])?.includes(SHOWN) !== true || text(messages[1])?.endsWith(call) !== true)
    return 0;
  const answer = messages.slice(messages.indexOf("'->'") + 1).join(" ");
  return [...answer.matchAll(/:(\d+)/g)].reduce((sum, [, rows]) => sum + Number(rows), 0);
};

export function decodeCompletion(event: Record<string, unknown>): Completion | undefined {
  const identifier = text(event.identifier);
  const at = number(event.timestamp);
  if (identifier === undefined || at === undefined) return undefined;
  const path = text(event.componentPath) ?? "";
  const usage = record(event.usageStats);
  const occ = record(event.occInfo);
  const calls: string[] = [];
  let viewed = 0;
  let logged = 0;
  for (const line of Array.isArray(event.logLines) ? event.logLines : []) {
    const messages = record(line)?.messages;
    if (Array.isArray(messages)) {
      viewed += carried(messages, "fields/view'");
      logged += carried(messages, "fields/push'");
    }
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
    viewed,
    logged,
  };
}

export interface Tail {
  readonly mean: number;
  readonly max: number;
  readonly behind: number;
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

  get retried(): Completion[] {
    return this.#all.filter(({ id, occ }) => id === SETTLE && occ !== undefined);
  }

  /** {@link Control}: a retried attempt that handed a successor read past its slice. */
  working(table: string): Completion[] {
    return this.retried.filter(
      ({ occ, calls }) =>
        (occ?.table === table || occ?.table.endsWith(`/${table}`) === true) &&
        calls.includes("fields/hand"),
    );
  }

  /** {@link Control} */
  pushed(table: string): Completion[] {
    return this.working(table).filter(({ occ }) => occ?.source.startsWith("embedded") === true);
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

  /** {@link Slice}: the fewest folds back each committed push read no row from before. */
  get tail(): Tail {
    const pushes = this.committed(PUSH);
    const ats = pushes.map(({ at }) => at);
    const sums = [0];
    for (const { logged } of pushes) sums.push((sums[sums.length - 1] ?? 0) + logged);
    const folds = this.committed(SETTLE).filter(({ writes }) => writes >= 2);
    const folded = folds.map(({ at }) => at);
    const since = (from: number, to: number): number =>
      (sums[after(ats, to)] ?? 0) - (sums[after(ats, from)] ?? 0);
    const behind = pushes.map(({ start, viewed }) => {
      const seen = after(folded, start);
      let low = 0;
      let high = seen;
      while (low < high) {
        const middle = (low + high) >> 1;
        if (since(folds[seen - 1 - middle]?.start ?? 0, start) >= viewed) high = middle;
        else low = middle + 1;
      }
      return low;
    });
    const viewed = pushes.map(({ viewed }) => viewed);
    return { mean: mean(viewed), max: Math.max(0, ...viewed), behind: Math.max(0, ...behind) };
  }
}
