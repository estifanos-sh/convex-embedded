import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { FOREIGN } from "./linear/tamper";
import { ResetCheck } from "./reset";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Plain } from "../../../docs/spec/fields/kinds.yaml";
import type { Held } from "../../../docs/spec/sync/pages.yaml";
import type { Idle } from "../../../docs/spec/sync/status.yaml";
import type { Kept } from "../../../docs/spec/sync/reset.md";

const seed = makeFunctionReference<"mutation">("spreads:seed");
const spread = makeFunctionReference<"mutation">("spreads:spread");
const rows = makeFunctionReference<"query">("spreads:rows");
const place = makeFunctionReference<"action">("local/spreads:place");

/** The rows the check writes: a block and its child seeded, and a child placed twice. */
const ROWS = 4;
/** The keystrokes each of two devices types at once, each awaited but none settled. */
const BURST = 30;
/** The document fields of a `spreads` row, which hold no system field of the row. */
const FIELDS = ["children", "nested"] as const;

/**
 * The `spread` product check: a document field reads exactly the object its declaration holds
 * ({@link Plain}), so a handler that spreads it back into a patch, as the notes demo's `rewritten`
 * does, writes a value its own validator takes. Two devices on the addon against the private
 * backend `run.ts --venue backend` deployed the bench's application to (`linear/convex/spreads.ts`):
 * each holding the rows as a screen showing them does ({@link Held}), the first seeds a block with
 * a child, places another child from a device action as the demo places an image, and types into
 * every row, online, settled and offline; the second, a store opened afresh, types once it holds
 * the rows, online and offline; both type a burst at once,
 * each keystroke awaited and none settled; the first reopens its store and types again, and each
 * device's rows come to read the deployment's, which an idle device does not wait on ({@link Idle}).
 * Then the component's stamp names another wire contract (`ResetCheck.stamp`), and a third device,
 * its store emptied as a release's is, types online and offline once the reset restored each row's
 * text ({@link Kept}). Every write must land, and every read, on each device and the deployment,
 * must hold no `_id` or `_creationTime` in a document field outside a list item.
 * Waits are bounded by `EMBEDDED_CHECKS_SETTLE_MS` as a hang guard; it writes
 * `PREFIX.backend.SCALE.spread.json` and exits 1 when red.
 */
export class SpreadCheck {
  constructor(private readonly setting: Setting) {}

  /** Each path inside `value` that names a system field, a list item's `_id` aside. */
  static leaks(value: unknown, path: string, out: string[]): void {
    if (Array.isArray(value)) {
      value.forEach((item, at) => {
        if (typeof item === "object" && item !== null && !Array.isArray(item)) {
          for (const [key, inner] of Object.entries(item))
            if (key === "_creationTime") out.push(`${path}[${at}].${key}`);
            else if (key !== "_id") SpreadCheck.leaks(inner, `${path}[${at}].${key}`, out);
        } else SpreadCheck.leaks(item, `${path}[${at}]`, out);
      });
    } else if (typeof value === "object" && value !== null) {
      for (const [key, inner] of Object.entries(value))
        if (key === "_id" || key === "_creationTime") out.push(`${path}.${key}`);
        else SpreadCheck.leaks(inner, `${path}.${key}`, out);
    }
  }

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "spread");
    verdict.watch();
    let stage = "open";
    const guard = setTimeout(
      () => verdict.fail(`the spread check stalled past its guard at ${stage}`),
      guardMs,
    );
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    await ResetCheck.fresh();
    const hosted = new ConvexHttpClient(url);
    const first = new Replica(join(stores, `spread-${run}`, "first.db"), url);
    const second = new Replica(join(stores, `spread-${run}`, "second.db"), url);
    let writes = 0;
    let reads = 0;

    const bounded = async (device: Replica, what: string, waited: Promise<unknown>) => {
      let timer: ReturnType<typeof setTimeout> | undefined;
      const late = new Promise<false>((resolve) => {
        timer = setTimeout(() => resolve(false), settleMs);
      });
      const landed = await Promise.race([
        waited.then(
          () => true as const,
          (error: unknown) => {
            failures.push(`${stage}: ${what}: ${String(error)}`);
            return true as const;
          },
        ),
        late,
      ]);
      clearTimeout(timer);
      if (!landed) failures.push(`${stage}: ${what} within ${settleMs} ms (${device.fault ?? ""})`);
    };
    const scan = (where: string, answer: unknown) => {
      reads += 1;
      if (!Array.isArray(answer)) {
        failures.push(`${stage}: ${where} answered ${JSON.stringify(answer)}`);
        return;
      }
      const found: string[] = [];
      for (const row of answer)
        for (const field of FIELDS)
          SpreadCheck.leaks((row as Record<string, unknown>)[field], field, found);
      if (found.length > 0) failures.push(`${stage}: ${where} read ${found.join(", ")}`);
    };
    const type = async (device: Replica, text: string) => {
      writes += 1;
      try {
        await device.mutation(spread, { run, text, stamp: writes });
      } catch (error) {
        failures.push(`${stage}: typing ${text}: ${String(error)}`);
      }
      try {
        scan("the device", await device.query(rows, { run }));
      } catch (error) {
        failures.push(`${stage}: reading after ${text}: ${String(error)}`);
      }
    };

    await first.open(true);
    first.watch(rows, { run }, () => {});
    await bounded(first, "the first device to come online", first.idle());
    stage = "seeded";
    try {
      await first.mutation(seed, { run, n: 1 });
    } catch (error) {
      failures.push(`${stage}: seeding: ${String(error)}`);
    }
    await first.action(place, { run }).catch((error: unknown) => {
      failures.push(`${stage}: placing: ${String(error)}`);
    });
    await type(first, "a");
    await bounded(first, "the first device to settle", first.idle());
    stage = "settled";
    await type(first, "b");
    first.network.cut();
    stage = "offline";
    await first.action(place, { run }).catch((error: unknown) => {
      failures.push(`${stage}: placing: ${String(error)}`);
    });
    await type(first, "c");
    first.network.raise();
    await bounded(first, "the first device to settle", first.idle());

    stage = "fresh";
    await second.open(true);
    await bounded(
      second,
      "the second device to hold every row",
      second.hold(rows, { run }, (answer) => Array.isArray(answer) && answer.length === ROWS),
    );
    await type(second, "d");
    await bounded(second, "the second device to settle", second.idle());
    second.network.cut();
    stage = "fresh offline";
    await type(second, "e");
    second.network.raise();
    await bounded(second, "the second device to settle", second.idle());

    stage = "burst";
    const burst = async (device: Replica, key: string) => {
      for (let at = 0; at < BURST; at += 1) await type(device, key);
    };
    await Promise.all([burst(first, "x"), burst(second, "y")]);
    await bounded(first, "the first device to settle", first.idle());
    await bounded(second, "the second device to settle", second.idle());

    stage = "reopened";
    await first.close();
    await first.open(true);
    await bounded(first, "the first device to settle", first.idle());
    await type(first, "f");
    await bounded(first, "the first device to settle", first.idle());
    await bounded(second, "the second device to settle", second.idle());

    stage = "landed";
    const there = await hosted.query(rows, { run });
    scan("the deployment", there);
    const shown = (answer: unknown): string[] =>
      Array.isArray(answer)
        ? answer.map((row: { content: { text: string } }) => row.content.text)
        : [];
    const texts = (answer: unknown) => JSON.stringify(shown(answer));
    const plain = shown(there).map((text) => text.replace(/[xy]/g, ""));
    if (JSON.stringify(plain) !== JSON.stringify(["abcdef", "abcdef", "abcdef", "cdef"]))
      failures.push(
        `landed: the deployment holds ${texts(there)}; the first device archived ${JSON.stringify(first.retained)}`,
      );
    for (const key of ["x", "y"])
      if (shown(there).some((text) => text.split(key).length - 1 !== BURST))
        failures.push(`landed: the deployment holds ${texts(there)}, not ${BURST} of ${key} each`);
    for (const [name, device] of [
      ["first", first],
      ["second", second],
    ] as const) {
      await bounded(
        device,
        `the ${name} device to read the deployment's rows`,
        device.until(rows, { run }, (answer) => texts(answer) === texts(there)),
      );
      const here = await device.query(rows, { run }).catch((error: unknown) => {
        failures.push(`${stage}: the ${name} device's read: ${String(error)}`);
        return [];
      });
      scan(`the ${name} device`, here);
      if (texts(here) !== texts(there))
        failures.push(`landed: the ${name} device holds ${texts(here)}`);
    }
    await first.destroy();
    await second.destroy();

    stage = "reset";
    await ResetCheck.stamp({ wire: FOREIGN, resetting: false });
    const third = new Replica(join(stores, `spread-${run}`, "third.db"), url);
    await third.open(true);
    await bounded(
      third,
      "the third device to hold every row's kept text",
      third.hold(rows, { run }, (answer) => texts(answer) === texts(there)),
    );
    await type(third, "g");
    await bounded(third, "the third device to settle", third.idle());
    third.network.cut();
    stage = "reset offline";
    await type(third, "h");
    third.network.raise();
    await bounded(third, "the third device to settle", third.idle());

    stage = "reset landed";
    const typed = JSON.stringify(shown(there).map((text) => `${text}gh`));
    const live = new ConvexClient(url);
    await bounded(
      third,
      "the deployment to hold the third device's writes",
      new Promise<void>((resolve) => {
        const stop = live.onUpdate(rows, { run }, (answer: unknown) => {
          if (texts(answer) !== typed) return;
          stop();
          resolve();
        });
      }),
    );
    await live.close();
    const reset = await hosted.query(rows, { run });
    scan("the deployment", reset);
    if (texts(reset) !== typed) failures.push(`reset landed: the deployment holds ${texts(reset)}`);
    const here = await third.query(rows, { run }).catch((error: unknown) => {
      failures.push(`${stage}: the third device's read: ${String(error)}`);
      return [];
    });
    scan("the third device", here);
    if (texts(here) !== texts(reset))
      failures.push(`reset landed: the third device holds ${texts(here)}`);
    await third.destroy();
    clearTimeout(guard);

    for (const failure of failures) console.error(`spread: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "spread",
      phase: "once",
      ops: writes,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      writes,
      reads,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.spread.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
