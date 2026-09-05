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

import { afterAll, describe, expect, test } from "vitest";

import { laneShortfall, readLaneTally } from "../../scripts/lane.ts";
import { laneSkipCounts, laneTestCounts } from "../testkit/lanes";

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

describe("the shortfall every counted lane is read through", () => {
  test("counts a lane that wrote no report as a lane that ran nothing", () => {
    // A lane whose browser is installed nowhere raises out of its provider before the first test,
    // which is the shape the `webkit` lane had while nothing had ever run it.
    expect(readLaneTally(join(stubDir, "absent.json"))).toBeUndefined();
    expect(
      laneShortfall("webkit", { executed: 0, failed: 0, skipped: 0 }, laneTestCounts.webkit, 0),
    ).toContain(`executed 0 of ${laneTestCounts.webkit} tests`);
  });

  test("passes the browser lane only when it ran every test it holds", () => {
    const held = laneTestCounts.browser;
    const skips = laneSkipCounts.browser;
    const ran = { executed: held, failed: 4, skipped: skips };
    expect(laneShortfall("browser", ran, held, skips)).toBeUndefined();
    expect(laneShortfall("browser", { ...ran, executed: held - 1 }, held, skips)).toContain(
      `executed ${held - 1} of ${held} tests`,
    );
    expect(laneShortfall("browser", { ...ran, skipped: skips + 1 }, held, skips)).toContain(
      `(${skips + 1} skipped)`,
    );
  });

  test("reads the executed total apart from the tests a report held back", () => {
    writeFileSync(
      join(stubDir, "report.json"),
      JSON.stringify({ numFailedTests: 4, numPassedTests: 33, numPendingTests: 6 }),
    );
    expect(readLaneTally(join(stubDir, "report.json"))).toEqual({
      executed: 37,
      failed: 4,
      skipped: 6,
    });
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
      CONVEX_EMBEDDED_VP: stub,
      LANE_STUB_REPORT: JSON.stringify(report),
      PATH: `${dirname(stub)}:${process.env.PATH ?? ""}`,
    },
  });
  return { status: run.status, stderr: run.stderr ?? "" };
}
