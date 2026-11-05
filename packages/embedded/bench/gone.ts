import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { GenericId } from "convex/values";

import { Lineage } from "../src/component/sequenced/lineage";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { ReclaimCheck } from "./reclaim";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Collected } from "../../../docs/spec/mutations/delete.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const edit = makeFunctionReference<"mutation">("notes:edit");
const flag = makeFunctionReference<"mutation">("notes:flag");
const remove = makeFunctionReference<"mutation">("notes:remove");
const get = makeFunctionReference<"query">("history:get");
const archive = makeFunctionReference<"query">("notes:archive");
const kept = makeFunctionReference<"query">("sequencer:kept");

const FIELDS = ["body", "plain", "doc"];

interface Shape {
  text: string;
}

/** What one case of the check counted on its device. */
interface Counted {
  idle: boolean;
  collected: boolean;
  archived: string[];
  shown: unknown;
  sent: number;
  ms: number;
}

/**
 * The `gone` product check: {@link Collected} for a field a device still has a write pending in.
 * Each case seeds a note, holds it on one device (on the addon, in this process), and deletes the
 * note from a hosted client while the device is offline.
 *
 * 1. `unfollowed`: the device never wrote the note, so it holds no log of the field: its offline
 *    write is refused `EMBEDDED_FIELD_PENDING` (docs/spec/fields/log.yaml, Followed), the row is
 *    gone when it returns, and the deployment holds nothing of the field.
 * 2. `pending`: the device's online write made it follow the field; its offline write goes out
 *    after the delete and is refused on the deployment.
 * 3. `restored`: the offline write is one the run's flag Heads; a copy of the store is taken, the
 *    original pushes the write and goes idle, the note is deleted and its fields collected, and
 *    only then the copy comes online: its push is answered from the record's receipt in a field
 *    the deployment holds nothing of (docs/spec/sync/reclaim.yaml, Settled).
 *
 * In each the device reaches `online` and `idle`, its accepted offline write ends archived as a
 * `rejected` revision equal to what it showed, the device no longer shows the note, and every field
 * of the note is collected. Reported: the frames the device sent once back online.
 */
export class GoneCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "gone");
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
        await new Promise((resolve) => setTimeout(resolve, 200));
      }
      return false;
    };
    const settles = (device: Replica) =>
      Promise.race([
        device.idle().then(() => true),
        new Promise<boolean>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);
    const cases: Record<string, Counted> = {};
    for (const name of ["unfollowed", "pending", "restored"] as const) {
      stage = name;
      const run = crypto.randomUUID().slice(0, 8);
      let back = false;
      let sent = 0;
      const taps = {
        sent: () => {
          if (back) sent += 1;
        },
      };
      const path = join(stores, `gone-${run}`, "store.db");
      let device = new Replica(path, url, { taps });
      const [id] = (await hosted.mutation(seed, { run, count: 1 })) as [GenericId<"notes">];
      const fields = FIELDS.map((field) => Lineage.ref("notes", id, field));
      const left = async () =>
        (
          await Promise.all(
            fields.map(async (field) => (await hosted.query(kept, { field })) as string[]),
          )
        ).flat().length;
      await device.open(true);
      let stop = () => {};
      await new Promise<void>((resolve) => {
        stop = device.watch<Shape | null>(get, { id }, (answer) => {
          if (answer !== null) resolve();
        });
      });
      if (name !== "unfollowed") {
        await device.mutation(edit, { id, pos: 0, remove: 0, text: "online " });
        await device.idle();
      }
      if (name === "restored") await hosted.mutation(flag, { run });
      await device.online(false);
      const typed = device.mutation(edit, {
        id,
        pos: 0,
        remove: 0,
        text: "gone ",
        mode: name === "restored" ? "shout" : "type",
      }) as Promise<{ after: string }>;
      let shown: string | undefined;
      if (name === "unfollowed") {
        const refused = await typed.then(
          () => undefined,
          (error: unknown) => String(error),
        );
        if (refused?.includes("EMBEDDED_FIELD_PENDING") !== true)
          failures.push(`${name}: the offline write was answered ${String(refused)}`);
      } else shown = (await typed).after;
      if (name === "restored") {
        stop();
        await device.close();
        const copy = join(stores, `gone-${run}-copy`, "store.db");
        await ReclaimCheck.files(path, copy, false);
        await device.open(true);
        if (!(await settles(device)))
          failures.push(`${name}: the original never went idle before the delete`);
        await hosted.mutation(remove, { id });
        if (!(await within(async () => (await left()) === 0)))
          failures.push(`${name}: the note's fields were not collected before the copy returned`);
        await device.destroy();
        device = new Replica(copy, url, { taps });
      } else {
        await hosted.mutation(remove, { id });
        if (name === "unfollowed" && !(await within(async () => (await left()) === 0)))
          failures.push(`${name}: the note's fields were not collected while the device was away`);
      }
      const from = performance.now();
      back = true;
      if (name === "restored") await device.open(true);
      else await device.online(true);
      const idle = await settles(device);
      const ms = performance.now() - from;
      if (!idle)
        failures.push(
          `${name}: the device never went idle${device.fault === undefined ? "" : `: ${device.fault}`}`,
        );
      const collected = await within(async () => (await left()) === 0);
      if (!collected) failures.push(`${name}: the note's fields were never collected`);
      stop();
      await device.close();
      await device.open(false);
      const archived = (await device.query(archive, { id })) as string[];
      if (shown !== undefined && !archived.includes(shown))
        failures.push(
          `${name}: the offline write ${JSON.stringify(shown)} is not archived rejected (${JSON.stringify(archived)})`,
        );
      const local = await device.query(get, { id });
      if (local !== null) failures.push(`${name}: the device still shows the deleted note`);
      cases[name] = { idle, collected, archived, shown: local, sent, ms };
      await device.destroy();
    }
    const ended = performance.now();

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "gone",
      phase: "once",
      ops: Object.keys(cases).length,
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
        intended: { heads: 0, rejected: Object.keys(cases).length - 1 },
        happened: {
          heads: 0,
          rejected: Object.values(cases).filter(({ archived }) => archived.length > 0).length,
        },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: Object.values(cases).map(({ idle, shown }, device) => ({
          device,
          idle,
          valuesMatch: shown === null,
        })),
      },
      gone: cases,
    };
    for (const failure of failures) console.error(`gone: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.gone.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    console.info(`check gone: ${JSON.stringify(report.check)} ${JSON.stringify(cases)}`);
    clearTimeout(guard);
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
