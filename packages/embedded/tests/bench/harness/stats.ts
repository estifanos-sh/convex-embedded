import type { BrowserScaleBenchSample } from "./types.js";

export interface BenchStats {
  max: number;
  mean: number;
  min: number;
  p50: number;
  p90: number;
}

export function summarizeBenchSamples(values: number[]): BrowserScaleBenchSample {
  const sorted = [...values].sort((a, b) => a - b);
  const sum = sorted.reduce((total, value) => total + value, 0);
  const percentile = (percent: number) =>
    sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * percent) - 1)] ?? 0;
  return {
    max: sorted[sorted.length - 1] ?? 0,
    mean: sum / Math.max(1, sorted.length),
    min: sorted[0] ?? 0,
    p50: percentile(0.5),
    p90: percentile(0.9),
    p95: percentile(0.95),
    p99: percentile(0.99),
    samples: values.length,
  };
}
