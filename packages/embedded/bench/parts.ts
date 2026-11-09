import { mkdir, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { ConvexError, convexToJson, type Value } from "convex/values";

import { DocumentSize } from "../src/lib/size";
import { LIMITS } from "../src/lib/limits";
import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import { Replica } from "./linear/replica";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Bounded } from "../../../docs/spec/fields/log.yaml";

const seed = makeFunctionReference<"mutation">("parts:seed");
const grow = makeFunctionReference<"mutation">("parts:grow");
const get = makeFunctionReference<"query">("parts:get");
const poke = makeFunctionReference<"mutation">("parts:poke");

/** Items each hosted write appends, inside a group's commands, and the zeros each item holds. */
const COUNT = 50;
const WIDTH = Number(process.env.EMBEDDED_PARTS_WIDTH ?? 500);
/** Writes: their list is about 1.8 MB as a Convex document and about 420 KB of JSON. */
const WRITES = 8;
/** One-item edits of the grown list, each a batch of its own: what a small change writes. */
const POKES = 20;

// A type, not an interface, so a row is a Convex `Value` as it is.
type Parts = { doc: { items?: { n: number[] }[] } };

/**
 * The `parts` product check: a list field grown toward a value past 1 MiB while its JSON stays
 * inside the field bounds (`fits`), against the private backend `run.ts --venue backend` deployed
 * the bench's application to. The deployment appends `WRITES` runs of items through a replicated
 * mutation run by no device; each places in its own transaction, and the write whose value would
 * pass 1 MiB is refused `limitExceeded`, writing nothing ({@link Bounded}), the appends after it
 * not sent. A hosted read must answer every item the applied writes appended, and a device holding the row
 * (on the addon, in this process) must show the same value, after `POKES` one-item edits that
 * each write what they change. `EMBEDDED_PARTS_WIDTH` narrows the items, for a list a document
 * holds. Every wait is bounded by
 * `EMBEDDED_CHECKS_SETTLE_MS` and the run by `EMBEDDED_BENCH_GUARD_MS`. It writes
 * `PREFIX.backend.SCALE.parts.json` and exits 1 when red.
 */
export class PartsCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, stores, settleMs, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "parts");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const run = crypto.randomUUID().slice(0, 8);
    const started = performance.now();
    stage = "seed";
    await hosted.mutation(seed, { run });
    let applied = 0;
    for (let write = 0; write < WRITES; write++) {
      stage = `write ${write + 1} of ${WRITES}`;
      // A second apart, under the local backend's 4 MiB a second of writes.
      if (write > 0) await new Promise((resolve) => setTimeout(resolve, 1000));
      try {
        await hosted.mutation(grow, { run, count: COUNT, width: WIDTH });
        applied += 1;
      } catch (error) {
        const data: unknown = error instanceof ConvexError ? error.data : undefined;
        const refusal =
          typeof data === "object" && data !== null ? Reflect.get(data, "refusal") : undefined;
        if (refusal !== "limitExceeded")
          failures.push(`hosted write ${write + 1}: ${String(error).slice(0, 400)}`);
        break;
      }
    }
    if (applied === WRITES && WIDTH === 500)
      failures.push(`every write applied: the list never reached a value past 1 MiB`);
    stage = "hosted read";
    const read = (await hosted.query(get, { run })) as Parts | null;
    const items = read?.doc.items?.length ?? 0;
    if (items !== applied * COUNT)
      failures.push(`the deployment reads ${items} items of the ${applied * COUNT} applied`);
    const value: Value = read?.doc.items ?? [];
    const json = JSON.stringify(convexToJson(value)).length;
    const bytes = DocumentSize.measure({ items: value }, LIMITS.shortestId);
    stage = "pokes";
    const poked = performance.now();
    for (let at = 0; at < POKES && items > 0; at++)
      await hosted.mutation(poke, { run, at: (at * 37) % items, value: at + 1 });
    const pokedEnd = performance.now();
    const final = (await hosted.query(get, { run })) as Parts | null;

    stage = "device";
    const device = new Replica(join(stores, `parts-${run}.db`), url);
    await device.open(true);
    const target = PartsCheck.#canonical(final);
    let last: Parts | null = null;
    const shown = await Promise.race([
      device.until<Parts | null>(get, { run }, (answer) => {
        last = answer;
        return PartsCheck.#canonical(answer) === target;
      }),
      new Promise<undefined>((resolve) => setTimeout(resolve, settleMs)),
    ]);
    if (shown === undefined)
      failures.push(
        `the device to show the deployment's ${items} items within ${settleMs} ms; its watch answered ${last === null ? "nothing" : PartsCheck.#canonical(last).slice(0, 200)}`,
      );
    await device.destroy();
    const ended = performance.now();
    clearTimeout(guard);

    const row: Row = {
      browser: "node",
      scale,
      subject: "embedded",
      workload: "parts",
      phase: "once",
      ops: WRITES,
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
        devices: [{ device: 0, idle: shown !== undefined, valuesMatch: failures.length === 0 }],
      },
      stats: { items, json, bytes },
      // The pokes' bounds in epoch seconds, which the backend's logs are read by.
      pokes: [(performance.timeOrigin + poked) / 1000, (performance.timeOrigin + pokedEnd) / 1000],
    };
    console.log(`parts: ${items} items, ${json} bytes of JSON, ${bytes} bytes as a document`);
    for (const failure of failures) console.error(`parts: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.parts.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  /** A row's items as JSON with each object's keys in order, so key order never parts two. */
  static #canonical(this: void, row: Parts | null): string {
    const sorted = (value: unknown): unknown =>
      Array.isArray(value)
        ? value.map(sorted)
        : typeof value === "object" && value !== null
          ? Object.fromEntries(
              Object.entries(value)
                .sort(([a], [b]) => (a < b ? -1 : 1))
                .map(([key, field]) => [key, sorted(field)]),
            )
          : value;
    return JSON.stringify(sorted(convexToJson(row?.doc.items ?? null)));
  }
}
