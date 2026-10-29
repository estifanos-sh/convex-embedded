import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Adopted, Epoch } from "../../../docs/spec/sync/reset.md";

const seed = makeFunctionReference<"mutation">("resets:seed");
const edit = makeFunctionReference<"mutation">("resets:edit");
const rows = makeFunctionReference<"query">("resets:rows");
const insertIssues = makeFunctionReference<"mutation">("local/linear:insertIssues");
const issue = makeFunctionReference<"query">("local/linear:get");

/** How many writes the device makes offline, which its outbox carries to the other deployment. */
const OFFLINE = 3;

type Kinds = { run: string; text: string; count: number };

/**
 * The `foreign` product check: {@link Epoch}, Principles 3 and 5, on a Node device against two
 * private backends of the bench's application, `A` (the race's) and `B` (`foreign`), each holding
 * state of its own.
 *
 * A device holding a row it wrote on A, and the feed of its collaborative fields, makes
 * {@link OFFLINE} writes offline, then opens the same store against B, as an application pointed
 * at another deployment does. B's state is another epoch: the store empties and its outbox
 * replays, so each offline write lands on B once and A's row reaches B never; the device goes
 * online and idle, its watch answering B's rows, and connects at most twice (its first connection
 * and the one after the reopen), never again while it settles, a write after and a hosted edit of
 * B's reach it.
 *
 * Before that, while B is fresh, a store first replicates B, reading its state before the first
 * stamp, and its own write stamps it ({@link Adopted}); opened against A, whose epoch is another,
 * it empties: the device-only row it wrote while it replicated B is gone.
 */
export class ForeignCheck {
  constructor(
    private readonly setting: Setting,
    private readonly foreign: string,
  ) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "before";
    const guard = setTimeout(() => {
      console.error(
        `foreign: stalled past its guard at ${stage}, after ${JSON.stringify(failures)}`,
      );
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const path = join(stores, `foreign-${run}`, "device.db");
    const onA = new ConvexHttpClient(url);
    const onB = new ConvexHttpClient(this.foreign);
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
    const texts = (held: unknown): string[] =>
      (Array.isArray(held) ? (held as Kinds[]) : []).map((row) => row.text).sort();

    const before = `${run}:before`;
    const beforePath = join(stores, `foreign-${run}`, "before.db");
    let first = new Replica(beforePath, this.foreign);
    await first.open(true);
    const [local] = (await first.mutation(insertIssues, {
      rows: [
        {
          key: `foreign-${run}`,
          team: "t",
          state: "s",
          assignee: "a",
          priority: 1,
          sortOrder: 1,
          title: "of fresh b",
          description: "",
          createdAt: 0,
          updatedAt: 0,
        },
      ],
    })) as string[];
    await first.mutation(seed, { run: before, n: 0, text: "on fresh b" });
    const heldFresh = await bounded(
      "the row written on fresh B to reach the device's watch",
      first
        .until(rows, { run: before }, (answer) => texts(answer).includes("on fresh b"))
        .then(() => true),
    );
    await bounded(
      "the device to settle on fresh B",
      first.idle().then(() => true),
    );
    await first.close();
    first = new Replica(beforePath, url);
    await first.open(true);
    await bounded(
      "the device first on fresh B to settle on A",
      first.idle().then(() => true),
    );
    const keptFresh = (await first.query(issue, { id: local })) !== null;
    await first.destroy();
    if (heldFresh !== true) failures.push("before: the device never held its row on fresh B");
    if (keptFresh)
      failures.push(
        `before: the store that read fresh B before its first stamp, opened against A, keeps the device-only row it wrote there`,
      );

    stage = "open";
    // B holds state of its own before the device meets it: its component is stamped.
    await onB.mutation(seed, { run: `${run}:b`, n: 0, text: "b's own" });

    let device = new Replica(path, url);
    await device.open(true);
    await device.mutation(seed, { run, n: 0, text: "on a" });
    const heldA = await bounded(
      "the row written on A to reach the device's watch",
      device.until(rows, { run }, (answer) => texts(answer).includes("on a")).then(() => true),
    );
    await bounded(
      "the device to settle on A",
      device.idle().then(() => true),
    );
    await device.close();

    stage = "offline";
    device = new Replica(path, url);
    await device.open(false);
    const offline = Array.from({ length: OFFLINE }, (_, n) => `offline ${n}`);
    for (const [n, text] of offline.entries()) await device.mutation(seed, { run, n: n + 1, text });
    await device.close();

    stage = "foreign";
    device = new Replica(path, this.foreign);
    await device.open(true);
    let connects = 0;
    let connected = false;
    void device.reach((state) => {
      if (state.session.isWebSocketConnected && !connected) connects += 1;
      connected = state.session.isWebSocketConnected;
      return false;
    });
    let shown: string[] = [];
    device.watch(rows, { run }, (answer) => (shown = texts(answer)));
    const idle = await bounded(
      "the device to settle on B",
      device.idle().then(() => true),
    );
    const landedB = texts(await onB.query(rows, { run }));
    const landedA = texts(await onA.query(rows, { run }));
    const settledConnects = connects;

    stage = "after";
    await device.mutation(seed, { run, n: OFFLINE + 1, text: "online" });
    await bounded(
      "the write after to settle on B",
      device.idle().then(() => true),
    );
    const edited =
      landedB.length === 0
        ? undefined
        : await onB.mutation(edit, { run, suffix: "!" }).then(() =>
            bounded(
              "B's hosted edit to reach the device",
              device
                .until(rows, { run }, (answer) => texts(answer).some((text) => text.endsWith("!")))
                .then(() => true),
            ),
          );
    const finalB = texts(await onB.query(rows, { run }));
    const finalDevice = texts(await device.query(rows, { run }));
    const state = device.state();
    const fault = device.fault;
    clearTimeout(guard);
    await device.destroy();

    const expected = [...offline].sort();
    if (heldA !== true) failures.push("open: the device never held its row on A");
    if (idle !== true)
      failures.push(
        `foreign: the device never settled (${fault ?? "no fault"}): ${JSON.stringify(state)}`,
      );
    if (JSON.stringify(landedB) !== JSON.stringify(expected))
      failures.push(
        `foreign: B holds ${JSON.stringify(landedB)}, not each offline write once (${JSON.stringify(expected)})`,
      );
    if (JSON.stringify(landedA) !== JSON.stringify(["on a"]))
      failures.push(`foreign: A holds ${JSON.stringify(landedA)}, not its own row alone`);
    if (settledConnects > 2)
      failures.push(
        `foreign: the device connected ${settledConnects} times settling, not at most 2`,
      );
    if (connects !== settledConnects)
      failures.push(
        `after: the device connected ${connects - settledConnects} more times after it settled`,
      );
    if (edited !== true) failures.push("after: B's hosted edit never reached the device");
    if (JSON.stringify(finalDevice) !== JSON.stringify(finalB))
      failures.push(
        `after: the device shows ${JSON.stringify(finalDevice)}, B ${JSON.stringify(finalB)}`,
      );

    for (const failure of failures) console.error(`foreign: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "foreign",
      phase: "once",
      ops: OFFLINE + 1,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      landed: { b: landedB, a: landedA },
      connects: { settled: settledConnects, total: connects },
      shown,
      final: { b: finalB, device: finalDevice },
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check foreign: ${JSON.stringify({ ...report, rows: undefined })}`);
    if (out !== undefined) {
      const file = `${out}.backend.${scale}.foreign.json`;
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
