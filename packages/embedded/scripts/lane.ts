/**
 * The verdict a counted lane reaches from its own JSON report.
 *
 * @remarks
 * `law:lane-counts` is one rule with more than one lane script behind it, so the reading of the
 * report and the sentence a short run prints live here rather than once per script. A report that
 * cannot be read is the shape a project takes when it fails before its first test — the whole
 * `webkit` lane looked exactly like this while its browser was never installed — so it is counted
 * as a lane that ran nothing rather than as a lane with nothing to say.
 *
 * This module is read by plain-Node lane scripts, so it imports nothing but `node:fs`.
 *
 * @internal
 */
import { readFileSync } from "node:fs";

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

/** The tally of one lane's report, or `undefined` when no readable report was written. */
export function readLaneTally(file: string): LaneTally | undefined {
  let report: JsonReport;
  try {
    report = JSON.parse(readFileSync(file, "utf8")) as JsonReport;
  } catch {
    return undefined;
  }
  // A `test.todo` body is never called, so the reporter counts it beside `test.skip` rather than
  // among the tests that ran: rewriting the lane to `.todo` must shrink it, not certify it.
  return {
    executed: (report.numPassedTests ?? 0) + (report.numFailedTests ?? 0),
    failed: report.numFailedTests ?? 0,
    skipped: (report.numPendingTests ?? 0) + (report.numTodoTests ?? 0),
  };
}

/** The sentence a short run prints, or `undefined` when the lane ran everything it holds. */
export function laneShortfall(
  lane: string,
  tally: LaneTally,
  held: number,
  skips: number,
): string | undefined {
  if (tally.executed >= held && tally.skipped <= skips) return undefined;
  return `The ${lane} lane executed ${tally.executed} of ${held} tests (${tally.skipped} skipped). A lane that runs fewer tests than it holds proves nothing; fix the lane or update laneTestCounts in tests/testkit/lanes.ts.`;
}
