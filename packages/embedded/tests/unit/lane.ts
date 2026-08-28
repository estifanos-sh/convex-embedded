/**
 * Pins the demo lane's sentinel: a run that executed fewer tests than the lane holds must exit
 * non-zero, whatever made it shrink.
 *
 * @remarks
 * The sentinel is the only thing standing between a lane that stopped running and a green CI, so
 * its own verdict is exercised here against a scripted reporter rather than a real deployment. The
 * shapes that matter are the ones that shrink a lane without breaking it: `.skip`, `-t` filtering,
 * deletion, and `test.todo`, which the reporter counts in a field of its own.
 */
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { spawnSync } from "node:child_process";

import { afterAll, describe, expect, test } from "vite-plus/test";

import { laneTestCounts } from "../testkit/lanes";

const packageDir = resolve(import.meta.dirname, "..", "..");
const stubDir = mkdtempSync(join(tmpdir(), "embedded-lane-stub-"));
const stub = join(stubDir, "vp");

writeFileSync(
  stub,
  `#!/usr/bin/env node
import { writeFileSync } from "node:fs";
const target = process.argv.find((argument) => argument.startsWith("--outputFile.json="));
if (target) writeFileSync(target.slice("--outputFile.json=".length), process.env.LANE_STUB_REPORT);
process.exit(Number(process.env.LANE_STUB_EXIT ?? "0"));
`,
);
chmodSync(stub, 0o755);

afterAll(() => rmSync(stubDir, { force: true, recursive: true }));

describe("demo lane sentinel", () => {
  test("passes a run that executed every test the lane holds", () => {
    expect(runLane({ numPassedTests: laneTestCounts.demo }).status).toBe(0);
  });

  test("fails a run whose tests were rewritten to test.todo", () => {
    // `test.todo` is the cheapest way to empty a red lane, and the reporter reports it apart from
    // both the tests that ran and the ones `.skip` held back.
    const run = runLane({ numTodoTests: laneTestCounts.demo });
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain(`executed 0 of ${laneTestCounts.demo} tests`);
  });

  test("fails a run that skipped, filtered, or deleted tests", () => {
    expect(
      runLane({ numPassedTests: laneTestCounts.demo - 1, numPendingTests: 1 }).status,
    ).not.toBe(0);
    expect(runLane({ numPassedTests: laneTestCounts.demo - 1 }).status).not.toBe(0);
    expect(runLane({}).status).not.toBe(0);
  });

  test("fails a run whose tests all executed and failed", () => {
    expect(runLane({ numFailedTests: laneTestCounts.demo }, 1).status).not.toBe(0);
  });
});

function runLane(
  report: Record<string, number>,
  exit = 0,
): { status: number | null; stderr: string } {
  const run = spawnSync("node", [join("scripts", "demo.ts")], {
    cwd: packageDir,
    encoding: "utf8",
    env: {
      ...process.env,
      LANE_STUB_EXIT: String(exit),
      LANE_STUB_REPORT: JSON.stringify(report),
      PATH: `${dirname(stub)}:${process.env.PATH ?? ""}`,
    },
  });
  return { status: run.status, stderr: run.stderr ?? "" };
}
