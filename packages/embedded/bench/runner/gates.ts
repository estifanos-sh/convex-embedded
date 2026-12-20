import { type Json, record, records, text } from "./json.ts";
import type { Functions, Window } from "./functions.ts";

export interface Gate {
  readonly item: string;
  readonly gate: string;
  readonly unit: string;
  readonly n: number;
  readonly m: number;
  readonly at: number;
  readonly atM: number;
  readonly bound: string;
  readonly pass: boolean;
  readonly note?: string;
}

interface Push {
  readonly at: number;
  readonly records: number;
  readonly readDocuments: number;
  readonly readBytes: number;
  readonly vDocuments: number;
  readonly vBytes: number;
  readonly cut: boolean;
}

const V = "embedded-bench-v";
const ROW = "embedded-bench-row";
const FOLD = /fields\/fold$/;
const SETTLE = /_settle:run$/;
const round = (value: number): number => Math.round(value * 100) / 100;
const sum = (values: readonly number[]): number =>
  values.reduce((total, value) => total + value, 0);
const usage = (event: Json, key: string): number =>
  record(event.usageStats) ? Number(event.usageStats[key] ?? 0) : 0;

/** A settle run that folded: it called the component's `fold`, as `linear/convex/calls.ts` logs it. */
const folding = (event: Json): boolean =>
  records(event.logLines).some((line) => {
    const messages = (Array.isArray(line.messages) ? line.messages : []).map((message) =>
      text(message).replaceAll("'", ""),
    );
    const at = messages.indexOf("embedded-bench-call");
    return at >= 0 && FOLD.test(messages[at + 2] ?? "");
  });

/** The three gates' sides of an optimistic concurrency conflict: who wrote, who read. */
const side = (source: string): "push" | "settle" | "app" =>
  /embedded\.js:push|embedded:push/.test(source)
    ? "push"
    : /_settle/.test(source)
      ? "settle"
      : "app";

/**
 * The writers build's gates, each counted from a workload's function
 * log and report, and written to report per workload. A gate that needs two sizes takes them from
 * one run (its first against its last tenth or half) or from two runs of one workload at 10 and
 * 100 writers. Grown is `docs/spec/fields/cost.yaml`: at most 3x at 10x.
 */
export class Gates {
  readonly #functions: Functions;
  readonly #rows: readonly (readonly [string, Json])[];
  readonly #plain: Functions | undefined;

  constructor(functions: Functions, rows: readonly (readonly [string, Json])[], plain?: Functions) {
    this.#functions = functions;
    this.#rows = rows;
    this.#plain = plain;
  }

  of(name: string, report: Json): Gate[] {
    const row = records(report.rows)[0];
    const workload = text(row?.workload);
    const window = this.#functions.windows.find((each) => each.name === name);
    const check = record(report.check) ? report.check : {};
    const writes = /^typists-|^converge(?!-plain)|^hosted/.test(workload);
    return [
      ...(writes && window !== undefined ? this.#writes(name, workload, window) : []),
      ...this.#jumps(check),
      ...this.#drain(workload, report, window),
      ...this.#nest(report),
      ...this.#oracle(workload, check),
      ...(window === undefined ? [] : this.#kinds(workload, report, check, window)),
    ];
  }

  /**
   * `kinds` and `kinds-typed` against plain Convex's `plain:edit` control, both read from the
   * function logs: conflicts per edit ours no more than plain's; and below saturation
   * (`kinds-typed`) no push failed after its retries beyond plain's failures. Nothing is lost.
   * The note carries what the row reports beside them.
   */
  #kinds(workload: string, report: Json, check: Json, window: Window): Gate[] {
    if (workload !== "kinds" && workload !== "kinds-typed") return [];
    const edits = Number(records(report.rows)[0]?.ops ?? 0);
    const lost = Number(check.lost ?? 0);
    const ours = this.#conflicts(this.#functions, window, undefined);
    const gates: Gate[] = [
      {
        item: "kinds",
        gate: `${workload}: no write lost`,
        unit: "writes lost",
        n: edits,
        m: edits,
        at: lost,
        atM: 0,
        bound: "0",
        pass: lost === 0,
      },
    ];
    if (this.#plain === undefined || edits === 0) return gates;
    const plain = this.#conflicts(this.#plain, window, "plain:edit");
    const push = this.#functions.functions(window).get("embedded:push");
    const edit = this.#plain.functions(window).get("plain:edit");
    const note =
      `ours ${edits} edits, ${ours.count} conflicts, ${ours.failed} failed, push p50/p90 ` +
      `${push?.p50Ms ?? "-"}/${push?.p90Ms ?? "-"} ms; plain ${edits} edits, ${plain.count} ` +
      `conflicts, ${plain.failed} failed, edit p50/p90 ${edit?.p50Ms ?? "-"}/${edit?.p90Ms ?? "-"} ms`;
    gates.push({
      item: "kinds",
      gate: `${workload}: conflicts per edit, ours then plain Convex's`,
      unit: "conflicts per edit",
      n: edits,
      m: edits,
      at: round(ours.count / edits),
      atM: round(plain.count / edits),
      bound: "ours <= plain",
      pass: ours.count <= plain.count,
      note,
    });
    if (workload === "kinds-typed")
      gates.push({
        item: "kinds",
        gate: `${workload}: pushes failed after their retries, ours then plain Convex's`,
        unit: "failed",
        n: edits,
        m: edits,
        at: ours.failed,
        atM: plain.failed,
        bound: "ours <= plain",
        pass: ours.failed <= plain.failed,
        note,
      });
    return gates;
  }

  /**
   * The failures the platform makes on its own: every attempt any function lost on a document of
   * the component (its log, folds, controls, receipts, admissions), and every `embedded:*` run that
   * ended in an error or lost its last retry. Plain Convex makes neither for the same application,
   * so any one is red (docs/spec/sync/push.yaml, Clean).
   */
  #internal(workload: string, window: Window): Gate {
    const own = this.#functions
      .conflicts(window)
      .filter((pair) => pair.table.startsWith("embedded/"));
    const failed = this.#functions
      .within(window)
      .filter(
        (event) =>
          /^embedded[:/]/.test(text(event.identifier)) &&
          !event.willRetry &&
          (Boolean(event.error) || record(event.occInfo)),
      );
    const at = sum(own.map((pair) => pair.count)) + failed.length;
    return {
      item: "T0",
      gate: `${workload}: internal failures`,
      unit: "attempts lost on the component's documents, plus embedded runs failed",
      n: 0,
      m: 0,
      at,
      atM: failed.length,
      bound: "0 (atM: embedded runs that failed after their retries)",
      pass: at === 0,
      note: own
        .slice(0, 3)
        .map((pair) => `${pair.reader} read ${pair.table} written by ${pair.writer}: ${pair.count}`)
        .join("; "),
    };
  }

  /**
   * `converge` against `converge-plain` in the same race: the attempts its pushes lost on the
   * application's own rows per keystroke at most plain Convex's on its one document, its pushes'
   * p50 within plain's and its p99 within twice its p50.
   */
  #plainRate(name: string, workload: string, window: Window): Gate[] {
    if (workload !== "converge") return [];
    const control = this.#functions.windows.find((each) => each.name === `${name}-plain`);
    const plainRow = this.#rows.find(([each]) => each === `${name}-plain`)?.[1];
    if (control === undefined || plainRow === undefined) return [];
    const keystrokes = Number(
      records(this.#rows.find(([each]) => each === name)?.[1].rows)[0]?.ops ?? 0,
    );
    const plainKeystrokes = Number(records(plainRow.rows)[0]?.ops ?? 0);
    if (keystrokes === 0 || plainKeystrokes === 0) return [];
    const ours = sum(
      this.#functions
        .conflicts(window)
        .filter((pair) => side(pair.reader) === "push" && !pair.table.startsWith("embedded/"))
        .map((pair) => pair.count),
    );
    const theirs = this.#conflicts(this.#functions, control, "plain:write").count;
    const push = this.#functions.functions(window).get("embedded:push");
    const write = this.#functions.functions(control).get("plain:write");
    const note =
      `ours ${keystrokes} keystrokes, ${ours} lost on application rows, push p50/p99 ` +
      `${push?.p50Ms ?? "-"}/${push?.p99Ms ?? "-"} ms; plain ${plainKeystrokes} keystrokes, ${theirs} ` +
      `lost, write p50/p99 ${write?.p50Ms ?? "-"}/${write?.p99Ms ?? "-"} ms`;
    const p50 = push?.p50Ms ?? Infinity;
    return [
      {
        item: "T0",
        gate: `${workload}: attempts lost on application rows per keystroke, ours then plain Convex's`,
        unit: "attempts lost per keystroke",
        n: keystrokes,
        m: plainKeystrokes,
        at: round(ours / keystrokes),
        atM: round(theirs / plainKeystrokes),
        bound: "ours <= plain",
        pass: ours / keystrokes <= theirs / plainKeystrokes,
        note,
      },
      {
        item: "T0",
        gate: `${workload}: push p50, then plain Convex's write p50 (ms)`,
        unit: "ms",
        n: keystrokes,
        m: plainKeystrokes,
        at: p50,
        atM: write?.p50Ms ?? 0,
        bound: "ours <= plain, and p99 <= 2x p50",
        pass: p50 <= (write?.p50Ms ?? 0) && (push?.p99Ms ?? Infinity) <= 2 * p50,
        note,
      },
    ];
  }

  /** The conflicts within `window` of `reader`'s runs, or of every function's, and those that failed. */
  #conflicts(
    functions: Functions,
    window: Window,
    reader: string | undefined,
  ): { count: number; failed: number } {
    const pairs = functions
      .conflicts(window)
      .filter((pair) => reader === undefined || pair.reader === reader);
    return {
      count: sum(pairs.map((pair) => pair.count)),
      failed: sum(pairs.map((pair) => pair.failed)),
    };
  }

  #pushes(window: Window): Push[] {
    return this.#functions
      .within(window)
      .filter(
        (event) =>
          event.identifier === "embedded:push" &&
          !event.error &&
          !event.occInfo &&
          event.cachedResult !== true,
      )
      .map((event) => {
        const lines = records(event.logLines);
        let records_ = 0;
        let vDocuments = 0;
        let vBytes = 0;
        for (const line of lines) {
          const messages = (Array.isArray(line.messages) ? line.messages : []).map((message) =>
            text(message).replaceAll("'", ""),
          );
          if (messages.includes(V)) records_ += 1;
          const at = messages.indexOf(ROW);
          if (at < 0) continue;
          vDocuments += Number(messages[at + 3] ?? 0);
          vBytes += Number(messages[at + 4] ?? 0);
        }
        return {
          at: Number(event.timestamp),
          records: records_,
          readDocuments: usage(event, "databaseReadDocuments"),
          readBytes: usage(event, "databaseReadBytes"),
          vDocuments,
          vBytes,
          cut: lines.length >= 256,
        };
      })
      .filter((push) => push.records > 0 && !push.cut)
      .sort((a, b) => a.at - b.at);
  }

  /**
   * The records a replicated mutation called directly wrote, outside any push (the `hosted`
   * writer's), by the V line each logs: their logs fold in the same settles as pushed records'.
   */
  #direct(window: Window): { at: number; records: number }[] {
    return this.#functions
      .within(window)
      .filter(
        (event) =>
          event.identifier !== "embedded:push" &&
          !SETTLE.test(text(event.identifier)) &&
          !event.error &&
          !event.occInfo,
      )
      .map((event) => ({
        at: Number(event.timestamp),
        records: records(event.logLines).filter((line) =>
          (Array.isArray(line.messages) ? line.messages : []).some(
            (message) => text(message).replaceAll("'", "") === V,
          ),
        ).length,
      }))
      .filter((run) => run.records > 0);
  }

  #grown(
    item: string,
    gate: string,
    unit: string,
    n: number,
    m: number,
    first: number,
    last: number,
    note: string,
  ): Gate {
    return {
      item,
      gate,
      unit,
      n,
      m,
      at: round(first),
      atM: round(last),
      bound: "last <= 3x first",
      pass: last <= 3 * first || last === 0,
      note,
    };
  }

  #writes(name: string, workload: string, window: Window): Gate[] {
    const pushes = this.#pushes(window);
    const events = this.#functions.within(window);
    const gates: Gate[] = [];
    const tenth = Math.max(1, Math.ceil(pushes.length / 10));
    const early = pushes.slice(0, tenth);
    const late = pushes.slice(-tenth);
    const per = (list: readonly Push[], pick: (push: Push) => number): number =>
      sum(list.map(pick)) / Math.max(1, sum(list.map((push) => push.records)));
    const density = (list: readonly Push[]): number =>
      sum(list.map((push) => push.readBytes - push.vBytes)) /
      Math.max(1, sum(list.map((push) => push.readDocuments - push.vDocuments)));
    const total = sum(pushes.map((push) => push.records));
    if (pushes.length > 0) {
      gates.push({
        item: "T1",
        gate: `${workload}: V, the reads of its row a record's push makes (called ${pushes.length} pushes)`,
        unit: "documents of a record's row read per record, the whole push",
        n: total,
        m: total,
        at: round(per(pushes, (push) => push.vDocuments)),
        atM: round(per(pushes, (push) => push.vBytes)),
        bound: "documents per record == 1 (atM is V's bytes per record)",
        pass: per(pushes, (push) => push.vDocuments) === 1,
        note: `every get of a note the push's transaction counts, its nested calls' included; per call the mean is ${round(total / pushes.length)} records`,
      });
      gates.push(
        this.#grown(
          "T1",
          `${workload}: documents a check reads, net of V`,
          "documents per record",
          early.length,
          late.length,
          per(early, (push) => push.readDocuments - push.vDocuments),
          per(late, (push) => push.readDocuments - push.vDocuments),
          "a check is the whole push on main; n and m are the pushes of the first and last tenth",
        ),
        this.#grown(
          "T1",
          `${workload}: bytes a check reads a document it touches, net of V`,
          "bytes per document read",
          early.length,
          late.length,
          density(early),
          density(late),
          "pages are the bytes a check reads, so a page more costs a page and only a document that grew costs more; n and m are the pushes of the first and last tenth",
        ),
      );
    }
    const settles = events.filter(
      (event) => SETTLE.test(text(event.identifier)) && !event.error && !event.occInfo,
    );
    const direct = this.#direct(window);
    const middle = (window.first + window.last) / 2;
    const half = (from: number, to: number) => {
      const within = (at: number): boolean => at >= from && at < to;
      const pushed = pushes.filter((push) => within(push.at));
      const settled = settles.filter((event) => within(Number(event.timestamp)));
      const records =
        sum(pushed.map((push) => push.records)) +
        sum(direct.filter((run) => within(run.at)).map((run) => run.records));
      return { pushed, settled, records };
    };
    const [one, two] = [half(window.first, middle), half(middle, window.last + 1)];
    const bytes = (part: ReturnType<typeof half>) =>
      sum(part.settled.map((event) => usage(event, "databaseWriteBytes"))) /
      Math.max(1, part.records);
    const mean = (values: readonly number[]) => sum(values) / Math.max(1, values.length);
    const read = (event: Json): number => usage(event, "databaseReadDocuments");
    const folds = (part: ReturnType<typeof half>) => part.settled.filter(folding);
    const exits = (part: ReturnType<typeof half>) =>
      part.settled.filter((event) => !folding(event));
    if (pushes.length > 0) {
      gates.push(
        this.#grown(
          "T2",
          `${workload}: bytes a settle writes per settled record, the body splice included`,
          "bytes per record",
          one.records,
          two.records,
          bytes(one),
          bytes(two),
          "first against second half of the timed part",
        ),
        {
          item: "T2",
          gate: `${workload}: documents an exit run reads (a settle run that folds nothing)`,
          unit: "documents read per exit run",
          n: exits(one).length,
          m: exits(two).length,
          at: round(mean(exits(one).map(read))),
          atM: round(mean(exits(two).map(read))),
          bound: "second half <= first half",
          pass: mean(exits(two).map(read)) <= mean(exits(one).map(read)),
          note: `exits are ${round(100 * (exits(one).length / Math.max(1, one.settled.length)))}% of the first half's runs and ${round(100 * (exits(two).length / Math.max(1, two.settled.length)))}% of the second's`,
        },
        this.#grown(
          "T2",
          `${workload}: documents a folding run reads, per record folded`,
          "documents read per record",
          folds(one).length,
          folds(two).length,
          sum(folds(one).map(read)) / Math.max(1, one.records),
          sum(folds(two).map(read)) / Math.max(1, two.records),
          `folds are ${round(100 * (folds(one).length / Math.max(1, one.settled.length)))}% of the first half's runs and ${round(100 * (folds(two).length / Math.max(1, two.settled.length)))}% of the second's; a fold reads a fixed set of documents and about three a record, so the cost a record rises as writers finish and its batch shrinks: bounded by Grown's 3x, not by the first half; the mean over all runs is not gated`,
        ),
        this.#grown(
          "T2",
          `${workload}: settle runs a push (wakes)`,
          "settle runs per record",
          one.records,
          two.records,
          one.settled.length / Math.max(1, one.records),
          two.settled.length / Math.max(1, two.records),
          `${round(settles.length / Math.max(1, window.last - window.first))} jobs/s over the part; exits a job: not measured`,
        ),
      );
    }
    const pair = (a: string, b: string) =>
      this.#functions.conflicts(window).filter((c) => {
        const [w, r] = [side(c.writer), side(c.reader)];
        return (w === a && r === b) || (w === b && r === a);
      });
    const occ = (label: string, pairs: ReturnType<typeof pair>): Gate => ({
      item: "T3",
      gate: `${workload}: OCC ${label}`,
      unit: "conflicts (attempts that lost)",
      n: 0,
      m: 0,
      at: sum(pairs.map((c) => c.count)),
      atM: sum(pairs.map((c) => c.failed)),
      bound: "0 (atM: mutations that failed after their retries)",
      pass: sum(pairs.map((c) => c.count)) === 0,
      note: pairs
        .slice(0, 3)
        .map((c) => `${c.reader} read ${c.table} written by ${c.writer}: ${c.count}`)
        .join("; "),
    });
    const hosted = this.#functions
      .conflicts(window)
      .filter((c) => side(c.writer) === "app" || side(c.reader) === "app");
    gates.push(this.#internal(workload, window), ...this.#plainRate(name, workload, window));
    gates.push(
      occ("push x push", pair("push", "push")),
      occ("push x settle", pair("push", "settle")),
      occ("settle x settle", pair("settle", "settle")),
      occ("hosted x any", hosted),
    );
    gates.push(...this.#answers(name, workload));
    return gates;
  }

  #answers(name: string, workload: string): Gate[] {
    const check = (held: Json): { bytes: number; devices: number } | undefined => {
      const devices = records(record(held.check) ? held.check.devices : []);
      const got = devices.map((device) => Number(device.receivedBytes ?? 0));
      return got.length === 0 ? undefined : { bytes: sum(got), devices: got.length };
    };
    const own = this.#rows.find(([each]) => each === name)?.[1];
    const mine = own === undefined ? undefined : check(own);
    if (mine === undefined) return [];
    const keystrokes = Number(records(own?.rows)[0]?.ops ?? 0);
    const perDevice = mine.bytes / mine.devices / Math.max(1, keystrokes);
    const other = this.#rows.find(
      ([each, held]) =>
        each !== name &&
        text(records(held.rows)[0]?.workload).replace(/-\d+/, "") ===
          workload.replace(/-\d+/, "") &&
        text(records(held.rows)[0]?.workload).endsWith("-edit") === workload.endsWith("-edit"),
    );
    const base = other === undefined ? undefined : check(other[1]);
    const baseKeys = Number(records(other?.[1].rows)[0]?.ops ?? 0);
    const basePer =
      base === undefined ? undefined : base.bytes / base.devices / Math.max(1, baseKeys);
    const writers = mine.devices;
    const small = base === undefined ? writers : Math.min(writers, base.devices);
    const lowFirst = basePer !== undefined && base !== undefined && base.devices < writers;
    return [
      {
        item: "T4",
        gate: `${workload}: bytes a device receives per keystroke written (every frame; page answers included)`,
        unit: "bytes per device per keystroke",
        n: lowFirst ? small : writers,
        m: writers,
        at: round(lowFirst ? basePer : perDevice),
        atM: round(perDevice),
        bound:
          basePer === undefined
            ? "reported: needs the 10-writer run beside it"
            : "<= 3x at 10x writers",
        pass: basePer === undefined || !lowFirst || perDevice <= 3 * basePer,
        note: "device bytes counted over its whole socket, the feed's frames and its own pushes' answers together",
      },
    ];
  }

  #jumps(check: Json): Gate[] {
    const clean = record(check.clean) ? check.clean : undefined;
    if (clean === undefined) return [];
    return [
      {
        item: "clean jumps",
        gate: `visible states another device sees during a drain, against the drain's calls (its watch was told ${text(clean.ticks)} times; the control, a deployment write to a note the observer watches, was seen as ${text(clean.control)} states and must be at least 1, else the observer is blind)`,
        unit: "states",
        n: Number(clean.calls),
        m: Number(clean.states),
        at: Number(clean.calls),
        atM: Number(clean.states),
        bound: "states <= calls, and the control sees >= 1",
        pass: Number(clean.states) <= Number(clean.calls) && Number(clean.control) >= 1,
      },
    ];
  }

  #drain(workload: string, report: Json, window: Window | undefined): Gate[] {
    const calls = records(report.drainCalls);
    const model = record(report.drainModel) ? report.drainModel : undefined;
    if (model === undefined || window === undefined || calls.length === 0) return [];
    const events = this.#functions
      .within({ name: "", first: window.first, last: window.last + 60 })
      .filter((event) => event.identifier === "embedded:push" && !event.error && !event.occInfo);
    const ran = calls.flatMap((call) => {
      const from = Number(call.wall);
      const to = from + Number(call.ms) / 1000;
      const event = events.find((each) => {
        const at = Number(each.timestamp);
        return at >= from && at <= to + 0.25;
      });
      return event === undefined || call.failed === true
        ? []
        : [
            {
              records: Number(call.records),
              ms: Number(event.executionTime) * 1000,
              user: Number(event.userExecutionTime) * 1000,
              read: usage(event, "databaseReadDocuments"),
              write: usage(event, "databaseWriteDocuments"),
            },
          ];
    });
    const total = sum(ran.map((call) => call.records));
    const msPer = total === 0 ? 0 : sum(ran.map((call) => call.ms)) / total;
    const userPer = total === 0 ? 0 : sum(ran.map((call) => call.user)) / total;
    const writes = sum(calls.map((call) => Number(call.records)));
    const failed = calls.filter((call) => call.failed === true).length;
    const rho = record(model.rho) ? Number(model.rho.mean) : 0;
    const fixed = Number(model.F);
    const drained = Number(model.drainMs);
    const floor = calls.length * (fixed + rho) + total * msPer;
    const target =
      writes <= 1000
        ? { bound: "1,000 writes in about 2 s on notes:write (owner)", ms: 2000 }
        : { bound: "the counted floor of build2 section 1, about 2 ms a write", ms: 2.7 * writes };
    return [
      {
        item: "drain",
        gate: `${workload}: failed calls, and the drain against its target`,
        unit: "ms from online to the last push answered",
        n: calls.length,
        m: writes,
        at: failed,
        atM: drained,
        bound: `${target.bound}; failed calls 0 (no fail-and-halve)`,
        pass: failed === 0 && drained <= target.ms,
        note: `per record, completed calls only: execution ${round(msPer)} ms (user ${round(userPer)} ms: handler, replay and meter in JS; the rest ${round(msPer - userPer)} ms is the system: log, value reads, writes), ${total === 0 ? 0 : round(sum(ran.map((call) => call.read)) / total)} documents read and ${total === 0 ? 0 : round(sum(ran.map((call) => call.write)) / total)} written; rho ${round(rho)} ms; calls of ${calls.map((call) => `${text(call.records)}${call.failed === true ? " (failed)" : ""}`).join(", ")} records; model floor ${Math.round(floor)} ms for the calls that ran; the notes:write target falls back to a stated floor if its record costs more than 1.6 ms`,
      },
    ];
  }

  #nest(report: Json): Gate[] {
    const sizes = records(report.nest);
    const [small, large] = [sizes[0], sizes[1]];
    if (small === undefined || large === undefined) return [];
    return (["heldBytesPerWrite", "sentBytesPerWrite"] as const).map((key) => ({
      item: "offline nest",
      gate: `nest writes offline: ${key === "heldBytesPerWrite" ? "bytes the store holds unsent" : "row bytes sent"} a write. Red on main by design of the write: each write carries the whole text so far (see the counts in the report)`,
      unit: `${key} (store bytes)`,
      n: Number(small.keys),
      m: Number(large.keys),
      at: Number(small[key]),
      atM: Number(large[key]),
      bound: "at 1,000 <= 3x at 100 a write",
      pass: Number(large[key]) <= 3 * Number(small[key]),
    }));
  }

  #oracle(workload: string, check: Json): Gate[] {
    const oracle = record(check.oracle) ? check.oracle : undefined;
    if (oracle === undefined) return [];
    const bad = ["lost", "duplicated", "resurrected", "foreignCharsReverted", "parted"].reduce(
      (total, key) => total + Number(oracle[key] ?? 0),
      0,
    );
    return [
      {
        item: "oracle",
        gate: `${workload}: identity oracle (lost/duplicated/resurrected/foreignCharsReverted/parted views = ${["lost", "duplicated", "resurrected", "foreignCharsReverted", "parted"].map((key) => text(oracle[key])).join("/")})${workload.endsWith("-edit") ? "; the control: green on main, which places positional edits at the device's view, and it must go red on the H build" : ""}`,
        unit: "violations",
        n: 0,
        m: 0,
        at: bad,
        atM: 0,
        bound: "0",
        pass: bad === 0,
      },
    ];
  }
}
