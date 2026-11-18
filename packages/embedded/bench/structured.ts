import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { EmbeddedError } from "../src/lib/error";
import { record } from "../src/lib/record";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Landing } from "../../../docs/spec/fields/disclosure.yaml";
import type { Conflicts } from "../../../docs/spec/fields/conflicts.yaml";
import type { Diff } from "../../../docs/spec/fields/kinds.yaml";
import type { Runs } from "../../../docs/spec/mutations/replay.yaml";

const reference = (name: string) => makeFunctionReference<"mutation">(`structured:${name}`);
const create = reference("create");
const snapshot = makeFunctionReference<"query">("structured:snapshot");
const held = makeFunctionReference<"query">("structured:held");

type Sheet = { name: string; title: string; blocks: (string | null)[] } | null;

/** One step a case draws: a device's write, or its going offline or coming back. */
type Step =
  | { device: number; kind: "offline" | "online" }
  | { device: number; kind: string; args: Record<string, Value> };

const WRITES = ["add", "add", "move", "type", "type", "retitle", "remove"] as const;

/**
 * The `structured` product check: concurrent block editing converges ({@link Conflicts},
 * {@link Diff}). Each case, from a seed of its own, draws 2 to 4 devices on the addon in this
 * process and `STEPS` steps over one sheet (`linear/convex/structured.ts`): blocks added at
 * a position of the body's `e.list(v.id("blocks"))`, moved, typed into and deleted, the sheet's
 * collaborative title retitled, and devices going offline (reopening their store with no
 * deployment) and coming back. No step waits for another device's write to land, so writes cross
 * in flight and offline. A device that goes offline after a page landed a row but before the
 * state of a field the page discloses of it did (a block another device just added, whose
 * snapshot install is a round trip after the page) holds that field disclosed but not loaded,
 * so a write on it offline is refused `EMBEDDED_PENDING` with nothing committed
 * ({@link Landing}): the check counts such a refusal as the law's outcome, and the same
 * refusal on an online device, which waits for the field instead, as red. No write leaves a
 * block's content empty, so a block answered `""`, by the deployment's own subscription or by a
 * device's watch, is a value no write wrote that a later answer swaps (Principles 1 and 4: a
 * seeded field is placed with its insert), and red. When every device is
 * back online and idle, every device must show what the deployment shows. A red case reports its
 * seed and its steps.
 *
 * Every wait, each step's mutation included, is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run
 * by `EMBEDDED_BENCH_GUARD_MS`; `EMBEDDED_STRUCTURED_SEEDS` (`2,5`) runs those cases alone. It
 * prints each case's devices and wall time as it ends, writes
 * `PREFIX.backend.SCALE.structured.json` and exits 1 when red.
 */
export class StructuredCheck {
  static readonly STEPS = 24;

  private state = 0;

  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { scale, out, guardMs } = this.setting;
    let at = "start";
    const verdict = new Verdict(out, scale, "structured");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${at}`),
      guardMs,
    );
    const started = performance.now();
    const cases = Math.max(4, Math.floor(scale / 20));
    const failures: string[] = [];
    const results: {
      seed: number;
      devices: number;
      steps: number;
      pending: number;
      ms: number;
      pass: boolean;
    }[] = [];
    at = "inserted";
    failures.push(...(await this.inserted()));
    const only = (process.env.EMBEDDED_STRUCTURED_SEEDS ?? "")
      .split(",")
      .filter(Boolean)
      .map(Number);
    for (let seed = 1; seed <= cases; seed += 1) {
      if (only.length > 0 && !only.includes(seed)) continue;
      at = `case ${seed}`;
      const begun = performance.now();
      const found = await this.case(seed);
      const result = {
        seed,
        devices: found.devices,
        steps: StructuredCheck.STEPS,
        pending: found.pending,
        ms: performance.now() - begun,
        pass: found.failures.length === 0,
      };
      results.push(result);
      failures.push(...found.failures);
      console.log(
        `structured case ${seed}: ${result.devices} devices, ${result.steps} steps, ${result.pending} refused pending offline, ${result.ms.toFixed(0)} ms, ${result.pass ? "pass" : "red"}`,
      );
    }
    const ended = performance.now();
    clearTimeout(guard);
    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "structured",
      phase: "once",
      ops: cases * StructuredCheck.STEPS,
      ms: ended - started,
      io: undefined,
      memory: { process: Footprint.read() },
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      cases: results,
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
    };
    for (const failure of failures) console.error(`structured: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.structured.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /**
   * A block placed offline and appended to through its index, both in the device's next push: the
   * append names, only in its held field, the row an earlier record of the call inserts, so it runs
   * after that record, and the text lands ({@link Runs}).
   */
  private async inserted(): Promise<string[]> {
    const { url, stores, settleMs } = this.setting;
    const run = crypto.randomUUID().slice(0, 8);
    const path = join(stores, `structured-${run}-inserted`, "store.db");
    const bounded = <T>(waited: Promise<T>): Promise<T | undefined> =>
      Promise.race([
        waited,
        new Promise<undefined>((resolve) => setTimeout(() => resolve(undefined), settleMs)),
      ]);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(create, { run, name: "sheet" });
    const holding = new Replica(path, url);
    await holding.open(true);
    holding.watch(held, { run }, () => undefined);
    const holds = await bounded(holding.until(snapshot, { run }, (sheet) => sheet !== null));
    await holding.close();
    const offline = new Replica(path, url);
    await offline.open(false);
    await offline.mutation(reference("place"), { run, content: "b" });
    await offline.mutation(reference("append"), { run, text: "x" });
    await offline.close();
    const device = new Replica(path, url);
    await device.open(true);
    const idle = (await bounded(device.idle().then(() => true))) === true;
    const state = JSON.stringify(device.state()).slice(0, 300);
    const there = record(await hosted.query(held, { run }));
    await device.destroy();
    const blocks = there?.["blocks"];
    const content = JSON.stringify(
      Array.isArray(blocks) ? blocks.map((row) => record(row)?.["content"]) : blocks,
    );
    console.log(
      `structured inserted: a block placed and appended to offline, one push: idle ${idle}, the deployment's content ${content}`,
    );
    const failures: string[] = [];
    if (holds === undefined) failures.push("inserted: the device never held the sheet");
    if (!idle) failures.push(`inserted: the device never went idle: ${state}`);
    if (content !== JSON.stringify(["bx"]))
      failures.push(`inserted: the deployment shows ${JSON.stringify(there)}`);
    return failures;
  }

  /** A uniform draw below `bound` from the case's seed (mulberry32). */
  private draw(bound: number): number {
    this.state = (this.state + 0x6d2b79f5) | 0;
    let t = this.state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return Math.floor((((t ^ (t >>> 14)) >>> 0) / 4294967296) * bound);
  }

  private async case(
    seed: number,
  ): Promise<{ devices: number; pending: number; failures: string[] }> {
    const { url, stores, settleMs } = this.setting;
    this.state = seed;
    const count = 2 + this.draw(3);
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(create, { run, name: "sheet" });
    const paths = Array.from({ length: count }, (_, device) =>
      join(stores, `structured-${run}-${device}`, "store.db"),
    );
    const devices = paths.map((path) => new Replica(path, url));
    const online = devices.map(() => true);
    const stops: (() => void)[] = devices.map(() => () => {});
    const bounded = <T>(waited: Promise<T>): Promise<T | undefined> =>
      Promise.race([
        waited,
        new Promise<undefined>((resolve) => setTimeout(() => resolve(undefined), settleMs)),
      ]);
    const reopen = async (device: number, replicating: boolean) => {
      await devices[device]?.close();
      const replica = new Replica(paths[device] ?? "", url);
      await replica.open(replicating);
      devices[device] = replica;
      online[device] = replicating;
      if (replicating) replica.watch(held, { run }, () => undefined);
      stops[device] = replicating
        ? replica.watch(snapshot, { run }, blank(`device ${device}`))
        : () => {};
    };
    const failures: string[] = [];
    let pending = 0;
    const blanked = new Set<string>();
    const blank = (by: string) => (answer: unknown) => {
      const blocks = record(answer)?.["blocks"];
      if (blanked.has(by) || !Array.isArray(blocks) || !blocks.includes("")) return;
      blanked.add(by);
      failures.push(
        `seed ${seed}: ${by} answered a block "" no write wrote: ${JSON.stringify(answer)}`,
      );
    };
    const watcher = new ConvexClient(url);
    const unwatch = watcher.onUpdate(snapshot, { run }, blank("the deployment"));
    for (const device of devices.keys()) {
      await reopen(device, true);
      const reached = await bounded(
        devices[device]?.until<Sheet>(snapshot, { run }, (sheet) => sheet !== null) ??
          Promise.resolve(undefined),
      );
      if (reached === undefined)
        failures.push(`seed ${seed}: device ${device} never held the sheet`);
    }
    if (failures.length > 0) return { devices: count, pending, failures };

    const steps: Step[] = [];
    for (let step = 0; step < StructuredCheck.STEPS; step += 1) {
      const device = this.draw(count);
      const roll = this.draw(10);
      if (roll === 0) steps.push({ device, kind: online[device] ? "offline" : "online" });
      else {
        const kind = WRITES[this.draw(WRITES.length)] ?? "add";
        const text = "abc".charAt(this.draw(3)).repeat(1 + this.draw(3));
        const args: Record<string, Value> =
          kind === "add"
            ? { run, at: this.draw(6), content: text }
            : kind === "move"
              ? { run, from: this.draw(6), to: this.draw(6) }
              : kind === "type"
                ? { run, index: this.draw(6), at: this.draw(4), text }
                : kind === "retitle"
                  ? { run, at: this.draw(4), text }
                  : { run, index: this.draw(6) };
        steps.push({ device, kind, args });
      }
      const drawn = steps[steps.length - 1];
      if (drawn === undefined) continue;
      if (drawn.kind === "offline" || drawn.kind === "online") {
        await reopen(device, drawn.kind === "online");
        continue;
      }
      if (!("args" in drawn)) continue;
      try {
        const answered = await bounded(
          (devices[device]?.mutation(reference(drawn.kind), drawn.args) ?? Promise.resolve()).then(
            () => true,
          ),
        );
        if (answered === undefined)
          failures.push(
            `seed ${seed}: step ${step} ${drawn.kind} on device ${device} never answered: ${JSON.stringify(devices[device]?.state()).slice(0, 300)}`,
          );
      } catch (error) {
        if (
          !online[device] &&
          error instanceof EmbeddedError &&
          error.code === "EMBEDDED_PENDING"
        ) {
          pending += 1;
          continue;
        }
        failures.push(
          `seed ${seed}: step ${step} ${drawn.kind} on device ${device} failed: ${String(error).slice(0, 200)}`,
        );
      }
    }
    for (const device of devices.keys()) if (!online[device]) await reopen(device, true);
    for (const [device, replica] of devices.entries())
      if ((await bounded(replica.idle().then(() => true))) === undefined)
        failures.push(
          `seed ${seed}: device ${device} never went idle: ${JSON.stringify(replica.state()).slice(0, 300)}`,
        );
    const there = (await hosted.query(snapshot, { run })) as Sheet;
    const want = JSON.stringify(there);
    for (const [device, replica] of devices.entries()) {
      const seen = await bounded(
        replica.until<Sheet>(snapshot, { run }, (sheet) => JSON.stringify(sheet) === want),
      );
      if (seen === undefined)
        failures.push(
          `seed ${seed}: device ${device} shows ${JSON.stringify(await bounded(replica.query(snapshot, { run })))} where the deployment shows ${want}`,
        );
    }
    if (failures.length > 0)
      failures.push(
        `seed ${seed}: ${count} devices, steps ${JSON.stringify(
          steps.map((step) =>
            "args" in step
              ? { device: step.device, kind: step.kind, ...step.args, run: undefined }
              : step,
          ),
        )}`,
      );
    unwatch();
    await watcher.close();
    for (const [device, replica] of devices.entries()) {
      stops[device]?.();
      await replica.destroy();
    }
    return { devices: count, pending, failures };
  }
}
