import { spawnSync } from "node:child_process";
import { mkdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { benchDefaults } from "../../../config/bench.ts";
import { benchEnv, benchValue } from "./benchargs.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoRoot = resolve(packageDir, "../..");
const args = process.argv.slice(2);
const env = benchEnv(args);
const testConfig = ["--config", "vite/tests.ts"];
/** The node lane loads only its own project so measuring native storage needs no browser toolchain. */
const nodeConfig = ["--config", "vite/bench.ts"];

if (args.includes("--browser-scale-matrix")) {
  runBrowserScaleMatrix(env, args.includes("--manual"));
  process.exit(0);
}

if (args.includes("--browser-scale-goal")) {
  runBrowserScaleGoalMatrix(env);
  process.exit(0);
}

if (args.includes("--browser-scale-stress")) {
  runBrowserScaleStressMatrix(env, args.includes("--manual"));
  process.exit(0);
}

if (args.includes("--metal-scale-matrix")) {
  runMetalScaleMatrix(env, args.includes("--manual"));
  process.exit(0);
}

if (args.includes("--metal-scale-goal")) {
  runMetalScaleGoalMatrix(env);
  process.exit(0);
}

if (args.includes("--metal-scale-stress")) {
  runMetalScaleStressMatrix(env, args.includes("--manual"));
  process.exit(0);
}

if (args.includes("--metal-reconnect-volume")) {
  env.EMBEDDED_METAL_BENCH_RECONNECT_VOLUME = "1";
  buildBrowserArtifacts(env);
  const result = spawnSync(
    "vp",
    [
      "test",
      "run",
      ...testConfig,
      "--project",
      "metal",
      "tests/metal/reconnect.ts",
      "-t",
      "benchmarks metal reconnect with remote volume",
    ],
    {
      cwd: packageDir,
      env,
      stdio: "inherit",
    },
  );
  process.exit(result.status ?? 1);
}

if (args.includes("--metal-scale")) {
  env.EMBEDDED_METAL_BENCH_SCALE = "1";
  buildBrowserArtifacts(env);
  const result = spawnSync(
    "vp",
    [
      "test",
      "run",
      ...testConfig,
      "--project",
      "metal",
      "tests/metal/scale.ts",
      "-t",
      "benchmarks metal remote scale sync",
    ],
    {
      cwd: packageDir,
      env,
      stdio: "inherit",
    },
  );
  process.exit(result.status ?? 1);
}

if (args.includes("--browser-scale")) {
  env.EMBEDDED_BROWSER_BENCH_SCALE = "1";
  buildBrowserArtifacts(env);
  const result = spawnSync(
    "vp",
    [
      "test",
      "run",
      ...testConfig,
      "--project",
      "browser",
      "tests/bench/browser/scale.ts",
      "-t",
      "benchmarks browser scale fanout",
    ],
    {
      cwd: packageDir,
      env,
      stdio: "inherit",
    },
  );
  process.exit(result.status ?? 1);
}

if (args.includes("--browser-startup")) {
  env.EMBEDDED_BROWSER_BENCH_STARTUP = "1";
  buildBrowserArtifacts(env);
  const result = spawnSync(
    "vp",
    [
      "test",
      "run",
      ...testConfig,
      "--project",
      "browser",
      "tests/browser/runtime.ts",
      "-t",
      "benchmarks browser startup and attach lifecycle",
    ],
    {
      cwd: packageDir,
      env,
      stdio: "inherit",
    },
  );
  process.exit(result.status ?? 1);
}

if (args.includes("--browser-remote")) {
  env.EMBEDDED_BROWSER_BENCH_REMOTE = "1";
  buildBrowserArtifacts(env);
  const result = spawnSync(
    "vp",
    [
      "test",
      "run",
      ...testConfig,
      "--project",
      "browser",
      "tests/bench/browser/remote.ts",
      "-t",
      "compares hosted Embedded convergence with direct Convex",
    ],
    {
      cwd: packageDir,
      env,
      stdio: "inherit",
    },
  );
  process.exit(result.status ?? 1);
}

if (args.includes("--browser")) {
  env.EMBEDDED_BROWSER_BENCH = "1";
  buildBrowserArtifacts(env);
  const result = spawnSync(
    "vp",
    [
      "test",
      "run",
      ...testConfig,
      "--project",
      "browser",
      "tests/browser/runtime.ts",
      "-t",
      "benchmarks browser real-world latency matrix",
    ],
    {
      cwd: packageDir,
      env,
      stdio: "inherit",
    },
  );
  process.exit(result.status ?? 1);
}

if (args.includes("--scale-matrix")) {
  runNodeScaleMatrix(env, args.includes("--manual"));
  process.exit(0);
}

if (args.includes("--scale-goal")) {
  runNodeScaleGoalMatrix(env);
  process.exit(0);
}

if (args.includes("--scale-stress")) {
  runNodeScaleStressMatrix(env, args.includes("--manual"));
  process.exit(0);
}

if (args.includes("--scale")) {
  env.EMBEDDED_BENCH_SCALE = "1";
  env.CONVEX_EMBEDDED_DEV_NATIVE ??= "1";
  run("cargo", ["build", "-p", "node", "--release", "--locked"], repoRoot);
  const result = spawnSync(
    "vp",
    [
      "test",
      "run",
      ...nodeConfig,
      "--project",
      "bench",
      "--disableConsoleIntercept",
      "tests/bench/scale.ts",
    ],
    {
      cwd: packageDir,
      env,
      stdio: "inherit",
    },
  );
  process.exit(result.status ?? 1);
}

if (usesNativeLayers(args)) {
  env.CONVEX_EMBEDDED_DEV_NATIVE ??= "1";
  run("cargo", ["build", "-p", "node", "--release", "--locked"], repoRoot);
}

process.exit(runNodeBench(env));

interface BenchmarkEntry {
  hz: number;
  meanMs: number;
  moeMs: number;
  rme: number;
  samples: number;
}

interface BenchmarkJsonReport {
  files: Array<{
    groups: Array<{
      benchmarks: Array<{
        hz: number;
        mean: number;
        moe: number;
        name: string;
        rme: number;
        sampleCount: number;
      }>;
      fullName: string;
    }>;
  }>;
}

interface BenchBaseline {
  maxRmePercent?: number;
  source: string;
  summaries: Array<{ gate?: boolean; hz: number; layer: string; meanMs: number; name: string }>;
  tolerancePercent?: number;
  version: 1 | 2;
}

interface BenchComparison {
  baselineHz: number;
  ceilingRatio: number;
  currentHz: number;
  key: string;
  ratio: number;
  rme: number;
  status: "fail" | "inconclusive" | "pass";
}

function runNodeBench(env: NodeJS.ProcessEnv): number {
  const trials = Math.max(1, Number(env.EMBEDDED_BENCH_TRIALS ?? "1"));
  const out = env.EMBEDDED_BENCH_OUT;
  const scratch = resolve(packageDir, "tests/bench/.out", `trials-${timestamp()}`);
  mkdirSync(scratch, { recursive: true });
  try {
    const reports: string[] = [];
    for (let trial = 0; trial < trials; trial += 1) {
      const json = out
        ? resolve(packageDir, trialOutPath(out, trial, trials))
        : join(scratch, `trial-${trial}.json`);
      const status = spawnSync(
        "vp",
        [
          "test",
          "bench",
          ...nodeConfig,
          "--project",
          "bench",
          "--disableConsoleIntercept",
          "--outputJson",
          json,
        ],
        { cwd: packageDir, env, stdio: "inherit" },
      ).status;
      if (status !== 0) return status ?? 1;
      reports.push(json);
    }

    const coldEnv = { ...env };
    if (out) coldEnv.EMBEDDED_BENCH_OUT = out.replace(/(\.json)?$/, ".cold.json");
    const cold = spawnSync(
      "vp",
      [
        "test",
        "run",
        ...nodeConfig,
        "--project",
        "bench",
        "--disableConsoleIntercept",
        "tests/bench/runtime.ts",
      ],
      { cwd: packageDir, env: coldEnv, stdio: "inherit" },
    ).status;
    if (cold !== 0) return cold ?? 1;

    if (!env.EMBEDDED_BENCH_COMPARE) return 0;
    return gateAgainstBaseline(reports, resolve(packageDir, env.EMBEDDED_BENCH_COMPARE), env);
  } finally {
    rmSync(scratch, { force: true, recursive: true });
  }
}

function trialOutPath(out: string, trial: number, trials: number): string {
  if (trials === 1) return out;
  return out.replace(/(\.json)?$/, `.trial${trial}.json`);
}

/**
 * A shortfall is only a regression when it survives the run's own sampling error. The gate compares
 * the baseline floor against both the measured throughput and the fastest end of its 95% confidence
 * interval (`mean - moe`), so a delta the margin of error already covers is reported as
 * inconclusive rather than as a proven regression.
 */
function gateAgainstBaseline(
  reports: readonly string[],
  baselinePath: string,
  env: NodeJS.ProcessEnv,
): number {
  const baseline = readComparisonBaseline(baselinePath);
  const measured = mergeTrials(reports);
  const tolerance =
    readEnvNumber(env, "EMBEDDED_BENCH_COMPARE_TOLERANCE_PERCENT") ??
    baseline.tolerancePercent ??
    0;
  const maxRme =
    readEnvNumber(env, "EMBEDDED_BENCH_MAX_RME_PERCENT") ?? baseline.maxRmePercent ?? 0;
  const floor = 1 - tolerance / 100;

  const comparisons: BenchComparison[] = [];
  for (const summary of baseline.summaries) {
    if (summary.gate === false) continue;
    const key = `${summary.layer}:${summary.name}`;
    const entry = measured.get(key);
    if (!entry) continue;
    const ratio = entry.hz / summary.hz;
    const ceilingHz =
      entry.meanMs > entry.moeMs ? 1_000 / (entry.meanMs - entry.moeMs) : Number.POSITIVE_INFINITY;
    const ceilingRatio = ceilingHz / summary.hz;
    comparisons.push({
      baselineHz: summary.hz,
      ceilingRatio,
      currentHz: entry.hz,
      key,
      ratio,
      rme: entry.rme,
      status:
        ratio >= floor
          ? "pass"
          : ceilingRatio >= floor || (maxRme > 0 && entry.rme > maxRme)
            ? "inconclusive"
            : "fail",
    });
  }

  printComparisons(comparisons, baseline, tolerance, maxRme, reports.length);
  const failures = comparisons.filter((comparison) => comparison.status === "fail");
  if (!failures.length) return 0;
  for (const failure of failures) {
    console.error(
      `Benchmark regression: ${failure.key} reached ${failure.ratio.toFixed(2)}x of ${baseline.source} and the whole ±${failure.rme.toFixed(2)}% confidence interval stays below the floor.`,
    );
  }
  return 1;
}

function printComparisons(
  comparisons: readonly BenchComparison[],
  baseline: BenchBaseline,
  tolerance: number,
  maxRme: number,
  trials: number,
): void {
  console.log("");
  console.log(
    `[comparison] baseline=${baseline.source} tolerance=${tolerance}% maxRme=${maxRme || "off"} trials=${trials}`,
  );
  console.log(
    `${"scenario".padEnd(46)} ${"current hz".padStart(12)} ${"baseline hz".padStart(12)} ${"ratio".padStart(8)} ${"ci ratio".padStart(9)} ${"rme".padStart(8)} ${"gate".padStart(13)}`,
  );
  for (const comparison of comparisons) {
    console.log(
      `${comparison.key.padEnd(46)} ${comparison.currentHz.toFixed(0).padStart(12)} ${comparison.baselineHz.toFixed(0).padStart(12)} ${`${comparison.ratio.toFixed(2)}x`.padStart(8)} ${`${comparison.ceilingRatio.toFixed(2)}x`.padStart(9)} ${`±${comparison.rme.toFixed(2)}%`.padStart(8)} ${comparison.status.padStart(13)}`,
    );
  }
}

function mergeTrials(reports: readonly string[]): Map<string, BenchmarkEntry> {
  const collected = new Map<string, BenchmarkEntry[]>();
  for (const path of reports) {
    const report = JSON.parse(readFileSync(path, "utf8")) as BenchmarkJsonReport;
    for (const file of report.files) {
      for (const group of file.groups) {
        const layer = group.fullName.split(" > ").at(-1) ?? group.fullName;
        for (const benchmark of group.benchmarks) {
          const key = `${layer}:${benchmark.name}`;
          const entries = collected.get(key) ?? [];
          entries.push({
            hz: benchmark.hz,
            meanMs: benchmark.mean,
            moeMs: benchmark.moe,
            rme: benchmark.rme,
            samples: benchmark.sampleCount,
          });
          collected.set(key, entries);
        }
      }
    }
  }

  const merged = new Map<string, BenchmarkEntry>();
  for (const [key, entries] of collected) {
    merged.set(key, {
      hz: median(entries.map((entry) => entry.hz)),
      meanMs: median(entries.map((entry) => entry.meanMs)),
      moeMs: median(entries.map((entry) => entry.moeMs)),
      rme: median(entries.map((entry) => entry.rme)),
      samples: entries.reduce((total, entry) => total + entry.samples, 0),
    });
  }
  return merged;
}

function readComparisonBaseline(path: string): BenchBaseline {
  const value = JSON.parse(readFileSync(path, "utf8")) as BenchBaseline;
  if ((value.version !== 1 && value.version !== 2) || !Array.isArray(value.summaries)) {
    throw new Error(`${path} is not a benchmark baseline file`);
  }
  return value;
}

function readEnvNumber(env: NodeJS.ProcessEnv, name: string): number | undefined {
  const raw = env[name];
  if (raw === undefined) return undefined;
  const parsed = Number(raw);
  if (!Number.isFinite(parsed) || parsed < 0) {
    throw new Error(`${name} must be a non-negative number`);
  }
  return parsed;
}

function median(values: readonly number[]): number {
  const sorted = [...values].sort((left, right) => left - right);
  const right = Math.floor(sorted.length / 2);
  if (sorted.length % 2 === 1) return sorted[right] ?? 0;
  return ((sorted[right - 1] ?? 0) + (sorted[right] ?? 0)) / 2;
}

function runNodeScaleMatrix(env: NodeJS.ProcessEnv, manual: boolean): void {
  const cases = manual
    ? [
        { clients: 20, durationMs: 5_000, revs: 500_000, timeoutMs: 300_000 },
        { clients: 50, durationMs: 5_000, revs: 1_000_000, timeoutMs: 300_000 },
      ]
    : quickScaleCases(2_000, 300_000);
  env.CONVEX_EMBEDDED_DEV_NATIVE ??= "1";
  run("cargo", ["build", "-p", "node", "--release", "--locked"], repoRoot);
  for (const entry of cases) {
    runScaleCase(env, entry, "scale");
  }
}

function runNodeScaleGoalMatrix(env: NodeJS.ProcessEnv): void {
  env.CONVEX_EMBEDDED_DEV_NATIVE ??= "1";
  run("cargo", ["build", "-p", "node", "--release", "--locked"], repoRoot);
  runAdaptiveScaleCases(env, goalScaleCases(5_000, 300_000), "scale");
}

function runNodeScaleStressMatrix(env: NodeJS.ProcessEnv, manual: boolean): void {
  env.CONVEX_EMBEDDED_DEV_NATIVE ??= "1";
  run("cargo", ["build", "-p", "node", "--release", "--locked"], repoRoot);
  for (const entry of stressScaleCases(2_000, 300_000, manual)) {
    runScaleCase(env, entry, "scale");
  }
}

function runBrowserScaleMatrix(env: NodeJS.ProcessEnv, manual: boolean): void {
  buildBrowserArtifacts(env);
  env.CONVEX_EMBEDDED_BENCH_SKIP_BROWSER_BUILD = "1";
  const cases = manual
    ? [
        { clients: 30, durationMs: 5_000, revs: 100_000 },
        { clients: 50, durationMs: 5_000, revs: 100_000 },
      ]
    : quickScaleCases(2_000);
  for (const entry of cases) {
    runScaleCase(env, entry, "browser-scale");
  }
}

function runBrowserScaleGoalMatrix(env: NodeJS.ProcessEnv): void {
  buildBrowserArtifacts(env);
  env.CONVEX_EMBEDDED_BENCH_SKIP_BROWSER_BUILD = "1";
  runAdaptiveScaleCases(env, goalScaleCases(5_000, 300_000), "browser-scale");
}

function runBrowserScaleStressMatrix(env: NodeJS.ProcessEnv, manual: boolean): void {
  buildBrowserArtifacts(env);
  env.CONVEX_EMBEDDED_BENCH_SKIP_BROWSER_BUILD = "1";
  for (const entry of stressScaleCases(2_000, 300_000, manual)) {
    runScaleCase(env, entry, "browser-scale");
  }
}

function runMetalScaleMatrix(env: NodeJS.ProcessEnv, manual: boolean): void {
  buildBrowserArtifacts(env);
  env.CONVEX_EMBEDDED_BENCH_SKIP_BROWSER_BUILD = "1";
  const cases = manual
    ? [
        { clients: 30, durationMs: 10_000, revs: 100_000, timeoutMs: 300_000 },
        { clients: 50, durationMs: 10_000, revs: 100_000, timeoutMs: 300_000 },
      ]
    : quickScaleCases(5_000, 300_000);
  for (const entry of cases) {
    runScaleCase(env, entry, "metal-scale");
  }
}

function runMetalScaleGoalMatrix(env: NodeJS.ProcessEnv): void {
  buildBrowserArtifacts(env);
  env.CONVEX_EMBEDDED_BENCH_SKIP_BROWSER_BUILD = "1";
  runAdaptiveScaleCases(env, goalScaleCases(10_000, 300_000), "metal-scale");
}

function runMetalScaleStressMatrix(env: NodeJS.ProcessEnv, manual: boolean): void {
  buildBrowserArtifacts(env);
  env.CONVEX_EMBEDDED_BENCH_SKIP_BROWSER_BUILD = "1";
  for (const entry of stressScaleCases(10_000, 300_000, manual)) {
    runScaleCase(env, entry, "metal-scale");
  }
}

function goalScaleCases(
  durationMs: number,
  timeoutMs: number,
): Array<{
  clients: number;
  durationMs: number;
  revs: number;
  timeoutMs: number;
}> {
  const clients = [1, 2, 3, 5, 8, 10, 15, 20, 30, 40, 50, 75, 100];
  const revs = [1_000, 2_000, 5_000, 10_000, 20_000, 50_000, 100_000, 200_000, 500_000];
  const volume = revs.map((revCount) => ({
    clients: 1,
    durationMs,
    revs: revCount,
    timeoutMs,
  }));
  const fanout = clients.map((clientCount) => ({
    clients: clientCount,
    durationMs,
    revs: 10_000,
    timeoutMs,
  }));
  return [
    ...new Map(
      [...volume, ...fanout].map((entry) => [`${entry.clients}:${entry.revs}`, entry]),
    ).values(),
  ];
}

function quickScaleCases(
  durationMs: number,
  timeoutMs?: number,
): Array<{
  clients: number;
  durationMs: number;
  revs: number;
  timeoutMs?: number;
}> {
  return [
    { clients: 1, durationMs, revs: 1_000, timeoutMs },
    { clients: 1, durationMs, revs: 2_000, timeoutMs },
    { clients: 1, durationMs, revs: 5_000, timeoutMs },
    { clients: 2, durationMs, revs: 1_000, timeoutMs },
    { clients: 5, durationMs, revs: 1_000, timeoutMs },
  ];
}

function stressScaleCases(
  durationMs: number,
  timeoutMs: number,
  manual: boolean,
): Array<{
  clients: number;
  durationMs: number;
  revs: number;
  skipRevList: true;
  timeoutMs: number;
}> {
  const revs = manual
    ? [200_000, 500_000, 1_000_000, 2_000_000, 5_000_000]
    : [200_000, 500_000, 1_000_000];
  const volume = revs.map((revCount) => ({
    clients: 1,
    durationMs,
    revs: revCount,
    skipRevList: true as const,
    timeoutMs,
  }));
  return [
    ...volume,
    {
      clients: 100,
      durationMs,
      revs: 100_000,
      skipRevList: true as const,
      timeoutMs,
    },
  ];
}

function runScaleCase(
  env: NodeJS.ProcessEnv,
  entry: {
    clients: number;
    durationMs: number;
    revs: number;
    skipRevList?: boolean;
    timeoutMs?: number;
    writes?: number;
  },
  mode: "browser-scale" | "metal-scale" | "scale",
): string {
  const skipSuffix = entry.skipRevList === true ? "-skip-rev-list" : "";
  const volumeNoun = mode === "metal-scale" ? "revs" : "rows";
  const out = `tests/bench/.out/${mode}-${entry.clients}clients-${entry.revs}${volumeNoun}${skipSuffix}-${timestamp()}.json`;
  const args = [
    "run",
    "@estifanos-sh/convex-embedded#bench",
    `--${mode}`,
    "--clients",
    String(entry.clients),
    mode === "metal-scale" ? "--revs" : "--rows",
    String(entry.revs),
    "--out",
    out,
  ];
  if (mode === "metal-scale") {
    args.push("--writes", String(entry.writes ?? benchDefaults.metal.writes));
  } else {
    args.push("--duration-ms", String(entry.durationMs));
  }
  if (mode === "scale") {
    args.push("--operations", String(entry.writes ?? benchDefaults.node.scale.operations));
  }
  if (entry.timeoutMs !== undefined) {
    args.push("--timeout-ms", String(entry.timeoutMs));
  }
  if (entry.skipRevList === true) {
    args.push("--skip-rev-list");
  }
  run("vp", args, packageDir);
  return resolve(packageDir, out);
}

interface ScaleSignal {
  meanMs: number;
  p95Ms: number;
}

function runAdaptiveScaleCases(
  env: NodeJS.ProcessEnv,
  cases: ReturnType<typeof goalScaleCases>,
  mode: "browser-scale" | "metal-scale" | "scale",
): void {
  const signals = new Map<number, ScaleSignal>();
  for (const entry of cases) {
    const out = runScaleCase(env, entry, mode);
    if (entry.clients === 1) signals.set(entry.revs, readScaleSignal(out));
  }
  const volumes = [...signals.keys()].sort((left, right) => left - right);
  for (let index = 1; index < volumes.length; index += 1) {
    const lower = volumes[index - 1]!;
    const upper = volumes[index]!;
    if (isScaleKnee(signals.get(lower)!, signals.get(upper)!)) {
      refineScaleKnee(env, mode, lower, upper, signals, cases[0]!);
    }
  }
}

function refineScaleKnee(
  env: NodeJS.ProcessEnv,
  mode: "browser-scale" | "metal-scale" | "scale",
  initialLower: number,
  initialUpper: number,
  signals: Map<number, ScaleSignal>,
  template: ReturnType<typeof goalScaleCases>[number],
): void {
  let lower = initialLower;
  let upper = initialUpper;
  while (upper - lower > Math.max(1_000, Math.floor(upper * 0.1))) {
    const midpoint = Math.round((lower + (upper - lower) / 2) / 1_000) * 1_000;
    if (midpoint <= lower || midpoint >= upper) return;
    const out = runScaleCase(env, { ...template, clients: 1, revs: midpoint }, mode);
    const signal = readScaleSignal(out);
    signals.set(midpoint, signal);
    if (isScaleKnee(signals.get(lower)!, signal)) upper = midpoint;
    else lower = midpoint;
  }
}

function readScaleSignal(out: string): ScaleSignal {
  const report = JSON.parse(readFileSync(out, "utf8")) as {
    results?: {
      mutation?: { write?: { meanMs?: number; p95Ms?: number } };
      revCycleMs?: { mean?: number; p95?: number };
      revCreateMs?: { mean?: number; p95?: number };
      writeMs?: { mean?: number; p95?: number };
    };
  };
  const meanMs =
    report.results?.mutation?.write?.meanMs ??
    report.results?.revCycleMs?.mean ??
    report.results?.revCreateMs?.mean ??
    report.results?.writeMs?.mean;
  const p95Ms =
    report.results?.mutation?.write?.p95Ms ??
    report.results?.revCycleMs?.p95 ??
    report.results?.revCreateMs?.p95 ??
    report.results?.writeMs?.p95;
  if (!Number.isFinite(meanMs) || !Number.isFinite(p95Ms)) {
    throw new Error(`Scale report ${out} does not contain finite write mean and p95 latency.`);
  }
  return { meanMs: meanMs!, p95Ms: p95Ms! };
}

function isScaleKnee(lower: ScaleSignal, upper: ScaleSignal): boolean {
  return upper.meanMs > lower.meanMs * 1.25 || upper.p95Ms > lower.p95Ms * 1.25;
}

function run(command: string, args: string[], cwd: string): void {
  const result = spawnSync(command, args, { cwd, stdio: "inherit" });
  if (result.status !== 0) {
    process.exit(result.status ?? 1);
  }
}

function buildBrowserArtifacts(env: NodeJS.ProcessEnv): void {
  if (env.CONVEX_EMBEDDED_BENCH_SKIP_BROWSER_BUILD === "1") return;
  run("vp", ["pack"], packageDir);
  run("node", ["scripts/wasm.ts"], packageDir);
}

function usesNativeLayers(args: string[]): boolean {
  const layer = benchValue(args, "--layer");
  if (!layer) return true;
  const layers = layer.split(",").map((part) => part.trim());
  return layers.some((part) => part === "all" || part === "native");
}

function timestamp(): string {
  return new Date().toISOString().replaceAll(/\D/g, "").slice(0, 14);
}
