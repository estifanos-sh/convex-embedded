import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { EmbeddedError } from "../src/lib/error";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";

const seed = makeFunctionReference<"mutation">("refused:seed");
const rows = makeFunctionReference<"query">("refused:rows");

type Json = Record<string, unknown>;
type Row = { n: number; body: string };
type Counts = { connects: number; reads: number; holds: number };

/**
 * The `withheld` product check: docs/laws/pages.md (a hold the deployment refuses), Principles 3,
 * 5 and 8 on one device. No registration a device rebuilds honestly fails its grant, so the
 * bench's tamper (`linear/tamper.ts`, `members`) names each page answer's first member twice
 * while armed; the device sends the members back in its `embedded:page` hold, which the
 * deployment refuses as a registration its grant does not sign.
 *
 * 1. `refusal`: armed, the device opens a query: the hold's refusal reaches the watch once, typed,
 *    after one read and one hold on one connection, and the watch answers nothing.
 * 2. `idle`: the device writes `operations` rows of its own, each settled: no read, hold or
 *    connection goes out, for no event reopens the refused query.
 * 3. `fixed`: disarmed, the network drops and returns: the reconnect, the refused query's event,
 *    reads and holds it once, and it answers every row.
 * 4. `batched`: armed for one query's page answers alone, the device opens it beside two others
 *    at once: one read and one hold carry all three, the deployment refuses that query's group
 *    alone, its watch reports the refusal once, typed, and the other two answer every row and
 *    no error, as Convex fails one query of many alone (docs/laws/pages.md, Order).
 */
export class WithheldCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "withheld");
    const started = performance.now();
    const counts: Counts = { connects: 0, reads: 0, holds: 0 };
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the withheld check stalled past its guard at ${phase} after ${Math.round(performance.now() - started)} ms: ${answers.length} answers, ${errors.length} errors, ${JSON.stringify(counts)}`,
        ),
      guardMs,
    );
    let phase = "seed";
    const codes: (string | undefined)[] = [];
    const errors: string[] = [];
    const answers: Row[][] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    await hosted.mutation(seed, { run, count: scale });
    const device = new Replica(join(stores, `withheld-${run}.db`), url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type === "Connect") counts.connects += 1;
          if (frame.type === "Mutation" && frame.udfPath === "embedded:page") {
            const [first] = (frame.args as Json[] | undefined) ?? [];
            if ((first?.request as Json | undefined)?.kind === "hold") counts.holds += 1;
          }
          if (frame.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
            const [first] = (change.args as Json[] | undefined) ?? [];
            const request = first?.request as Json | undefined;
            if (request?.kind === "open" || request?.kind === "rerun") counts.reads += 1;
          }
        },
      },
    });
    await device.open(true);
    // A fresh deployment grants no read before its first hold makes its key; one held query
    // before the tamper is armed keeps that ungranted first open out of the refusal's counts.
    const keyed = `${run}:key`;
    await hosted.mutation(seed, { run: keyed, count: 1 });
    await device.until<Row[]>(rows, { run: keyed }, (answer) => answer.length === 1);
    await device.idle();
    const taken = (): Counts => {
      const now = { ...counts };
      counts.connects = 0;
      counts.reads = 0;
      counts.holds = 0;
      return now;
    };

    taken();
    phase = "refusal";
    await device.tamper("members");
    let refused = (): void => {};
    const refusal = new Promise<void>((resolve) => (refused = resolve));
    const stop = device.watch<Row[]>(
      rows,
      { run },
      (answer) => answers.push(answer),
      (error) => {
        errors.push(String(error).slice(0, 300));
        codes.push(error instanceof EmbeddedError ? error.code : undefined);
        refused();
      },
    );
    await refusal;
    const atRefusal = taken();
    const answersAtRefusal = answers.length;

    phase = "idle";
    const side = `${run}:side`;
    for (let n = 0; n < operations; n += 1) {
      await device.mutation(seed, { run: side, count: 1, from: n });
      await device.idle();
    }
    const whileIdle = taken();
    const errorsWhileIdle = errors.length;

    phase = "fixed";
    const tampered = await device.tamper(null);
    device.network.cut();
    device.network.raise();
    const fixed = await device.until<Row[]>(rows, { run }, (answer) => answer.length === scale);
    await device.idle();
    const afterFix = taken();

    phase = "batched";
    const [lone, ...others] = ["x", "y", "z"].map((name) => `${run}-${name}`);
    for (const batched of [lone, ...others])
      await hosted.mutation(seed, { run: batched, count: 3 });
    await device.tamper({ members: lone });
    const batchedErrors: { run: string; code: string | undefined }[] = [];
    const answered = new Map<string, number>();
    let settled = (): void => {};
    const done = new Promise<void>((resolve) => (settled = resolve));
    const check = () => {
      if (batchedErrors.length > 0 && others.every((name) => answered.get(name) === 3)) settled();
    };
    const stops = [lone, ...others].map((name) =>
      device.watch<Row[]>(
        rows,
        { run: name },
        (answer) => {
          answered.set(name, answer.length);
          check();
        },
        (error) => {
          batchedErrors.push({
            run: name,
            code: error instanceof EmbeddedError ? error.code : undefined,
          });
          check();
        },
      ),
    );
    await done;
    await device.idle();
    const atBatch = taken();
    await device.tamper(null);
    for (const halt of stops) halt();
    stop();
    await device.close();
    clearTimeout(guard);

    const [code] = codes;
    const failures = [
      ...(errorsWhileIdle === 1 && errors.length === 1
        ? []
        : [
            `the refusal surfaced ${errorsWhileIdle} times, then ${errors.length} in all, not once`,
          ]),
      ...(code === undefined ? [`the refusal carried no code: ${errors[0]}`] : []),
      ...(atRefusal.reads === 1 && atRefusal.holds === 1 && atRefusal.connects === 0
        ? []
        : [`the refusal took ${JSON.stringify(atRefusal)}, not one read and one hold`]),
      ...(answersAtRefusal === 0 ? [] : [`the refused query answered ${answersAtRefusal} times`]),
      ...(whileIdle.reads + whileIdle.holds + whileIdle.connects === 0
        ? []
        : [`the refused query went out with no event: ${JSON.stringify(whileIdle)}`]),
      ...(afterFix.reads === 1 && afterFix.holds === 1 && afterFix.connects === 1
        ? []
        : [`the reconnect took ${JSON.stringify(afterFix)}, not one connection, read and hold`]),
      ...(fixed.length === scale ? [] : [`the fixed query answered ${fixed.length} rows`]),
      ...(batchedErrors.length === 1 &&
      batchedErrors[0]?.run === lone &&
      batchedErrors[0]?.code === "EMBEDDED_INVALID_ARGUMENT"
        ? []
        : [`the batch reported ${JSON.stringify(batchedErrors)}, not the one refused query's`]),
      ...(answered.has(lone) ? [`the refused query of the batch answered`] : []),
      ...(atBatch.reads === 1 && atBatch.holds === 1
        ? []
        : [`the batch took ${JSON.stringify(atBatch)}, not one read and one hold`]),
    ];
    const report = {
      browser: "node",
      rows: [],
      scale,
      code,
      error: errors[0],
      tampered,
      atRefusal,
      answersAtRefusal,
      idleWrites: operations,
      whileIdle,
      afterFix,
      atBatch,
      batchedErrors,
      check: { pass: failures.length === 0, failures },
    };
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.withheld.json`;
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, JSON.stringify(report, null, 2));
    }
    console.log(`check withheld: ${JSON.stringify(report)}`);
    if (failures.length > 0) {
      console.error(`check withheld: ${failures.join("; ")}`);
      process.exitCode = 1;
    }
  }
}
