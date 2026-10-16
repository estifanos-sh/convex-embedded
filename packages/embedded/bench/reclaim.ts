import { copyFile, mkdir, readdir, rm, writeFile } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { WsDialer } from "../src/node/socket";
import type { Dialer } from "../src/storage/socket";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const seed = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const text = makeFunctionReference<"query">("notes:text");
const archive = makeFunctionReference<"query">("notes:archive");
const ids = makeFunctionReference<"query">("notes:ids");

/** Keystrokes typed before the copy, by the copy's twin, and by the restored copy offline. */
const BEFORE = 3;
const TWIN = 5;
const RESTORED = 8;
/** The first marker; every keystroke types one of its own. */
const MARKS = 0x4e00;

/** What the device's socket carried while it was watched. */
interface Wire {
  /**
   * The replica and root of each push batch it sent, in order, and whether it carried records and
   * pins.
   */
  batches: { replicaId: string; replicaRoot: string; records: number; pins: number }[];
  /** The replicas whose removal it asked for. */
  removed: string[];
  /** How the deployment answered the records of its batches, by outcome. */
  outcomes: Map<string, number>;
}

/**
 * The `reclaim` product check: AGENTS.md "Retention and recovery" on the notes' plain text, against
 * the private backend `tool bench --venue backend` deployed the bench's application to. One device
 * (on the addon, in this process):
 *
 * 1. types `BEFORE` keystrokes and inserts a note online, which binds the prefix of the ids it
 *    mints to its replica's root, and settles; its store is copied while it is closed;
 * 2. types `TWIN` more online, which land, and closes: the copy's twin, gone once restored;
 * 3. has the copy restored over its store, and types `RESTORED` keystrokes and inserts a second
 *    note offline under the replica and counters the twin already spent;
 * 4. reconnects.
 *
 * The deployment answers the restored records at the twin's counters `reclaimed` (or `acked`, once
 * the twin's receipts retired), and the device takes a fresh replica (its batches carry another
 * id, with records and pins) and asks the deployment to remove the one it left. It passes when the
 * deployment's text holds every keystroke before the copy and every one of the twin once, every
 * restored keystroke is in it once or else in a rejected revision the device archived (the
 * after-image it showed for that keystroke), every archived revision is one of those after-images,
 * no keystroke is in it twice (nothing pushed twice), and the device shows what the deployment
 * holds. The archives are counted exactly: the `TWIN` records at the twin's counters are answered
 * `reclaimed` or `acked`, and the restored keystrokes past them, moved to the fresh replica on a
 * view that holds the reclaimed ones, settle Head; each of those after-images is archived, and
 * nothing else is. The second note's record is past the twin's counters, so the device moves it to its fresh
 * replica, and it lands under the prefix the first note bound: every batch names one root, and the
 * deployment holds both notes. Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by
 * `EMBEDDED_BENCH_GUARD_MS`. It writes `PREFIX.backend.SCALE.reclaim.json` and exits 1 when red.
 */
export class ReclaimCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "reclaim");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const wait = async (what: string, done: () => Promise<boolean>): Promise<boolean> => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        if (await done()) return true;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      failures.push(`${what} within ${settleMs} ms`);
      return false;
    };
    const run = crypto.randomUUID().slice(0, 8);
    stage = "seed";
    const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
    if (id === undefined) throw new Error("reclaim: the seed made no note");
    const deployed = async () =>
      ((await hosted.query(text, { id, plain: true })) as string | null) ?? "";
    const notes = async () =>
      (
        (await hosted.query(ids, { run, paginationOpts: { numItems: 8, cursor: null } })) as {
          page: string[];
        }
      ).page.length;

    const wire: Wire = { batches: [], removed: [], outcomes: new Map() };
    const ws = new WsDialer();
    const dialer: Dialer = {
      dial: (to, headers, events) => {
        const line = ws.dial(to, headers, {
          open: () => events.open(),
          gone: (reason) => events.gone(reason),
          message: (message) => {
            ReclaimCheck.received(wire, message);
            return events.message(message);
          },
        });
        return {
          send: (message) => {
            ReclaimCheck.sent(wire, message);
            line.send(message);
          },
          close: (code, reason) => line.close(code, reason),
        };
      },
    };
    const path = join(stores, `reclaim-${run}`, "store.db");
    const copy = join(stores, `reclaim-${run}-copy`);
    const device = new Replica(path, url, dialer);
    let marker = 0;
    const next = () => String.fromCodePoint(MARKS + marker++);
    /** The device holds the note while a watch reads its text, until its client closes. */
    const holds = () =>
      new Promise<void>((resolve) => {
        device.watch<string | null>(text, { id, plain: true }, (answer) => {
          if (answer !== null) resolve();
        });
      });
    const settles = () =>
      Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);

    stage = "before";
    await device.open(true);
    await holds();
    const before: string[] = [];
    for (let at = 0; at < BEFORE; at += 1) {
      before.push(next());
      await device.mutation(type, { id, text: before.at(-1)!, plain: true });
    }
    await device.mutation(seed, { run, count: 1 });
    let idle = await settles();
    await wait("the keystrokes and the note before the copy to land", async () => {
      const shown = await deployed();
      return before.every((ch) => shown.includes(ch)) && (await notes()) === 2;
    });
    await device.close();
    await ReclaimCheck.files(path, copy, false);

    stage = "twin";
    await device.open(true);
    await holds();
    const twin = Array.from({ length: TWIN }, next);
    await Promise.all(twin.map((ch) => device.mutation(type, { id, text: ch, plain: true })));
    await wait("the twin's keystrokes to land", async () => {
      const shown = await deployed();
      return twin.every((ch) => shown.includes(ch));
    });
    await device.close();

    stage = "restore";
    await ReclaimCheck.files(copy, path, true);
    await device.open(false);
    const restored: string[] = [];
    /** What the device showed after each restored keystroke: each one's after-image. */
    const images: string[] = [];
    for (let at = 0; at < RESTORED; at += 1) {
      restored.push(next());
      await device.mutation(type, { id, text: restored.at(-1)!, plain: true });
      images.push(((await device.query(text, { id, plain: true })) as string | null) ?? "");
    }
    await device.mutation(seed, { run, count: 1 });
    await device.close();

    stage = "reconnect";
    const batches = wire.batches.length;
    wire.outcomes.clear();
    await device.open(true);
    await holds();
    idle &&= await settles();
    const matches = await wait("the device to show what the deployment holds", async () => {
      const shown = (await device.query(text, { id, plain: true })) as string | null;
      return shown === (await deployed());
    });
    const inserted = await wait(
      "the note inserted offline under the old prefix to land",
      async () => (await notes()) === 3,
    );
    const final = await deployed();
    const archives = (await device.query(archive, { id, plain: true })) as string[];
    await device.destroy();
    await rm(copy, { recursive: true, force: true });

    const after = wire.batches.slice(batches);
    const left = after[0]?.replicaId;
    const taken = after.find((batch) => batch.replicaId !== left);
    const reclaimed = wire.outcomes.get("reclaimed") ?? 0;
    const acked = wire.outcomes.get("acked") ?? 0;
    if (reclaimed === 0) failures.push(`no record was answered reclaimed (acked: ${acked})`);
    if (taken === undefined) failures.push("the device pushed under no other replica");
    else {
      if (taken.records === 0) failures.push("the fresh replica pushed no record");
      if (!after.some((batch) => batch.replicaId === taken.replicaId && batch.pins > 0))
        failures.push("the fresh replica pinned nothing");
    }
    const roots = new Set(wire.batches.map((batch) => batch.replicaRoot));
    if (roots.size !== 1) failures.push(`the device's batches named ${roots.size} replica roots`);
    if (left !== undefined && !wire.removed.includes(left))
      failures.push("the device never asked the deployment to remove the replica it left");
    const count = (ch: string) => Array.from(final).filter((held) => held === ch).length;
    for (const ch of [...before, ...twin, ...restored])
      if (count(ch) > 1) failures.push(`keystroke ${ch} landed ${count(ch)} times`);
    for (const ch of [...before, ...twin])
      if (count(ch) === 0) failures.push(`keystroke ${ch}, pushed before the restore, is lost`);
    let landed = 0;
    for (const [at, ch] of restored.entries()) {
      if (count(ch) === 1) landed += 1;
      else if (!archives.includes(images[at]!))
        failures.push(`restored keystroke ${ch} is neither in the note nor archived`);
    }
    if (landed === 0) failures.push("no restored keystroke past the twin's counters landed");
    for (const image of archives)
      if (!images.includes(image)) failures.push(`an archive the device never showed: ${image}`);
    // The twin spent `TWIN` counters, so exactly that many restored records are reclaimed. Each
    // restored keystroke past them moves to the fresh replica standing on a view that holds the
    // reclaimed ones, which its base no longer reads as: it settles Head, and is archived too.
    const heads = wire.outcomes.get("head") ?? 0;
    if (reclaimed + acked !== TWIN)
      failures.push(
        `${reclaimed + acked} records answered reclaimed or acked, not the twin's ${TWIN}`,
      );
    if (heads !== RESTORED - TWIN)
      failures.push(
        `${heads} moved records settled Head, not the ${RESTORED - TWIN} past the twin`,
      );
    const struck = (from: number, to: number) =>
      images.slice(from, to).filter((image) => archives.includes(image)).length;
    const rejected = struck(0, TWIN);
    const headed = struck(TWIN, RESTORED);
    if (archives.length !== rejected + headed || rejected !== TWIN || headed !== RESTORED - TWIN)
      failures.push(
        `${archives.length} archives: ${rejected} of the ${TWIN} reclaimed and ${headed} of the ${RESTORED - TWIN} Head'ed records`,
      );
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "reclaim",
      phase: "once",
      ops: BEFORE + TWIN + RESTORED,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: failures.filter((failure) => failure.includes("lost") || failure.includes("neither"))
          .length,
        intended: { heads: RESTORED - TWIN, rejected: TWIN },
        happened: { heads: headed, rejected },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle, valuesMatch: matches }],
      },
      reclaim: {
        reclaimed,
        acked,
        landed,
        archived: archives.length,
        replicas: [...new Set(after.map((batch) => batch.replicaId))].length,
        inserted,
        final: Array.from(final).length,
        outcomes: Object.fromEntries(wire.outcomes),
      },
    };
    if (out !== undefined) {
      const written = `${out}.backend.${scale}.reclaim.json`;
      await mkdir(dirname(written), { recursive: true });
      await writeFile(written, JSON.stringify(report, null, 2));
    }
    console.info(`check reclaim: ${JSON.stringify({ ...report.check, ...report.reclaim })}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Copies the store's files at `from` (its file and every file beside it its engine keeps). */
  static async files(from: string, to: string, over: boolean): Promise<void> {
    const source = from.endsWith("store.db") ? from : join(from, "store.db");
    const target = to.endsWith("store.db") ? to : join(to, "store.db");
    await mkdir(dirname(target), { recursive: true });
    const name = basename(target);
    if (over)
      for (const entry of await readdir(dirname(target)))
        if (entry.startsWith(name)) await rm(join(dirname(target), entry), { force: true });
    for (const entry of await readdir(dirname(source)))
      if (entry.startsWith(basename(source)))
        await copyFile(join(dirname(source), entry), join(dirname(target), entry));
  }

  /** A frame the device sent: a push batch's replica, records and pins, or a replica's removal. */
  static sent(wire: Wire, message: string): void {
    const parsed = ReclaimCheck.parse(message);
    if (parsed?.type !== "Mutation") return;
    const args = parsed.args;
    const request = (Array.isArray(args) ? args[0] : undefined) as
      | {
          request?: {
            kind?: string;
            replicaId?: string;
            replicaRoot?: string;
            records?: unknown[];
            pins?: unknown[];
          };
        }
      | undefined;
    const sent = request?.request;
    if (sent?.replicaId === undefined) return;
    if (sent.kind === "batch")
      wire.batches.push({
        replicaId: sent.replicaId,
        replicaRoot: sent.replicaRoot ?? "",
        records: sent.records?.length ?? 0,
        pins: sent.pins?.length ?? 0,
      });
    else if (sent.kind === "remove") wire.removed.push(sent.replicaId);
  }

  /** A frame the deployment sent: the outcome of each record a batch's answer settles. */
  static received(wire: Wire, message: string): void {
    const parsed = ReclaimCheck.parse(message);
    if (parsed?.type !== "MutationResponse" || parsed.success !== true) return;
    const result = parsed.result as { answers?: { outcome?: string }[] } | null | undefined;
    for (const answer of result?.answers ?? [])
      if (typeof answer.outcome === "string")
        wire.outcomes.set(answer.outcome, (wire.outcomes.get(answer.outcome) ?? 0) + 1);
  }

  static parse(message: string): Record<string, unknown> | undefined {
    try {
      const parsed: unknown = JSON.parse(message);
      return typeof parsed === "object" && parsed !== null
        ? (parsed as Record<string, unknown>)
        : undefined;
    } catch {
      return undefined;
    }
  }
}
