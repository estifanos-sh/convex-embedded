import { benchDefaults, parseLayers, type BenchLayer } from "../../config/bench-options.js";

export interface NodeBenchOptions {
  iterations: number;
  layers: BenchLayer[];
  out?: string;
  rows: number;
  smoke: boolean;
  split: boolean;
  trials: number;
  warmups: number;
  watcherFanout: number;
}

export function nodeBenchOptions(): NodeBenchOptions {
  const smoke = process.env.EMBEDDED_BENCH_SMOKE === "1";
  const runtime = benchDefaults.node.runtime;
  const iterations =
    readNumber("EMBEDDED_BENCH_ITERATIONS") ??
    (smoke ? runtime.smokeIterations : runtime.iterations);
  const requestedWarmups =
    readNumber("EMBEDDED_BENCH_WARMUPS") ?? readNumber("EMBEDDED_BENCH_WARMUP") ?? runtime.warmups;
  return {
    iterations,
    layers: parseLayers(process.env.EMBEDDED_BENCH_LAYER ?? "all"),
    out: process.env.EMBEDDED_BENCH_OUT,
    rows: readNumber("EMBEDDED_BENCH_ROWS") ?? (smoke ? runtime.smokeRows : runtime.rows),
    smoke,
    split: process.env.EMBEDDED_BENCH_SPLIT === "1",
    trials: readNumber("EMBEDDED_BENCH_TRIALS") ?? 1,
    warmups: Math.min(iterations, requestedWarmups),
    watcherFanout: readNonNegativeNumber("EMBEDDED_BENCH_WATCHERS") ?? runtime.watcherFanout,
  };
}

export function readNumber(name: string): number | undefined {
  const raw = process.env[name];
  if (raw === undefined) return undefined;
  const parsed = Number(raw);
  if (!Number.isFinite(parsed) || parsed <= 0) {
    throw new Error(`${name} must be a positive number`);
  }
  return Math.floor(parsed);
}

export function readNonNegativeNumber(name: string): number | undefined {
  const raw = process.env[name];
  if (raw === undefined) return undefined;
  const parsed = Number(raw);
  if (!Number.isFinite(parsed) || parsed < 0) {
    throw new Error(`${name} must be a non-negative number`);
  }
  return Math.floor(parsed);
}
