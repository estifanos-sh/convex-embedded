import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Lineage } from "../src/component/sequenced/lineage";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict, type Row } from "./verdict";
import type { Unlanded } from "../../../docs/spec/fields/log.yaml";
import type { Upgraded } from "../../../docs/spec/queries/watches.yaml";
import type { CatchUp } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const get = makeFunctionReference<"query">("history:get");
const whole = makeFunctionReference<"query">("notes:whole");
const archive = makeFunctionReference<"query">("notes:archive");
const below = makeFunctionReference<"query">("fieldlog:below");

const KEYS = 16;
const LATE = 8;
const BULK = 4096;
const REWRITES = 6;

interface Shape {
  text: string;
}

/** What one case of the check counted. */
interface Counted {
  feedsBeforeTyping: number;
  floorPassed: boolean;
  keystrokeMs: number;
  idleMs: number[];
  characters: Record<string, number>;
  agree: boolean;
  deployment: number;
  archived: number[];
}

const count = (text: string, char: string) => text.split(char).length - 1;

/**
 * The `reconnect` product check, {@link Unlanded}: two devices open a note online and never write
 * it, so neither follows its field, go offline, type at either end of it while a hosted client
 * types too, and come back together, one still typing through the landing. Every character typed
 * stands exactly once on the deployment and both devices, as in plain Convex. A record whose handler
 * computed its position from the device's view runs again at the head on reconnect and is archived
 * as a revision (docs/spec/fields/merge.yaml, Reads and Head; docs/spec/fields/log.yaml, Reads),
 * so `logged`, `plain` and `floored` always archive, and where the devices' order against a hosted
 * write is racy (`fresh`, `written`, `reopened`, `dormant`) a device archives all of its writes or
 * none: either outcome is accepted, and no device archives more writes than it made. `fresh` is a
 * note with no text and `written` one a hosted write gave text before they opened it, no log
 * started on either, so the two devices meet at the seed; `reopened` also closes a store offline
 * and reopens it online, its screen holding the note again as a relaunched app's does
 * ({@link CatchUp}); `dormant` reopens it holding nothing of it whole ({@link Upgraded}); `logged` is a note a third device started, typed into by a hosted client
 * while they are away. `plain` is a note no device started, typed into by a hosted client while
 * they are away, its text held once and its archived writes reported. `floored` rewrites a logged note while they are away and
 * the third device writes on the rewrite, so the floor passes what they hold: no snapshot holds
 * their base, so their writes run at head, each archived, and only the text is held. `first` runs first, on a
 * deployment no device has pushed to, whose pages hold no capability: its writes too run at head.
 * `cleared` empties a note no device started while they are away, so the open seeds no row.
 */
export class ReconnectCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "reconnect");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const within = async (done: () => Promise<boolean>): Promise<boolean> => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        if (await done()) return true;
        await new Promise((resolve) => setTimeout(resolve, 100));
      }
      return false;
    };
    const cases: Record<string, Counted> = {};
    for (const name of [
      "first",
      "fresh",
      "written",
      "reopened",
      "dormant",
      "logged",
      "plain",
      "cleared",
      "floored",
    ] as const) {
      stage = name;
      const run = crypto.randomUUID().slice(0, 8);
      let feeds = 0;
      const taps = {
        sent: (message: string) => {
          if (message.includes('"kind":"feed"') && message.includes('"type":"Add"')) feeds += 1;
        },
      };
      const [id] = (await hosted.mutation(seed, { run, count: 1 })) as [GenericId<"notes">];
      if (name !== "fresh" && name !== "first")
        await hosted.mutation(edit, { id, pos: 0, remove: 0, text: "-----" });
      const baseText = name === "fresh" || name === "first" ? "" : "-----";
      let kept: Replica | undefined;
      if (name === "logged" || name === "floored") {
        const starter = new Replica(join(stores, `reconnect-${run}-c`, "store.db"), url);
        await starter.open(true);
        await starter.hold(whole, { id }, (note) => note !== null);
        let stopStarter = () => {};
        await new Promise<void>((resolve) => {
          stopStarter = starter.watch<Shape | null>(get, { id }, (answer) => {
            if (answer?.text === baseText) resolve();
          });
        });
        await starter.mutation(edit, { id, pos: 0, remove: 0, text: "-" });
        await starter.idle();
        stopStarter();
        if (name === "floored") kept = starter;
        else await starter.destroy();
      }
      const typedBase = name === "logged" || name === "floored" ? `-${baseText}` : baseText;
      const devices = ["a", "b"].map(
        (who) => new Replica(join(stores, `reconnect-${run}-${who}`, "store.db"), url, { taps }),
      );
      const [a, b] = devices as [Replica, Replica];
      const stops: (() => void)[] = [];
      for (const device of devices) {
        await device.open(true);
        await device.hold(whole, { id }, (note) => note !== null);
        await new Promise<void>((resolve) => {
          stops.push(
            device.watch<Shape | null>(get, { id }, (answer) => {
              if (answer?.text === typedBase) resolve();
            }),
          );
        });
      }
      const feedsBeforeTyping = feeds;
      for (const device of devices) await device.online(false);
      const keystrokes: number[] = [];
      let atA = typedBase.length;
      const type = async (device: Replica, pos: number, char: string) => {
        const from = performance.now();
        await device.mutation(edit, { id, pos, remove: 0, text: char });
        keystrokes.push(performance.now() - from);
      };
      for (let key = 0; key < KEYS; key += 1) {
        await type(a, atA, "a");
        atA += 1;
        await type(b, 0, "b");
        if (name === "logged" || name === "plain")
          await hosted.mutation(edit, { id, pos: 0, remove: 0, text: "h" });
      }
      if (name === "cleared")
        await hosted.mutation(edit, { id, pos: 0, remove: baseText.length, text: "" });
      let floorPassed = false;
      if (name === "floored" && kept !== undefined) {
        let text = "";
        for (let at = 0; at < REWRITES; at += 1) {
          const held = (await hosted.query(get, { id })) as Shape;
          text = `${"h".repeat(KEYS)}${(at % 2 === 0 ? "f" : "g").repeat(BULK)}`;
          await hosted.mutation(edit, {
            id,
            pos: 0,
            remove: Array.from(held.text).length,
            text,
          });
        }
        const follower = kept;
        await new Promise<void>((resolve) => {
          const stop = follower.watch<Shape | null>(get, { id }, (answer) => {
            if (answer?.text === text) {
              stop();
              resolve();
            }
          });
        });
        await follower.mutation(edit, { id, pos: 0, remove: 0, text: "c" });
        await follower.idle();
        floorPassed = await within(
          async () =>
            (await hosted.query(below, { field: Lineage.ref("notes", id, "body") })) as boolean,
        );
        if (!floorPassed) failures.push(`${name}: the floor never passed what the devices hold`);
      }
      for (const stop of stops.splice(0)) stop();
      const from = performance.now();
      if (name === "reopened" || name === "dormant") {
        await a.close();
        await a.open(true);
        if (name === "reopened") stops.push(a.watch(whole, { id }, () => {}));
      } else await a.online(true);
      await b.online(true);
      for (let key = 0; key < LATE; key += 1) {
        await type(a, atA, "A");
        atA += 1;
      }
      const idleMs: number[] = [];
      for (const device of devices) {
        const idled = await Promise.race([
          device.idle().then(() => true),
          new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
        ]);
        idleMs.push(performance.now() - from);
        if (!idled)
          failures.push(
            `${name}: a device never went idle${device.fault === undefined ? "" : `: ${device.fault}`}`,
          );
      }
      const expected: Record<string, number> = {
        a: KEYS,
        b: KEYS,
        A: LATE,
        ...(name === "logged" || name === "plain" || name === "floored" ? { h: KEYS } : {}),
        ...(name === "floored" ? { c: 1 } : {}),
      };
      const read = async () => ((await hosted.query(get, { id })) as Shape | null)?.text ?? "";
      const held = async (device: Replica) =>
        ((await device.query(get, { id })) as Shape | null)?.text ?? "";
      const stands = (text: string) =>
        Object.entries(expected).every(([char, times]) => count(text, char) === times);
      let there = "";
      const agree = await within(async () => {
        there = await read();
        const shown = await Promise.all(devices.map(held));
        return stands(there) && shown.every((text) => text === there);
      });
      const shown = await Promise.all(devices.map(held));
      const characters = Object.fromEntries(
        Object.keys(expected).map((char) => [char, count(there, char)]),
      );
      if (!agree)
        failures.push(
          `${name}: the deployment holds ${JSON.stringify(characters)} of ${JSON.stringify(expected)} and the devices hold ${shown
            .map((text) => (text === there ? "the same" : text.slice(0, 60)))
            .join(", ")}`,
        );
      const archived = await Promise.all(
        devices.map(async (device) => ((await device.query(archive, { id })) as string[]).length),
      );
      const made = [KEYS + LATE, KEYS];
      archived.forEach((held, device) => {
        if (held > (made[device] ?? 0))
          failures.push(`${name}: device ${device} archived ${held} of ${made[device]} writes`);
      });
      if (name === "floored" && archived.some((held) => held === 0))
        failures.push(
          `${name}: ${archived.join(" and ")} writes archived: the floor never passed what they hold`,
        );
      await kept?.destroy();
      cases[name] = {
        feedsBeforeTyping,
        floorPassed,
        keystrokeMs: Math.max(...keystrokes),
        idleMs,
        characters,
        agree,
        deployment: Array.from(there).length,
        archived,
      };
      for (const device of devices) await device.destroy();
    }
    const ended = performance.now();
    const row: Row = {
      browser: "node",
      scale,
      workload: "reconnect",
      ops: Object.keys(cases).length,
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
        happened: {
          heads: 0,
          rejected: Object.values(cases).reduce(
            (sum, { archived }) => sum + archived.reduce((all, held) => all + held, 0),
            0,
          ),
        },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: Object.values(cases).map(({ agree }, device) => ({
          device,
          idle: true,
          valuesMatch: agree,
        })),
      },
      reconnect: cases,
    };
    for (const failure of failures) console.error(`reconnect: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.reconnect.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check reconnect: ${JSON.stringify(report.check)} ${JSON.stringify(cases)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
