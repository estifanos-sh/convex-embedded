import { closeSync, existsSync, openSync, readFileSync, readSync, statSync, watch } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { record } from "../src/lib/record";
import { type Json, text } from "./runner/json";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const seed = makeFunctionReference<"mutation">("titles:seed");
const ids = makeFunctionReference<"query">("titles:ids");
const edit = makeFunctionReference<"mutation">("titles:edit");
const move = makeFunctionReference<"mutation">("titles:move");
const stats = makeFunctionReference<"query">("sequencer:stats");
const handed = makeFunctionReference<"query">("sequencer:handles");
const begin = makeFunctionReference<"mutation">("sequencer:begin");
const mark = makeFunctionReference<"mutation">("sequencer:mark");

/** The mark that fails a title's versions, and the filter value that cures it (`linear/convex/embedded.ts`). */
const POISON = "\u2620";
const CURED = "~cured";
/** Keystrokes the second device types offline into its title while the poisoned record waits. */
const TYPED = 100;
const BASE32 = "0123456789abcdefghjkmnpqrstvwxyz";
const COUNTED = [
  "sequencer:begin",
  "sequencer:due",
  "sequencer:revive",
  "sequencer:wake",
  "sequencer:drive",
  "sequencer:sequence",
  "sequencer:relay",
  "sequencer:stop",
  "sequencer:resume",
];

type Titled = { id: string; title: string };
type Handles = { version: string; retire: string };

/**
 * The `handles` check (docs/laws/search.md, Handles; docs/laws/retention.md, the driver):
 *
 * 1. `poison`: a device types `POISON` into a title, whose every version the bench's versions
 *    function then refuses (an application's own data failure): its record queues and every batch
 *    of it fails. A second device types `TYPED` keystrokes offline into another title and comes
 *    back: every one of them is placed, the poisoned record's field failing alone, and the
 *    poisoned record stays queued.
 * 2. `stale`: a device call that queues nothing (`begin`) hands the component handles naming no
 *    function (this deployment's, their ids altered): the term it starts is refused and stops,
 *    with the poisoned record queued. Once the older term has ended too (its relay void), a hosted
 *    filter write cures the title, and no push follows: a `begin` with this deployment's handles
 *    alone places its record.
 *
 * Every call of the sequencer's driver is counted from the function log, each phase between two
 * fences (`sequencer:mark`).
 */
export class HandlesCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "handles");
    verdict.watch();
    let phase = "seed";
    const guard = setTimeout(
      () => verdict.fail(`the handles check stalled past its guard at ${phase}`),
      guardMs,
    );
    if (out === undefined)
      verdict.fail("the handles check reads the function log beside its report");
    const log = `${out}.backend.functions.jsonl`;
    const started = performance.now();
    const failures: string[] = [];
    const hosted = new ConvexHttpClient(url);
    const live = new ConvexClient(url);
    const run = `k${crypto.randomUUID().slice(0, 8)}`;

    const poisonRun = `${run}:p`;
    const title = "alpha poison";
    await hosted.mutation(seed, { run: poisonRun, n: 0, title });
    await hosted.mutation(seed, { run: `${run}:t`, n: 0, title: "alpha beta" });
    const [poisoned] = (await hosted.query(ids, { run: poisonRun })) as Titled[];
    const [typed] = (await hosted.query(ids, { run: `${run}:t` })) as Titled[];
    if (poisoned === undefined || typed === undefined) verdict.fail("the seeded titles are gone");
    const poisonField = Lineage.ref("titles", poisoned.id, "title");
    const typedField = Lineage.ref("titles", typed.id, "title");
    const poisonPlace = { table: "titles", id: poisoned.id, field: "title" };
    const seq = async (field: string) =>
      (record(await hosted.query(stats, { field }))?.seq as number | undefined) ?? -1;

    phase = "poison";
    console.info("handles: phase poison");
    const fenceA = await HandlesCheck.fence(log, hosted);
    const first = new Replica(join(stores, `handles-first-${run}.db`), url);
    await first.open(true);
    await first.until<Titled[]>(ids, { run: poisonRun }, (rows) => rows.length === 1);
    const poisonSeq = await seq(poisonField);
    // The device's call answers once its record is placed, so the check goes on without it: the
    // deployment's first failed batch of the record says it queued.
    const poisonWrite = first
      .mutation(edit, { id: poisoned.id, pos: title.length, remove: 0, text: ` ${POISON}` })
      .then(
        () => undefined,
        (error: unknown) => String(error).slice(0, 300),
      );
    await HandlesCheck.until(log, fenceA, (events) =>
      events.some(
        (event) =>
          event.identifier === "sequencer:sequence" && text(event.error).includes("poisoned"),
      ),
    );
    const second = new Replica(join(stores, `handles-second-${run}.db`), url);
    await second.open(true);
    await second.until<Titled[]>(ids, { run: `${run}:t` }, (rows) => rows.length === 1);
    const typedSeq = await seq(typedField);
    await second.online(false);
    for (let at = 0; at < TYPED; at += 1)
      await second.mutation(edit, { id: typed.id, pos: 5, remove: 0, text: "z" });
    const expected = `alpha${"z".repeat(TYPED)} beta`;
    await second.online(true);
    await second.idle();
    await HandlesCheck.landed(live, `${run}:t`, (rows) => rows[0]?.title === expected);
    const placedTyped = (await seq(typedField)) - typedSeq;
    const poisonQueued = await first.ahead([poisonPlace]);
    const poisonUnplaced = (await seq(poisonField)) === poisonSeq;
    if (!poisonQueued) failures.push("the poisoned record left the queue");
    if (!poisonUnplaced) failures.push("the poisoned record was placed");
    const countedA = await HandlesCheck.counted(log, fenceA, hosted);

    phase = "stale";
    console.info("handles: phase stale");
    const fenceB = await HandlesCheck.fence(log, hosted);
    const real = (await hosted.query(handed, {})) as Handles;
    const stale = {
      version: HandlesCheck.stale(real.version),
      retire: HandlesCheck.stale(real.retire),
    };
    await hosted.mutation(begin, { handles: stale });
    // The stale term is refused and stops; the older term runs on until its relay bound and
    // ends at its relay, void under the newer term, which writes nothing.
    phase = "superseded";
    console.info("handles: phase superseded");
    const ended = await HandlesCheck.until(log, fenceB, (events) => {
      const refused = events.some(
        (event) =>
          event.identifier === "sequencer:sequence" &&
          text(event.error).includes("EMBEDDED_DEFINITION"),
      );
      const voided = events.some(
        (event) =>
          event.identifier === "sequencer:relay" &&
          Number(record(event.usageStats)?.databaseWriteDocuments ?? 0) === 0,
      );
      return refused && voided;
    });
    const refusedError = text(
      ended.find(
        (event) =>
          event.identifier === "sequencer:sequence" &&
          text(event.error).includes("EMBEDDED_DEFINITION"),
      )?.error,
    ).slice(0, 300);
    await hosted.mutation(move, { id: poisoned.id, run: `${poisonRun}${CURED}` });
    const cured = await seq(poisonField);
    const stillQueued = await first.ahead([poisonPlace]);
    if (!stillQueued) failures.push("the poisoned record was placed before the device's begin");
    const countedB = await HandlesCheck.counted(log, fenceB, hosted);

    phase = "begin";
    console.info("handles: phase begin");
    const fenceC = await HandlesCheck.fence(log, hosted);
    await hosted.mutation(begin, { handles: real });
    await new Promise<void>((resolve) => {
      const stop = live.onUpdate(stats, { field: poisonField }, (answer) => {
        if ((record(answer)?.seq as number | undefined) === undefined) return;
        if ((record(answer)?.seq as number) <= cured) return;
        stop();
        resolve();
      });
    });
    const poisonRefused = await poisonWrite;
    if (poisonRefused !== undefined) failures.push(`the poisoned write failed: ${poisonRefused}`);
    await first.idle();
    const placedPoison = !(await first.ahead([poisonPlace]));
    if (!placedPoison) failures.push("the begin placed nothing of the queued record");
    const countedC = await HandlesCheck.counted(log, fenceC, hosted);
    clearTimeout(guard);
    const finished = performance.now();

    await first.close();
    await second.close();
    await live.close();
    if (placedTyped < 1) failures.push(`the second device's title moved ${placedTyped} seqs`);
    const measured: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "handles",
      phase: "once",
      ops: TYPED,
      ms: finished - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [measured],
      timed: [
        (performance.timeOrigin + started) / 1000,
        (performance.timeOrigin + finished) / 1000,
      ],
      check: {
        pass: failures.length === 0,
        failures,
        poison: {
          typed: TYPED,
          typedSeqs: placedTyped,
          poisonQueued,
          poisonUnplaced,
          counted: countedA,
        },
        stale: { refusedError, stillQueued, counted: countedB },
        begin: { placedPoison, counted: countedC },
      },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.handles.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check handles: ${JSON.stringify(report.check)}`);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Resolves once the deployment's titles of `run` satisfy `reached`. */
  static landed(live: ConvexClient, run: string, reached: (rows: Titled[]) => boolean) {
    return new Promise<void>((resolve) => {
      const stop = live.onUpdate(ids, { run }, (rows: Titled[]) => {
        if (!reached(rows)) return;
        stop();
        resolve();
      });
    });
  }

  /**
   * `handle` with its id's sixteen bytes altered and its checksum made again (convex-backend
   * `crates/value/src/id_v6.rs`), its `#` name kept (`bootstrap_model/components/handles.rs`): a
   * well-formed handle no function of the deployment has.
   */
  static stale(handle: string): string {
    const scheme = "function://";
    const bytes: number[] = [];
    let held = 0;
    let bits = 0;
    const [id = "", ...named] = handle.slice(scheme.length).split("#");
    for (const char of id) {
      held = ((held << 5) | BASE32.indexOf(char)) & 0xfff;
      bits += 5;
      if (bits >= 8) {
        bits -= 8;
        bytes.push((held >> bits) & 0xff);
      }
    }
    let at = 0;
    while ((bytes[at] ?? 0) >= 0x80) at += 1;
    at += 1;
    for (let byte = at; byte < at + 16; byte += 1) bytes[byte] = (bytes[byte] ?? 0) ^ 0xa5;
    let low = 0;
    let high = 0;
    for (const byte of bytes.slice(0, at + 16)) {
      low = (low + byte) & 0xff;
      high = (high + low) & 0xff;
    }
    bytes[at + 16] = low;
    bytes[at + 17] = high;
    let spelled = "";
    held = 0;
    bits = 0;
    for (const byte of bytes) {
      held = (held << 8) | byte;
      bits += 8;
      while (bits >= 5) {
        bits -= 5;
        spelled += BASE32[(held >> bits) & 31];
      }
      held &= (1 << bits) - 1;
    }
    if (bits > 0) spelled += BASE32[(held << (5 - bits)) & 31];
    return [`${scheme}${spelled}`, ...named].join("#");
  }

  /** The function log's completions from `since` on. */
  static lines(log: string, since: number): Json[] {
    return HandlesCheck.parse(existsSync(log) ? readFileSync(log, "utf8") : "", since);
  }

  static parse(this: void, written: string, since: number): Json[] {
    return written.split("\n").flatMap((line) => {
      try {
        const event = record(JSON.parse(line));
        return event?.kind === "Completion" && Number(event.timestamp) >= since ? [event] : [];
      } catch {
        return [];
      }
    });
  }

  /**
   * Resolves with the log's completions from `since` once they satisfy `reached`, reading only
   * what each change of the file appended.
   */
  static until(log: string, since: number, reached: (events: Json[]) => boolean) {
    return new Promise<Json[]>((resolve) => {
      const events: Json[] = [];
      let read = 0;
      let partial = "";
      const check = () => {
        const size = statSync(log).size;
        const fresh = Buffer.alloc(size - read);
        const file = openSync(log, "r");
        readSync(file, fresh, 0, fresh.length, read);
        closeSync(file);
        read = size;
        const appended = partial + fresh.toString("utf8");
        const end = appended.lastIndexOf("\n") + 1;
        partial = appended.slice(end);
        events.push(...HandlesCheck.parse(appended.slice(0, end), since));
        if (!reached(events)) return false;
        watcher.close();
        resolve(events);
        return true;
      };
      // The file is watched before it is read: a line written between a read and a later watch
      // wakes nothing. A directory's watch reports no append on macOS.
      const watcher = watch(log, () => void check());
      check();
    });
  }

  /** A fence in the function log: the time from which a phase's completions count. */
  static async fence(log: string, hosted: ConvexHttpClient): Promise<number> {
    const since = Date.now() / 1000;
    const marks = HandlesCheck.lines(log, since).filter(
      (event) => event.identifier === "sequencer:mark",
    ).length;
    await hosted.mutation(mark, {});
    await HandlesCheck.until(
      log,
      since,
      (events) => events.filter((event) => event.identifier === "sequencer:mark").length > marks,
    );
    return since;
  }

  /**
   * The component's driver calls the log holds from `since` to a fence written now, by function:
   * how many succeeded and failed, and the documents and bytes each read in all.
   */
  static async counted(log: string, since: number, hosted: ConvexHttpClient) {
    const to = await HandlesCheck.fence(log, hosted);
    const counted: Record<string, { ok: number; failed: number; read: number; bytes: number }> = {};
    for (const event of HandlesCheck.lines(log, since)) {
      const name = String(event.identifier);
      if (event.componentPath !== "embedded" || !COUNTED.includes(name)) continue;
      if (Number(event.timestamp) >= to) continue;
      const usage = record(event.usageStats) ?? {};
      const row = (counted[name] ??= { ok: 0, failed: 0, read: 0, bytes: 0 });
      if (event.error === undefined || event.error === null || event.error === "") row.ok += 1;
      else row.failed += 1;
      row.read += Number(usage.databaseReadDocuments ?? 0);
      row.bytes += Number(usage.databaseReadBytes ?? 0);
    }
    return counted;
  }
}
