import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { type FunctionReference, makeFunctionReference } from "convex/server";
import type { Value } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Load, Nested } from "../../../docs/spec/runtime/meta.yaml";
import type { Join } from "../../../docs/spec/mutations/nested.yaml";

const seed = makeFunctionReference<"mutation">("nests:seed");
const fan = makeFunctionReference<"mutation">("nests:fan");
const large = makeFunctionReference<"mutation">("nests:large");
const list = makeFunctionReference<"query">("nests:list");
const get = makeFunctionReference<"query">("nests:get");

type Nest = { n: number; body: string; spent?: Record<string, number> };

/** The nested calls of the smaller scale; the larger makes ten times as many. */
const CALLS = Number(process.env.EMBEDDED_NESTED_CALLS ?? 4);
/** What the deployment's run spends, counted as Convex counts it, at each scale. */
const METRICS = [
  "databaseQueries",
  "documentsRead",
  "documentsWritten",
  "bytesRead",
  "bytesWritten",
];
/** A linear cost grows 10x from one scale to the next and a quadratic 100x; past this is red. */
const LINEAR = 20;
/** The large probe's rows: each a text of `TEXT` characters, the first `WRITTEN` written. */
const ROWS = Number(process.env.EMBEDDED_NESTED_ROWS ?? 10);
const WRITTEN = Number(process.env.EMBEDDED_NESTED_WRITTEN ?? 6);
const TEXT = Number(process.env.EMBEDDED_NESTED_TEXT ?? 1_000_000);

/**
 * The `nested` product check: {@link Join}, {@link Nested} and {@link Load}, against the private backend `run.ts --venue backend` deployed the
 * bench's application to, with one device on the addon in this process.
 *
 * 1. `scale`: a device runs `nests:fan`, whose nested calls each write a row of their own, at
 *    `CALLS` and ten times as many calls; the deployment's run of its record writes what its
 *    transaction had spent, as Convex counts it, once the calls returned. Each metric must grow
 *    at most `LINEAR` times from one scale to the next: a call costs what it writes and reads,
 *    never the record or the ledger before it.
 * 2. `large`: `ROWS` texts of `TEXT` characters each, which a device holds and whose run reads
 *    them all, writes `WRITTEN` of them and then calls a nested mutation: what the run's replay,
 *    its ledger and its read-ahead `B` hold together is past Convex's 16 MiB of a function's
 *    arguments, which the nested call never carries, so the record lands.
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`.
 * It writes `PREFIX.backend.SCALE.nested.json` and exits 1 when red.
 */
export class NestedCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "nested");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const device = new Replica(join(stores, `nested-${crypto.randomUUID().slice(0, 8)}.db`), url);
    await device.open(true);
    const watcher = new ConvexClient(url);
    const settled = async <T>(
      run: string,
      query: FunctionReference<"query">,
      args: Record<string, Value>,
      done: (answer: T) => boolean,
    ): Promise<T | undefined> => {
      let last: T | undefined;
      let stop = () => {};
      const ok = await Promise.race([
        new Promise<true>((resolve) => {
          stop = watcher.onUpdate(query, args, (answer: T) => {
            last = answer;
            if (done(answer)) resolve(true);
          });
        }),
        new Promise<false>((resolve) => setTimeout(() => resolve(false), settleMs)),
      ]);
      stop();
      if (!ok) failures.push(`${run}: the deployment's rows did not settle within ${settleMs} ms`);
      return last;
    };
    const held = (query: FunctionReference<"query">, args: Record<string, Value>) =>
      Promise.race([
        device.until(query, args, (answer) => answer !== null && answer !== undefined),
        new Promise((resolve) => setTimeout(resolve, settleMs)),
      ]);

    const spent: Record<string, number>[] = [];
    for (const calls of [CALLS, 10 * CALLS]) {
      const run = `fan-${calls}-${crypto.randomUUID().slice(0, 8)}`;
      stage = `scale ${calls}`;
      await hosted.mutation(seed, { run, from: 0, count: calls, body: "a" });
      await held(list, { run });
      await device.mutation(fan, { run });
      const rows = await settled<Nest[]>(
        run,
        list,
        { run },
        (rows) => rows.every(({ body }) => body === "a!") && rows[0]?.spent !== undefined,
      );
      spent.push(rows?.[0]?.spent ?? {});
    }
    const [low, high] = spent;
    const ratios: Record<string, number> = {};
    for (const metric of METRICS) {
      const ratio = (high?.[metric] ?? 0) / Math.max(1, low?.[metric] ?? 0);
      ratios[metric] = Math.round(ratio * 10) / 10;
      if (ratio > LINEAR)
        failures.push(
          `scale: ${metric} grew ${ratios[metric]}x from ${CALLS} nested calls to ${10 * CALLS}`,
        );
    }

    const run = `large-${crypto.randomUUID().slice(0, 8)}`;
    stage = "large seed";
    for (let n = 0; n < ROWS; n++) {
      // One text a transaction, a second apart, under the local backend's 4 MiB a second of writes.
      if (n > 0) await new Promise((resolve) => setTimeout(resolve, 1000));
      await hosted.mutation(seed, {
        run,
        from: n,
        count: 1,
        body: String.fromCharCode(97 + (n % 26)).repeat(TEXT),
      });
    }
    stage = "large hold";
    for (let n = 0; n < ROWS; n++) await held(get, { run, n });
    stage = "large";
    try {
      await device.mutation(large, { run, writes: WRITTEN });
    } catch (error) {
      failures.push(`large: the device's run threw ${String(error).slice(0, 400)}`);
    }
    const first = await settled<Nest | null>(
      run,
      get,
      { run, n: 0 },
      (row) => row?.body.endsWith("!?") === true,
    );
    if (first?.body.endsWith("!?") !== true)
      failures.push(
        `large: the device's watch refused ${device.refused}; its fault ${device.fault}`,
      );
    const probe = first?.spent ?? {};
    for (let n = 1; n < ROWS; n++) {
      const row: Nest | null = await hosted.query(get, { run, n });
      if (row?.body.endsWith("!") !== n < WRITTEN) failures.push(`large: row ${n} differs`);
    }
    await device.destroy();
    await watcher.close();
    const ended = performance.now();
    clearTimeout(guard);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "nested",
      phase: "once",
      ops: 11 * CALLS + 1,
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
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [{ device: 0, idle: true, valuesMatch: failures.length === 0 }],
      },
      stats: { calls: [CALLS, 10 * CALLS], spent, ratios, large: { ROWS, WRITTEN, TEXT, probe } },
    };
    console.log(`nested: ${CALLS} calls spent ${JSON.stringify(low)}`);
    console.log(`nested: ${10 * CALLS} calls spent ${JSON.stringify(high)}`);
    console.log(`nested: ratios ${JSON.stringify(ratios)}`);
    console.log(`nested: large spent ${JSON.stringify(probe)}`);
    for (const failure of failures) console.error(`nested: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.nested.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
