/** A knob `tool bench` passes through the environment, or `undefined` when unset or blank. */
function environmentValue(name: string): string | undefined {
  return process.env[name]?.trim() || undefined;
}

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
  node: {
    runtime: {
      iterations: 1_000,
      smokeIterations: 25,
      warmups: 100,
      rows: 10_000,
      smokeRows: 250,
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
