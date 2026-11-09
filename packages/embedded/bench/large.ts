import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { ConvexError } from "convex/values";
import type { GenericId } from "convex/values";

import { EmbeddedError } from "../src/lib/error";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Logged } from "../../../docs/spec/runtime/limits/fields.yaml";
import type { Bounded } from "../../../docs/spec/fields/log.yaml";
import type { Unreturned } from "../../../docs/spec/sync/pages.yaml";

const seed = makeFunctionReference<"mutation">("notes:seed");
const set = makeFunctionReference<"mutation">("notes:set");
const text = makeFunctionReference<"query">("notes:text");
const list = makeFunctionReference<"query">("notes:rows");

/** A paste just inside the log row's bound (`Logged`: 1,048,075 ASCII characters for a text). */
const ALONE = 1_040_000;
/** Two writes of one field whose rows together pass one log page, each fitting alone. */
const HALF = 600_000;
/** The shortest paste past a value's bound: its Convex size, its length and two, passes 1 MiB. */
const OVER = 1_048_575;

/**
 * The `large` product check: {@link Logged}, a record's write as the log keeps it, on the
 * notes' plain text against the private backend `run.ts --venue backend` deployed the bench's
 * application to, with one device on the addon in this process, which holds both notes whole so
 * its writes run on the device ({@link Unreturned}).
 *
 * 1. `alone`: the device pastes `ALONE` characters, one record whose row is about its size: it
 *    places in a batch of its own and the deployment and the device hold it.
 * 2. `split`: the device pastes `HALF`, then replaces it with another `HALF`, two records whose rows
 *    together pass one log page: the batch places the first and the next batch the second, and
 *    both land.
 * 3. `over`: a paste of `OVER`, past a value's bound ({@link Bounded}), is refused
 *    `EMBEDDED_INADMISSIBLE` `limitExceeded` on the device and by the deployment's hosted
 *    mutation alike, and neither text changes.
 *
 * Every wait is bounded by `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`.
 * It writes `PREFIX.backend.SCALE.large.json` and exits 1 when red.
 */
export class LargeCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "large");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    stage = "seed";
    await hosted.mutation(seed, { run, count: 2 });
    const device = new Replica(join(stores, `large-${run}`, "store.db"), url);
    await device.open(true);
    // The device names its rows by its own ids, which its pages give it.
    const held = await device.until<{ page: { _id: GenericId<"notes"> }[] }>(
      list,
      { run, paginationOpts: { numItems: 2, cursor: null } },
      (answer) => answer.page.length === 2,
    );
    const ids = held.page.map((note) => note._id);
    const [first, second] = ids;
    if (first === undefined || second === undefined)
      throw new Error("large: the seed made no notes");
    // The deployment names the same rows, in the same order, by its own ids.
    const listed = (await hosted.query(list, {
      run,
      paginationOpts: { numItems: 2, cursor: null },
    })) as { page: { _id: GenericId<"notes"> }[] };
    const named = new Map(ids.map((id, at) => [id, listed.page[at]?._id ?? id]));
    // The device holds a row while a query it holds lists it: these watches hold both notes.
    device.watch(list, { run, paginationOpts: { numItems: 2, cursor: null } }, () => {});
    for (const id of ids)
      await new Promise<void>((ready) => {
        device.watch<string | null>(text, { id, plain: true }, (shown) => {
          if (shown !== null) ready();
        });
      });
    const read = async (id: GenericId<"notes">) =>
      ((await hosted.query(text, { id: named.get(id) ?? id, plain: true })) as string | null) ?? "";
    /** Waits until the deployment's text and the device's both read `length` characters. */
    const lands = async (what: string, id: GenericId<"notes">, length: number) => {
      const deadline = performance.now() + settleMs;
      while (performance.now() < deadline) {
        const deployed = await read(id);
        const shown = ((await device.query(text, { id, plain: true })) as string | null) ?? "";
        if (deployed.length === length && shown === deployed) return;
        await new Promise((resolve) => setTimeout(resolve, 250));
      }
      failures.push(
        `${what}: ${length} characters to land within ${settleMs} ms (${device.fault ?? "no fault"})`,
      );
    };
    const paste = (id: GenericId<"notes">, ch: string, count: number) => ({
      id,
      plain: ch.repeat(count),
    });
    /** Runs one of the device's writes, a failure named by its stage. */
    const write = async (args: ReturnType<typeof paste>) => {
      try {
        await device.mutation(set, args);
      } catch (error) {
        failures.push(`${stage}: the device's write failed: ${String(error).slice(0, 300)}`);
      }
    };

    stage = "alone";
    await write(paste(first, "a", ALONE));
    await lands(stage, first, ALONE);

    stage = "split";
    await write(paste(second, "a", HALF));
    await write(paste(second, "b", HALF));
    await lands(stage, second, HALF);

    stage = "over";
    const refused = (error: unknown): boolean =>
      (error instanceof EmbeddedError && error.code === "EMBEDDED_INADMISSIBLE") ||
      (error instanceof ConvexError &&
        typeof error.data === "object" &&
        error.data !== null &&
        "refusal" in error.data &&
        error.data.refusal === "limitExceeded");
    try {
      await device.mutation(set, paste(first, "c", OVER));
      failures.push("over: the device took a value past 1 MiB");
    } catch (error) {
      if (!refused(error)) failures.push(`over: the device refused it otherwise: ${String(error)}`);
    }
    try {
      await hosted.mutation(set, paste(named.get(first) ?? first, "c", OVER));
      failures.push("over: the deployment took a value past 1 MiB");
    } catch (error) {
      if (!refused(error))
        failures.push(`over: the deployment refused it otherwise: ${String(error).slice(0, 300)}`);
    }
    await lands(stage, first, ALONE);
    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "large",
      phase: "once",
      ops: 4,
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
    };
    for (const failure of failures) console.error(`large: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.large.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }
}
