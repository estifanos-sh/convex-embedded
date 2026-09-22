import { parseLayers } from "../../config/bench-options.js";

export function usesNativeLayers(args: string[]): boolean {
  return parseLayers(benchValue(args, "--layer") ?? "all").some((layer) => layer !== "memory");
}

export function benchEnv(
  args: readonly string[],
  source: NodeJS.ProcessEnv = process.env,
): NodeJS.ProcessEnv {
  const env = { ...source };
  if (args.includes("--smoke")) env.EMBEDDED_BENCH_SMOKE = "1";
  const rows = benchValue(args, "--rows");
  const iterations = benchValue(args, "--iterations");
  const layer = benchValue(args, "--layer");
  const out = benchValue(args, "--out");
  const trials = benchValue(args, "--trials");
  const warmups = benchValue(args, "--warmups");
  if (rows) env.EMBEDDED_BENCH_ROWS = rows;
  if (iterations) env.EMBEDDED_BENCH_ITERATIONS = iterations;
  if (layer) env.EMBEDDED_BENCH_LAYER = layer;
  if (trials) env.EMBEDDED_BENCH_TRIALS = trials;
  if (out) env.EMBEDDED_BENCH_OUT = out;
  if (warmups) env.EMBEDDED_BENCH_WARMUPS = warmups;
  return env;
}

export function benchValue(args: readonly string[], flag: string): string | undefined {
  const index = args.indexOf(flag);
  if (index === -1) return undefined;
  const value = args[index + 1];
  if (!value) throw new Error(`${flag} requires a value`);
  return value;
}
