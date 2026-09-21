import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export const laneTestCounts = {
  browser: 41,
  bun: 8,
  demo: 10,
  remote: 39,
  replication: 1,
  webkit: 7,
} as const;

/** The tests of each browser lane that replicate through a hosted deployment. */
export const laneHostedCounts = {
  browser: 7,
  replication: 1,
  webkit: 2,
} as const;

export const laneSkipCounts = {
  browser: 0,
  demo: 0,
  remote: 0,
  replication: 0,
  webkit: 0,
} as const;

interface JsonReport {
  numFailedTests?: number;
  numPassedTests?: number;
  numPendingTests?: number;
  numTodoTests?: number;
}

export interface LaneTally {
  executed: number;
  failed: number;
  skipped: number;
}

export interface LaneResult {
  commandFailed: boolean;
  problem?: string;
}

export type CountedLaneResult = LaneResult;

export function readLaneTally(file: string): LaneTally | undefined {
  let report: JsonReport;
  try {
    report = JSON.parse(readFileSync(file, "utf8")) as JsonReport;
  } catch {
    return undefined;
  }
  return {
    executed: (report.numPassedTests ?? 0) + (report.numFailedTests ?? 0),
    failed: report.numFailedTests ?? 0,
    skipped: (report.numPendingTests ?? 0) + (report.numTodoTests ?? 0),
  };
}

export function laneShortfall(
  lane: string,
  tally: LaneTally,
  held: number,
  skips: number,
): string | undefined {
  if (tally.failed > 0) {
    return `The ${lane} lane reported ${tally.failed} failing tests.`;
  }
  if (tally.executed === held && tally.skipped <= skips) return undefined;
  return `The ${lane} lane executed ${tally.executed} of ${held} tests (${tally.skipped} skipped). A counted lane must execute exactly the tests it holds; fix the lane or update laneTestCounts in tests/testkit/lanes.ts.`;
}

export function laneEvidenceFailure(lane: string, tally: LaneTally): string | undefined {
  if (tally.executed === 0) {
    return `The ${lane} lane executed no tests. Its project must collect and run at least one test.`;
  }
  if (tally.failed > 0) {
    return `The ${lane} lane reported ${tally.failed} failing tests.`;
  }
  if (tally.skipped > 0) {
    return `The ${lane} lane skipped or deferred ${tally.skipped} tests.`;
  }
  return undefined;
}

function runReportedLane(
  lane: string,
  command: (reportFile: string) => void,
  assess: (tally: LaneTally) => string | undefined,
): LaneResult {
  const reportDir = mkdtempSync(join(tmpdir(), `embedded-${lane}-`));
  const reportFile = join(reportDir, `${lane}.json`);
  let commandFailed = false;
  try {
    try {
      command(reportFile);
    } catch {
      commandFailed = true;
    }
    const tally = readLaneTally(reportFile);
    if (tally === undefined) {
      return {
        commandFailed,
        problem: `The ${lane} lane produced no JSON report at ${reportFile}, so its test result could not be checked.`,
      };
    }
    const problem = assess(tally);
    return problem === undefined ? { commandFailed } : { commandFailed, problem };
  } finally {
    rmSync(reportDir, { force: true, recursive: true });
  }
}

export function runEvidenceLane(lane: string, command: (reportFile: string) => void): LaneResult {
  return runReportedLane(lane, command, (tally) => laneEvidenceFailure(lane, tally));
}

export function runCountedLane(
  lane: keyof typeof laneSkipCounts,
  command: (reportFile: string) => void,
): CountedLaneResult {
  return runReportedLane(lane, command, (tally) =>
    laneShortfall(lane, tally, laneTestCounts[lane], laneSkipCounts[lane]),
  );
}
