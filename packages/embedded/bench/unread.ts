import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference, type FunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Lineage } from "../src/component/sequenced/lineage";
import { EmbeddedError } from "../src/lib/error";
import { Footprint } from "./linear/footprint";
import * as files from "./linear/local/files";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Forwarded, Manifest, Started, Zero } from "../../../docs/spec/fields/disclosure.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const text = makeFunctionReference<"query">("notes:text");
const archive = makeFunctionReference<"query">("notes:archive");
const list = makeFunctionReference<"query">("notes:list");
const stats = makeFunctionReference<"query">("sequencer:stats");
const card = makeFunctionReference<"mutation">("cards:seed");
const cardOne = makeFunctionReference<"query">("cards:one");

/** Characters each rewrite holds: past `copyRebase`'s span bytes, as the `pins` check's. */
const BULK = 4096;
/** Whole-text rewrites that move a field's oldest kept base past the seq they start from. */
const REWRITES = 3;

/**
 * The `unread` product check: {@link Zero} and {@link Started} for a field at seq 0 that a hosted write
 * then starts, against the private backend `run.ts --venue backend` deployed the bench's
 * application to. One device (on the addon, in this process) holds hosted notes through a query
 * that reads only their rich text, so their plain text, which no write has started, is disclosed
 * at seq 0 and held empty.
 *
 * 1. `held`: the device holds a note no write of its own has touched, and a hosted write starts
 *    its plain text.
 * 2. `written`: the device holds a second note, runs a mutation reading it whole, and a hosted
 *    write starts its plain text.
 *
 * 3. `inserted`: the device inserts a note and holds it, and a hosted write starts its plain text.
 * 4. `restored`: the device holds a hosted note and closes; a hosted write starts its plain text
 *    while it is closed, and the device reopens online.
 *
 * In each, the page runs again without reading the text, so the device drops it and holds it only
 * as a manifest: online, a mutation reading the plain text goes to the deployment, which answers
 * the text the hosted write started, never the empty value the device held
 * ({@link Forwarded}). Reopened offline, a query of each note's plain text is refused
 * `EMBEDDED_FIELD_PENDING`, never answered empty; reopened online, it loads and answers the
 * deployment's text.
 *
 * 6. `absent`: online, the device inserts a card whose optional note no write sets, and a
 *    device-only query reads the note absent before the card lands. The deployment inserts
 *    another, and hosted queries hold both: each query, hosted or device-only, answers and never
 *    loads for an optional field no write set ({@link Manifest}).
 *
 * 0. `owned`: offline, the device inserts a note and types into its plain text, which no page
 *    reads. Back online, its record merges and the device follows the field under the
 *    capability the push answered until the record resolves: it goes idle, and a note it inserts
 *    next reaches the deployment, which holds the typed text.
 * 5. `base0`: the device holds another note, whose plain text it pins at seq 0, goes offline and
 *    types into the text on base 0 while hosted rewrites start it and move it on. The pin holds
 *    the field's floor at 0, so the record merges when the device returns: the deployment's text
 *    holds the keystroke and the device archives no rejected revision of it.
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`.
 * It writes `PREFIX.backend.SCALE.unread.json` and exits 1 when red.
 */
export class UnreadCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "unread");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const device = new Replica(join(stores, `unread-${run}`, "store.db"), url);
    stage = "owned";
    const owner = `${run}-owned`;
    const idle = async (what: string) => {
      const went = await Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);
      if (!went)
        failures.push(
          `${stage}: the device never went idle ${what} within ${settleMs} ms${device.fault === undefined ? "" : `: ${device.fault}`}`,
        );
      return went;
    };
    await device.open(false);
    const [inserted] = (await device.mutation(seed, {
      run: owner,
      count: 1,
    })) as GenericId<"notes">[];
    if (inserted === undefined) throw new Error("unread: the device's seed made no note");
    await device.mutation(edit, { id: inserted, pos: 0, remove: 0, text: "x", plain: true });
    await device.close();
    await device.open(true);
    if (await idle("after its record on an undisclosed field merged"))
      await device.mutation(seed, { run: owner, count: 1 });
    let owned: { page: { _id: GenericId<"notes"> }[] } = { page: [] };
    for (const deadline = performance.now() + settleMs; performance.now() < deadline;) {
      owned = (await hosted.query(list, {
        run: owner,
        paginationOpts: { numItems: 10, cursor: null },
      })) as { page: { _id: GenericId<"notes"> }[] };
      if (owned.page.length === 2) break;
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    if (owned.page.length !== 2)
      failures.push(
        `owned: the deployment holds ${owned.page.length} of the device's 2 notes after ${settleMs} ms`,
      );
    const typed = await Promise.all(
      owned.page.map(async ({ _id }) => await hosted.query(text, { id: _id, plain: true })),
    );
    if (!typed.includes("x"))
      failures.push("owned: the deployment's text lacks what the device typed offline");

    // Each page reads only the rich text and stays open, so the device keeps holding its note.
    const hold = async (): Promise<GenericId<"notes">> => {
      const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
      if (id === undefined) throw new Error("unread: the seed made no note");
      await new Promise<void>((resolve) => {
        device.watch<string | null>(text, { id }, (answer) => {
          if (answer !== null) resolve();
        });
      });
      return id;
    };
    const keystroke = (id: GenericId<"notes">) =>
      device.mutation(edit, { id, pos: 0, remove: 0, text: "a" });
    /** A hosted write starts the plain text of the note the deployment names `id`. */
    const write = (id: GenericId<"notes">) =>
      hosted.mutation(edit, { id, pos: 0, remove: 0, text: "P", plain: true });
    /**
     * The device stops running a mutation on the plain text of `id` it held empty: an edit that
     * inserts nothing answers the text its run read, the deployment's once the device lets it go.
     */
    const refuses = async (phase: string, id: GenericId<"notes">) => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        let read: unknown;
        try {
          read = await device.mutation(edit, { id, pos: 0, remove: 0, text: "", plain: true });
        } catch (error) {
          failures.push(
            `${phase}: a mutation reading a manifest-only field failed online: ${String(error).slice(0, 200)}`,
          );
          return;
        }
        if (typeof read === "object" && read !== null && "after" in read && read.after === "P")
          return;
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      failures.push(
        `${phase}: the device still ran a mutation on the plain text it held empty ${settleMs} ms after a hosted write started it`,
      );
    };

    const start = async (phase: string, id: GenericId<"notes">) => {
      await write(id);
      await refuses(phase, id);
    };
    /** Each page of `id` that reads only the rich text, opened again on a reopened client. */
    const watch = (id: GenericId<"notes">) =>
      new Promise<void>((resolve) => {
        device.watch<string | null>(text, { id }, (answer) => {
          if (answer !== null) resolve();
        });
      });

    stage = "held";
    const unsealed = await hold();
    await start(stage, unsealed);

    stage = "written";
    const sealed = await hold();
    try {
      await keystroke(sealed);
    } catch (error) {
      failures.push(
        `written: a mutation reading the note whole failed: ${String(error).slice(0, 200)}`,
      );
    }
    await start(stage, sealed);

    stage = "inserted";
    const insertedRun = `${run}-inserted`;
    const [local] = (await device.mutation(seed, {
      run: insertedRun,
      count: 1,
    })) as GenericId<"notes">[];
    if (local === undefined) throw new Error("unread: the device's seed made no note");
    await watch(local);
    let landed: { page: { _id: GenericId<"notes"> }[] } = { page: [] };
    for (const deadline = performance.now() + settleMs; performance.now() < deadline;) {
      landed = (await hosted.query(list, {
        run: insertedRun,
        paginationOpts: { numItems: 1, cursor: null },
      })) as { page: { _id: GenericId<"notes"> }[] };
      if (landed.page.length === 1) break;
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    const remote = landed.page[0]?._id;
    if (remote === undefined)
      failures.push("inserted: the device's note never reached the deployment");
    else {
      await write(remote);
      await refuses(stage, local);
    }

    stage = "restored";
    const restored = await hold();
    await idle("before it closed");
    await device.close();
    await write(restored);
    await device.open(true);
    await watch(restored);
    await refuses(stage, restored);
    const caught: { text: string | null; caught?: string }[] = [];
    device.watch<{ text: string | null; caught?: string }>(
      files.caughtText,
      { id: restored },
      (answer) => caught.push(answer),
    );
    await refuses(stage, restored);
    await idle("after a device-only query read the manifest-only field");
    if (caught.length > 0)
      failures.push(
        `restored: online a device-only query read the manifest-only field and answered ${JSON.stringify(caught[0])}, a stand-in`,
      );

    stage = "absent";
    /**
     * The first answer of `n`'s card through `reference`, `undefined` when it loads past the
     * settle; `strict` requires the note absent.
     */
    const answers = async (
      what: string,
      reference: FunctionReference<"query">,
      n: number,
      strict: boolean,
    ) => {
      let stop = () => {};
      const answer = await Promise.race([
        new Promise<{ note: string | null } | null>((resolve) => {
          stop = device.watch<{ note: string | null } | null>(reference, { n }, resolve);
        }),
        new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
      ]);
      if (answer === undefined)
        failures.push(`absent: ${what} of a card with no note loaded for ${settleMs} ms`);
      else if (strict && answer?.note !== null)
        failures.push(`absent: ${what} answered ${JSON.stringify(answer)}, not an absent note`);
      return stop;
    };
    const mine = 2 ** 40 + Number.parseInt(run, 16) * 2;
    const deployed = mine + 1;
    await device.mutation(card, { n: mine });
    await hosted.mutation(card, { n: deployed });
    (
      await answers("a device-only query of its card before it lands", files.cardNote, mine, true)
    )();
    // The deployment answers an unstarted optional note "", where the device holds it absent.
    const holds = [
      await answers("a hosted query", cardOne, mine, false),
      await answers("a hosted query", cardOne, deployed, false),
    ];
    await idle("holding both cards");
    for (const n of [mine, deployed])
      (await answers("a device-only query of a held card", files.cardNote, n, false))();
    for (const stop of holds) stop();

    stage = "base0";
    const based = await hold();
    await idle("before it closed");
    await device.close();
    await device.open(false);
    await device.mutation(edit, { id: based, pos: 0, remove: 0, text: "z", plain: true });
    await device.close();
    const field = Lineage.ref("notes", based, "plain");
    for (let at = 0; at < REWRITES; at += 1) {
      const before = Array.from(
        ((await hosted.query(text, { id: based, plain: true })) as string | null) ?? "",
      );
      await hosted.mutation(edit, {
        id: based,
        pos: 0,
        remove: before.length,
        text: String.fromCodePoint(0x61 + at).repeat(BULK),
        plain: true,
      });
    }
    const kept = (await hosted.query(stats, { field })) as { floor: number; pin: number | null };
    if (kept.pin !== 0 || kept.floor > 0)
      failures.push(
        `base0: the field's floor ${kept.floor} under its lowest pin ${kept.pin}, not held at 0`,
      );

    stage = "offline";
    await device.close();
    await device.open(false);
    for (const id of [unsealed, sealed, local, restored])
      try {
        const read = await device.query(text, { id, plain: true });
        failures.push(`offline: a plain text no page discloses read ${JSON.stringify(read)}`);
      } catch (error) {
        if (!(error instanceof EmbeddedError && error.code === "EMBEDDED_FIELD_PENDING"))
          failures.push(`offline: a read failed untyped: ${String(error).slice(0, 200)}`);
      }

    stage = "online";
    await device.close();
    await device.open(true);
    await idle("once it reopened");
    let merged: string | null = null;
    for (const deadline = performance.now() + settleMs; performance.now() < deadline;) {
      merged = (await hosted.query(text, { id: based, plain: true })) as string | null;
      if (merged?.includes("z") === true) break;
      await new Promise((resolve) => setTimeout(resolve, 200));
    }
    if (merged?.includes("z") !== true)
      failures.push(
        `base0: the deployment's text lacks the keystroke typed on base 0 within ${settleMs} ms: ${JSON.stringify(merged?.slice(0, 40))}`,
      );
    const archived = (await device.query(archive, { id: based, plain: true })) as string[];
    if (archived.length > 0)
      failures.push(`base0: the record on base 0 settled Head (${archived.length} archived)`);
    let shown: true | undefined = true;
    for (const id of [unsealed, sealed, local, restored])
      if (
        (await Promise.race([
          device.until<string | null>(text, { id, plain: true }, (answer) => answer === "P"),
          new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
        ])) === undefined
      ) {
        shown = undefined;
        failures.push(`online: the device did not show a hosted plain text within ${settleMs} ms`);
      }
    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "unread",
      phase: "once",
      ops: 1,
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
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: shown !== undefined, valuesMatch: failures.length === 0 }],
      },
    };
    for (const failure of failures) console.error(`unread: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.unread.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
