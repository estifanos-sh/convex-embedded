import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";

import { expect, test } from "vitest";

import { causalBench } from "../config/bench-options.js";
import { hostedRemoteUrl } from "../config/environment.js";
import { CAUSAL_TIMER_CONTRACT, runCausalBench } from "./harness/causal.js";
import type { CausalBenchReport } from "./harness/causal.js";
import { packageRoot } from "../config/paths.js";

const options = causalBench();

test.skipIf(process.env.EMBEDDED_BENCH_CAUSAL !== "1")(
  "causal benchmark measures merge settlement latency, rebases, and seeded edit history cost",
  async () => {
    const remoteUrl = hostedRemoteUrl();
    if (!remoteUrl) {
      throw new Error("Set VITE_CONVEX_URL in the root .env.local before the causal benchmark.");
    }
    const report = await runCausalBench(remoteUrl, {
      backlogDepths: options.backlogDepths,
      hardLimitMs: options.hardLimitMs,
      operations: options.operations,
      out: options.out,
      rounds: options.rounds,
      seedBatch: options.seedBatch,
      targetMs: options.targetMs,
      timeoutMs: options.timeoutMs,
      writers: options.writers,
    });
    const output = resolve(packageRoot, options.out ?? `tests/bench/.out/causal-${stamp()}.json`);
    mkdirSync(dirname(output), { recursive: true });
    writeFileSync(output, `${JSON.stringify(report, null, 2)}\n`);
    print(report, output);
    expect(report.slo.violations, "settlement latency service level").toEqual([]);
  },
  options.budgetMs,
);

function print(report: CausalBenchReport, output: string): void {
  console.log(`Timer: ${CAUSAL_TIMER_CONTRACT}`);
  console.table(
    Object.entries(report.cases).map(([name, result]) => ({
      case: name,
      seededEdits: result.seededEdits,
      writers: result.writers,
      ops: result.operations,
      failed: result.failures,
      rebases: result.rebases,
      "rebase/settle": result.rebasesPerSettlement.toFixed(2),
      p50: result.latencyMs.p50.toFixed(0),
      p95: result.latencyMs.p95.toFixed(0),
      p99: result.latencyMs.p99.toFixed(0),
      max: result.latencyMs.maximum.toFixed(0),
      localP50: result.localMs.p50.toFixed(0),
      "ops/s": result.throughputPerSecond.toFixed(2),
    })),
  );
  for (const [name, result] of Object.entries(report.cases)) {
    const codes = Object.entries(result.errorCodes);
    if (codes.length > 0) {
      console.log(`${name} errors: ${codes.map(([code, n]) => `${code}=${n}`).join(", ")}`);
    }
  }
  if (report.setupError !== undefined) {
    console.log(`Run did not complete: ${report.setupError}`);
  }
  if (report.remoteErrors.length > 0) {
    console.log(`Remote errors: ${report.remoteErrors.join(" | ")}`);
  }
  console.log(
    report.slo.passed
      ? "Latency SLO passed."
      : `Latency SLO failed:\n${report.slo.violations.join("\n")}`,
  );
  console.log(`Wrote ${output}`);
}

function stamp(): string {
  return new Date().toISOString().replaceAll(":", "-");
}
