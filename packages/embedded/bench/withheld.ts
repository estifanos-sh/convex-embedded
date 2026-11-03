import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { EmbeddedError } from "../src/lib/error";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Alone, Cut, Withheld } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("refused:seed");
const set = makeFunctionReference<"mutation">("refused:set");
const rows = makeFunctionReference<"query">("refused:rows");

type Json = Record<string, unknown>;
type Row = { n: number; body: string };
type Counts = { connects: number; reads: number };

/**
 * The `withheld` product check: {@link Withheld} (an open its read refuses typed), Principles 3,
 * 5 and 8 on one device.
 *
 * 1. `heavy`: the device opens 15 queries of one 1 MB row each and a last of two, whose run is
 *    heavier than any before it and than the transaction has left once they are read: the read
 *    drops that open with no group, no query is refused, and the last answers both rows from the
 *    next read, which gives it the whole budget ({@link Cut}).
 * 2. `alone`: the device opens a query whose run alone reads past the 16 MiB a Convex query may,
 *    first, beside two small ones: the first is refused `limitExceeded`, typed, once and with no
 *    rows, and the other two answer every row and no error ({@link Alone}). Each read answers the
 *    opens before the heavy one and cuts the rest, and the read it leads refuses it, having spent
 *    the budget ({@link Cut}): two reads, three where the read's order puts it between the small
 *    ones.
 * 3. `idle`: the device writes `operations` rows of its own, each settled: no read or connection
 *    goes out and the refused query answers nothing, for no event reopens it.
 * 4. `fixed`: the deployment shrinks the refused query's rows, and the network drops and returns:
 *    the reconnect, the refused query's event, reads it once, and it answers every row.
 */
export class WithheldCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, stores, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "withheld");
    const started = performance.now();
    const counts: Counts = { connects: 0, reads: 0 };
    const guard = setTimeout(
      () =>
        verdict.fail(
          `the withheld check stalled past its guard at ${phase} after ${Math.round(performance.now() - started)} ms: ${JSON.stringify(counts)}`,
        ),
      guardMs,
    );
    let phase = "seed";
    let aloneOrder: unknown[] | undefined;
    const run = crypto.randomUUID().slice(0, 8);
    const hosted = new ConvexHttpClient(url);
    const device = new Replica(join(stores, `withheld-${run}.db`), url, {
      taps: {
        sent: (text) => {
          const frame = JSON.parse(text) as Json;
          if (frame.type === "Connect") counts.connects += 1;
          if (frame.type !== "ModifyQuerySet") return;
          for (const change of (frame.modifications as Json[]) ?? []) {
            if (change.type !== "Add" || change.udfPath !== "embedded:pull") continue;
            const [first] = (change.args as Json[] | undefined) ?? [];
            const request = first?.request as Json | undefined;
            if (request?.kind === "open" || request?.kind === "rerun") counts.reads += 1;
            if (request?.kind === "open" && phase === "alone")
              aloneOrder ??= ((request.opens as Json[] | undefined) ?? []).map(
                (open) => (open.args as Json | undefined)?.run,
              );
          }
        },
      },
    });
    await device.open(true);
    await device.idle();
    const taken = (): Counts => {
      const now = { ...counts };
      counts.connects = 0;
      counts.reads = 0;
      return now;
    };

    phase = "heavy";
    const fats = Array.from({ length: 15 }, (_, n) => `${run}-fat${n}`);
    const last = `${run}-last`;
    for (const name of fats) await hosted.mutation(seed, { run: name, count: 1, size: 1_000_000 });
    await hosted.mutation(seed, { run: last, count: 2, size: 1_000_000 });
    taken();
    const heavyErrors: string[] = [];
    const heavyRows = new Map<string, number>();
    let heavySettled = (): void => {};
    const heavyDone = new Promise<void>((resolve) => (heavySettled = resolve));
    const heavyCheck = () => {
      if (
        heavyErrors.length > 0 ||
        (heavyRows.get(last) === 2 && fats.every((name) => heavyRows.get(name) === 1))
      )
        heavySettled();
    };
    const heavyStops = [...fats, last].map((name) =>
      device.watch<Row[]>(
        rows,
        { run: name },
        (answer) => {
          heavyRows.set(name, answer.length);
          heavyCheck();
        },
        (error) => {
          heavyErrors.push(`${name}: ${String(error).slice(0, 200)}`);
          heavyCheck();
        },
      ),
    );
    await heavyDone;
    await device.idle();
    const atHeavy = taken();
    for (const halt of heavyStops) halt();

    phase = "alone";
    const over = `${run}-over`;
    const small = [`${run}-s0`, `${run}-s1`];
    await hosted.mutation(seed, { run: over, count: 9, size: 1_000_000 });
    await hosted.mutation(seed, { run: over, count: 8, from: 9, size: 1_000_000 });
    for (const name of small) await hosted.mutation(seed, { run: name, count: 3 });
    taken();
    const aloneErrors: { run: string; code: string | undefined; refusal: string | undefined }[] =
      [];
    const aloneRows = new Map<string, number>();
    let aloneSettled = (): void => {};
    const aloneDone = new Promise<void>((resolve) => (aloneSettled = resolve));
    const aloneCheck = () => {
      if (aloneErrors.length > 0 && small.every((name) => aloneRows.get(name) === 3))
        aloneSettled();
    };
    const aloneStops = [over, ...small].map((name) =>
      device.watch<Row[]>(
        rows,
        { run: name },
        (answer) => {
          aloneRows.set(name, answer.length);
          aloneCheck();
        },
        (error) => {
          aloneErrors.push({
            run: name,
            code: error instanceof EmbeddedError ? error.code : undefined,
            refusal: error instanceof EmbeddedError ? error.refusal : undefined,
          });
          aloneCheck();
        },
      ),
    );
    await aloneDone;
    await device.idle();
    const atAlone = taken();
    const at = aloneOrder?.indexOf(over) ?? -1;
    const aloneReads = at > 0 && at < (aloneOrder?.length ?? 0) - 1 ? 3 : 2;
    const aloneAnswered = aloneRows.get(over);

    phase = "idle";
    const side = `${run}:side`;
    for (let n = 0; n < operations; n += 1) {
      await device.mutation(seed, { run: side, count: 1, from: n });
      await device.idle();
    }
    const whileIdle = taken();
    const errorsWhileIdle = aloneErrors.length;
    const answeredWhileIdle = aloneRows.get(over);

    phase = "fixed";
    for (let n = 0; n < 17; n += 1) await hosted.mutation(set, { run: over, n, body: "x" });
    device.network.cut();
    device.network.raise();
    const fixed = await device.until<Row[]>(rows, { run: over }, (answer) => answer.length === 17);
    await device.idle();
    const afterFix = taken();
    for (const halt of aloneStops) halt();
    await device.close();
    clearTimeout(guard);

    const failures = [
      ...(heavyErrors.length === 0 ? [] : [`the heavy batch refused ${heavyErrors.join("; ")}`]),
      ...(heavyRows.get(last) === 2 ? [] : [`the last open answered ${heavyRows.get(last)} rows`]),
      ...(atHeavy.reads === 2
        ? []
        : [`the heavy batch took ${JSON.stringify(atHeavy)}, not two reads`]),
      ...(aloneErrors.length === 1 &&
      aloneErrors[0]?.run === over &&
      aloneErrors[0]?.code === "EMBEDDED_INADMISSIBLE" &&
      aloneErrors[0]?.refusal === "limitExceeded" &&
      aloneAnswered === undefined
        ? []
        : [`the batch reported ${JSON.stringify(aloneErrors)}, not the first open's refusal once`]),
      ...(atAlone.reads === aloneReads
        ? []
        : [
            `the alone batch took ${JSON.stringify(atAlone)}, not ${aloneReads} reads for its first open's order ${JSON.stringify(aloneOrder)}`,
          ]),
      ...(errorsWhileIdle === 1 && answeredWhileIdle === undefined
        ? []
        : [
            `the refused query reported ${errorsWhileIdle} refusals and answered ${answeredWhileIdle} rows while idle`,
          ]),
      ...(whileIdle.reads + whileIdle.connects === 0
        ? []
        : [`the refused query went out with no event: ${JSON.stringify(whileIdle)}`]),
      ...(afterFix.reads === 1 && afterFix.connects === 1
        ? []
        : [`the reconnect took ${JSON.stringify(afterFix)}, not one connection and one read`]),
      ...(fixed.length === 17 ? [] : [`the fixed query answered ${fixed.length} rows`]),
    ];
    const report = {
      browser: "node",
      rows: [],
      scale,
      atHeavy,
      heavyErrors,
      atAlone,
      aloneErrors,
      idleWrites: operations,
      whileIdle,
      afterFix,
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
