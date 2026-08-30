/**
 * Cold-read latency. Every other node scenario moved to `runtime.bench.ts` and is measured by
 * `vp test bench`, but a cache-miss read needs the runtime read cache dropped immediately before
 * each timed call. Benchmark mode runs no per-iteration hook — tinybench's `setup` fires once per
 * phase — so clearing the cache there would measure a warm read, and clearing it inside the timed
 * body would fold the clear into the sample. The measured miss also has to be *proved* to be a
 * miss, which is what the cache hit/miss delta reported here is for.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname } from "node:path";
import { performance } from "node:perf_hooks";

import { expect, test } from "vitest";

import {
  createNativeRuntimeBenchHarness,
  type RuntimeBenchHarness,
  runtimeBenchRevs,
} from "./harness/fixture";
import { nodeBenchOptions, type NodeBenchOptions } from "./harness/node";
import {
  trialAggregate,
  trialRead,
  type TrialAggregate,
  type TrialMeasurement,
} from "./harness/trials";
import type { ReadCacheStats } from "../../src/storage/binding";

interface ColdResult extends TrialMeasurement {
  iterations: number;
  name: string;
  trialAggregate?: TrialAggregate;
}

interface ColdReport {
  iterations: number;
  layer: "runtime-cold";
  node: string;
  results: ColdResult[];
  rows: number;
  runtime: "typescript";
  semanticNotes: string[];
  smoke: boolean;
  timestamp: string;
  trials?: number;
  version: 4;
  warmups: number;
}

interface ColdScenario {
  name: string;
  run(harness: RuntimeBenchHarness): unknown;
}

const scenarios: ColdScenario[] = [
  {
    name: "query.get.cache_miss",
    run: (harness) => harness.runner.runQuery(runtimeBenchRevs.get, { id: harness.ids[0] }),
  },
  ...[20, 100, 1_000].map((limit) => ({
    name: `query.index.take${limit}.cache_miss`,
    run: (harness: RuntimeBenchHarness) =>
      harness.runner.runQuery(runtimeBenchRevs.listByChannel, {
        channel: harness.channel,
        limit,
      }),
  })),
  {
    name: "query.index.count.cache_miss",
    run: (harness) =>
      harness.runner.runQuery(runtimeBenchRevs.countByChannel, { channel: harness.channel }),
  },
];

const options = nodeBenchOptions();

test.skipIf(!options.layers.includes("runtime-cold"))(
  "typescript runtime cold-read benchmark",
  async () => {
    const results = await runTrials(options);
    const report: ColdReport = {
      iterations: options.iterations,
      layer: "runtime-cold",
      node: process.version,
      results,
      rows: options.rows,
      runtime: "typescript",
      semanticNotes: [
        "the runtime read cache is dropped before every timed call, so each sample is a cache miss",
        "the cache miss count is the proof the cold path ran; a zero miss count invalidates the run",
        "throughput gates live in tests/bench/runtime.bench.ts and scripts/bench.ts, not here",
        ...(options.trials > 1
          ? [
              "public metrics are the median of fresh, serial trials; pooled samples stay diagnostic",
            ]
          : []),
      ],
      smoke: options.smoke,
      timestamp: new Date().toISOString(),
      trials: options.trials > 1 ? options.trials : undefined,
      version: 4,
      warmups: options.warmups,
    };

    printReport(report);
    if (options.out) {
      mkdirSync(dirname(options.out), { recursive: true });
      writeFileSync(options.out, `${JSON.stringify(report, null, 2)}\n`);
      console.log(`\nWrote ${options.out}`);
    }

    expect(report.results.map((result) => result.name)).toEqual(
      scenarios.map((scenario) => scenario.name),
    );
    for (const result of report.results) {
      expect(Number.isFinite(result.hz)).toBe(true);
      expect(result.iterations).toBe(options.iterations);
      expect(result.trialAggregate?.count ?? 1).toBe(options.trials);
      expect(result.cacheMisses ?? 0).toBeGreaterThan(0);
    }
  },
  300_000,
);

async function runTrials(benchOptions: NodeBenchOptions): Promise<ColdResult[]> {
  const trials: ColdResult[][] = [];
  for (let trial = 0; trial < benchOptions.trials; trial += 1) {
    trials.push(await runScenarios(benchOptions));
  }
  const first = trials[0]!;
  if (trials.length === 1) return first;
  return first.map((result, index) => {
    const runs = trials.map((trial) => trial[index]!);
    const aggregate = trialAggregate(runs);
    return { ...result, ...aggregate.metrics, trialAggregate: aggregate.aggregate };
  });
}

async function runScenarios(benchOptions: NodeBenchOptions): Promise<ColdResult[]> {
  const results: ColdResult[] = [];
  for (const scenario of scenarios) {
    const harness = await createNativeRuntimeBenchHarness({ seedRows: benchOptions.rows });
    try {
      results.push(await measure(scenario, harness, benchOptions.iterations));
    } finally {
      await harness.close();
    }
  }
  return results;
}

async function measure(
  scenario: ColdScenario,
  harness: RuntimeBenchHarness,
  iterations: number,
): Promise<ColdResult> {
  const clear = harness.clearReadCache;
  if (!clear) throw new Error("the cold-read benchmark requires a clearable runtime read cache");

  for (let index = 0; index < options.warmups; index += 1) {
    clear();
    await scenario.run(harness);
  }

  const startStats = harness.readCacheStats?.();
  const startHeap = process.memoryUsage().heapUsed;
  const samples: number[] = [];
  for (let index = 0; index < iterations; index += 1) {
    clear();
    const started = performance.now();
    await scenario.run(harness);
    samples.push(performance.now() - started);
  }
  const heapDeltaBytes = process.memoryUsage().heapUsed - startHeap;
  const endStats = harness.readCacheStats?.();
  const cacheDelta = diffStats(startStats, endStats);

  return {
    cacheBytes: endStats?.bytes,
    cacheHits: cacheDelta?.hits,
    cacheMisses: cacheDelta?.misses,
    heapBytesPerOp: heapDeltaBytes / iterations,
    heapDeltaBytes,
    iterations,
    name: scenario.name,
    samplesMs: samples,
    ...trialRead(samples),
  };
}

function diffStats(
  before: ReadCacheStats | undefined,
  after: ReadCacheStats | undefined,
): { hits: number; misses: number } | undefined {
  if (!before || !after) return undefined;
  return {
    hits: sumStats(after.hits) - sumStats(before.hits),
    misses: sumStats(after.misses) - sumStats(before.misses),
  };
}

function sumStats(stats: Record<string, number>): number {
  return Object.values(stats).reduce((sum, value) => sum + value, 0);
}

function printReport(report: ColdReport): void {
  console.log("Embedded runtime cold-read benchmark");
  const trials = report.trials ? ` trials=${report.trials}` : "";
  console.log(
    `runtime=typescript node=${report.node} layer=runtime-cold rows=${report.rows} iterations=${report.iterations}${trials} warmups=${report.warmups}`,
  );
  for (const note of report.semanticNotes) console.log(`note=${note}`);
  console.log("");
  console.log(
    `${"scenario".padEnd(30)} ${"ops/sec".padStart(12)} ${"mean ms".padStart(10)} ${"p95 ms".padStart(10)} ${"p99 ms".padStart(10)} ${"max ms".padStart(10)} ${"rsd %".padStart(8)} ${"cache h/m".padStart(13)} ${"heap KB".padStart(9)}`,
  );
  for (const result of report.results) {
    console.log(
      `${result.name.padEnd(30)} ${format(result.hz).padStart(12)} ${format(result.meanMs).padStart(10)} ${format(result.p95Ms).padStart(10)} ${format(result.p99Ms).padStart(10)} ${format(result.maxMs).padStart(10)} ${(result.relativeStddev * 100).toFixed(1).padStart(8)} ${formatCache(result).padStart(13)} ${format((result.heapDeltaBytes ?? 0) / 1024).padStart(9)}`,
    );
  }
}

function format(value: number): string {
  if (value >= 1_000) return value.toFixed(0);
  if (value >= 100) return value.toFixed(1);
  return value.toFixed(3);
}

function formatCache(result: ColdResult): string {
  if (result.cacheHits === undefined || result.cacheMisses === undefined) return "";
  return `${result.cacheHits}/${result.cacheMisses}`;
}
