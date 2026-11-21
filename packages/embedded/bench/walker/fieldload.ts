import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { getTimerTime, getWallTime } from "../../src/lib/time";
import { Author, FieldLog, type Spent, type Typed } from "./fieldlog";
import { FOLDS, Settles } from "./settles";
import type {
  Control,
  Cursor,
  Deferred,
  Idle,
  Settled,
  Slice,
} from "../../../../docs/spec/fields/log.yaml";

const seedPlain = makeFunctionReference<"mutation">("controls:seed");
const bumpPlain = makeFunctionReference<"mutation">("controls:bump");
const setPlain = makeFunctionReference<"mutation">("controls:set");
const rowsPlain = makeFunctionReference<"query">("controls:rows");
const stamp = makeFunctionReference<"mutation">("fieldlog:stamp");
const jobs = makeFunctionReference<"query">("fieldlog:jobs");

const SETTLE = "_embedded/transport/_settle:run";
const PUSH = "embedded:push";
const SMALL = 300;
const GROWN = 10;

const logFactor = (n: number): number => Math.log(GROWN * n) / Math.log(n);

const quantile = (values: readonly number[], q: number): number => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(q * sorted.length))] ?? 0;
};

interface Pressure {
  readonly ms: number;
  readonly failed: number;
  readonly pushes: number;
  readonly spent: ReadonlyMap<string, Spent>;
  readonly settles: Settles;
}

/**
 * Gates 17-20 of `review162/report.md`, on the wire a device speaks and beside plain Convex on the
 * same backend, typed into a note's `e.text` (`plain`, which the chunked store holds) and again into
 * its `e.rich` (`body`, which the sequenced store holds): many fields' settles against an application's scheduled jobs, a hot row's settle
 * against records that render in their own transaction ({@link Deferred}, {@link Settled}), push
 * exhaustions by rep against plain at 1-3 writers and at 10, and the job documents a keystroke
 * leaves for Convex's retention. Counts are reported; a lost write fails, and so do a field left
 * behind its log or rendered other than as its log folds, a working fold retried on a push's log
 * row, a push or a settle that grows past the log factor from N to 10N, and a push that reads a row
 * logged before the last {@link FOLDS} folds it could see began ({@link Control}, {@link Idle},
 * {@link Cursor}, {@link Slice}).
 */
export class FieldLoad {
  constructor(
    private readonly gate: FieldLog,
    /** The note field typed into: `plain`, chunked, or `body`, sequenced. */
    private readonly field: Typed = "plain",
  ) {}

  /** Load `n`'s label, naming the field typed into. */
  #load(n: number): string {
    return `load ${n} ${this.field}`;
  }

  #client(): ConvexHttpClient {
    return new ConvexHttpClient(this.gate.url);
  }

  #author(from: Author): Author {
    return new Author(
      { hosted: this.#client(), url: this.gate.url, epoch: this.gate.epoch },
      from.id,
      from.cap,
      from.table,
      from.field,
      from.kind,
    );
  }

  /** Sends `record` until the deployment takes it, as a device's outbox does. */
  static async send(author: Author, record: Record<string, unknown>): Promise<number> {
    for (let failed = 0; ; failed += 1)
      try {
        await author.send([record]);
        return failed;
      } catch (error) {
        if (!String(error).includes("changed while")) throw error;
      }
  }

  /** What `body` run under `spent` cost in occ retries over `pushes` calls of `function`. */
  static #occ(spent: ReadonlyMap<string, Spent>): { total: number; byFunction: string } {
    const held = [...spent].filter(([, { occ }]) => occ > 0);
    return {
      total: held.reduce((sum, [, { occ }]) => sum + occ, 0),
      byFunction: held.map(([id, { occ }]) => `${id} ${occ}`).join(", ") || "none",
    };
  }

  /** The delays of `count` application jobs scheduled through `work`, in ms. */
  async #delays(run: string, count: number, work: () => Promise<void>): Promise<number[]> {
    const scheduling = (async () => {
      for (let n = 0; n < count; n += 1) {
        await this.gate.hosted.mutation(stamp, { run, n, at: getWallTime() });
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
    })();
    await Promise.all([work(), scheduling]);
    await this.gate.idle();
    const { page } = (await this.gate.hosted.query(rowsPlain, {
      run,
      paginationOpts: { numItems: count, cursor: null },
    })) as { page: { body: string }[] };
    return page.map(({ body }) => Number(body));
  }

  async many(): Promise<void> {
    const COUNT = 1_000;
    const authors: Author[] = [];
    for (let at = 0; at < COUNT; at += 1) authors.push(await this.gate.note(this.field));
    const plain = (await this.gate.hosted.mutation(seedPlain, {
      run: `many-${getWallTime()}`,
      count: COUNT,
    })) as string[];
    const rounds = async (label: string, send: (at: number) => Promise<unknown>): Promise<void> => {
      let delays: number[] = [];
      let sent = 0;
      let drained = 0;
      const started = getTimerTime();
      const spent = await this.gate.spent(async () => {
        delays = await this.#delays(`${label}-${getWallTime()}`, 40, async () => {
          await Promise.all(
            Array.from({ length: 16 }, async () => {
              while (sent < COUNT) {
                const at = sent;
                sent += 1;
                await send(at);
              }
            }),
          );
          drained = getTimerTime() - started;
        });
      });
      const quiet = getTimerTime() - started;
      FieldLog.print(
        `  ${label}: ${COUNT} writes sent in ${drained.toFixed(0)} ms, idle at ${quiet.toFixed(0)} ms (settle queue lag ${(quiet - drained).toFixed(0)} ms); app job delay p50 ${quantile(delays, 0.5).toFixed(0)} p99 ${quantile(delays, 0.99).toFixed(0)} ms over ${delays.length} jobs; ${((spent.get(SETTLE)?.runs ?? 0) / COUNT).toFixed(2)} settles per write`,
      );
      FieldLog.table(spent);
    };
    await rounds("ours", (at) => {
      const author = authors[at];
      if (author === undefined) throw new Error("no author");
      return author.send([author.whole("x")]);
    });
    for (let at = 0; at < COUNT; at += 16)
      await Promise.all(
        authors
          .slice(at, at + 16)
          .map((author, n) => this.gate.converged(author, `${this.#load(17)} field ${at + n}`)),
      );
    await rounds("plain", (at) =>
      this.gate.hosted.mutation(setPlain, { id: plain[at] ?? "", body: "x" }),
    );
  }

  async hot(): Promise<void> {
    const WRITERS = 10;
    const first = await this.gate.note(this.field);
    const authors = [first, ...Array.from({ length: WRITERS - 1 }, () => this.#author(first))];
    await Promise.all(authors.slice(1).map((author) => author.catchUp()));
    let from = 0;
    const window = async (label: string, each: number): Promise<void> => {
      let writes = 0;
      const started = getTimerTime();
      let sent = 0;
      const events = await this.gate.traced(async () => {
        await Promise.all(
          authors.map(async (author, index) => {
            for (let at = from; at < from + each; at += 1) {
              const run = (at + index) % 3 === 0 ? "hot" : undefined;
              if (run !== undefined) writes += 1;
              await FieldLoad.send(
                author,
                author.edits(
                  [
                    {
                      path: [],
                      change: {
                        kind: "insert",
                        rank: Array.from(author.text).length,
                        text: String(index),
                      },
                    },
                  ],
                  run,
                ),
              );
              if (at % 8 === 0) await author.catchUp();
            }
          }),
        );
        sent = getTimerTime() - started;
      });
      from += each;
      const spent = FieldLog.tally(events);
      const settles = new Settles(events);
      const quiet = getTimerTime() - started;
      const pushed = spent.get(PUSH);
      const settled = spent.get(SETTLE);
      const retried = {
        fieldLog: settles.working("fieldLog"),
        fieldRendered: settles.working("fieldRendered"),
        fieldRoots: settles.working("fieldRoots"),
        notes: settles.working("notes"),
      };
      const render = settles.pushed("fieldRendered").length + settles.pushed("fieldRoots").length;
      const { tail } = settles;
      FieldLog.print(
        `  ${label}: ${each * WRITERS} records, ${writes} row-writing, sent ${sent.toFixed(0)} ms, settled ${(quiet - sent).toFixed(0)} ms later; per push ${((pushed?.documents ?? 0) / Math.max(1, pushed?.runs ?? 1)).toFixed(1)} docs ${((pushed?.bytes ?? 0) / Math.max(1, pushed?.runs ?? 1)).toFixed(0)} bytes; ${settled?.runs ?? 0} settles at ${((settled?.documents ?? 0) / Math.max(1, settled?.runs ?? 1)).toFixed(1)} docs; occ ${FieldLoad.#occ(spent).byFunction}`,
      );
      FieldLog.print(
        `    settles retried: ${settles.conflicts}; working folds retried on fieldLog ${retried.fieldLog.length}, on fieldRendered ${retried.fieldRendered.length} (${settles.pushed("fieldRendered").length} by a push, ${FieldLoad.docs(retried.fieldRendered)} docs each), on fieldRoots ${retried.fieldRoots.length}, on the row ${retried.notes.length} (${FieldLoad.docs(retried.notes)} docs each); log rows a push's views read mean ${tail.mean.toFixed(1)}, max ${tail.max}, at most ${tail.behind} folds behind`,
      );
      this.gate.check(
        tail.behind <= FOLDS,
        `${this.#load(18)} ${label}: a push read a row logged before the last ${tail.behind} folds it saw began, past ${FOLDS}`,
      );
      this.gate.check(
        retried.fieldLog.length === 0,
        `${this.#load(18)} ${label}: ${retried.fieldLog.length} working folds retried on fieldLog`,
      );
      this.gate.check(
        render === 0,
        `${this.#load(18)} ${label}: ${render} working folds retried on a push's render path`,
      );
      FieldLog.table(spent);
      await this.gate.idle();
      await this.gate.converged(first, `${this.#load(18)} ${label}`);
    };
    await window("the N window", 20);
    await window("the 10N window", 20 * GROWN);
    for (const author of authors) await author.catchUp();
    this.gate.check(
      new Set(authors.map(({ text }) => text)).size === 1,
      "hot: the writers' folds differ at rest",
    );
  }

  static docs(runs: readonly { readonly reads: number }[]): number {
    return Math.round(runs.reduce((sum, { reads }) => sum + reads, 0) / Math.max(1, runs.length));
  }

  async #ours(writers: number, keystrokes: number): Promise<Pressure> {
    const first = await this.gate.note(this.field);
    const authors = [first, ...Array.from({ length: writers - 1 }, () => this.#author(first))];
    await Promise.all(authors.slice(1).map((author) => author.catchUp()));
    let failed = 0;
    const started = getTimerTime();
    const events = await this.gate.traced(async () => {
      await Promise.all(
        authors.map(async (author, index) => {
          for (let at = 0; at < Math.ceil(keystrokes / writers); at += 1) {
            failed += await FieldLoad.send(
              author,
              author.edits([
                {
                  path: [],
                  change: {
                    kind: "insert",
                    rank: Array.from(author.text).length,
                    text: String(index),
                  },
                },
              ]),
            );
            if (at % 16 === 0) await author.catchUp();
          }
        }),
      );
    });
    const ms = getTimerTime() - started;
    await this.gate.converged(
      first,
      `${this.#load(19)} ${writers} writers ${keystrokes} keystrokes`,
    );
    return {
      ms,
      failed,
      pushes: authors.length * Math.ceil(keystrokes / writers),
      spent: FieldLog.tally(events),
      settles: new Settles(events),
    };
  }

  async #plain(writers: number, keystrokes: number): Promise<Pressure> {
    const run = `plain-${getWallTime()}`;
    await this.gate.hosted.mutation(seedPlain, { run, count: 1 });
    const clients = Array.from({ length: writers }, () => this.#client());
    let failed = 0;
    const started = getTimerTime();
    const events = await this.gate.traced(async () => {
      await Promise.all(
        clients.map(async (client, index) => {
          for (let at = 0; at < Math.ceil(keystrokes / writers); at += 1)
            for (;;)
              try {
                await client.mutation(bumpPlain, { run, n: 0, body: `${index}:${at}` });
                break;
              } catch (error) {
                if (!String(error).includes("changed while")) throw error;
                failed += 1;
              }
        }),
      );
    });
    return {
      ms: getTimerTime() - started,
      failed,
      pushes: clients.length * Math.ceil(keystrokes / writers),
      spent: FieldLog.tally(events),
      settles: new Settles(events),
    };
  }

  async exhaustions(): Promise<void> {
    const REPS = 3;
    const bound = logFactor(SMALL);
    for (const writers of [1, 2, 3, 10]) {
      const totals = { ours: 0, plain: 0 };
      for (let rep = 0; rep < REPS; rep += 1) {
        const small = await this.#ours(writers, SMALL);
        const ours = await this.#ours(writers, GROWN * SMALL);
        const plain = await this.#plain(writers, GROWN * SMALL);
        totals.ours += ours.failed;
        totals.plain += plain.failed;
        const line = ({ ms, failed, pushes, spent }: Pressure): string => {
          const occ = FieldLoad.#occ(spent);
          return `exhausted ${failed} (${((100 * failed) / pushes).toFixed(2)}% of ${pushes} pushes), occ retries ${occ.total} (${occ.byFunction}), ${ms.toFixed(0)} ms`;
        };
        const cost = ({ spent, pushes }: Pressure, id: string) =>
          (spent.get(id)?.documents ?? 0) / pushes;
        const { settles } = ours;
        const { tail } = settles;
        const retried = {
          fieldLog: settles.working("fieldLog"),
          fieldRendered: settles.working("fieldRendered"),
          fieldRoots: settles.working("fieldRoots"),
        };
        FieldLog.print(
          `  ${writers} writers, rep ${rep}: ${small.pushes} and ${ours.pushes} keystrokes\n    ours  ${line(ours)}\n    plain ${line(plain)}\n    push docs per keystroke ${cost(small, PUSH).toFixed(2)} at ${small.pushes}, ${cost(ours, PUSH).toFixed(2)} at ${ours.pushes} (${(cost(ours, PUSH) / cost(small, PUSH)).toFixed(2)}x, log factor ${bound.toFixed(2)})\n    settle docs per keystroke ${cost(small, SETTLE).toFixed(2)} at ${small.pushes}, ${cost(ours, SETTLE).toFixed(2)} at ${ours.pushes} (${(cost(ours, SETTLE) / cost(small, SETTLE)).toFixed(2)}x)\n    settles ${settles.committed(SETTLE).length} committed (${(settles.committed(SETTLE).length / ours.pushes).toFixed(2)} per keystroke), retried: ${settles.conflicts}\n    working folds retried on fieldLog ${retried.fieldLog.length}, on fieldRendered ${retried.fieldRendered.length}, on fieldRoots ${retried.fieldRoots.length}; peak backlog ${settles.backlog} settle jobs; log rows a push's views read mean ${tail.mean.toFixed(1)} (${small.settles.tail.mean.toFixed(1)} at ${small.pushes}), max ${tail.max} (${small.settles.tail.max}), at most ${tail.behind} folds behind (${small.settles.tail.behind})`,
        );
        this.gate.check(
          retried.fieldLog.length === 0,
          `${this.#load(19)} ${writers} writers rep ${rep}: ${retried.fieldLog.length} working folds retried on fieldLog (${FieldLoad.docs(retried.fieldLog)} docs each)`,
        );
        for (const id of [PUSH, SETTLE])
          this.gate.check(
            cost(ours, id) <= bound * cost(small, id),
            `${this.#load(19)} ${writers} writers rep ${rep}: ${id} reads ${cost(small, id).toFixed(2)} documents per keystroke at ${small.pushes} and ${cost(ours, id).toFixed(2)} at ${ours.pushes}, past the log factor ${bound.toFixed(2)}`,
          );
      }
      FieldLog.print(
        `  ${writers} writers over ${REPS} reps of ${GROWN * SMALL}: exhausted ${totals.ours} ours, ${totals.plain} plain`,
      );
    }
  }

  async jobs(): Promise<void> {
    const KEYSTROKES = 500;
    const author = await this.gate.note(this.field);
    const read = async () => {
      const held = { count: 0, bytes: 0 };
      for (let cursor: string | null = null; ;) {
        const page = (await this.gate.hosted.query(jobs, {
          paginationOpts: { numItems: 1024, cursor },
        })) as { count: number; bytes: number; continueCursor: string; isDone: boolean };
        held.count += page.count;
        held.bytes += page.bytes;
        if (page.isDone) return held;
        cursor = page.continueCursor;
      }
    };
    await this.gate.idle();
    const before = await read();
    const spent = await this.gate.spent(async () => {
      for (let at = 0; at < KEYSTROKES; at += 1)
        await author.send([
          author.edits([
            {
              path: [],
              change: { kind: "insert", rank: Array.from(author.text).length, text: "." },
            },
          ]),
        ]);
    });
    const settles = spent.get(SETTLE)?.runs ?? 0;
    const after = await read();
    await this.gate.converged(author, this.#load(20));
    const count = after.count - before.count;
    const bytes = after.bytes - before.bytes;
    FieldLog.print(
      `  ${KEYSTROKES} keystrokes at one writer's pace: ${count} job documents (${(count / KEYSTROKES).toFixed(3)} per keystroke), ${bytes} bytes (${(bytes / KEYSTROKES).toFixed(0)} per keystroke), ${settles} settles; each held for Convex's 7-day retention, so a typist at 5 keystrokes a second holds ${((5 * 86_400 * 7 * bytes) / KEYSTROKES / 1_048_576).toFixed(0)} MiB at most`,
    );
  }
}
