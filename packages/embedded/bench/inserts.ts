import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record, text } from "../src/lib/record";
import { Calls } from "./linear/convex/calls";
import { Marks } from "./marks";
import { Replica } from "./linear/replica";
import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Born, Tail } from "../../../docs/spec/fields/log.yaml";
import type { Ahead } from "../../../docs/spec/runtime/limits/transactions.yaml";
import type { Calls as CallsLaw } from "../../../docs/spec/mutations/replay.yaml";
import type { Offline } from "../../../docs/spec/mutations/online.yaml";

const create = makeFunctionReference<"mutation">("papers:create");
const insert = makeFunctionReference<"mutation">("papers:insert");
const get = makeFunctionReference<"query">("papers:get");
const outline = makeFunctionReference<"query">("papers:outline");
const type = makeFunctionReference<"mutation">("papers:type");
const plainCreate = makeFunctionReference<"mutation">("plain:create");
const plainInsert = makeFunctionReference<"mutation">("plain:insert");
const rename = makeFunctionReference<"mutation">("papers:rename");
const trim = makeFunctionReference<"mutation">("papers:trim");

/** The ratio of a per-insert cost at 10N over N past which inserting is not linear. */
const LINEAR = 1.5;
/** The settle jobs per insert past which a born field woke one: a call's own wake is far below it. */
const BORN = 1;
/** The component calls of a record whose run writes the paper's held body at head: its push alone, a held field naming no view ({@link CallsLaw}). */
const HEAD = ["embedded/fields/push"];
/** The settle function, as the deployment's log names it. */
const SETTLE = "/_embedded/transport/_settle:run";
/** Deployments a device never reaches: a port refusing its dial, and an address never answering it. */
const UNREACHABLE = { refused: "http://127.0.0.1:9", silent: "http://10.255.255.1" };

interface Measured {
  readonly inserts: number;
  readonly ms: number;
  readonly pushes: number;
  readonly records: number;
  readonly storeJobs: number;
  readonly ticks: number;
  readonly calls: Record<
    string,
    { count: number; read: number; written: number; ms: number; adopts: number }
  >;
  readonly hosted: Measured["calls"];
  readonly plain: { readonly ms: number; readonly calls: Measured["calls"] };
  readonly outcomes: Record<string, number>;
  readonly perInsert: {
    pushes: number;
    records: number;
    storeJobs: number;
    read: number;
    written: number;
    ms: number;
    settleRead: number;
    jobs: number;
    adopts: number;
    plainRead: number;
  };
  /** The push's documents read and execution for each record it was sent ({@link Ahead}). */
  readonly perRecord: { pushMs: number; pushRead: number };
  /** As {@link Measured.perRecord}, per insert: a cut push resends records, never inserts. */
  readonly perPushed: { pushMs: number; pushRead: number };
  readonly grown: Grown | undefined;
  /** {@link CallsLaw}: the component functions a record writing at head called, in order. */
  readonly headed: string[] | undefined;
}

/**
 * The last longest push's largest run, a record's share of it: a run of consecutive records is one
 * transport call, its records' component calls one walk and one push ({@link CallsLaw}, Runs), so
 * the log holds no record apart from its run.
 */
interface Grown {
  readonly shown: number;
  readonly runs: number;
  readonly record: number;
  readonly each: Recorded;
}

interface Run extends Recorded {
  readonly records: number;
}

interface Recorded {
  readonly bytes: number;
  readonly tails: number;
  readonly answered: number;
  readonly reads: number;
  /** The argument and result bytes of the run's transport call, beside its component calls'. */
  readonly run: number;
}

/**
 * The `inserts` product check and scale gate: a device holding a paper's outline inserts `scale`
 * blocks one after another, each after the last, then `10 × scale`: every insert lands, the device
 * reads `idle` with none left unsent, and pushes, records, store jobs and the deployment's documents
 * per insert, the push's documents read per insert, the documents per pull, and a record's share
 * of its push's largest run: component call bytes, tail bytes, documents read and transport call
 * bytes ({@link Grown}, {@link Tail}), at about N and 10N ids, at 10N stay within {@link LINEAR} of
 * N's (the push's execution per record and per insert, and plain Convex's per insert, reported
 * beside them), beside plain Convex inserting as many blocks
 * (`linear/convex/plain.ts`), and no field a push started pays a settle ({@link Born}): at N and
 * 10N the settle's jobs per insert stay below {@link BORN}, and 10N adopts no more than N, the
 * adoptions of the body the deployment created. Then a device
 * holding the outline, reopened against a deployment it cannot reach, inserts offline: each insert
 * resolves on the device, and a mutation naming a row it does not hold answers nothing and counts
 * in flight, the deployment's to answer ({@link Offline}).
 */
export class InsertsCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "inserts");
    verdict.watch();
    let stage = "open";
    let device: Replica | undefined;
    const guard = setTimeout(
      () =>
        verdict.fail(
          `stalled past its guard at ${stage}: ${device?.fault ?? JSON.stringify(device?.state())}`,
        ),
      guardMs,
    );
    if (out === undefined)
      verdict.fail("the inserts check reads the function log beside its report");
    const marks = new Marks(`${out}.backend.functions.jsonl`);
    const hosted = new ConvexHttpClient(url);
    const run = crypto.randomUUID().slice(0, 8);
    const failures: string[] = [];
    const measured: Measured[] = [];
    const late = Symbol("late");
    const bounded = async <T>(
      what: string,
      waited: Promise<T>,
      moved: () => number = () => 0,
      bound = settleMs,
    ): Promise<T | typeof late> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const stalled = new Promise<typeof late>((resolve) => {
        let last = moved();
        const check = () => {
          const now = moved();
          if (now === last) return resolve(late);
          last = now;
          timer = setTimeout(check, bound);
        };
        timer = setTimeout(check, bound);
      });
      const landed = await Promise.race([waited, stalled]);
      clearTimeout(timer);
      if (landed === late)
        failures.push(
          `${stage}: ${what}, none moving for ${bound} ms (${device?.fault ?? JSON.stringify(device?.state())})`,
        );
      return landed;
    };

    try {
      for (const inserts of [scale, 10 * scale]) {
        stage = `online ${inserts}`;
        const paper = String(await hosted.mutation(create, { run: `${run}:${inserts}` }));
        const at = new Replica(join(stores, `inserts-${run}`, `${inserts}.db`), url);
        device = at;
        await at.open(true);
        await bounded("the device to come online", at.idle());
        const stop = at.watch(outline, { paper }, () => {});
        const held = at.watch(get, { paper }, () => {});
        await bounded(
          "the outline to load",
          Promise.all([
            at.until(outline, { paper }, () => true),
            at.until(get, { paper }, () => true),
          ]),
        );
        const since = await marks.fence(hosted);
        const split = new Map(at.split);
        const settledFrom = at.settled.length;
        const started = performance.now();
        let after: string | null = null;
        for (let index = 0; index < inserts; index += 1) {
          stage = `online ${inserts}: insert ${index}`;
          after = String(await at.mutation(insert, { paper, after, text: `${index}` }));
        }
        stage = `online ${inserts}: idle`;
        await bounded(`${inserts} inserts to settle`, at.idle(), () => at.settled.length);
        const ms = performance.now() - started;
        const delta = (key: string) => (at.split.get(key) ?? 0) - (split.get(key) ?? 0);
        const records = delta("remote.tick.push.attempted");
        const storeJobs = delta("remote.tick.store.jobs");
        const ticks = delta("remote.tick.count");
        const blocks: string[] = await hosted.query(outline, { paper });
        if (blocks.length !== inserts)
          failures.push(`${stage}: the deployment holds ${blocks.length} of ${inserts} blocks`);
        const ended = await marks.fence(hosted);
        stage = `online ${inserts}: head`;
        await at.online(false);
        await at.mutation(trim, { paper });
        await hosted.mutation(rename, { paper, run: `${run}:${inserts}:first` });
        await at.online(true);
        await bounded("the head to settle", at.idle(), () => at.settled.length);
        const trimmed: string[] = await hosted.query(outline, { paper });
        if (trimmed.length !== blocks.length - 1 || trimmed[0] !== blocks[1])
          failures.push(`${stage}: the run's own trim does not stand on the deployment`);
        await marks.fence(hosted);
        const headed = InsertsCheck.headed(marks, ended);
        if (headed?.join() !== HEAD.join())
          failures.push(
            `${stage}: a record writing at head called the component ${JSON.stringify(headed)}, not ${JSON.stringify(HEAD)}`,
          );
        stage = `online ${inserts}: idle`;
        stop();
        held();
        const outcomes: Record<string, number> = {};
        for (const settled of at.settled.slice(settledFrom)) {
          const key = `${String(settled.outcome)}${settled.code === undefined ? "" : ` ${String(settled.code)}: ${String(settled.cause).slice(0, 160)}`}`;
          outcomes[key] = (outcomes[key] ?? 0) + 1;
        }
        for (const [outcome, count] of Object.entries(outcomes))
          if (!outcome.startsWith("applied"))
            failures.push(`${stage}: ${count} inserts settled ${outcome}`);
        const probed = await marks.fence(hosted);
        await hosted.mutation(insert, { paper, after: blocks.at(-1) ?? null, text: "hosted" });
        await hosted.query(outline, { paper });
        const controlled = await marks.fence(hosted);
        const control = String(await hosted.mutation(plainCreate, { run: `${run}:${inserts}` }));
        const plainStarted = performance.now();
        let last: string | null = null;
        for (let index = 0; index < inserts; index += 1)
          last = String(
            await hosted.mutation(plainInsert, { paper: control, after: last, text: `${index}` }),
          );
        const plainMs = performance.now() - plainStarted;
        const calls = await InsertsCheck.calls(marks, since, hosted, ended);
        const grown = InsertsCheck.grown(marks, since, ended);
        const probe = await InsertsCheck.calls(marks, probed, hosted, controlled);
        const plain = { ms: plainMs, calls: await InsertsCheck.calls(marks, controlled, hosted) };
        const read = Object.values(calls).reduce((total, call) => total + call.read, 0);
        const written = Object.values(calls).reduce((total, call) => total + call.written, 0);
        const pushes = calls["/embedded:push"]?.count ?? 0;
        const pushed = calls["/embedded:push"] ?? {
          count: 0,
          read: 0,
          written: 0,
          ms: 0,
          adopts: 0,
        };
        const adopts = Object.values(calls).reduce((total, call) => total + call.adopts, 0);
        measured.push({
          inserts,
          ms,
          pushes,
          records,
          storeJobs,
          ticks,
          calls,
          hosted: probe,
          plain,
          outcomes,
          perInsert: {
            pushes: pushes / inserts,
            records: records / inserts,
            storeJobs: storeJobs / inserts,
            read: read / inserts,
            written: written / inserts,
            ms: ms / inserts,
            settleRead: (calls[SETTLE]?.read ?? 0) / inserts,
            jobs: (calls[SETTLE]?.count ?? 0) / inserts,
            adopts: adopts / inserts,
            plainRead: (plain.calls["/plain:insert"]?.read ?? 0) / inserts,
          },
          perRecord: { pushMs: pushed.ms / records, pushRead: pushed.read / records },
          perPushed: { pushMs: pushed.ms / inserts, pushRead: pushed.read / inserts },
          grown,
          headed,
        });
        if (grown === undefined) failures.push(`${stage}: no push's log shows a run of records`);
        if ((calls[SETTLE]?.count ?? 0) >= BORN * inserts)
          failures.push(`${stage}: ${calls[SETTLE]?.count} settle jobs for ${inserts} inserts`);
        await at.destroy();
      }
    } catch (error: unknown) {
      failures.push(`${stage}: ${String(error)}`);
    }

    const offline: Record<string, number> = {};
    const waited: Record<string, { inflight: number; answer: string; closed: string }> = {};
    const elsewhere = String(await hosted.mutation(create, { run: `${run}:elsewhere` }));
    const unheld = String(
      await hosted.mutation(insert, { paper: elsewhere, after: null, text: "elsewhere" }),
    );
    for (const [name, away] of Object.entries(UNREACHABLE)) {
      stage = `offline ${name}`;
      const paper = String(await hosted.mutation(create, { run: `${run}:${name}` }));
      const path = join(stores, `inserts-${run}`, `${name}.db`);
      const holder = new Replica(path, url);
      device = holder;
      await holder.open(true);
      await bounded("the device to come online", holder.idle());
      await bounded(
        "the outline to load",
        Promise.all([
          holder.hold(outline, { paper }, () => true),
          holder.hold(get, { paper }, () => true),
        ]),
      );
      await holder.close();
      const cut = new Replica(path, away);
      device = cut;
      await cut.open(true);
      let after: string | null = null;
      offline[name] = 0;
      for (let index = 0; index < scale; index += 1) {
        stage = `offline ${name}: insert ${index}`;
        const id: unknown = await bounded(
          `the offline insert ${index} to resolve`,
          cut.mutation(insert, { paper, after, text: `${index}` }),
        );
        if (id === late) break;
        after = String(id);
        offline[name] += 1;
      }
      stage = `offline ${name}: unheld`;
      const owed = cut.inflight();
      let answer = "unanswered";
      const called = cut.mutation(type, { id: unheld, text: "x" }).then(
        () => {
          answer = "resolved";
        },
        (error: unknown) => {
          answer = String(error).slice(0, 120);
        },
      );
      await bounded(
        "a mutation naming a row the device does not hold to count in flight",
        Promise.race([called, cut.reach(({ session }) => session.inflightMutations > owed)]),
      );
      const offlineAnswer = answer;
      const inflight = cut.inflight() - owed;
      if (offlineAnswer !== "unanswered" || inflight !== 1)
        failures.push(
          `${stage}: answered ${offlineAnswer} and counted ${inflight} in flight with its deployment never reached`,
        );
      stage = `offline ${name}: close`;
      await cut.destroy();
      await bounded("the closed store to answer the waiting mutation", called);
      waited[name] = { inflight, answer: offlineAnswer, closed: answer };
    }
    clearTimeout(guard);

    const [small, large] = measured;
    if (small === undefined || large === undefined)
      verdict.fail(failures.join("; ") || "the inserts check measured no run");
    const pulled = ({ calls }: Measured) =>
      (calls["/embedded:pull"]?.read ?? 0) / (calls["/embedded:pull"]?.count ?? 1);
    const ratios = {
      pullReadPerCall: pulled(large) / pulled(small),
      pushesPerInsert: large.perInsert.pushes / small.perInsert.pushes,
      recordsPerInsert: large.perInsert.records / small.perInsert.records,
      storeJobsPerInsert: large.perInsert.storeJobs / small.perInsert.storeJobs,
      readPerInsert: large.perInsert.read / small.perInsert.read,
      writtenPerInsert: large.perInsert.written / small.perInsert.written,
      pushReadPerInsert: large.perPushed.pushRead / small.perPushed.pushRead,
      recordBytes: (large.grown?.each.bytes ?? 0) / (small.grown?.each.bytes ?? 1),
      recordReads: (large.grown?.each.reads ?? 0) / (small.grown?.each.reads ?? 1),
      recordRunBytes: (large.grown?.each.run ?? 0) / (small.grown?.each.run ?? 1),
      tailPerRecord: (large.grown?.each.tails ?? 0) / (small.grown?.each.tails ?? 1),
    };
    const adopted = ({ calls }: Measured) =>
      Object.values(calls).reduce((total, call) => total + call.adopts, 0);
    if (adopted(large) > adopted(small))
      failures.push(`10N adopted ${adopted(large)} times to N's ${adopted(small)}`);
    const timed = {
      pushMsPerRecord: large.perRecord.pushMs / small.perRecord.pushMs,
      pushMsPerInsert: large.perPushed.pushMs / small.perPushed.pushMs,
      plainMsPerInsert: large.plain.ms / large.inserts / (small.plain.ms / small.inserts),
    };
    for (const [name, ratio] of Object.entries(ratios))
      if (!(ratio <= LINEAR))
        failures.push(`${name} at 10N is ${ratio.toFixed(2)}x N's, past ${LINEAR}x: not linear`);

    const row: Row = {
      browser: "node",
      scale,
      workload: "inserts",
      ops: small.inserts + large.inserts,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      runs: measured,
      ratios,
      timed,
      offline,
      waited,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check inserts: ${JSON.stringify({ ...report, rows: undefined })}`);
    for (const failure of failures) console.error(`check inserts: ${failure}`);
    const written = `${out}.backend.${scale}.inserts.json`;
    mkdirSync(dirname(written), { recursive: true });
    writeFileSync(written, JSON.stringify(report, null, 2));
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** {@link CallsLaw}: the component calls of the last `papers:trim` record logged since `since`. */
  static headed(this: void, marks: Marks, since: number): string[] | undefined {
    let found: string[] | undefined;
    for (const event of marks.lines(since)) {
      if (event.identifier !== "embedded:push") continue;
      let open: string[] = [];
      for (const line of Array.isArray(event.logLines) ? event.logLines : []) {
        const messages = record(line)?.messages;
        if (!Array.isArray(messages)) continue;
        const parts = messages.map((part) => String(part).replace(/^'|'$/g, ""));
        const at = parts.findIndex((part) => part === Calls.RUN || part === Calls.MARK);
        if (at < 0) continue;
        const [mark, , target = ""] = parts.slice(at);
        if (mark === Calls.MARK) open.push(target.slice(Calls.COMPONENT.length));
        else if (!target.endsWith("_settle:rows")) {
          if (target.endsWith("/papers:trim")) found = open;
          open = [];
        }
      }
    }
    return found;
  }

  /**
   * {@link Grown}, from the 256 log lines a Convex run keeps: a run ends at its transport's line, a
   * shared run's (`embeddedRun`, which {@link Calls.RECORDS} counts the records of) or a lone
   * record's `papers:insert`.
   */
  static grown(marks: Marks, since: number, until: number): Grown | undefined {
    let longest: Run[] = [];
    let total = 0;
    for (const event of marks.lines(since)) {
      if (Number(event.timestamp) >= until || event.identifier !== "embedded:push") continue;
      const runs: Run[] = [];
      const empty = { bytes: 0, tails: 0, answered: 0, reads: 0, run: 0 };
      let open = empty;
      let count = 1;
      let read = 0;
      for (const line of Array.isArray(event.logLines) ? event.logLines : []) {
        const messages = record(line)?.messages;
        if (!Array.isArray(messages)) continue;
        const parts = messages.map((part) => String(part).replace(/^'|'$/g, ""));
        if (parts[0] === Calls.RECORDS) {
          count = Number(parts[1]);
          continue;
        }
        const at = parts.findIndex((part) => part === Calls.RUN || part === Calls.MARK);
        if (at < 0) continue;
        const [mark, , target = "", args = "0", result = "0", tails = "0", , , documents = "0"] =
          parts.slice(at);
        if (mark === Calls.MARK)
          open = {
            ...open,
            bytes: open.bytes + Number(args),
            tails: open.tails + Number(tails),
            answered: open.answered + Math.max(0, Number(result)),
          };
        else if (target.endsWith("/papers:insert") || target.endsWith(":embeddedRun")) {
          runs.push({
            records: Math.max(1, count),
            ...open,
            reads: Number(documents) - read,
            run: Number(args) + Math.max(0, Number(result)),
          });
          read = Number(documents);
          open = empty;
          count = 1;
        }
      }
      const records = runs.reduce((sum, run) => sum + run.records, 0);
      if (records >= total) [longest, total] = [runs, records];
    }
    const [largest] = [...longest].sort((a, b) => b.records - a.records);
    if (largest === undefined) return undefined;
    const share = (bytes: number) => bytes / largest.records;
    return {
      shown: total,
      runs: longest.length,
      record: largest.records,
      each: {
        bytes: share(largest.bytes),
        tails: share(largest.tails),
        answered: share(largest.answered),
        reads: share(largest.reads),
        run: share(largest.run),
      },
    };
  }

  /**
   * The deployment's completions from `since` to `until`, by function: calls, documents read and
   * written. It reads the log once a mark it writes after them lands there.
   */
  static async calls(
    marks: Marks,
    since: number,
    hosted: ConvexHttpClient,
    until = Infinity,
  ): Promise<Measured["calls"]> {
    await marks.fence(hosted);
    const calls: Measured["calls"] = {};
    for (const event of marks.lines()) {
      const at = Number(event.timestamp);
      if (at < since || at >= until || event.identifier === "sequencer:mark") continue;
      const usage = record(event.usageStats) ?? {};
      const name = `${text(event.componentPath) ?? ""}/${text(event.identifier) ?? ""}`;
      const held = calls[name] ?? { count: 0, read: 0, written: 0, ms: 0, adopts: 0 };
      held.count += 1;
      held.read += Number(usage.databaseReadDocuments ?? 0);
      held.written += Number(usage.databaseWriteDocuments ?? 0);
      held.ms += Number(event.executionTime ?? 0) * 1000;
      held.adopts += (Array.isArray(event.logLines) ? event.logLines : []).filter((line) => {
        const logged = JSON.stringify(line);
        return logged.includes("embedded-bench-call") && logged.includes("adopted");
      }).length;
      calls[name] = held;
    }
    return calls;
  }
}
