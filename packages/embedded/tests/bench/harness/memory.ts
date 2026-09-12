export type MemoryScenario = "boot" | "steady100" | "pull10k";

export const MEMORY_SCENARIOS: readonly MemoryScenario[] = ["boot", "steady100", "pull10k"];

export interface MemorySample {
  initialKiB: number;
  jsHeapUsedKiB: number | null;
  maximumKiB: number;
  peakKiB: number;
  scenario: MemoryScenario;
  settledKiB: number;
}

export interface MemoryBudget {
  capturedPeakKiB: number;
  capturedRuns: number;
  capturedSpreadKiB: number;
  maximumKiB: number;
  peakKiB: number;
  scenario: MemoryScenario;
}

export interface MemoryBaseline {
  capturedAt: string;
  notes: string[];
  budgets: MemoryBudget[];
  source: string;
}

export interface MemoryComparison {
  budgetPeakKiB: number;
  currentPeakKiB: number;
  currentMaximumKiB: number;
  maximumBudgetKiB: number;
  scenario: MemoryScenario;
  status: "fail" | "pass";
}

export interface MemorySummary {
  initialKiB: number;
  jsHeapUsedKiB: number | null;
  maximumKiB: number;
  peakKiB: number;
  runs: number;
  scenario: MemoryScenario;
  settledKiB: number;
  spreadKiB: number;
}

/** Wasm linear-memory size in KiB. */
export function probeHeapKiB(memory: WebAssembly.Memory): number {
  return memory.buffer.byteLength / 1024;
}

/** A scenario passes only when both committed high-water and reservation limit stay in budget. */
export function compareMemory(
  samples: readonly MemorySample[],
  baseline: MemoryBaseline,
): MemoryComparison[] {
  return samples.map((sample) => {
    const target = baseline.budgets.find((entry) => entry.scenario === sample.scenario);
    if (!target) {
      throw new Error(`memory budget has no scenario ${sample.scenario}`);
    }
    return {
      budgetPeakKiB: target.peakKiB,
      currentPeakKiB: sample.peakKiB,
      currentMaximumKiB: sample.maximumKiB,
      maximumBudgetKiB: target.maximumKiB,
      scenario: sample.scenario,
      status:
        sample.peakKiB <= target.peakKiB && sample.maximumKiB <= target.maximumKiB
          ? "pass"
          : "fail",
    };
  });
}

/** Reduces repeated fresh-worker measurements without hiding the worst run. */
export function summarizeMemory(samples: readonly MemorySample[]): MemorySummary[] {
  return MEMORY_SCENARIOS.map((scenario) => {
    const runs = samples.filter((sample) => sample.scenario === scenario);
    if (runs.length === 0) throw new Error(`memory samples have no scenario ${scenario}`);
    const peaks = runs.map((sample) => sample.peakKiB);
    const jsHeap = runs
      .map((sample) => sample.jsHeapUsedKiB)
      .filter((value): value is number => value !== null);
    return {
      initialKiB: Math.max(...runs.map((sample) => sample.initialKiB)),
      jsHeapUsedKiB: jsHeap.length === 0 ? null : Math.max(...jsHeap),
      maximumKiB: Math.max(...runs.map((sample) => sample.maximumKiB)),
      peakKiB: Math.max(...peaks),
      runs: runs.length,
      scenario,
      settledKiB: Math.max(...runs.map((sample) => sample.settledKiB)),
      spreadKiB: Math.max(...peaks) - Math.min(...peaks),
    };
  });
}

export function readMemoryBaseline(value: unknown): MemoryBaseline {
  const baseline = value as MemoryBaseline;
  if (!Array.isArray(baseline.budgets) || typeof baseline.source !== "string") {
    throw new Error("memory budget is malformed");
  }
  for (const scenario of MEMORY_SCENARIOS) {
    const budget = baseline.budgets.find((entry) => entry.scenario === scenario);
    if (
      budget === undefined ||
      !Number.isFinite(budget.peakKiB) ||
      !Number.isFinite(budget.maximumKiB) ||
      !Number.isFinite(budget.capturedPeakKiB) ||
      !Number.isInteger(budget.capturedRuns) ||
      !Number.isFinite(budget.capturedSpreadKiB) ||
      budget.peakKiB <= 0 ||
      budget.maximumKiB < budget.peakKiB ||
      budget.capturedPeakKiB > budget.peakKiB ||
      budget.capturedRuns < 2 ||
      budget.capturedSpreadKiB < 0
    ) {
      throw new Error(`memory budget is malformed for ${scenario}`);
    }
  }
  return baseline;
}
