import { execFile } from "node:child_process";
import { mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { promisify } from "node:util";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import type { Kept } from "../../../docs/spec/storage/outbox.md";
import type { Diverged } from "../../../docs/spec/sync/drift.yaml";

const seed = makeFunctionReference<"mutation">("resets:seed");
const edit = makeFunctionReference<"mutation">("resets:edit");
const rows = makeFunctionReference<"query">("resets:whole");
const insertIssues = makeFunctionReference<"mutation">("local/linear:insertIssues");
const issue = makeFunctionReference<"query">("local/linear:get");

const BEFORE = ["1", "2", "3"];
const AFTER = ["a", "b", "c", "d", "e"];

type Kinds = { run: string; text: string };

/** The `diverged` product check: {@link Diverged}, {@link Kept} (`bench/SPEC.md`). */
export class DivergedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    const { EMBEDDED_BENCH_PROJECT: project, EMBEDDED_BENCH_CONVEX: convex } = process.env;
    if (project === undefined || convex === undefined)
      throw new Error("the diverged check needs EMBEDDED_BENCH_PROJECT and EMBEDDED_BENCH_CONVEX");
    let stage = "open";
    const guard = setTimeout(() => {
      console.error(
        `diverged: stalled past its guard at ${stage}, after ${JSON.stringify(failures)}`,
      );
      process.exit(1);
    }, guardMs);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    const path = join(stores, `diverged-${run}`, "device.db");
    const snapshot = join(stores, `diverged-${run}`, "export.zip");
    const hosted = new ConvexHttpClient(url);
    const cli = async (args: string[]): Promise<void> => {
      await promisify(execFile)(convex, args, { cwd: project, env: process.env });
    };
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
    const text = (held: unknown): string | undefined =>
      Array.isArray(held) ? (held as Kinds[])[0]?.text : undefined;

    await hosted.mutation(seed, { run, n: 0, text: "v" });
    let device = new Replica(path, url);
    await device.open(true);
    const [local] = (await device.mutation(insertIssues, {
      rows: [
        {
          key: `diverged-${run}`,
          team: "t",
          state: "s",
          assignee: "a",
          priority: 1,
          sortOrder: 1,
          title: "device only",
          description: "",
          createdAt: 0,
          updatedAt: 0,
        },
      ],
    })) as string[];
    device.watch(rows, { run }, () => {});
    await bounded(
      "the seeded text to reach the device",
      device.until(rows, { run }, (answer) => text(answer) === "v").then(() => true),
    );
    const unsent = `${run}:unsent`;
    const unsentPath = join(stores, `diverged-${run}`, "unsent.db");
    await hosted.mutation(seed, { run: unsent, n: 0, text: "v" });
    let writer = new Replica(unsentPath, url);
    await writer.open(true);
    writer.watch(rows, { run: unsent }, () => {});
    await bounded(
      "the seeded text to reach the writing device",
      writer.until(rows, { run: unsent }, (answer) => text(answer) === "v").then(() => true),
    );

    stage = "export";
    mkdirSync(dirname(snapshot), { recursive: true });
    rmSync(snapshot, { force: true });
    await cli(["export", "--path", snapshot]);

    stage = "before";
    for (const suffix of BEFORE) await device.mutation(edit, { run, suffix });
    const held = `v${BEFORE.join("")}`;
    const undone = `${run}:undone`;
    await hosted.mutation(seed, { run: undone, n: 0, text: "undone" });
    const heldUndone = await bounded(
      "a row the restore takes to reach the device",
      device.hold(rows, { run: undone }, (answer) => text(answer) === "undone").then(() => true),
    );
    const tookBefore = await bounded(
      "the edits before the restore to reach the device",
      device.until(rows, { run }, (answer) => text(answer) === held).then(() => true),
    );
    await bounded(
      "the device to settle before the restore",
      device.idle().then(() => true),
    );
    await device.close();
    await writer.mutation(edit, { run: unsent, suffix: "1" });
    await bounded(
      "the writing device to settle before the restore",
      writer.idle().then(() => true),
    );
    await writer.online(false);
    await writer.replication((state) => state.status !== "online");
    await writer.mutation(edit, { run: unsent, suffix: "2" });
    await writer.close();

    stage = "restore";
    await cli(["import", snapshot, "--replace-all", "-y"]);
    const restored = text(await hosted.query(rows, { run }));
    for (const suffix of AFTER) await hosted.mutation(edit, { run, suffix });
    const expected = `v${AFTER.join("")}`;
    const deployment = text(await hosted.query(rows, { run }));

    stage = "reopen";
    device = new Replica(path, url);
    await device.open(true);
    let connects = 0;
    let connected = false;
    void device.reach((state) => {
      if (state.session.isWebSocketConnected && !connected) connects += 1;
      connected = state.session.isWebSocketConnected;
      return false;
    });
    const shown: string[] = [];
    device.watch(rows, { run }, (answer) => {
      const now = text(answer);
      if (now !== undefined && shown.at(-1) !== now) shown.push(now);
    });
    const converged = await bounded(
      "the device to show the restored deployment's text",
      device.until(rows, { run }, (answer) => text(answer) === expected).then(() => true),
    );
    await bounded(
      "the device to settle after the restore",
      device.idle().then(() => true),
    );
    const kept = (await device.query(issue, { id: local })) !== null;
    const final = text(await device.query(rows, { run }));
    const state = device.state();
    const fault = device.fault;
    await device.online(false);
    const left = text(await device.query(rows, { run: undone }));
    await device.destroy();

    stage = "unsent";
    writer = new Replica(unsentPath, url);
    await writer.open(true);
    writer.watch(rows, { run: unsent }, () => {});
    await bounded(
      "the unsent write to land on the restored deployment",
      writer.until(rows, { run: unsent }, (answer) => text(answer) === "v2").then(() => true),
    );
    await bounded(
      "the writing device to settle after the restore",
      writer.idle().then(() => true),
    );
    await writer.destroy();
    const replayed = text(await hosted.query(rows, { run: unsent }));
    rmSync(snapshot, { force: true });
    clearTimeout(guard);

    if (tookBefore !== true) failures.push("before: the device never held the edited text");
    if (restored !== "v")
      failures.push(`restore: the deployment reads ${JSON.stringify(restored)}, not "v"`);
    if (deployment !== expected)
      failures.push(`restore: the deployment reads ${JSON.stringify(deployment)}, not ${expected}`);
    if (converged !== true)
      failures.push(
        `reopen: the device never showed ${expected} (${fault ?? "no fault"}): ${JSON.stringify(state)}`,
      );
    if (final !== expected)
      failures.push(`reopen: the device reads ${JSON.stringify(final)}, not ${expected}`);
    if (heldUndone !== true)
      failures.push("before: the device never held the row the restore took");
    if (left !== undefined)
      failures.push(
        `reopen: the store still answers ${JSON.stringify(left)} offline: it met no epoch on \`diverged\``,
      );
    if (!kept) failures.push("reopen: the emptying lost the store's device-only row");
    if (replayed !== "v2")
      failures.push(`unsent: the deployment reads ${JSON.stringify(replayed)}, not "v2"`);
    if (shown.some((now) => now !== held && now !== expected))
      failures.push(`reopen: the watch showed ${JSON.stringify(shown)}, a text of neither history`);
    if (connects > 2)
      failures.push(`reopen: the device connected ${connects} times, not at most 2`);

    for (const failure of failures) console.error(`diverged: ${failure}`);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "diverged",
      phase: "once",
      ops: BEFORE.length + AFTER.length,
      ms: performance.now() - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      scale,
      texts: { held, restored, deployment, final, shown },
      kept,
      left,
      replayed,
      connects,
      check: { pass: failures.length === 0, failures },
    };
    console.log(`check diverged: ${JSON.stringify({ ...report, rows: undefined })}`);
    if (out !== undefined) {
      const file = `${out}.backend.${scale}.diverged.json`;
      mkdirSync(dirname(file), { recursive: true });
      writeFileSync(file, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
