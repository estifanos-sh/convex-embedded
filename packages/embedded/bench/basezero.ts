import { mkdirSync, writeFileSync } from "node:fs";
import { copyFile, mkdir, readdir, rm } from "node:fs/promises";
import { basename, dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import type { Row } from "./verdict";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Based } from "../../../docs/spec/mutations/admission.yaml";
import type { Forwarded } from "../../../docs/spec/fields/disclosure.yaml";
import type { Deferred, Prepared, Settled } from "../../../docs/spec/fields/log.yaml";
import type { Turn } from "../../../docs/spec/fields/merge.yaml";
import type { Archive } from "../../../docs/spec/mutations/revisions.yaml";
import type { OwnWrites } from "../../../docs/spec/queries/watches.yaml";
import type { Rotate } from "../../../docs/spec/sync/reclaim.yaml";

const seed = makeFunctionReference<"mutation">("cards:seed");
const one = makeFunctionReference<"query">("cards:one");
const set = makeFunctionReference<"mutation">("cards:note");
const tag = makeFunctionReference<"mutation">("cards:tag");
const tagged = makeFunctionReference<"mutation">("cards:tagged");
const lateSeed = makeFunctionReference<"mutation">("lates:seed");
const lateHeld = makeFunctionReference<"query">("lates:held");
const lateOne = makeFunctionReference<"query">("lates:one");
const lateSet = makeFunctionReference<"mutation">("lates:set");
const localOne = makeFunctionReference<"query">("local/lates:one");

/** Writes device A makes past the first in `collected`, so the log holds more than the first. */
const ROUNDS = 6;

/**
 * How the field B first writes offline stood on the deployment when B wrote it, and who inserted
 * its row: B (`absent`), a hosted client (`collected`) or A (`pulled`), so B names the field from
 * its own minted lineage, the hosted id and the lineage its pull carried.
 */
type Case = "absent" | "collected" | "pulled";

/**
 * The `basezero` product check: {@link Based}. Two Node devices hold a card whose
 * optional note no write has set. B goes offline; A sets the note, its first version the write's
 * own (`absent`, `pulled`), or first sets it empty, so a version 0 is held, and writes on until
 * the floor passes 0 (`collected`). B, offline, then sets the note, a write at base 0 under no
 * capability, its argument declaring the note's whole value, and comes back: the deployment runs
 * it at head with that argument rewritten to B's edit applied there ({@link Prepared}), so the
 * write is applied and merges, and once A shows it placed ({@link Settled}) the deployment's note
 * holds both writers' text, B archives no revision, and both devices converge on the deployment's
 * note. From its write on, B shows its own write until it shows the deployment's note, never
 * loading or a note without it ({@link OwnWrites}). Last, B writes a note its run reads a plain tag
 * into, which a hosted client set meanwhile, so its run at head writes both writers' text and the
 * tag, and is replaced by that write as Convex runs it ({@link Turn}): B archives the note it showed
 * as one revision ({@link Archive}), shows only notes holding its text, and ends on the deployment's
 * note. Then B holds a late note's row whole offline while only a device-only query reads the
 * note, and comes back: that query shows B's write, then both writers' note, never loading,
 * through its settling and reopened, then its later write's, which is the device's and
 * sends no forward call ({@link Forwarded}), replacing the note it saw once the
 * deployment's settle renders it ({@link Deferred}); a copy of B restored after a twin spent its counters shows it across the
 * rotation ({@link Rotate}); B's later write lands, and the query shows the deployment's note
 * once a page discloses it.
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
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const live = new ConvexClient(url);
    const a = new Replica(join(stores, `basezero-${run}`, "a.db"), url);
    const outcomes = new Map<string, number>();
    const bPath = join(stores, `basezero-${run}`, "b.db");
    const forwards = { sent: [] as number[] };
    const b = new Replica(bPath, url, {
      taps: {
        sent: (message) => BasezeroCheck.forward(forwards.sent, message),
        received: (message) => BasezeroCheck.received(outcomes, message),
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
      await (seeding ?? hosted).mutation(seed, { n });
      if (seeding !== undefined) await idle(seeding, "the card to land");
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
      for (let round = 0; held === "collected" && round < ROUNDS; round += 1) {
        written = `${written}!`;
        await write("A", a, { n, note: written });
        await placed("A's next note placed");
      }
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
      if (!BasezeroCheck.merges(deployed, written))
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
          `${held}: B archived ${archived.length} revisions (${JSON.stringify(archived)}), its write was replaced or refused`,
        );
      for (const release of holds) release();
      const outcomes = b.settled.slice(settled).map((event) => event.outcome);
      counts[held] = {
        deployed,
        archivedA: a.retained.slice(kept),
        archived: archived.length,
        outcomes,
        shown,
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
    const mine = "hello";
    await write("A", a, { n, note: mine });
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
    const suffix = "!";
    await hosted.mutation(tag, { n, tag: suffix });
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
    await idle(b, "B's replaced note to settle");
    await bounded(
      "the deployment to place B's tagged note",
      new Promise<true>((resolve) => {
        const stop = live.onUpdate(one, { n }, (answer) => {
          const placed = note(answer);
          if (typeof placed === "string" && placed.includes("world") && placed.endsWith(suffix)) {
            stop();
            resolve(true);
          }
        });
      }),
    );
    const deployed = note(await hosted.query(one, { n }));
    if (
      typeof deployed !== "string" ||
      !deployed.endsWith(suffix) ||
      !BasezeroCheck.merges(deployed.slice(0, -suffix.length), mine)
    )
      failures.push(
        `headed: the deployment's note is ${JSON.stringify(deployed)}, not ${JSON.stringify(mine)} merged with "world", then ${JSON.stringify(suffix)}`,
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
        `headed: B archived ${archived.length} revisions (${JSON.stringify(archived)}), not the one its replaced write keeps`,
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
    await idle(b, "B's note to settle");
    const settledLocal = shownLocal.slice(shownLocal.indexOf("world"));
    const merged = settledLocal.at(-1);
    if (
      settledLocal[0] !== "world" ||
      settledLocal.includes("(loading)") ||
      typeof merged !== "string" ||
      !merged.includes("hello")
    )
      failures.push(
        `local: B's device-only watch showed ${JSON.stringify(settledLocal)} from its write on, not "world" then both notes`,
      );
    await b.close();
    await b.open(true);
    const reopened: unknown[] = [];
    watchLocal(reopened);
    b.watch<unknown>(lateHeld, { n: nLocal }, () => undefined);
    await idle(b, "B's reopened watch to answer");
    const reopenedShown = reopened.slice(reopened[0] === "(loading)" ? 1 : 0);
    if (reopenedShown.length !== 1 || reopenedShown[0] !== merged)
      failures.push(
        `local: reopened, B's device-only watch answered ${JSON.stringify(reopened)}, not ${JSON.stringify(merged)}`,
      );

    stage = "forward";
    const forwarded: unknown[] = [];
    watchLocal(forwarded);
    await idle(b, "B's device-only watch before its forwarded write");
    const forwarding = performance.now();
    await localWrite("B", b, "anew");
    const forwardMs = performance.now() - forwarding;
    await idle(b, "B's forwarded note to settle");
    await deployedLocal(
      (value) => typeof value === "string" && value.includes("anew"),
      "the deployment to render B's later note",
    );
    const anew = note(await hosted.query(lateOne, { n: nLocal }));
    if (anew !== "anew")
      failures.push(
        `forward: the deployment holds ${JSON.stringify(anew)} after B's write, not "anew" over the note B saw`,
      );
    if (forwarded.length !== 2 || forwarded[0] !== merged || forwarded[1] !== "anew")
      failures.push(
        `forward: B's device-only watch showed ${JSON.stringify(forwarded)}, not ${JSON.stringify(merged)} then "anew"`,
      );
    if (forwards.sent.length !== 0)
      failures.push(`forward: B sent ${forwards.sent.length} forward calls for a blind patch`);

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
    if (rotation.rotating.at(-1) !== "anew" || rotation.rotated.join() !== "anew")
      failures.push(
        `rotate: after the rotation B showed ${JSON.stringify(rotation.rotating)} then ${JSON.stringify(rotation.rotated)}, not "anew"`,
      );

    stage = "local";
    await localWrite("B", b, "again");
    await idle(b, "B's later note to settle");
    await deployedLocal(
      (value) => typeof value === "string" && value.includes("again"),
      "the deployment to render B's last note",
    );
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
    console.log(`basezero: ${JSON.stringify({ ...counts, headed, local: localCase })}`);
    const row: Row = {
      browser: "node",
      scale,
      workload: "basezero",
      ops: 2,
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      counts: { ...counts, headed, local: localCase },
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const at = `${out}.backend.${scale}.basezero.json`;
      mkdirSync(dirname(at), { recursive: true });
      writeFileSync(at, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** Whether `deployed` is `written` with B's "world" placed once among it. */
  static merges(deployed: unknown, written: string): boolean {
    return (
      typeof deployed === "string" &&
      deployed.length === written.length + "world".length &&
      deployed.includes("world") &&
      deployed.replace("world", "") === written
    );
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
