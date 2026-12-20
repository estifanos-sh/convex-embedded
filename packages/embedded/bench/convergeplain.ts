import { mkdir, writeFile } from "node:fs/promises";
import { dirname } from "node:path";

import { ConvexClient, ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import type { Venue } from "./search";
import { Verdict, type Row } from "./verdict";

const create = makeFunctionReference<"mutation">("plain:create");
const write = makeFunctionReference<"mutation">("plain:write");
/** Convex's code for a mutation every retry of which lost its OCC race (convex-backend `OCC_ERROR`). */
const OCC_EXHAUSTED = "OptimisticConcurrencyControlFailure";
const DEVICES = 3;

/**
 * The `converge-plain` product check: `converge`'s control on the same backend. Three clients of
 * plain Convex each patch one plain document `operations` times at a converge device's rate (5 to
 * 8 a second, exponential gaps, the same draws), so the function log counts `plain:write`'s
 * conflicts, its runs' p50 and the mutations failed after their retries beside `embedded:push`'s.
 */
export class ConvergePlainCheck {
  constructor(private readonly setting: Venue) {}

  async run(): Promise<void> {
    const { url, scale, operations, out, guardMs } = this.setting;
    const verdict = new Verdict(out, scale, "converge-plain");
    verdict.watch();
    const guard = setTimeout(() => verdict.fail("the check stalled past its guard"), guardMs);
    const now = () => performance.timeOrigin + performance.now();
    const paper = await new ConvexHttpClient(url).mutation(create, {
      run: `p${crypto.randomUUID().slice(0, 8)}`,
    });
    const started = now();
    const local: number[] = [];
    let failed = 0;
    await Promise.all(
      Array.from({ length: DEVICES }, async (_, device) => {
        const client = new ConvexClient(url);
        let random = 7 + device * 7919;
        const uniform = () => {
          random = (random * 1103515245 + 12345) % 2147483648;
          return (random % 1_000_000) / 1_000_000;
        };
        const rate = 5 + uniform() * 3;
        const sent: Promise<void>[] = [];
        let due = started;
        for (let at = 0; at < operations; at += 1) {
          due += (-Math.log(1 - uniform()) * 1000) / rate;
          await new Promise((resolve) => setTimeout(resolve, Math.max(0, due - now())));
          const arrived = now();
          sent.push(
            client.mutation(write, { paper, run: `${device}-${at}` }).then(
              () => {
                local.push(now() - arrived);
              },
              (error: unknown) => {
                if (!String(error).includes(OCC_EXHAUSTED)) throw error;
                failed += 1;
              },
            ),
          );
        }
        await Promise.all(sent);
        await client.close();
      }),
    );
    const ended = now();
    clearTimeout(guard);
    local.sort((a, b) => a - b);
    const at = (q: number) => local[Math.min(local.length - 1, Math.floor(q * local.length))];
    const row: Row = {
      browser: "node",
      scale,
      workload: "converge-plain",
      ops: DEVICES * operations,
    };
    const report = {
      browser: "node",
      rows: [row],
      timed: [started / 1000, ended / 1000],
      check: { pass: true, failures: [], devices: [] },
      stats: { failed, local: { p50: at(0.5), p99: at(0.99), count: local.length } },
    };
    console.log(`converge-plain: ${JSON.stringify(report.stats)}`);
    if (out !== undefined) {
      const path = `${out}.backend.${scale}.converge-plain.json`;
      await mkdir(dirname(path), { recursive: true });
      await writeFile(path, JSON.stringify(report, null, 2));
    }
    process.exit(0);
  }
}
