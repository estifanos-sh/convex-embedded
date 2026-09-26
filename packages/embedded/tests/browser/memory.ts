/**
 * Release-WASM memory regression gate.
 *
 * Each sample runs in a fresh dedicated worker and opens the packaged `dist/wasm/index.wasm` store.
 * The worker observes the exact shared `WebAssembly.Memory` constructed by the package, then drives
 * boot, 100-row steady state, or a 10k-row remote-shaped volume commit. `buffer.byteLength` is the
 * committed linear-memory high-water. The constructor's `maximum` is reported separately because
 * engines may reserve that virtual range even though it is not JavaScript heap or committed memory.
 * Chromium makes this deterministic in CI; it does not model WebKit's process kill threshold, so a
 * passing gate complements rather than replaces physical iPhone/iPad validation.
 */
import { describe, expect, test } from "vitest";

import memoryBudget from "../bench/memory.json";
import {
  compareMemory,
  readMemoryBaseline,
  summarizeMemory,
  type MemorySample,
  type MemoryScenario,
} from "../bench/harness/memory";
import { runWorker } from "../testkit/browser/worker";
import type { CycleSample, WatchSample } from "./memoryworker";

interface MemoryResult extends MemorySample {
  rows: number;
}

const baseline = readMemoryBaseline(memoryBudget);
const RUNS = 3;
const REPEATABILITY_SPREAD_KIB = 16 * 1024;
const BOOT_ROWS = 2_000;
const scenarios: ReadonlyArray<{ expectedRows: number; rows: number; scenario: MemoryScenario }> = [
  { expectedRows: BOOT_ROWS, rows: 0, scenario: "boot" },
  { expectedRows: 100, rows: 100, scenario: "steady100" },
  { expectedRows: 10_000, rows: 10_000, scenario: "pull10k" },
];

describe("release WASM memory", () => {
  test("stays inside mobile high-water and reservation budgets", async () => {
    const samples: MemorySample[] = [];
    for (const { expectedRows, rows, scenario } of scenarios) {
      for (let run = 0; run < RUNS; run += 1) {
        const result = await sampleMemory(scenario, rows, run);
        expect(result.rows, `${scenario} run ${run + 1} row count`).toBe(expectedRows);
        expect(result.settledKiB).toBeLessThanOrEqual(result.peakKiB);
        samples.push(result);
      }
    }

    const summaries = summarizeMemory(samples);
    console.info(
      "release WASM memory samples",
      JSON.stringify({
        distinction:
          "peak/settled are committed WASM linear memory; maximum is its reservation limit; jsHeapUsed is independent optional engine telemetry",
        samples,
        summaries,
      }),
    );

    for (const summary of summaries) {
      expect(summary.runs, summary.scenario).toBe(RUNS);
      expect(summary.spreadKiB, `${summary.scenario} fresh-worker spread`).toBeLessThanOrEqual(
        REPEATABILITY_SPREAD_KIB,
      );
    }

    const worst = summaries.map((summary) => ({
      initialKiB: summary.initialKiB,
      jsHeapUsedKiB: summary.jsHeapUsedKiB,
      maximumKiB: summary.maximumKiB,
      peakKiB: summary.peakKiB,
      scenario: summary.scenario,
      settledKiB: summary.settledKiB,
    }));
    const failures = compareMemory(worst, baseline).filter(
      (comparison) => comparison.status === "fail",
    );
    expect(failures, JSON.stringify({ failures, summaries })).toEqual([]);
  }, 180_000);
});

/**
 * Counted gates on the `--testkit` artifact, whose counting allocator reports every thread's live
 * heap bytes. A leak in a browser store is permanent: linear memory grows and is never returned.
 * Samples follow a full JS collection, so a napi wrapper awaiting finalization is not counted as
 * retained; `close` itself must release the store, leaving only those wrappers. Linear memory is
 * judged by its plateau, never by its size after a fixed cycle: where the allocator's first pages
 * settle moves with the static data's layout, so a few bytes of rodata can add a page early, but a
 * leak keeps adding them.
 */
describe("testkit WASM heap", () => {
  const CYCLES = 32;
  const SETTLED = 16;
  const GROUPS = 50;
  const WATCHES = 200;
  /** What a closed store's napi wrappers hold until they are finalized. */
  const WRAPPERS = 1024;

  test("a store opened and closed again in one instance leaves nothing behind", async () => {
    const samples = await inWorker<CycleSample[]>({
      op: "cycles",
      cycles: CYCLES,
      groups: GROUPS,
      storageId: `cycles-${crypto.randomUUID()}`,
    });
    console.info("testkit WASM open/close cycles", JSON.stringify(samples));
    expect(samples).toHaveLength(CYCLES);
    const settled = samples[CYCLES - SETTLED - 1];
    if (settled === undefined) throw new Error("no settled cycle sample");
    const later = samples.slice(CYCLES - SETTLED);
    expect(
      later.map((sample) => sample.liveBytes - settled.liveBytes),
      "live heap growth over the last cycles",
    ).toEqual(later.map(() => 0));
    // Linear memory never shrinks and holds the most the heap ever held at once. The store grows
    // every cycle, and the engine holds its segments' block indexes while open, so that peak
    // grows with it; a cycle may grow linear memory only as far as its peak grew, to the
    // 64 KiB page, never by what a closed store left behind.
    const PAGE = 65_536;
    expect(
      later
        .map((sample) => ({
          linear: sample.linearBytes - settled.linearBytes,
          peak: sample.peakBytes - settled.peakBytes,
        }))
        .filter(({ linear, peak }) => linear > Math.ceil(Math.max(0, peak) / PAGE) * PAGE),
      "linear memory growth past the heap's peak growth over the last cycles",
    ).toEqual([]);
    expect(
      samples
        .map((sample) => sample.closedBytes - sample.liveBytes)
        .filter((awaiting) => awaiting > WRAPPERS),
      "bytes a closed store holds until its wrappers are collected",
    ).toEqual([]);
  }, 180_000);

  test("a watched query subscribed and stopped returns the heap to its baseline", async () => {
    const sample = await inWorker<WatchSample>({
      op: "watch",
      cycles: WATCHES,
      rows: 200,
      storageId: `watch-${crypto.randomUUID()}`,
    });
    console.info("testkit WASM watch cycles", JSON.stringify(sample));
    expect(sample.liveBytes - sample.baselineBytes, "live heap growth").toBeLessThanOrEqual(0);
    expect(
      sample.linearBytes - sample.settledLinearBytes,
      "linear memory growth over the second half",
    ).toBe(0);
  }, 180_000);
});

async function inWorker<T>(request: Record<string, unknown>): Promise<T> {
  const worker = new Worker(new URL("./memoryworker.ts", import.meta.url), { type: "module" });
  try {
    return await runWorker<T>(
      worker,
      request,
      150_000,
      `${String(request.op)} heap sample timed out`,
      `${String(request.op)} heap worker failed`,
    );
  } finally {
    worker.terminate();
  }
}

async function sampleMemory(
  scenario: MemoryScenario,
  rows: number,
  run: number,
): Promise<MemoryResult> {
  const worker = new Worker(new URL("./memoryworker.ts", import.meta.url), { type: "module" });
  const storageId = `memory-${scenario}-${run}-${crypto.randomUUID()}`;
  try {
    if (scenario === "boot") await seedBootStore(storageId);
    return await runWorker<MemoryResult>(
      worker,
      { op: "memory", rows, scenario, storageId },
      120_000,
      `${scenario} release-WASM memory sample timed out`,
      `${scenario} memory worker failed`,
    );
  } finally {
    worker.terminate();
  }
}

async function seedBootStore(storageId: string): Promise<void> {
  const worker = new Worker(new URL("./memoryworker.ts", import.meta.url), { type: "module" });
  try {
    await runWorker(
      worker,
      { op: "seed", rows: BOOT_ROWS, storageId },
      80_000,
      "boot memory fixture timed out",
      "boot memory fixture worker failed",
    );
  } finally {
    worker.terminate();
  }
}
