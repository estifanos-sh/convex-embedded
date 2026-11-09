import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { ConvexError } from "convex/values";

import { Footprint } from "./linear/footprint";
import type { Row } from "./linear/measure";
import type { Setting } from "./search";
import { Verdict } from "./verdict";
import type { Write } from "../../../docs/spec/fields/hosted.yaml";
import type { Items } from "../../../docs/spec/runtime/limits/fields.yaml";
import type { Lookup, Unhosted } from "../../../docs/spec/fields/lineage.yaml";
import type { Hosted } from "../../../docs/spec/fields/log.yaml";

const seed = makeFunctionReference<"mutation">("kinds:seed");
const grow = makeFunctionReference<"mutation">("kinds:grow");
const fill = makeFunctionReference<"mutation">("kinds:fill");
const create = makeFunctionReference<"mutation">("papers:create");
const blocks = makeFunctionReference<"mutation">("papers:seed");
const order = makeFunctionReference<"mutation">("papers:order");
const arrange = makeFunctionReference<"mutation">("papers:arrange");
const copy = makeFunctionReference<"mutation">("papers:copy");

/** The list sizes each timed append is written at: the last ends on Convex's 8,192 array items. */
const SIZES = [1_000, 2_000, 4_000, 8_182];
/** Blocks each seeding call inserts into the reordered paper. */
const SEEDED = 512;
/** Blocks the timed reorder moves from the paper's end to its start. */
const ROTATED = 100;
/** Items each timed append adds. */
const APPEND = 10;
const ARRAY = 8_192;
const FILLS = [
  { list: ARRAY, tree: 0 },
  { list: 0, tree: ARRAY },
] as const;

/**
 * The `hosted-list` product check: {@link Write}, a hosted write appending to a large list, on the
 * kinds row's nested list against the private backend `run.ts --venue backend` deployed the bench's
 * application to. A client's direct call grows the list to each of `SIZES`, then appends `APPEND`
 * items, the timed write; the last ends on 8,192 items, the most an array holds. Each write must
 * be applied within the deployment's limits, which a mutation past its execution time is not. Then
 * the largest writes ({@link Items}): a row inserted with a list of 8,192 items, and one with a tree
 * of 8,192 nodes, each applied in one hosted write, within the component's 64 MB of memory; and one
 * placing an item past them, refused `limitExceeded` before it places anything. Last, a paper's
 * list of 8,192 block ids reordered in one hosted write whose cut is the whole list
 * ({@link Unhosted}): its last 100 moved first, and all of it reversed, each applied within the
 * deployment's index ranges, for a field no device wrote holds no log whose record a bound counts
 * ({@link Hosted}). Then a paper inserted
 * listing all 8,192 ids and an empty paper written with them ({@link Lookup}): each applied, or
 * refused `limitExceeded` before Convex refuses its reads. The seeding's floor passes are held
 * below Convex's warning line. The report's rows are each timed write's wall time,
 * as the client waited for it.
 *
 * The run is bounded by `EMBEDDED_BENCH_GUARD_MS`. It writes `PREFIX.backend.SCALE.hosted-list.json`
 * and exits 1 when red.
 */
export class HostedListCheck {
  constructor(private readonly setting: Setting) {}

  async run(): Promise<void> {
    const { url, scale, out, guardMs } = this.setting;
    let stage = "start";
    const verdict = new Verdict(out, scale, "hosted-list");
    const guard = setTimeout(
      () => verdict.fail(`the check stalled past its guard at ${stage}`),
      guardMs,
    );
    const hosted = new ConvexHttpClient(url);
    const failures: string[] = [];
    const rows: Row[] = [];
    const started = performance.now();
    const run = crypto.randomUUID().slice(0, 8);
    stage = "seed";
    await hosted.mutation(seed, { run });
    let held = 0;
    const append = async (count: number): Promise<number | undefined> => {
      const from = performance.now();
      try {
        const length: unknown = await hosted.mutation(grow, { run, count });
        held = typeof length === "number" ? length : held + count;
        return performance.now() - from;
      } catch (error) {
        failures.push(
          `${stage}: ${count} items onto ${held} failed: ${String(error).slice(0, 300)}`,
        );
        return undefined;
      }
    };
    for (const size of SIZES) {
      stage = `grow to ${size}`;
      if ((await append(size - held)) === undefined) break;
      stage = `append at ${size}`;
      const ms = await append(APPEND);
      if (ms === undefined) break;
      console.log(`hosted-list: ${APPEND} items appended to ${size} in ${ms.toFixed(0)} ms`);
      rows.push({
        browser: "node",
        scale: size,
        subject: "embedded",
        workload: "hosted-list",
        phase: "once",
        ops: 1,
        ms,
        io: undefined,
        memory: { process: Footprint.read() },
      });
    }
    for (const sized of FILLS) {
      stage = `fill ${sized.list} items and ${sized.tree} nodes`;
      const from = performance.now();
      try {
        await hosted.mutation(fill, { run: `${run}:${sized.list}:${sized.tree}`, ...sized });
      } catch (error) {
        failures.push(`${stage} failed: ${String(error).slice(0, 300)}`);
        continue;
      }
      const ms = performance.now() - from;
      console.log(`hosted-list: ${stage} in ${ms.toFixed(0)} ms`);
      rows.push({
        browser: "node",
        scale: sized.list + sized.tree,
        subject: "embedded",
        workload: `hosted-list fill ${sized.list === 0 ? "tree" : "list"}`,
        phase: "once",
        ops: 1,
        ms,
        io: undefined,
        memory: { process: Footprint.read() },
      });
    }
    stage = "seed a paper of 8,192 blocks";
    try {
      const paper = String(await hosted.mutation(create, { run }));
      const ids: string[] = [];
      while (ids.length < ARRAY) {
        const texts = Array.from({ length: Math.min(SEEDED, ARRAY - ids.length) }, () => "b");
        const answer: unknown = await hosted.mutation(blocks, { paper, texts });
        const added = Array.isArray(answer) ? answer.map(String) : [];
        if (added.length === 0) throw new Error(`papers:seed answered ${String(answer)}`);
        await hosted.mutation(order, { paper, ids: added });
        ids.push(...added);
      }
      stage = `move ${ROTATED} of ${ids.length} block ids first`;
      const from = performance.now();
      await hosted.mutation(arrange, {
        paper,
        ids: [...ids.slice(-ROTATED), ...ids.slice(0, -ROTATED)],
      });
      const ms = performance.now() - from;
      console.log(`hosted-list: ${stage} in ${ms.toFixed(0)} ms`);
      rows.push({
        browser: "node",
        scale: ids.length,
        subject: "embedded",
        workload: "hosted-list reorder ids",
        phase: "once",
        ops: 1,
        ms,
        io: undefined,
        memory: { process: Footprint.read() },
      });
      stage = `reverse ${ids.length} block ids`;
      try {
        const reversing = performance.now();
        await hosted.mutation(arrange, { paper, ids: [...ids].reverse() });
        console.log(
          `hosted-list: ${stage}: applied in ${(performance.now() - reversing).toFixed(0)} ms`,
        );
      } catch (error) {
        failures.push(`${stage}: refused: ${String(error).slice(0, 300)}`);
      }
      stage = `insert a paper listing ${ids.length} block ids`;
      failures.push(
        ...(await HostedListCheck.#introduce(stage, async () => {
          await hosted.mutation(copy, { run, ids });
        })),
      );
      stage = `write ${ids.length} block ids into an empty paper`;
      failures.push(
        ...(await HostedListCheck.#introduce(stage, async () => {
          const empty = String(await hosted.mutation(create, { run }));
          await hosted.mutation(arrange, { paper: empty, ids });
        })),
      );
    } catch (error) {
      failures.push(`${stage} failed: ${String(error).slice(0, 300)}`);
    }
    stage = "fill past one array";
    try {
      await hosted.mutation(fill, { run: `${run}:over`, list: ARRAY, tree: 1 });
      failures.push(`${stage}: a write placing ${ARRAY + 1} items was applied`);
    } catch (error) {
      if (!HostedListCheck.#limited(error))
        failures.push(`${stage}: refused otherwise: ${String(error).slice(0, 300)}`);
    }
    const ended = performance.now();
    clearTimeout(guard);
    const report = {
      browser: "node",
      scale,
      rows,
      timed: [(performance.timeOrigin + started) / 1000, (performance.timeOrigin + ended) / 1000],
      check: {
        pass: failures.length === 0,
        failures,
        root: "not exposed by the product",
        lost: 0,
        intended: { heads: 0, rejected: 0 },
        happened: { heads: 0, rejected: 0 },
        cascade: { count: 0, records: 0, fraction: 0 },
        devices: [],
      },
    };
    for (const failure of failures) console.error(`hosted-list: ${failure}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.hosted-list.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(failures.length === 0 ? 0 : 1);
  }

  static async #introduce(
    this: void,
    stage: string,
    write: () => Promise<void>,
  ): Promise<string[]> {
    const from = performance.now();
    try {
      await write();
      console.log(`hosted-list: ${stage}: applied in ${(performance.now() - from).toFixed(0)} ms`);
      return [];
    } catch (error) {
      if (!HostedListCheck.#limited(error))
        return [`${stage}: refused otherwise: ${String(error).slice(0, 300)}`];
      console.log(`hosted-list: ${stage}: refused limitExceeded: ${String(error).slice(0, 300)}`);
      return [];
    }
  }

  static #limited(this: void, error: unknown): boolean {
    return (
      error instanceof ConvexError &&
      typeof error.data === "object" &&
      error.data !== null &&
      "refusal" in error.data &&
      error.data.refusal === "limitExceeded"
    );
  }
}
