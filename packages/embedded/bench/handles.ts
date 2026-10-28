import { closeSync, existsSync, openSync, readFileSync, readSync, statSync, watch } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { LIMITS } from "../src/lib/limits";
import { record } from "../src/lib/record";
import { type Json, text } from "./runner/json";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Handles as HandlesLaw } from "../../../docs/spec/fields/sequencer.md";
import type { Sequenced } from "../../../docs/spec/mutations/revisions.yaml";
import type { Moved, Unrecognised } from "../../../docs/spec/search/handles.md";

const seed = makeFunctionReference<"mutation">("titles:seed");
const ids = makeFunctionReference<"query">("titles:ids");
const edit = makeFunctionReference<"mutation">("titles:edit");
const archive = makeFunctionReference<"query">("titles:archive");
const stats = makeFunctionReference<"query">("sequencer:stats");
const handed = makeFunctionReference<"query">("sequencer:handles");
const begin = makeFunctionReference<"mutation">("sequencer:begin");
const mark = makeFunctionReference<"mutation">("sequencer:mark");

/**
 * The marks that fail a title's versions (`linear/convex/embedded.ts`): `POISON` by an untyped
 * throw, `TYPED_POISON` by a `ConvexError` whose data names `POISONED`.
 */
const POISON = "\u2620";
const TYPED_POISON = "\u2623";
/** Keystrokes the second device types offline into its title while the poisoned record fails. */
const TYPED = 100;
/**
 * Keystrokes the first device types offline at the start of its title after the poisoned one,
 * which pushes them in one call behind it: a full batch whose every halving holds the poisoned
 * record first.
 */
const BEHIND = LIMITS.sequencerBatch - 1;
/** Keystrokes typed behind the second poisoned record, so its term is still placing at the begin. */
const BACKLOG = 200;
const BASE32 = "0123456789abcdefghjkmnpqrstvwxyz";
const COUNTED = [
  "sequencer:begin",
  "sequencer:due",
  "sequencer:revive",
  "sequencer:wake",
  "sequencer:drive",
  "sequencer:sequence",
  "sequencer:reject",
  "sequencer:relay",
  "sequencer:stop",
  "sequencer:resume",
];

type Titled = { id: string; title: string };
type Archived = { title: string; code?: string; data: unknown };
type Handles = { version: string; retire: string };

/**
 * The `handles` check ({@link Moved}, {@link Unrecognised}; {@link HandlesLaw}):
 *
 * 1. `poison`: a device types `POISON` into a title, whose every version the bench's versions
 *    function then refuses (an application's own data failure), and `BEHIND` keystrokes after it
 *    at the title's start, all offline, then comes back. The poisoned record's field halves its
 *    batch down to that record alone, which fails and is refused: its device archives it as a
 *    `rejected` revision coded `EMBEDDED_REJECTED` with no data ({@link Sequenced}),
 *    the keystrokes behind it are placed, and no batch fails after the
 *    refusal. A second device types `TYPED` keystrokes offline into another title and comes back:
 *    every one of them is placed.
 * 2. `stale`: the device poisons the title again, by `TYPED_POISON`, with `BACKLOG` keystrokes
 *    behind, and as the
 *    term placing them first fails, a device call that queues nothing (`begin`) hands the
 *    component handles naming no function (this deployment's, their ids altered): the term it
 *    starts is refused and stops, and the older term, superseded, starts no batch past its next
 *    list and ends without a relay.
 * 3. `begin`: a `begin` with this deployment's handles alone, and no push, starts a term that
 *    refuses the second poisoned record, archived `EMBEDDED_REJECTED` with the `ConvexError`'s
 *    data, and places what was left behind it.
 *
 * Every call of the sequencer's driver is counted from the function log, each phase between two
 * fences (`sequencer:mark`); a batch is its term's by the drive that called it.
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
    const typedField = Lineage.ref("titles", typed.id, "title");
    const poisonPlace = { table: "titles", id: poisoned.id, field: "title" };
    const seq = async (field: string) =>
      (record(await hosted.query(stats, { field }))?.seq as number | undefined) ?? -1;
    const poison = async (device: Replica, at: number, behind: string, mark: string) => {
      await device.online(false);
      await device.mutation(edit, { id: poisoned.id, pos: at, remove: 0, text: mark });
      for (let n = 0; n < behind.length; n += 1)
        await device.mutation(edit, { id: poisoned.id, pos: 0, remove: 0, text: behind[n] ?? "" });
      await device.online(true);
    };

    phase = "poison";
    console.info("handles: phase poison");
    const fenceA = await HandlesCheck.fence(log, hosted);
    const first = new Replica(join(stores, `handles-first-${run}.db`), url);
    await first.open(true);
    await first.until<Titled[]>(ids, { run: poisonRun }, (rows) => rows.length === 1);
    // The watch holds the title on the device while it types offline.
    const holding = first.watch(ids, { run: poisonRun }, () => {});
    const second = new Replica(join(stores, `handles-second-${run}.db`), url);
    await second.open(true);
    await second.until<Titled[]>(ids, { run: `${run}:t` }, (rows) => rows.length === 1);
    const typedSeq = await seq(typedField);
    await second.online(false);
    for (let at = 0; at < TYPED; at += 1)
      await second.mutation(edit, { id: typed.id, pos: 5, remove: 0, text: "z" });
    const expected = `alpha${"z".repeat(TYPED)} beta`;
    const cleared = `${"y".repeat(BEHIND)}${title}`;
    await poison(first, title.length, "y".repeat(BEHIND), POISON);
    await second.online(true);
    await HandlesCheck.landed(live, poisonRun, (rows) => rows[0]?.title === cleared);
    await HandlesCheck.landed(live, `${run}:t`, (rows) => rows[0]?.title === expected);
    await first.idle();
    await second.idle();
    const placedTyped = (await seq(typedField)) - typedSeq;
    const archivedA = (await first.query(archive, { id: poisoned.id })) as Archived[];
    const [untyped] = archivedA;
    if (archivedA.length !== 1 || untyped === undefined || !untyped.title.includes(POISON))
      failures.push(`poison: the device archived ${JSON.stringify(archivedA)}`);
    else if (untyped.code !== "EMBEDDED_REJECTED" || untyped.data !== null)
      failures.push(`poison: the untyped throw archived ${untyped.code} ${text(untyped.data)}`);
    if (await first.ahead([poisonPlace]))
      failures.push("poison: the device still waits on a record");
    const eventsA = await HandlesCheck.window(log, fenceA, hosted);
    const poisonA = HandlesCheck.poison(eventsA);
    if (poisonA.rejected !== 1) failures.push(`poison: ${poisonA.rejected} refusals, not 1`);
    if (poisonA.after > 0)
      failures.push(`poison: ${poisonA.after} poisoned batches after the refusal`);
    const countedA = HandlesCheck.counted(eventsA);

    phase = "stale";
    console.info("handles: phase stale");
    const fenceB = await HandlesCheck.fence(log, hosted);
    const real = (await hosted.query(handed, {})) as Handles;
    const stale = {
      version: HandlesCheck.stale(real.version),
      retire: HandlesCheck.stale(real.retire),
    };
    await poison(first, cleared.length, "w".repeat(BACKLOG), TYPED_POISON);
    await HandlesCheck.until(log, fenceB, (events) =>
      events.some(
        (event) =>
          event.identifier === "sequencer:sequence" && text(event.error).includes("poisoned"),
      ),
    );
    await hosted.mutation(begin, { handles: stale });
    phase = "superseded";
    console.info("handles: phase superseded");
    await HandlesCheck.until(
      log,
      fenceB,
      (events) => HandlesCheck.superseded(events) !== undefined,
    );
    const eventsB = await HandlesCheck.window(log, fenceB, hosted);
    const terms = HandlesCheck.terms(eventsB);
    if (terms.late > 1)
      failures.push(`stale: the superseded term started ${terms.late} batches past the newer one`);
    if (terms.relays > 0) failures.push(`stale: ${terms.relays} relays`);
    const stillQueued = await first.ahead([poisonPlace]);
    const countedB = HandlesCheck.counted(eventsB);

    phase = "begin";
    console.info("handles: phase begin");
    const fenceC = await HandlesCheck.fence(log, hosted);
    await hosted.mutation(begin, { handles: real });
    const done = `${"w".repeat(BACKLOG)}${cleared}`;
    await HandlesCheck.landed(live, poisonRun, (rows) => rows[0]?.title === done);
    await first.idle();
    const archivedC = (await first.query(archive, { id: poisoned.id })) as Archived[];
    if (archivedC.length !== 2)
      failures.push(`begin: the device archived ${archivedC.length}, not 2`);
    const typedRefusal = archivedC.find((archived) => archived.title.includes(TYPED_POISON));
    if (
      typedRefusal?.code !== "EMBEDDED_REJECTED" ||
      record(typedRefusal.data)?.code !== "POISONED"
    )
      failures.push(`begin: the ConvexError archived ${JSON.stringify(typedRefusal)}`);
    if (await first.ahead([poisonPlace]))
      failures.push("begin: the device still waits on a record");
    const eventsC = await HandlesCheck.window(log, fenceC, hosted);
    const poisonC = HandlesCheck.poison(eventsC);
    const countedC = HandlesCheck.counted(eventsC);
    clearTimeout(guard);
    const finished = performance.now();

    holding();
    await first.close();
    await second.close();
    await live.close();
    if (placedTyped < TYPED) failures.push(`the second device's title moved ${placedTyped} seqs`);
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
          behind: BEHIND,
          archived: archivedA.length,
          code: untyped?.code,
          data: untyped?.data,
          ...poisonA,
          counted: countedA,
        },
        stale: { backlog: BACKLOG, ...terms, stillQueued, counted: countedB },
        begin: {
          archived: archivedC.length,
          code: typedRefusal?.code,
          data: typedRefusal?.data,
          ...poisonC,
          counted: countedC,
        },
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

  /**
   * The poisoned batches of `events` (each failure of the versions function), the refusals, how
   * many poisoned batches failed after the last refusal, and the batches that lost to contention
   * (Convex's optimistic concurrency failure, which rests a record rather than refusing it).
   */
  static poison(events: readonly Json[]) {
    const failed = events.filter(
      (event) =>
        event.identifier === "sequencer:sequence" && text(event.error).includes("poisoned"),
    );
    const rejects = events.filter(
      (event) => event.identifier === "sequencer:reject" && !HandlesCheck.failed(event),
    );
    const last = Math.max(...rejects.map((event) => Number(event.timestamp)));
    const contended = events.filter(
      (event) =>
        event.identifier === "sequencer:sequence" &&
        text(event.error).includes("changed while this mutation was being run"),
    );
    return {
      failed: failed.length,
      rejected: rejects.length,
      contended: contended.length,
      after: failed.filter((event) => Number(event.timestamp) > last).length,
    };
  }

  /**
   * The newer term's refused batch, and the drive of the term it superseded: one that called
   * batches of its own and ended with neither a stop nor a relay, its end void.
   */
  static superseded(events: readonly Json[]): { newer: Json; old: Json } | undefined {
    const newer = events.find(
      (event) =>
        event.identifier === "sequencer:sequence" &&
        text(event.error).includes("EMBEDDED_DEFINITION"),
    );
    if (newer === undefined) return undefined;
    const old = events.find((drive) => {
      if (drive.identifier !== "sequencer:drive" || drive.executionId === newer.parentExecutionId)
        return false;
      const called = events.filter((event) => event.parentExecutionId === drive.executionId);
      return (
        called.some((event) => event.identifier === "sequencer:sequence") &&
        !called.some(
          (event) =>
            event.identifier === "sequencer:stop" || event.identifier === "sequencer:relay",
        )
      );
    });
    return old === undefined ? undefined : { newer, old };
  }

  /**
   * The superseded term of `events`: the batches (sequence and reject) it called, how many of
   * them began after the newer term's refused batch began (`late`), and the relays of the phase.
   */
  static terms(events: readonly Json[]) {
    const began = (event: Json) => Number(event.timestamp) - Number(event.executionTime ?? 0);
    const found = HandlesCheck.superseded(events);
    const ours = events.filter(
      (event) =>
        (event.identifier === "sequencer:sequence" || event.identifier === "sequencer:reject") &&
        event.parentExecutionId === found?.old.executionId,
    );
    const from = found === undefined ? Infinity : began(found.newer);
    return {
      drives: events.filter((event) => event.identifier === "sequencer:drive").length,
      supersededBatches: ours.length,
      late: ours.filter((event) => began(event) > from).length,
      relays: events.filter((event) => event.identifier === "sequencer:relay").length,
    };
  }

  static failed(this: void, event: Json): boolean {
    return !(event.error === undefined || event.error === null || event.error === "");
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

  /** The log's completions from `since` to a fence written now. */
  static async window(log: string, since: number, hosted: ConvexHttpClient): Promise<Json[]> {
    const to = await HandlesCheck.fence(log, hosted);
    return HandlesCheck.lines(log, since).filter((event) => Number(event.timestamp) < to);
  }

  /**
   * The component's driver calls of `events`, by function: how many succeeded and failed, and the
   * documents and bytes each read in all.
   */
  static counted(events: readonly Json[]) {
    const counted: Record<string, { ok: number; failed: number; read: number; bytes: number }> = {};
    for (const event of events) {
      const name = String(event.identifier);
      if (event.componentPath !== "embedded" || !COUNTED.includes(name)) continue;
      const usage = record(event.usageStats) ?? {};
      const row = (counted[name] ??= { ok: 0, failed: 0, read: 0, bytes: 0 });
      if (HandlesCheck.failed(event)) row.failed += 1;
      else row.ok += 1;
      row.read += Number(usage.databaseReadDocuments ?? 0);
      row.bytes += Number(usage.databaseReadBytes ?? 0);
    }
    return counted;
  }
}
