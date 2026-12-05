import { copyFile, mkdir, readdir, rm, writeFile } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Copies, Moved, Rotate, Taken } from "../../../docs/spec/sync/reclaim.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const type = makeFunctionReference<"mutation">("notes:type");
const text = makeFunctionReference<"query">("notes:text");
const whole = makeFunctionReference<"query">("notes:whole");
const archive = makeFunctionReference<"query">("notes:archive");
const ids = makeFunctionReference<"query">("notes:ids");

/** Keystrokes typed before the copy, by the copy's twin, and by the restored copy offline. */
const BEFORE = 3;
const TWIN = 5;
const RESTORED = 8;
/** The first marker; every keystroke types one of its own. */
const MARKS = 0x4e00;

interface Case {
  name: string;
  plain: boolean;
  awake: boolean;
}

const CASES: readonly Case[] = [
  { name: "plain awake", plain: true, awake: true },
  { name: "plain asleep", plain: true, awake: false },
  { name: "rich awake", plain: false, awake: true },
  { name: "rich asleep", plain: false, awake: false },
];

/** What the device's socket carried while it was watched. */
export interface Wire {
  /**
   * The replica and root of each push batch it sent, in order, and how many records it carried.
   */
  batches: { replicaId: string; replicaRoot: string; records: number }[];
  /** How the deployment answered the records of its batches, by outcome. */
  outcomes: Map<string, number>;
  /**
   * The held fields' writes the deployment answered replaced by its correction: the answer's
   * `held` as `encodeAnswer` sends it, pages of `{ verdict, correction? }`, one replaced with no
   * correction a retraction, which keeps no revision (`docs/spec/mutations/revisions.yaml`,
   * Archive).
   */
  replaced: number;
}

/**
 * The `reclaim` product check: {@link Rotate} on the notes' collaborative text, plain and rich,
 * against the private backend `run.ts --race product` deployed the bench's application to. Each
 * of {@link CASES} is one fresh note and one device (on the addon, in this process):
 *
 * 1. types `BEFORE` keystrokes and inserts a note online, which binds the prefix of the ids it
 *    mints to its replica's root, and settles; its store is copied while it is closed;
 * 2. types `TWIN` more online, which land, and closes: the copy's twin, gone once restored;
 * 3. has the copy restored over its store, and types `RESTORED` keystrokes and inserts a second
 *    note offline under the replica and counters the twin already spent;
 * 4. reconnects: awake, it reads at once, so its page's tails race the reclaim; asleep, it holds
 *    no page while it settles and reads after, so the tails bringing the twin's rows follow the
 *    rotation, and the moved rows' answers wait for them.
 *
 * The copy closed clean, so it holds no marker and its open takes no fresh writer ({@link Copies}):
 * the first restored record at a counter the twin's receipt holds under another seed is answered
 * `taken`, never refused, and every later one of its call out of order ({@link Taken}); the device
 * rotates, moving every restored record to a fresh replica (its batches carry another id, with
 * records), each minted again there and run once after the twin's. It passes when no record is
 * answered `reclaimed` or `acked`, at least one is answered `taken`, the deployment's text holds
 * every keystroke before the copy, every one of the twin and every restored one exactly once (nothing
 * pushed twice, nothing lost), and the device shows what the deployment holds. The moved records
 * settle as their merge decides ({@link Moved}): the second note's insert, which sends no row of
 * a collaborative field, is answered `none`. A rich text's moved record appends after the twin's
 * newer text, so whether it lands where the device's row placed it is racy: either all `RESTORED`
 * keystrokes merge and keep no revision, or all run again at the head and are archived, one
 * archive each and each the after-image the device showed (`docs/spec/fields/merge.yaml`, Reads
 * and Head; `docs/spec/fields/log.yaml`, Reads), and no keystroke is lost or lands twice. A plain text's
 * run at head appends after the twin's keystrokes where the moved rows render beside them, so the
 * deployment replaces each with its correction, and each is applied as Head, keeping the
 * after-image the device showed as a revision (`docs/spec/mutations/revisions.yaml`, Archive): the
 * archives are the replaced writes, each one an after-image the device showed, and no record is
 * rejected. The second note lands under the prefix the first
 * note bound: every batch names one root, and the deployment holds both notes. Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS`
 * and the run by `EMBEDDED_BENCH_GUARD_MS`. It writes `PREFIX.backend.SCALE.reclaim.json` and exits
 * 1 when red.
 */
export class ReclaimCheck {
  constructor(private readonly setting: Setting) {}

  private stage = "start";

  async run(): Promise<void> {
    const { scale, out, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "reclaim");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${this.stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const played = [];
    for (const how of CASES) played.push(await this.play(how, failures));
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      workload: "reclaim",
      ops: (BEFORE + TWIN + RESTORED) * CASES.length,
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
        intended: {
          heads: played.reduce((sum, one) => sum + one.replaced, 0),
          rejected: 0,
        },
        happened: {
          heads: played.reduce((sum, one) => sum + one.heads, 0),
          rejected: played.reduce((sum, one) => sum + one.rejected, 0),
        },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: played.map(({ idle, matches }, device) => ({
          device,
          idle,
          valuesMatch: matches,
        })),
      },
      reclaim: { cases: played.map((one) => one.reclaim) },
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

  private async play(how: Case, failures: string[]) {
    const { url, stores, settleMs } = this.setting;
    const hosted = new ConvexHttpClient(url);
    const failed = (failure: string) => failures.push(`${how.name}: ${failure}`);
    const wait = async (what: string, done: () => Promise<boolean>): Promise<boolean> => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        if (await done()) return true;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      failed(`${what} within ${settleMs} ms`);
      return false;
    };
    const { plain, awake } = how;
    const run = crypto.randomUUID().slice(0, 8);
    this.stage = `${how.name} seed`;
    const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
    if (id === undefined) throw new Error("reclaim: the seed made no note");
    const deployed = async () => ((await hosted.query(text, { id, plain })) as string | null) ?? "";
    const notes = async () =>
      (
        (await hosted.query(ids, { run, paginationOpts: { numItems: 8, cursor: null } })) as {
          page: string[];
        }
      ).page.length;

    const wire: Wire = { batches: [], outcomes: new Map(), replaced: 0 };
    const path = join(stores, `reclaim-${run}`, "store.db");
    const copy = join(stores, `reclaim-${run}-copy`);
    const device = new Replica(path, url, {
      taps: {
        sent: (message) => ReclaimCheck.sent(wire, message),
        received: (message) => ReclaimCheck.received(wire, message),
      },
    });
    let marker = 0;
    const next = () => String.fromCodePoint(MARKS + marker++);
    /** The device holds the note while a watch reads its text, until its client closes. */
    const holds = () =>
      new Promise<void>((resolve) => {
        device.watch(whole, { id }, () => undefined);
        device.watch<string | null>(text, { id, plain }, (answer) => {
          if (answer !== null) resolve();
        });
      });
    const settles = () =>
      Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);

    this.stage = `${how.name} before`;
    await device.open(true);
    await holds();
    const before: string[] = [];
    for (let at = 0; at < BEFORE; at += 1) {
      before.push(next());
      await device.mutation(type, { id, text: before.at(-1)!, plain });
    }
    await device.mutation(seed, { run, count: 1 });
    let idle = await settles();
    await wait("the keystrokes and the note before the copy to land", async () => {
      const shown = await deployed();
      return before.every((ch) => shown.includes(ch)) && (await notes()) === 2;
    });
    await device.close();
    await ReclaimCheck.files(path, copy, false);

    this.stage = `${how.name} twin`;
    await device.open(true);
    await holds();
    const twin = Array.from({ length: TWIN }, next);
    await Promise.all(twin.map((ch) => device.mutation(type, { id, text: ch, plain })));
    await wait("the twin's keystrokes to land", async () => {
      const shown = await deployed();
      return twin.every((ch) => shown.includes(ch));
    });
    await device.close();

    this.stage = `${how.name} restore`;
    await ReclaimCheck.files(copy, path, true);
    await device.open(false);
    const restored: string[] = [];
    /** What the device showed after each restored keystroke: each one's after-image. */
    const images: string[] = [];
    for (let at = 0; at < RESTORED; at += 1) {
      restored.push(next());
      await device.mutation(type, { id, text: restored.at(-1)!, plain });
      images.push(((await device.query(text, { id, plain })) as string | null) ?? "");
    }
    await device.mutation(seed, { run, count: 1 });
    await device.close();

    this.stage = `${how.name} reconnect`;
    const batches = wire.batches.length;
    wire.outcomes.clear();
    wire.replaced = 0;
    await device.open(true);
    if (!awake) idle &&= await settles();
    await holds();
    idle &&= await settles();
    const matches = await wait("the device to show what the deployment holds", async () => {
      const shown = (await device.query(text, { id, plain })) as string | null;
      return shown === (await deployed());
    });
    const inserted = await wait(
      "the note inserted offline under the old prefix to land",
      async () => (await notes()) === 3,
    );
    const final = await deployed();
    const archives = (await device.query(archive, { id, plain })) as string[];
    await device.destroy();
    await rm(copy, { recursive: true, force: true });

    const after = wire.batches.slice(batches);
    const left = after[0]?.replicaId;
    const taken = after.find((batch) => batch.replicaId !== left);
    const reclaimed = wire.outcomes.get("reclaimed") ?? 0;
    const acked = wire.outcomes.get("acked") ?? 0;
    const takenAnswers = wire.outcomes.get("taken") ?? 0;
    if (takenAnswers === 0) failed("no record was answered taken");
    if (reclaimed + acked !== 0)
      failed(
        `${reclaimed} records answered reclaimed and ${acked} acked, where a copy's are taken`,
      );
    if (taken === undefined) failed("the device pushed under no other replica");
    else {
      if (taken.records === 0) failed("the fresh replica pushed no record");
      if (!after.some((batch) => batch.replicaId === taken.replicaId && batch.records > 0))
        failed("the fresh replica pushed nothing");
    }
    const roots = new Set(wire.batches.map((batch) => batch.replicaRoot));
    if (roots.size !== 1) failed(`the device's batches named ${roots.size} replica roots`);
    const count = (ch: string) => Array.from(final).filter((held) => held === ch).length;
    for (const ch of [...before, ...twin, ...restored])
      if (count(ch) > 1) failed(`keystroke ${ch} landed ${count(ch)} times`);
    for (const ch of [...before, ...twin])
      if (count(ch) === 0) failed(`keystroke ${ch}, pushed before the restore, is lost`);
    let landed = 0;
    for (const ch of restored) {
      if (count(ch) === 1) landed += 1;
      else if (count(ch) === 0) failed(`restored keystroke ${ch} is lost`);
    }
    const merges = wire.outcomes.get("merge") ?? 0;
    const heads = wire.outcomes.get("head") ?? 0;
    const none = wire.outcomes.get("none") ?? 0;
    const shown = archives.filter((image) => images.includes(image)).length;
    if (how.plain) {
      if (merges !== RESTORED || none !== 1)
        failed(
          `${merges} moved keystrokes merged and ${none} records wrote no collaborative field, not the ${RESTORED} restored and the note's insert`,
        );
      if (archives.length !== wire.replaced || shown !== archives.length)
        failed(
          `${archives.length} archives (${shown} of them after-images the device showed) where ${wire.replaced} moved writes were replaced`,
        );
    } else {
      const merged = merges === RESTORED && heads === 0 && archives.length === 0;
      const archived =
        heads === RESTORED &&
        merges === 0 &&
        archives.length === RESTORED &&
        new Set(archives).size === RESTORED &&
        shown === RESTORED;
      if (none !== 1 || !(merged || archived))
        failed(
          `${merges} moved keystrokes merged, ${heads} ran at head, ${none} records wrote no collaborative field and ${archives.length} archives (${shown} of them after-images the device showed), not all ${RESTORED} merged with none archived or all ${RESTORED} at head with one shown archive each, and the note's insert`,
        );
    }
    return {
      idle,
      matches,
      heads: archives.length,
      rejected: wire.outcomes.get("rejected") ?? 0,
      replaced: wire.replaced,
      reclaim: {
        name: how.name,
        reclaimed,
        acked,
        taken: takenAnswers,
        landed,
        archived: archives.length,
        replicas: new Set(after.map((batch) => batch.replicaId)).size,
        inserted,
        final: Array.from(final).length,
        outcomes: Object.fromEntries(wire.outcomes),
        replaced: wire.replaced,
      },
    };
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

  /** A frame the device sent: a push batch's replica and records. */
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
          };
        }
      | undefined;
    const sent = request?.request;
    if (sent?.replicaId === undefined || sent.kind !== "batch") return;
    wire.batches.push({
      replicaId: sent.replicaId,
      replicaRoot: sent.replicaRoot ?? sent.replicaId,
      records: sent.records?.length ?? 0,
    });
  }

  /** A frame the deployment sent: the outcome of each record a batch's answer settles. */
  static received(wire: Wire, message: string): void {
    const parsed = ReclaimCheck.parse(message);
    if (parsed?.type !== "MutationResponse" || parsed.success !== true) return;
    const result = parsed.result as
      | {
          answers?: {
            outcome?: string;
            held?: { verdict?: string; correction?: unknown }[][];
          }[];
        }
      | null
      | undefined;
    for (const answer of result?.answers ?? []) {
      if (typeof answer.outcome === "string")
        wire.outcomes.set(answer.outcome, (wire.outcomes.get(answer.outcome) ?? 0) + 1);
      wire.replaced += (answer.held ?? [])
        .flat()
        .filter((held) => held.verdict === "replaced" && held.correction !== undefined).length;
    }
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
