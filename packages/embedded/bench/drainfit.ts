import type { Sent } from "./callsize";

const mean = (values: readonly number[]): number =>
  values.length === 0 ? 0 : values.reduce((sum, value) => sum + value, 0) / values.length;
const quantile = (values: readonly number[], at: number): number => {
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor(sorted.length * at))] ?? 0;
};

/**
 * The drain model's parts, counted from one returning device's calls and the deployment's
 * completions of them: `F`, the fixed part of a call, and `r`, its part a record, fitted by least
 * squares of each call's execution time on its records; `rho`, the device's gap between a call's
 * answer and the next call's send (its round trip and call building); and the model's floor
 * `calls x (F + rho) + records x r` beside what the drain took.
 */
export class DrainFit {
  /** `rows` hold `[records, answered, executionMs, failed]` for each call that carried records, in order. */
  static report(calls: readonly Sent[], rows: readonly (readonly number[])[], drainMs: number) {
    const sent = calls.filter((call) => call.records > 0);
    const whole = rows.filter((row) => row[3] === 0);
    const records = whole.map((row) => row[0] ?? 0);
    const executions = whole.map((row) => row[2] ?? 0);
    const meanRecords = mean(records);
    const meanExecution = mean(executions);
    const spread = records.reduce((sum, count) => sum + (count - meanRecords) ** 2, 0);
    const slope =
      spread === 0
        ? undefined
        : records.reduce(
            (sum, count, at) =>
              sum + (count - meanRecords) * ((executions[at] ?? 0) - meanExecution),
            0,
          ) / spread;
    const fixed = slope === undefined ? meanExecution : meanExecution - slope * meanRecords;
    const gaps = sent.slice(1).map((call, at) => {
      const last = sent[at]!;
      return call.at - (last.at + (last.ms ?? 0));
    });
    const total = sent.reduce((sum, call) => sum + call.records, 0);
    const perRecord = slope ?? (total === 0 ? 0 : (meanExecution * whole.length) / total);
    const rho = mean(gaps);
    return {
      calls: sent.length,
      records: total,
      recordsPerCall: {
        p50: quantile(
          sent.map((call) => call.records),
          0.5,
        ),
        max: Math.max(0, ...sent.map((call) => call.records)),
      },
      failed: rows.filter((row) => row[3] !== 0).length,
      F: Math.round(fixed * 10) / 10,
      r: Math.round(perRecord * 1000) / 1000,
      fitted: slope !== undefined,
      rho: { mean: Math.round(rho * 10) / 10, p50: Math.round(quantile(gaps, 0.5) * 10) / 10 },
      userMsPerRecord:
        total === 0
          ? 0
          : Math.round(
              (1000 * whole.reduce((sum, row) => sum + (row[4] ?? 0), 0)) /
                Math.max(
                  1,
                  whole.reduce((sum, row) => sum + (row[0] ?? 0), 0),
                ),
            ) / 1000,
      floorMs: Math.round(sent.length * (fixed + rho) + total * perRecord),
      drainMs: Math.round(drainMs),
    };
  }
}
