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
const gated = makeFunctionReference<"query">("watch:gated");

const BODY = 200;

type Json = Record<string, unknown>;

/**
 * The `watch` product check: docs/laws/pages.md (Cost) on one device. It holds one page of
 * `scale` rows, the deployment changes each row once, and the device waits for each change before
 * the next, so every change is its own transition. A watch must send the body of the row that
 * changed and no other: the row bytes it sent grow with the changes, not with their square.
 *
 * Then docs/laws/pages.md (refusals) and Principle 3: the deployment refuses the page while it is
 * reachable, and the device writes `operations` rows of its own, each settled, so its session
 * stays busy with events while the page stays refused. A refused page is asked again only on its
 * event, as Convex's client never retries a failed query: no page read goes out until the
 * deployment answers the page again, and exactly one, the re-run that reads it whole, after.
 */
export class WatchCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "watch");
    const guard = setTimeout(() => verdict.fail("the watch check stalled past its guard"), guardMs);
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: scale, bytes: BODY });
    let bodies = 0;
    let bytes = 0;
    let reads = 0;
    const device = new Replica(join(stores, `watch-${run}.db`), url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
            const [first] = (change.args as Json[] | undefined) ?? [];
            const request = first?.request as Json | undefined;
            if (request?.kind === "open" || request?.kind === "rerun") reads += 1;
          }
        },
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
    const bodiesSent = bodies;
    const bodyBytesSent = bytes;

    const control = `${run}:ctl`;
    await hosted.mutation(seed, { run: control, count: 1, bytes: BODY });
    let refused = (): void => {};
    const refusal = new Promise<void>((resolve) => (refused = resolve));
    const held = device.watch(
      gated,
      args,
      () => {},
      () => refused(),
    );
    await device.until<unknown[]>(gated, args, (answer) => answer.length === scale);
    await device.idle();
    await hosted.mutation(bump, { run: control, n: 0, body: "refuse" });
    await refusal;
    reads = 0;
    const side = `${run}:side`;
    for (let n = 0; n < operations; n += 1) {
      await device.mutation(seed, { run: side, count: 1, bytes: BODY, from: n });
      await device.idle();
    }
    const readsWhileRefused = reads;
    reads = 0;
    await hosted.mutation(bump, { run: control, n: 0, body: "open" });
    await device.until<unknown[]>(gated, args, (answer) => answer.length === scale);
    await device.idle();
    const readsAfterEvent = reads;
    held();
    await device.close();
    clearTimeout(guard);
    const failures = [
      ...(readsWhileRefused === 0
        ? []
        : [`a refused page was read ${readsWhileRefused} times before its event`]),
      ...(readsAfterEvent === 1
        ? []
        : [`a refused page was read ${readsAfterEvent} times after its event, not once`]),
    ];
    const report = {
      browser: "node",
      rows: [],
      scale,
      body: BODY,
      changes: scale,
      bodiesSent,
      bodyBytesSent,
      refusedWrites: operations,
      readsWhileRefused,
      readsAfterEvent,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.watch.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    if (failures.length > 0) {
      console.error(`check watch: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }
}
