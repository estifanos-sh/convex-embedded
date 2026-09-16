import { environmentValue } from "../../../../config/workspace.js";

type BrowserProfile = "full" | "smoke";
type BrowserTab = "one" | "two";

export const benchDefaults = {
  causal: {
    backlogDepths: [0, 100, 500],
    budgetMs: 1_800_000,
    hardLimitMs: 5_000,
    operations: 20,
    rounds: 5,
    seedBatch: 25,
    targetMs: 800,
    timeoutMs: 90_000,
    writers: [2, 6],
  },
  browser: {
    iterations: 100,
    warmups: 3,
    profile: "smoke",
    rowCounts: [0, 10, 100, 1_000],
    tabs: ["one", "two"],
    latencyP99BudgetMs: 10,
    timeoutMs: 300_000,
    scaleClients: 2,
    scaleDurationMs: 250,
    scaleRows: 1_000,
  },
  hosted: {
    clients: 5,
    writes: 50,
    scaleRevs: 2_000,
    reconnectRevs: 5,
    timeoutMs: 120_000,
  },
  node: {
    runtime: {
      iterations: 1_000,
      smokeIterations: 25,
      warmups: 100,
      rows: 10_000,
      smokeRows: 250,
      watcherFanout: 0,
    },
    scale: {
      clients: 8,
      smokeClients: 2,
      durationMs: 2_000,
      smokeDurationMs: 100,
      operations: 1_000,
      smokeOperations: 20,
      rows: 100_000,
      smokeRows: 1_000,
      seedBatchSize: 10_000,
    },
  },
} as const;

export function readDefaultNumber(name: string, fallback: number): number {
  const raw = environmentValue(name);
  if (raw === undefined) return fallback;
  const value = Number(raw);
  return Number.isFinite(value) ? value : fallback;
}

export function readList(name: string, fallback: readonly number[]): number[] {
  const raw = environmentValue(name);
  if (raw === undefined) return [...fallback];
  const parsed = raw
    .split(",")
    .map((part) => Number(part.trim()))
    .filter((part) => Number.isFinite(part) && part >= 0);
  return parsed.length > 0 ? parsed : [...fallback];
}

export function readTabs(name: string, fallback: readonly BrowserTab[]): BrowserTab[] {
  const raw = environmentValue(name);
  if (raw === undefined) return [...fallback];
  const parsed = raw
    .split(",")
    .map((part) => part.trim())
    .filter((part): part is BrowserTab => part === "one" || part === "two");
  return parsed.length > 0 ? parsed : [...fallback];
}

export function browserBench() {
  const defaults = benchDefaults.browser;
  return {
    iterations: readDefaultNumber("EMBEDDED_BROWSER_BENCH_ITERATIONS", defaults.iterations),
    warmups: readDefaultNumber("EMBEDDED_BROWSER_BENCH_WARMUPS", defaults.warmups),
    profile: browserBenchProfile(),
    rowCounts: readList("EMBEDDED_BROWSER_BENCH_ROWS", defaults.rowCounts),
    tabs: readTabs("EMBEDDED_BROWSER_BENCH_TABS", defaults.tabs),
    latencyP99BudgetMs: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_LATENCY_P90_BUDGET_MS",
      defaults.latencyP99BudgetMs,
    ),
    timeoutMs: readDefaultNumber("EMBEDDED_BROWSER_BENCH_TIMEOUT_MS", defaults.timeoutMs),
    scaleClients: readDefaultNumber("EMBEDDED_BROWSER_BENCH_CLIENTS", defaults.scaleClients),
    scaleDurationMs: readDefaultNumber(
      "EMBEDDED_BROWSER_BENCH_DURATION_MS",
      defaults.scaleDurationMs,
    ),
    scaleRows: readDefaultNumber("EMBEDDED_BROWSER_BENCH_SCALE_ROWS", defaults.scaleRows),
  };
}

export function causalBench() {
  const defaults = benchDefaults.causal;
  return {
    backlogDepths: readList("EMBEDDED_CAUSAL_BENCH_DEPTHS", defaults.backlogDepths),
    budgetMs: readDefaultNumber("EMBEDDED_CAUSAL_BENCH_BUDGET_MS", defaults.budgetMs),
    hardLimitMs: readDefaultNumber("EMBEDDED_CAUSAL_BENCH_HARD_LIMIT_MS", defaults.hardLimitMs),
    operations: readDefaultNumber("EMBEDDED_CAUSAL_BENCH_OPERATIONS", defaults.operations),
    out: environmentValue("EMBEDDED_CAUSAL_BENCH_OUT"),
    rounds: readDefaultNumber("EMBEDDED_CAUSAL_BENCH_ROUNDS", defaults.rounds),
    seedBatch: readDefaultNumber("EMBEDDED_CAUSAL_BENCH_SEED_BATCH", defaults.seedBatch),
    targetMs: readDefaultNumber("EMBEDDED_CAUSAL_BENCH_TARGET_MS", defaults.targetMs),
    timeoutMs: readDefaultNumber("EMBEDDED_CAUSAL_BENCH_TIMEOUT_MS", defaults.timeoutMs),
    writers: readList("EMBEDDED_CAUSAL_BENCH_WRITERS", defaults.writers),
  };
}

export function hostedBench() {
  const defaults = benchDefaults.hosted;
  return {
    clients: readDefaultNumber("EMBEDDED_HOSTED_BENCH_CLIENTS", defaults.clients),
    writes: readDefaultNumber("EMBEDDED_HOSTED_BENCH_WRITES", defaults.writes),
    scaleRevs: readDefaultNumber("EMBEDDED_HOSTED_BENCH_REVS", defaults.scaleRevs),
    timeoutMs: readDefaultNumber("EMBEDDED_HOSTED_BENCH_TIMEOUT_MS", defaults.timeoutMs),
  };
}

function browserBenchProfile(): BrowserProfile {
  const raw = environmentValue("EMBEDDED_BROWSER_BENCH_PROFILE");
  if (raw === "full") return "full";
  if (raw === "smoke") return "smoke";
  return benchDefaults.browser.profile;
}

export type BenchLayer =
  | "adapter"
  | "binding"
  | "client"
  | "memory"
  | "runtime-cold"
  | "runtime-hot"
  | "runtime-insert";

const layerNames = [
  "adapter",
  "binding",
  "client",
  "memory",
  "runtime-cold",
  "runtime-hot",
  "runtime-insert",
] as const satisfies readonly BenchLayer[];

export function parseLayers(raw: string): BenchLayer[] {
  const layers = raw.split(",").flatMap<BenchLayer>((part) => {
    const layer = part.trim();
    if (layer === "all") return ["memory", "runtime-hot", "runtime-cold", "adapter", "binding"];
    if (layer === "native") return ["runtime-hot", "runtime-cold", "adapter", "binding"];
    if ((layerNames as readonly string[]).includes(layer)) return [layer as BenchLayer];
    throw new Error(`EMBEDDED_BENCH_LAYER must be one of: all, native, ${layerNames.join(", ")}`);
  });
  return [...new Set(layers)];
}
