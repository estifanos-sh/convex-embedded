import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import { ResetCheck } from "./reset";
import type { Setting } from "./search";
import type { Kept } from "../../../docs/spec/storage/outbox.md";
import type { Adopted, Epoch, Foreign } from "../../../docs/spec/sync/reset.md";

const seed = makeFunctionReference<"mutation">("resets:seed");
const edit = makeFunctionReference<"mutation">("resets:edit");
const rows = makeFunctionReference<"query">("resets:whole");
const insertIssues = makeFunctionReference<"mutation">("local/linear:insertIssues");
const issue = makeFunctionReference<"query">("local/linear:get");

/** How many writes the device makes offline, which its outbox carries to the other deployment. */
const OFFLINE = 3;

type Kinds = { run: string; text: string; count: number };

/**
 * The `foreign` product check: {@link Epoch}, Principles 3 and 5, on a Node device against two
 * private backends of the bench's application, `A` (the race's, emptied first: a push naming no
 * epoch is a first epoch's alone, {@link Adopted}) and `B` (`foreign`), each holding state of its own.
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
 * it empties: read offline, a query it held on B and no one subscribes again answers nothing,
 * as only the emptying takes its rows, and the device-only row it wrote stands ({@link Kept}).
 *
 * Last, a store whose every identity answer on A named no epoch ({@link Foreign}) holds a row it
 * wrote there, makes {@link OFFLINE} writes offline and opens against B: it empties as for
 * another epoch, each offline write landing on B once, its held query of A answering nothing
 * offline and its device-only row standing.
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
    await ResetCheck.fresh();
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
        .hold(rows, { run: before }, (answer) => texts(answer).includes("on fresh b"))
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
    await first.online(false);
    const leftFresh = texts(await first.query(rows, { run: before }));
    await first.destroy();
    if (heldFresh !== true) failures.push("before: the device never held its row on fresh B");
    if (leftFresh.length > 0)
      failures.push(
        `before: the store that read fresh B before its first stamp, opened against A, still answers ${JSON.stringify(leftFresh)} offline: it met no epoch`,
      );
    if (!keptFresh)
      failures.push("before: the emptying lost the device-only row the store wrote on fresh B");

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
    await device.destroy();

    stage = "unstamped";
    const unstamped = `${run}:unstamped`;
    const unstampedPath = join(stores, `foreign-${run}`, "unstamped.db");
    let held = new Replica(unstampedPath, url, { speaks: "unstamped" });
    await held.open(true);
    const [unstampedLocal] = (await held.mutation(insertIssues, {
      rows: [
        {
          key: `foreign-${run}-unstamped`,
          team: "t",
          state: "s",
          assignee: "a",
          priority: 1,
          sortOrder: 1,
          title: "of unstamped a",
          description: "",
          createdAt: 0,
          updatedAt: 0,
        },
      ],
    })) as string[];
    await held.mutation(seed, { run: unstamped, n: 0, text: "on unstamped a" });
    held.watch(rows, { run: unstamped }, () => {});
    const dormant = `${unstamped}:dormant`;
    await onA.mutation(seed, { run: dormant, n: 0, text: "of a" });
    const heldDormant = await bounded(
      "a row of A's own to reach the device",
      held
        .hold(rows, { run: dormant }, (answer) => texts(answer).includes("of a"))
        .then(() => true),
    );
    const heldUnstamped = await bounded(
      "the row written on A unstamped to reach the device's watch",
      held
        .hold(rows, { run: unstamped }, (answer) => texts(answer).includes("on unstamped a"))
        .then(() => true),
    );
    const settledUnstamped = await bounded(
      "the device to settle on A unstamped",
      held.idle().then(() => true),
    );
    if (settledUnstamped !== true)
      failures.push(
        `unstamped: unsettled on A: ${JSON.stringify(held.state())}; ${held.fault ?? "no fault"}; ${await held.stall()}`,
      );
    const unstampedTampered = await held.tamper(null);
    if (unstampedTampered === 0)
      failures.push("unstamped: no identity answer on A was tampered to name no epoch");
    await held.online(false);
    const unstampedRows = await onA.query(rows, { run: unstamped });
    const unstampedIds = (Array.isArray(unstampedRows) ? unstampedRows : []).flatMap((row) => {
      const id = record(row)?._id;
      return typeof id === "string" ? [id] : [];
    });
    let unstampedHeld = 0;
    for (const id of unstampedIds) if (await held.holds("kinds", id)) unstampedHeld += 1;
    console.log(
      `foreign: unstamped starts with ${unstampedHeld} of ${unstampedIds.length} rows held`,
    );
    await held.mutation(edit, { run: unstamped, suffix: " edited offline" });
    for (const [n, text] of offline.entries())
      await held.mutation(seed, { run: unstamped, n: n + 1, text });
    await held.close();
    held = new Replica(unstampedPath, this.foreign);
    await held.open(true);
    const refusals = new Set<string>();
    let dials = 0;
    let dialed = false;
    void held.reach((state) => {
      if (state.session.isWebSocketConnected && !dialed) dials += 1;
      dialed = state.session.isWebSocketConnected;
      const text = JSON.stringify(state);
      for (const code of text.match(/capability[A-Z][a-z]+|EMBEDDED_[A-Z_]+/g) ?? [])
        refusals.add(code);
      return false;
    });
    held.watch(rows, { run: unstamped }, () => {});
    const idleUnstamped = await bounded(
      "the device that read no epoch on A to settle on B",
      held.idle().then(() => true),
    );
    const landedUnstamped = texts(await onB.query(rows, { run: unstamped }));
    const keptUnstamped = (await held.query(issue, { id: unstampedLocal })) !== null;
    const unstampedState = held.state();
    const unstampedFault = held.fault ?? held.refused;
    await held.online(false);
    const leftUnstamped = texts(await held.query(rows, { run: dormant }));
    await held.destroy();
    clearTimeout(guard);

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

    if (heldUnstamped !== true)
      failures.push("unstamped: the device never held its row on A unstamped");
    if (idleUnstamped !== true)
      failures.push(
        `unstamped: the device never settled on B (${unstampedFault ?? "no fault"}): ${JSON.stringify(unstampedState)}`,
      );
    if (heldDormant !== true) failures.push("unstamped: the device never held A's own row");
    if (leftUnstamped.length > 0)
      failures.push(
        `unstamped: the store that read no epoch on A, opened against B, still answers ${JSON.stringify(leftUnstamped)} offline: it met no epoch`,
      );
    if (!keptUnstamped)
      failures.push("unstamped: the emptying lost the device-only row the store wrote on A");
    if (dials > 2)
      failures.push(`unstamped: the device connected ${dials} times on B, not at most 2`);
    if (refusals.size > 0)
      failures.push(`unstamped: replication on B reported ${JSON.stringify([...refusals])}`);
    if (JSON.stringify(landedUnstamped) !== JSON.stringify(expected))
      failures.push(
        `unstamped: B holds ${JSON.stringify(landedUnstamped)}, not each offline write once (${JSON.stringify(expected)})`,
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
      landed: { b: landedB, a: landedA, unstamped: landedUnstamped },
      unstamped: {
        tampered: unstampedTampered,
        kept: keptUnstamped,
        left: leftUnstamped,
        refusals: [...refusals],
        connects: dials,
      },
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
