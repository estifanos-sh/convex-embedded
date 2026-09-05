/**
 * Decomposes a call into the two costs that decide whether moving handler
 * execution into the wasm artifact is worth doing.
 *
 * `bindingMs` is time spent inside `StoreBinding` members. That surface is flat
 * and every member is implemented by the native artifact, so one member call is
 * one FFI crossing and an interpreter change does not slow the work behind it.
 *
 * `jsMs` is everything else the call spends — the handler, the runner, the
 * database surface, the codec. All of it would run in whatever engine executes
 * handler code, so a bytecode interpreter slows the whole of it rather than
 * only the application's own lines. Measuring the handler alone would
 * understate the cost by the size of the runtime.
 */
import { performance } from "node:perf_hooks";

import { expect, test } from "vitest";

import type { ReadCacheStats } from "../../src/storage/cache";
import {
  createRecordedNativeRuntimeBenchHarness,
  runtimeBenchRevs,
  type RecordedRuntimeBenchHarness,
} from "./harness/fixture";

interface Scenario {
  readonly name: string;
  run(harness: RecordedRuntimeBenchHarness, index: number): Promise<unknown>;
}

const ROWS = 1_000;
const PAGE = 40;
const ITERATIONS = 200;
const WARMUP = 20;

const scenarios: readonly Scenario[] = [
  {
    name: "query.get",
    run: (harness, index) =>
      harness.runner.runQuery(runtimeBenchRevs.get, {
        id: harness.ids[index % harness.ids.length],
      }),
  },
  {
    name: `query.list(${PAGE})`,
    run: (harness) =>
      harness.runner.runQuery(runtimeBenchRevs.listByChannel, {
        channel: harness.channel,
        limit: PAGE,
      }),
  },
  {
    name: `query.digest(${PAGE}x20)`,
    run: (harness) =>
      harness.runner.runQuery(runtimeBenchRevs.digestByChannel, {
        channel: harness.channel,
        limit: PAGE,
        rounds: 20,
      }),
  },
  {
    name: "mutation.insert",
    run: (harness, index) =>
      harness.runner.runMutation(runtimeBenchRevs.insert, {
        body: `crossing-${index}`,
        channel: harness.channel,
        sequence: index,
      }),
  },
  {
    name: "mutation.patch",
    run: (harness, index) =>
      harness.runner.runMutation(runtimeBenchRevs.patch, {
        body: `crossing-${index}`,
        id: harness.ids[index % harness.ids.length],
        updated: index,
      }),
  },
  {
    name: "mutation.readYourWrites",
    run: (harness, index) =>
      harness.runner.runMutation(runtimeBenchRevs.readYourWrites, {
        body: `crossing-ryw-${index}`,
        channel: harness.channel,
        sequence: index,
      }),
  },
];

interface Measurement {
  readonly scenario: string;
  readonly mode: "warm" | "cold";
  readonly wallPerOp: number;
  readonly bindingPerOp: number;
  readonly jsPerOp: number;
  readonly crossingsPerOp: number;
  readonly jsSharePct: number;
  readonly cacheHits: number;
  readonly cacheMisses: number;
  readonly top: readonly { method: string; calls: number; totalMs: number }[];
}

function totalCacheCounts(stats: ReadCacheStats): { hits: number; misses: number } {
  const sum = (counts: Record<string, number>): number =>
    Object.values(counts).reduce((total, value) => total + value, 0);
  return { hits: sum(stats.hits), misses: sum(stats.misses) };
}

/**
 * The clear is deliberately outside the timed span. Folding it in would charge
 * the cache reset to the call it is supposed to be measuring, which is the
 * mistake `tests/bench/runtime.ts` documents for the same reason.
 */
async function measure(scenario: Scenario, mode: "warm" | "cold"): Promise<Measurement> {
  const harness = await createRecordedNativeRuntimeBenchHarness({ seedRows: ROWS });
  try {
    const clear = harness.clearReadCache;
    if (mode === "cold" && !clear)
      throw new Error("the native harness exposes no read-cache clear");
    for (let index = 0; index < WARMUP; index += 1) await scenario.run(harness, index);
    harness.recorder.reset();
    const before = totalCacheCounts(harness.readCacheStats!());
    let wallMs = 0;
    for (let index = 0; index < ITERATIONS; index += 1) {
      if (mode === "cold") clear!();
      const startedAt = performance.now();
      await scenario.run(harness, index);
      wallMs += performance.now() - startedAt;
    }
    const after = totalCacheCounts(harness.readCacheStats!());
    const report = harness.recorder.report();
    const wallPerOp = wallMs / ITERATIONS;
    const bindingPerOp = report.totalMs / ITERATIONS;
    const jsPerOp = wallPerOp - bindingPerOp;
    return {
      scenario: scenario.name,
      mode,
      wallPerOp,
      bindingPerOp,
      jsPerOp,
      crossingsPerOp: report.calls / ITERATIONS,
      jsSharePct: wallPerOp > 0 ? (jsPerOp / wallPerOp) * 100 : 0,
      cacheHits: after.hits - before.hits,
      cacheMisses: after.misses - before.misses,
      top: report.byMethod.slice(0, 3),
    };
  } finally {
    await harness.close();
  }
}

function pad(text: string, width: number): string {
  return text.length >= width ? text : `${text}${" ".repeat(width - text.length)}`;
}

function padStart(text: string, width: number): string {
  return text.length >= width ? text : `${" ".repeat(width - text.length)}${text}`;
}

test("decomposes each call into binding time and interpreter time", async () => {
  const measurements: Measurement[] = [];
  for (const scenario of scenarios) {
    measurements.push(await measure(scenario, "warm"));
    measurements.push(await measure(scenario, "cold"));
  }

  const header = [
    pad("scenario", 24),
    pad("mode", 6),
    padStart("wall/op", 10),
    padStart("binding/op", 12),
    padStart("js/op", 10),
    padStart("crossings", 11),
    padStart("js share", 10),
    padStart("hit/miss", 12),
    padStart("break-even", 12),
  ].join("");
  const lines = [header, "-".repeat(header.length)];
  for (const entry of measurements) {
    lines.push(
      [
        pad(entry.scenario, 24),
        pad(entry.mode, 6),
        padStart(`${entry.wallPerOp.toFixed(3)}ms`, 10),
        padStart(`${entry.bindingPerOp.toFixed(3)}ms`, 12),
        padStart(`${entry.jsPerOp.toFixed(3)}ms`, 10),
        padStart(entry.crossingsPerOp.toFixed(1), 11),
        padStart(`${entry.jsSharePct.toFixed(1)}%`, 10),
        padStart(`${entry.cacheHits}/${entry.cacheMisses}`, 12),
        padStart(
          entry.jsPerOp > 0 ? `${(1 + entry.bindingPerOp / entry.jsPerOp).toFixed(1)}x` : "n/a",
          12,
        ),
      ].join(""),
    );
  }
  lines.push(
    "",
    "break-even is the largest interpreter slowdown that could still pay for itself, and it",
    "assumes the whole binding cost vanishes — an upper bound no real move can reach, since",
    "only the crossing overhead would go and the store work behind it would remain.",
    "",
    "top binding members per scenario (calls and total ms over the run):",
  );
  for (const entry of measurements) {
    const detail = entry.top
      .map((method) => `${method.method} x${method.calls} ${method.totalMs.toFixed(1)}ms`)
      .join(", ");
    lines.push(`  ${pad(`${entry.scenario} ${entry.mode}`, 30)} ${detail || "(none)"}`);
  }
  console.log(lines.join("\n"));

  for (const entry of measurements) {
    expect(
      entry.jsPerOp,
      `${entry.scenario} ${entry.mode} spent time outside the binding`,
    ).toBeGreaterThan(0);
  }
  for (const entry of measurements.filter((measurement) => measurement.mode === "cold")) {
    expect(entry.crossingsPerOp, `${entry.scenario} cold crossed the binding`).toBeGreaterThan(0);
  }
});
