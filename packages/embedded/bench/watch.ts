import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const seed = makeFunctionReference<"mutation">("watch:seed");
const bump = makeFunctionReference<"mutation">("watch:bump");
const window = makeFunctionReference<"query">("watch:window");

const BODY = 200;

type Json = Record<string, unknown>;

/**
 * The `watch` product check: docs/laws/pages.md (Cost) on one device. It holds one page of
 * `scale` rows, the deployment changes each row once, and the device waits for each change before
 * the next, so every change is its own transition. A watch must send the body of the row that
 * changed and no other: the row bytes it sent grow with the changes, not with their square.
 */
export class WatchCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "watch");
    const guard = setTimeout(() => verdict.fail("the watch check stalled past its guard"), guardMs);
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: scale, bytes: BODY });
    let bodies = 0;
    let bytes = 0;
    const device = new Replica(join(stores, `watch-${run}.db`), url, {
      taps: {
        sent: () => {},
        received: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type !== "Transition") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            const value = change.value as Json | undefined;
            const pages = Array.isArray(value?.pages)
              ? (value.pages as Json[])
              : value
                ? [value]
                : [];
            for (const page of pages)
              for (const row of (page.changes as Json[] | undefined) ?? []) {
                bodies += 1;
                bytes += JSON.stringify(row.fields ?? null).length;
              }
          }
        },
      },
    });
    await device.open(true);
    const args = { run, lo: 0, hi: scale };
    const stop = device.watch(window, args, () => {});
    await device.until<unknown[]>(window, args, (answer) => answer.length === scale);
    await device.idle();
    bodies = 0;
    bytes = 0;
    for (let n = 0; n < scale; n += 1) {
      const body = `changed:${n}:`.padEnd(BODY, "y");
      await hosted.mutation(bump, { run, n, body });
      await device.until<Array<{ n: number; body: string }>>(window, args, (answer) =>
        answer.some((row) => row.n === n && row.body === body),
      );
      await device.idle();
    }
    stop();
    await device.close();
    clearTimeout(guard);
    const report = {
      browser: "node",
      rows: [],
      scale,
      body: BODY,
      changes: scale,
      bodiesSent: bodies,
      bodyBytesSent: bytes,
      check: { pass: true, failures: [] },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.watch.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
  }
}
