import { mkdirSync, writeFileSync } from "node:fs";
import { copyFile, mkdir, readdir, rm } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Lineage } from "../src/component/sequenced/lineage";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Empty } from "../../../docs/spec/fields/base.yaml";
import type { Based } from "../../../docs/spec/mutations/admission.yaml";
import type { Lag } from "../../../docs/spec/fields/sequencer.yaml";
import type { Shown } from "../../../docs/spec/fields/disclosure.yaml";
import type { Forward } from "../../../docs/spec/sync/push.yaml";
import type { OwnWrites } from "../../../docs/spec/queries/watches.yaml";
import type { Closing } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("cards:seed");
const one = makeFunctionReference<"query">("cards:one");
const set = makeFunctionReference<"mutation">("cards:note");
const tag = makeFunctionReference<"mutation">("cards:tag");
const tagged = makeFunctionReference<"mutation">("cards:tagged");
const stats = makeFunctionReference<"query">("sequencer:stats");
const lateSeed = makeFunctionReference<"mutation">("lates:seed");
const lateHeld = makeFunctionReference<"query">("lates:held");
const lateOne = makeFunctionReference<"query">("lates:one");
const lateSet = makeFunctionReference<"mutation">("lates:set");
const localOne = makeFunctionReference<"query">("local/lates:one");

/** The mark whose versions the deployment refuses in a late note (`linear/convex/embedded.ts`). */
const POISON = "\u2620";

/** Writes device A makes past the first while it waits for the floor to pass seq 0. */
const ROUNDS = 6;

/**
 * How the field B first writes offline stood on the deployment when B wrote it, and who inserted
 * its row: B (`absent`), a hosted client (`collected`) or A (`pulled`), so B names the field from
 * its own minted lineage, the hosted id and the lineage its pull carried.
 */
type Case = "absent" | "collected" | "pulled";

/**
 * The `basezero` product check: {@link Empty} and {@link Based}. Two Node devices hold a card whose
 * optional note no write has set. B goes offline; A sets the note, its first version the write's
 * own (`absent`, `pulled`), or first sets it empty, so a version 0 is held, and writes on until
 * the floor passes 0 (`collected`). B, offline, then sets the note, a write at base 0 under no
 * capability, and comes back: the write is admitted and merges, so once A shows it placed
 * ({@link Lag}) the deployment's note holds both writers' text, B archives no revision, and both
 * devices converge on the deployment's note. From its write on, B shows its own write until it
 * shows the deployment's note, never loading or a note without it ({@link OwnWrites}). Last, B
 * writes a note its run reads a plain tag into, which a hosted client set meanwhile, so its write
 * at base 0 is Head'ed with no follow: B archives exactly one revision and shows the deployment's
 * note. A late note B writes offline is Head'ed and its placement swept while B is closed, B
 * closing once with its watch of the note's row released and once holding it ({@link Closing}):
 * reopened, B archives the write. Then ({@link Shown}), B holds a late note's row by a page that reads no note, writes the
 * note offline while only a device-only query reads it, and comes back: that query shows B's write
 * from then on, never loading, through its placement and let-go, and reopened, then its forwarded
 * write's ({@link Forward}); a copy of B restored after a twin spent its counters shows it until its
 * replica rotates, then the manifest; B's later write lands, and the query shows the deployment's
 * note once a page discloses it.
 *
 * Each wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard. It writes
 * `PREFIX.backend.SCALE.basezero.json` and exits 1 when red.
 */
export class BasezeroCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(`basezero: stalled past its guard at ${stage}: ${JSON.stringify(failures)}`);
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const live = new ConvexClient(url);
    const a = new Replica(join(stores, `basezero-${run}`, "a.db"), url);
    const outcomes = new Map<string, number>();
    const bPath = join(stores, `basezero-${run}`, "b.db");
    const forwards = { sent: [] as number[], answered: [] as number[] };
    const b = new Replica(bPath, url, {
      taps: {
        sent: (message) => BasezeroCheck.forward(forwards.sent, message),
        received: (message) => {
          BasezeroCheck.received(outcomes, message);
          BasezeroCheck.forwarded(forwards.answered, message);
        },
      },
    });
    await Promise.all([a.open(true), b.open(true)]);
    const bounded = async <T>(what: string, waited: Promise<T>): Promise<T | undefined> => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<undefined>((resolve) => {
        timer = setTimeout(() => resolve(undefined), settleMs);
      });
      const landed = await Promise.race([waited, late]);
      clearTimeout(timer);
      if (landed === undefined) failures.push(`${stage}: ${what} within ${settleMs} ms`);
      return landed;
    };
    const idle = (device: Replica, what: string) =>
      bounded(
        what,
        device.idle().then(() => true),
      );
    const write = async (name: string, device: Replica, args: { n: number; note: string }) => {
      try {
        await device.mutation(set, args);
      } catch (error) {
        failures.push(
          `${stage}: ${name}'s write of ${JSON.stringify(args.note)} threw ${String(error)}`,
        );
      }
    };
    const note = (answer: unknown) =>
      typeof answer === "object" && answer !== null && "note" in answer ? answer.note : undefined;
    await idle(a, "A online");
    await idle(b, "B online");

    const counts: Record<Case, unknown> = {
      absent: undefined,
      collected: undefined,
      pulled: undefined,
    };
    const first = 2 ** 41 + Number.parseInt(run, 16) * 3;
    for (const [index, held] of (["absent", "collected", "pulled"] as const).entries()) {
      stage = held;
      const n = first + index;
      const seeding = held === "absent" ? b : held === "pulled" ? a : undefined;
      const lineage = String(await (seeding ?? hosted).mutation(seed, { n }));
      if (seeding !== undefined) await idle(seeding, "the card to land");
      const field = Lineage.ref("cards", lineage, "note");
      const holds = [a, b].map((device) => device.watch<unknown>(one, { n }, () => undefined));
      for (const device of [a, b])
        await bounded(
          "the card's absent note",
          device.until<unknown>(one, { n }, (answer) => note(answer) === null),
        );
      b.network.cut();
      await bounded(
        "B offline",
        b.replication(({ status }) => status !== "online").then(() => true),
      );
      let written = "hello";
      if (held === "collected") {
        await write("A", a, { n, note: "" });
        await idle(a, "A's empty note to land");
      }
      const placed = async (what: string) => {
        let stop: (() => void) | undefined;
        await bounded(
          what,
          new Promise<true>((resolve) => {
            stop = live.onUpdate(one, { n }, (answer) => {
              if (note(answer) === written) resolve(true);
            });
          }),
        );
        stop?.();
      };
      await write("A", a, { n, note: written });
      await placed("A's note placed");
      let floor = 0;
      for (let round = 0; held === "collected" && floor === 0 && round < ROUNDS; round += 1) {
        written = `${written}!`;
        await write("A", a, { n, note: written });
        await placed("A's next note placed");
        floor = ((await hosted.query(stats, { field })) as { floor: number } | null)?.floor ?? 0;
      }
      if (held === "collected" && floor === 0)
        failures.push(`collected: the floor stood at 0 after ${ROUNDS} more writes`);
      const retained = b.retained.length;
      const kept = a.retained.length;
      const settled = b.settled.length;
      const shown: unknown[] = [];
      const stop = b.watch<unknown>(
        one,
        { n },
        (answer) => {
          if (shown.at(-1) !== note(answer)) shown.push(note(answer));
        },
        undefined,
        () => {
          if (shown.at(-1) !== "(loading)") shown.push("(loading)");
        },
      );
      await write("B", b, { n, note: "world" });
      b.network.raise();
      await idle(b, "B's offline note to settle");
      await bounded(
        "A to show B's note placed",
        a.until<unknown>(one, { n }, (answer) => String(note(answer)).includes("world")),
      );
      const deployed = note(await hosted.query(one, { n }));
      const merged =
        typeof deployed === "string" &&
        deployed.length === written.length + "world".length &&
        deployed.includes("world") &&
        deployed.replace("world", "") === written;
      if (!merged)
        failures.push(
          `${held}: the deployment's note is ${JSON.stringify(deployed)}, not ${JSON.stringify(written)} merged with "world"`,
        );
      for (const [name, device] of [
        ["A", a],
        ["B", b],
      ] as const)
        if (
          (await bounded(
            `${name} to show the deployment's note`,
            device.until<unknown>(one, { n }, (answer) => note(answer) === deployed),
          )) === undefined
        )
          failures.push(`${held}: ${name} never showed ${JSON.stringify(deployed)}`);
      stop();
      const after = shown.slice(shown.indexOf("world"));
      if (after.length !== 2 || after[0] !== "world" || after[1] !== deployed)
        failures.push(
          `${held}: B showed ${JSON.stringify(after)} from its write on, not "world" then ${JSON.stringify(deployed)}`,
        );
      const archived = b.retained.slice(retained);
      if (archived.length > 0)
        failures.push(
          `${held}: B archived ${archived.length} revisions (${JSON.stringify(archived)}), its write Head'ed or was refused`,
        );
      for (const release of holds) release();
      const outcomes = b.settled.slice(settled).map((event) => event.outcome);
      counts[held] = {
        deployed,
        archivedA: a.retained.slice(kept),
        floor,
        archived: archived.length,
        outcomes,
        shown,
        stats: await hosted.query(stats, { field }),
      };
    }
    stage = "headed";
    const n = 2 ** 42 + Number.parseInt(run, 16);
    await hosted.mutation(seed, { n });
    const holds = [a, b].map((device) => device.watch<unknown>(one, { n }, () => undefined));
    for (const device of [a, b])
      await bounded(
        "the card's absent note",
        device.until<unknown>(one, { n }, (answer) => note(answer) === null),
      );
    b.network.cut();
    await bounded(
      "B offline",
      b.replication(({ status }) => status !== "online").then(() => true),
    );
    await write("A", a, { n, note: "hello" });
    await bounded(
      "A's note placed",
      new Promise<true>((resolve) => {
        const stop = live.onUpdate(one, { n }, (answer) => {
          if (note(answer) === "hello") {
            stop();
            resolve(true);
          }
        });
      }),
    );
    await hosted.mutation(tag, { n, tag: "!" });
    const retained = b.retained.length;
    const shown: unknown[] = [];
    const stop = b.watch<unknown>(
      one,
      { n },
      (answer) => {
        if (shown.at(-1) !== note(answer)) shown.push(note(answer));
      },
      undefined,
      () => {
        if (shown.at(-1) !== "(loading)") shown.push("(loading)");
      },
    );
    try {
      await b.mutation(tagged, { n, note: "world" });
    } catch (error) {
      failures.push(`headed: B's tagged write threw ${String(error)}`);
    }
    b.network.raise();
    await idle(b, "B's Head'ed note to settle");
    const deployed = note(await hosted.query(one, { n }));
    if (deployed !== "helloworld!")
      failures.push(
        `headed: the deployment's note is ${JSON.stringify(deployed)}, not "helloworld!"`,
      );
    for (const [name, device] of [
      ["A", a],
      ["B", b],
    ] as const)
      if (
        (await bounded(
          `${name} to show the deployment's note`,
          device.until<unknown>(one, { n }, (answer) => note(answer) === deployed),
        )) === undefined
      )
        failures.push(`headed: ${name} never showed ${JSON.stringify(deployed)}`);
    stop();
    const archived = b.retained.slice(retained);
    if (archived.length !== 1)
      failures.push(
        `headed: B archived ${archived.length} revisions, not the one its Head'ed write keeps`,
      );
    const after = shown.slice(shown.indexOf("world"));
    if (after.some((shown) => typeof shown !== "string" || !shown.includes("world")))
      failures.push(`headed: B showed ${JSON.stringify(after)} from its write on`);
    for (const release of holds) release();
    const headed = { deployed, archived: archived.length, shown };

    const offline = (device: Replica) =>
      bounded(
        "B offline",
        device.replication(({ status }) => status !== "online").then(() => true),
      );
    const lateCases: Record<string, unknown> = {};
    for (const holding of [false, true]) {
      stage = holding ? "late-held" : "late";
      const nLate = n + (holding ? 3 : 1);
      const lateId = String(await hosted.mutation(lateSeed, { n: nLate }));
      const lateField = Lineage.ref("lates", lateId, "note");
      const holdLate = b.watch<unknown>(lateHeld, { n: nLate }, () => undefined);
      await bounded(
        "B to hold the late note",
        b.until<unknown>(lateHeld, { n: nLate }, (answer) => answer !== null),
      );
      const lateWrite = async (name: string, device: Replica, value: string) => {
        try {
          await device.mutation(lateSet, { n: nLate, note: value });
        } catch (error) {
          failures.push(
            `${stage}: ${name}'s write of ${JSON.stringify(value)} threw ${String(error)}`,
          );
        }
      };
      const latePlaced = (value: string) =>
        bounded(
          `the late note ${JSON.stringify(value)} placed`,
          new Promise<true>((resolve) => {
            const stop = live.onUpdate(lateOne, { n: nLate }, (answer) => {
              if (note(answer) === value) {
                stop();
                resolve(true);
              }
            });
          }),
        );
      b.network.cut();
      await offline(b);
      await lateWrite("A", a, "hello");
      await latePlaced("hello");
      const at =
        ((await hosted.query(stats, { field: lateField })) as { seq: number } | null)?.seq ?? 0;
      await lateWrite("B", b, `world${POISON}`);
      const beforeLate = b.retained.length;
      const answered = b.holding(b.settled, b.settled.length + 1);
      b.network.raise();
      await bounded(
        "B's push answered",
        answered.then(() => true),
      );
      if (!holding) holdLate();
      await b.close();
      const unarchived = b.retained.length === beforeLate;
      let swept = false;
      let lateWritten = "hello";
      for (let round = 0; !swept && round < 2 * ROUNDS; round += 1) {
        lateWritten = `${lateWritten}!`;
        await lateWrite("A", a, lateWritten);
        await latePlaced(lateWritten);
        const placed = (
          (await hosted.query(stats, { field: lateField })) as { placed: number | null } | null
        )?.placed;
        swept = placed !== null && placed !== undefined && placed > at + 1;
      }
      if (!swept) failures.push(`${stage}: B's placement was not swept after ${2 * ROUNDS} writes`);
      await b.open(true);
      await bounded(
        "B to archive its write the batch Head'ed",
        b.holding(b.retained, beforeLate + 1).then(() => true),
      );
      lateCases[stage] = {
        unarchived,
        swept,
        archived: b.retained.length - beforeLate,
        stats: await hosted.query(stats, { field: lateField }),
      };
      if (!unarchived)
        failures.push(`${stage}: B archived its write before it closed, so swept nothing`);
    }

    stage = "local";
    const nLocal = n + 2;
    await hosted.mutation(lateSeed, { n: nLocal });
    b.watch<unknown>(lateHeld, { n: nLocal }, () => undefined);
    await bounded(
      "B to hold the local note's row",
      b.until<unknown>(lateHeld, { n: nLocal }, (answer) => answer !== null),
    );
    const localWrite = async (name: string, device: Replica, value: string) => {
      try {
        await device.mutation(lateSet, { n: nLocal, note: value });
      } catch (error) {
        failures.push(`local: ${name}'s write of ${JSON.stringify(value)} threw ${String(error)}`);
      }
    };
    const deployedLocal = (settled: (note: unknown) => boolean, what: string) =>
      bounded(
        what,
        new Promise<true>((resolve) => {
          const stop = live.onUpdate(lateOne, { n: nLocal }, (answer) => {
            if (settled(note(answer))) {
              stop();
              resolve(true);
            }
          });
        }),
      );
    const watchLocal = (shown: unknown[]) =>
      b.watch<unknown>(
        localOne,
        { n: nLocal },
        (answer) => {
          if (shown.at(-1) !== note(answer)) shown.push(note(answer));
        },
        (error) => shown.push(`(refused ${String(error).slice(0, 80)})`),
        () => {
          if (shown.at(-1) !== "(loading)") shown.push("(loading)");
        },
      );
    b.network.cut();
    await offline(b);
    await localWrite("A", a, "hello");
    await deployedLocal((value) => value === "hello", "A's local-case note placed");
    const shownLocal: unknown[] = [];
    watchLocal(shownLocal);
    await localWrite("B", b, "world");
    b.network.raise();
    await idle(b, "B's note to settle under its device-only watch");
    await deployedLocal(
      (value) => typeof value === "string" && value.includes("world"),
      "the deployment to hold B's note",
    );
    await idle(b, "B to let its placed note go");
    const settledLocal = shownLocal.slice(shownLocal.indexOf("world"));
    if (settledLocal.length !== 1 || settledLocal[0] !== "world")
      failures.push(
        `local: B's device-only watch showed ${JSON.stringify(settledLocal)} from its write on, not "world" alone`,
      );
    await b.close();
    await b.open(true);
    const reopened: unknown[] = [];
    watchLocal(reopened);
    b.watch<unknown>(lateHeld, { n: nLocal }, () => undefined);
    await idle(b, "B's reopened watch to answer");
    const reopenedShown = reopened.slice(reopened[0] === "(loading)" ? 1 : 0);
    if (reopenedShown.length !== 1 || reopenedShown[0] !== "world")
      failures.push(
        `local: reopened, B's device-only watch answered ${JSON.stringify(reopened)}, not "world" alone`,
      );

    stage = "forward";
    const forwarded: unknown[] = [];
    watchLocal(forwarded);
    await idle(b, "B's device-only watch before its forwarded write");
    const forwarding = performance.now();
    await localWrite("B", b, "anew");
    const forwardMs = performance.now() - forwarding;
    await idle(b, "B's forwarded note to settle");
    const anew = note(await hosted.query(lateOne, { n: nLocal }));
    if (anew !== "anew")
      failures.push(`forward: the deployment holds ${JSON.stringify(anew)} after B's write`);
    const fromWorld = forwarded.slice(forwarded.indexOf("world"));
    if (fromWorld.length !== 2 || fromWorld[0] !== "world" || fromWorld[1] !== "anew")
      failures.push(
        `forward: B's device-only watch showed ${JSON.stringify(forwarded)}, not "world" then "anew"`,
      );
    if (forwards.answered.length === 0)
      failures.push("forward: no forwarded call answered a shown value");

    stage = "rotate copy";
    const copied = join(stores, `basezero-${run}`, "copy", "b.db");
    await b.close();
    await BasezeroCheck.files(bPath, copied);
    stage = "rotate twin";
    await b.open(true);
    await bounded("B's twin record", b.mutation(lateSeed, { n: nLocal + 1 }));
    await idle(b, "B's twin record to settle");
    await b.close();
    await BasezeroCheck.files(copied, bPath);
    stage = "rotate restored";
    await b.open(false);
    const restored: unknown[] = [];
    watchLocal(restored);
    await bounded(
      "the restored B's device-only watch to answer",
      b.until<unknown>(localOne, { n: nLocal }, (answer) => note(answer) !== undefined),
    );
    await bounded("the restored B's record", b.mutation(lateSeed, { n: nLocal + 2 }));
    await b.close();
    stage = "rotate reconnect";
    outcomes.clear();
    await b.open(true);
    const rotating: unknown[] = [];
    watchLocal(rotating);
    b.watch<unknown>(lateHeld, { n: nLocal }, () => undefined);
    await idle(b, "B to rotate its replica");
    const rotated: unknown[] = [];
    watchLocal(rotated);
    await idle(b, "B's watch after the rotation to answer");
    const reclaimed = outcomes.get("reclaimed") ?? 0;
    const rotation = { restored: [...restored], rotating: [...rotating], rotated: [...rotated] };
    if (reclaimed === 0)
      failures.push(`rotate: no record of the restored B was answered reclaimed`);
    if (!rotation.restored.includes("anew"))
      failures.push(`rotate: restored, B showed ${JSON.stringify(rotation.restored)}, not "anew"`);
    if (rotation.rotating.at(-1) !== "(loading)" || rotation.rotated.includes("anew"))
      failures.push(
        `rotate: after the rotation B showed ${JSON.stringify(rotation.rotating)} then ${JSON.stringify(rotation.rotated)}, not its manifest`,
      );

    stage = "local";
    await localWrite("B", b, "again");
    await idle(b, "B's later note to settle");
    const later = note(await hosted.query(lateOne, { n: nLocal }));
    if (typeof later !== "string" || !later.includes("again"))
      failures.push(`local: the deployment holds ${JSON.stringify(later)} after B's later write`);
    const disclosing = b.watch<unknown>(lateOne, { n: nLocal }, () => undefined);
    await bounded(
      "B's device-only watch to show the deployment's note once a page discloses it",
      b.until<unknown>(localOne, { n: nLocal }, (answer) => note(answer) === later),
    );
    disclosing();
    const localCase = {
      shown: shownLocal,
      reopened,
      forwarded,
      forward: { ms: forwardMs, ...forwards },
      rotate: { ...rotation, reclaimed },
      later,
    };

    await Promise.all([a.destroy(), b.destroy(), live.close()]);
    clearTimeout(guard);

    for (const failure of failures) console.error(`basezero: ${failure}`);
    console.log(
      `basezero: ${JSON.stringify({ ...counts, headed, late: Object.keys(lateCases), local: localCase })}`,
    );
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "basezero",
      phase: "once",
      ops: 2,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts: { ...counts, headed, ...lateCases, local: localCase },
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.basezero.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Copies the store at `from`, with every file its engine keeps beside it, over `to`'s. */
  static async files(from: string, to: string): Promise<void> {
    await mkdir(dirname(to), { recursive: true });
    for (const entry of await readdir(dirname(to)))
      if (entry.startsWith(basename(to))) await rm(join(dirname(to), entry), { force: true });
    for (const entry of await readdir(dirname(from)))
      if (entry.startsWith(basename(from)))
        await copyFile(
          join(dirname(from), entry),
          join(dirname(to), entry.replace(basename(from), basename(to))),
        );
  }

  static forward(sizes: number[], message: string): void {
    if (message.includes('"kind":"forward"')) sizes.push(message.length);
  }

  static forwarded(sizes: number[], message: string): void {
    let parsed: unknown;
    try {
      parsed = JSON.parse(message);
    } catch {
      return;
    }
    if (typeof parsed !== "object" || parsed === null) return;
    if (!("type" in parsed) || parsed.type !== "MutationResponse") return;
    const result = "result" in parsed ? parsed.result : undefined;
    const shown =
      typeof result === "object" && result !== null && "shown" in result ? result.shown : [];
    if (Array.isArray(shown) && shown.length > 0) sizes.push(message.length);
  }

  /** Counts each outcome a push answer the device received names. */
  static received(outcomes: Map<string, number>, message: string): void {
    let parsed: unknown;
    try {
      parsed = JSON.parse(message);
    } catch {
      return;
    }
    if (typeof parsed !== "object" || parsed === null) return;
    if (!("type" in parsed) || parsed.type !== "MutationResponse") return;
    const result = "result" in parsed ? parsed.result : undefined;
    const answers =
      typeof result === "object" && result !== null && "answers" in result ? result.answers : [];
    for (const answer of Array.isArray(answers) ? answers : [])
      if (
        typeof answer === "object" &&
        answer !== null &&
        "outcome" in answer &&
        typeof answer.outcome === "string"
      )
        outcomes.set(answer.outcome, (outcomes.get(answer.outcome) ?? 0) + 1);
  }
}
