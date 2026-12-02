import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference, type FunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { EmbeddedError } from "../src/lib/error";
import * as files from "./linear/local/files";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Absent, Forwarded } from "../../../docs/spec/fields/disclosure.yaml";
import type { Hosted, Settled, Unlanded } from "../../../docs/spec/fields/log.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const text = makeFunctionReference<"query">("notes:text");
const whole = makeFunctionReference<"query">("notes:whole");
const archive = makeFunctionReference<"query">("notes:archive");
const list = makeFunctionReference<"query">("notes:list");
const stored = makeFunctionReference<"query">("notes:whole");
const card = makeFunctionReference<"mutation">("cards:seed");
const cardOne = makeFunctionReference<"query">("cards:one");
const cardSet = makeFunctionReference<"mutation">("cards:note");

/** Characters each rewrite holds: past `copyRebase`'s span bytes, as the `pins` check's. */
const BULK = 4096;
/** Whole-text rewrites that move a field's oldest kept base past the seq they start from. */
const REWRITES = 3;

/**
 * The `unread` product check: a field at seq 0 that a hosted write
 * then starts, against the private backend `run.ts --race product` deployed the bench's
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
 * In each, the page returns none of the row, so the device holds it withheld: online, a mutation
 * reading the plain text goes to the deployment, which answers the text the hosted write started,
 * never an empty value ({@link Forwarded}). Reopened offline, a query of each note's plain text is refused
 * `EMBEDDED_PENDING`, never answered empty; reopened online, it loads and answers the
 * deployment's text.
 *
 * 6. `absent`: online, the device inserts a card whose optional note no write sets, and a
 *    device-only query reads the note absent before the card lands. The deployment inserts
 *    another, and the device's queries hold both: the deployment's query, the held one, the
 *    device-only one, each offline and again reopened, answers the note absent and never loads
 *    ({@link Absent}). A note written later, on the device to one card and on the deployment to
 *    the other, starts the field and reads back everywhere.
 *
 * 0. `owned`: offline, the device inserts a note and types into its plain text, which no page
 *    reads. Back online, its record merges and the device follows the field under the
 *    capability the push answered until the record resolves: it goes idle, and a note it inserts
 *    next reaches the deployment, which holds the typed text.
 * 5. `base0`: the device holds another note whole, whose plain text no write has started, goes
 *    offline and types into it on the row's value while hosted rewrites start it and move its
 *    floor on. The first rewrite is logged on the seed of the value the row held before it
 *    ({@link Hosted}), the one the device keyed its record on, so the record merges when the
 *    device returns ({@link Unlanded}): the deployment's text holds the keystroke and the device
 *    archives no rejected revision of it.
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
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const device = new Replica(join(stores, `unread-${run}`, "store.db"), url);
    /** The latest answer of each note a watch of this check waits on, which a stall names. */
    const latest = new Map<string, unknown>();
    const guard = setTimeout(() => {
      const said = (() => {
        try {
          return JSON.stringify(device.state());
        } catch (error) {
          return String(error);
        }
      })();
      void device.stall().then(
        (stall) =>
          verdict.fail(
            `the check stalled past its guard at ${stage}: latest ${JSON.stringify([...latest])}; ${said}; ${device.fault ?? "no fault"}; refused ${device.refused ?? "none"}; ${stall ?? "no stall report"}`,
          ),
        (error) => verdict.fail(`the check stalled past its guard at ${stage}: ${String(error)}`),
      );
    }, guardMs);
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
    const hold = async (read = text): Promise<GenericId<"notes">> => {
      const [id] = (await hosted.mutation(seed, { run, count: 1 })) as GenericId<"notes">[];
      if (id === undefined) throw new Error("unread: the seed made no note");
      await new Promise<void>((resolve) => {
        device.watch<unknown>(read, { id }, (answer) => {
          latest.set(id, answer);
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
          latest.set(id, answer);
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
    stage = "restored: closing";
    await device.close();
    stage = "restored: the hosted write";
    await write(restored);
    stage = "restored: reopening online";
    await device.open(true);
    stage = "restored: the reopened watch";
    await watch(restored);
    stage = "restored";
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
     * The first answer of `n`'s card through `run`, `undefined` when it loads past the settle,
     * each held to `note`: `null` where the field is absent.
     */
    const answers = async (
      what: string,
      run: (answer: (value: unknown) => void) => () => void,
      note: string | null,
    ) => {
      let stop = () => {};
      const answer = await Promise.race([
        new Promise<unknown>((resolve) => {
          stop = run(resolve);
        }),
        new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
      ]);
      if (answer === undefined) failures.push(`absent: ${what} loaded for ${settleMs} ms`);
      else if (typeof answer !== "object" || answer === null || !("note" in answer))
        failures.push(`absent: ${what} answered ${JSON.stringify(answer)}, not a card`);
      else if (answer.note !== note)
        failures.push(`absent: ${what} answered ${JSON.stringify(answer)}, not ${note}`);
      return stop;
    };
    const watching =
      (reference: FunctionReference<"query">, n: number) => (answer: (value: unknown) => void) =>
        device.watch<unknown>(reference, { n }, answer);
    const once = (read: () => Promise<unknown>) => (answer: (value: unknown) => void) => {
      void read().then(answer, (error: unknown) =>
        answer(`refused ${String(error).slice(0, 200)}`),
      );
      return () => {};
    };
    /** The card `n` as the deployment renders it, which follows a push's answer ({@link Settled}). */
    const deployment = (n: number, note: string | null = null) =>
      once(async () => {
        for (const deadline = performance.now() + settleMs; performance.now() < deadline;) {
          const held = (await hosted.query(cardOne, { n })) as { note: string | null } | null;
          if (held?.note === note) return held;
          await new Promise((resolve) => setTimeout(resolve, 200));
        }
        return await hosted.query(cardOne, { n });
      });
    const mine = 2 ** 40 + Number.parseInt(run, 16) * 2;
    const deployed = mine + 1;
    const cards = [mine, deployed];
    await device.mutation(card, { n: mine });
    await hosted.mutation(card, { n: deployed });
    (
      await answers(
        "a device-only query of its card before it lands",
        watching(files.cardNote, mine),
        null,
      )
    )();
    for (const n of cards) await answers(`a held query of card ${n}`, watching(cardOne, n), null);
    await idle("holding both cards");
    for (const n of cards) {
      (await answers(`the deployment's query of card ${n}`, deployment(n), null))();
      (await answers(`a device-only query of held card ${n}`, watching(files.cardNote, n), null))();
    }
    await device.close();
    await device.open(false);
    for (const n of cards)
      for (const reference of [cardOne, files.cardNote])
        (
          await answers(
            `offline, a query of card ${n}`,
            once(() => device.query(reference, { n })),
            null,
          )
        )();
    await device.close();
    await device.open(true);
    await idle("reopened holding both cards");
    for (const n of cards)
      (
        await answers(
          `reopened, a device-only query of card ${n}`,
          watching(files.cardNote, n),
          null,
        )
      )();
    /** `write`, its refusal a failure of the stage. */
    const writes = async (what: string, write: () => Promise<unknown>) => {
      try {
        await write();
      } catch (error) {
        failures.push(`absent: ${what} was refused: ${String(error).slice(0, 200)}`);
      }
    };
    await writes("the device's note", () => device.mutation(cardSet, { n: mine, note: "m" }));
    await writes("the deployment's note", () =>
      hosted.mutation(cardSet, { n: deployed, note: "d" }),
    );
    await idle("after both notes were written");
    for (const [n, note] of [
      [mine, "m"],
      [deployed, "d"],
    ] as const) {
      (
        await answers(`the deployment's query of card ${n} once written`, deployment(n, note), note)
      )();
      const seen = await Promise.race([
        device.until<{ note: string | null } | null>(
          cardOne,
          { n },
          (answer) => answer?.note === note,
        ),
        new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
      ]);
      if (seen === undefined)
        failures.push(`absent: card ${n} never read its written note on the device`);
    }

    stage = "base0";
    const based = await hold(whole);
    await new Promise<void>((resolve) => {
      device.watch<unknown>(stored, { id: based }, (answer) => {
        if (answer !== null) resolve();
      });
    });
    await idle("before it closed");
    await device.close();
    await device.open(false);
    await device.mutation(edit, { id: based, pos: 0, remove: 0, text: "z", plain: true });
    await device.close();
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

    stage = "offline";
    await device.close();
    await device.open(false);
    for (const id of [unsealed, sealed, local, restored])
      try {
        const read = await device.query(text, { id, plain: true });
        failures.push(`offline: a plain text no page discloses read ${JSON.stringify(read)}`);
      } catch (error) {
        if (!(error instanceof EmbeddedError && error.code === "EMBEDDED_PENDING"))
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
      workload: "unread",
      ops: 1,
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
