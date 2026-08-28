/**
 * Runs the demo durability lane and refuses a run that executed fewer tests than the lane holds.
 *
 * A lane whose preconditions are environmental can shrink instead of breaking — a filter typo, a
 * dropped `include` entry, a stray `.skip` — and a shrunken green lane is indistinguishable from a
 * passing one in CI. The JSON reporter is read here so "the lane did not actually run" is a
 * non-zero exit rather than a quiet success.
 */
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { laneTestCounts } from "../tests/testkit/lanes.ts";

interface JsonReport {
  numFailedTests?: number;
  numPassedTests?: number;
  numPendingTests?: number;
  numTodoTests?: number;
}

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const reportDir = mkdtempSync(join(tmpdir(), "embedded-demo-"));
const reportFile = join(reportDir, "demo.json");

let failed = false;
try {
  execFileSync(
    "vp",
    [
      "test",
      "run",
      "--config",
      "vite/tests.ts",
      "--project",
      "demo",
      "--reporter=default",
      "--reporter=json",
      `--outputFile.json=${reportFile}`,
    ],
    { cwd: packageDir, stdio: "inherit" },
  );
} catch {
  failed = true;
}

const report = readReport();
// A `test.todo` body is never called, so the reporter counts it beside `test.skip` rather than
// among the tests that ran: rewriting the lane to `.todo` must shrink it, not certify it.
const executed = (report.numPassedTests ?? 0) + (report.numFailedTests ?? 0);
const skipped = (report.numPendingTests ?? 0) + (report.numTodoTests ?? 0);
rmSync(reportDir, { force: true, recursive: true });

if (executed < laneTestCounts.demo || skipped > 0) {
  console.error(
    `The demo lane executed ${executed} of ${laneTestCounts.demo} tests (${skipped} skipped). A lane that runs fewer tests than it holds proves nothing; fix the lane or update laneTestCounts in tests/testkit/lanes.ts.`,
  );
  process.exit(1);
}
if (failed) process.exit(1);

function readReport(): JsonReport {
  try {
    return JSON.parse(readFileSync(reportFile, "utf8")) as JsonReport;
  } catch {
    console.error(
      `The demo lane produced no JSON report at ${reportFile}, so its test count could not be checked.`,
    );
    process.exit(1);
  }
}
