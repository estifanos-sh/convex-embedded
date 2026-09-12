import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, describe, expect, test } from "vitest";

import { defaultProjectLanes, projectLane, runProjectLaneMain } from "../commands/lane";
import { defaultProjectNames, defaultProjects } from "../config/projects";
import {
  laneShortfall,
  laneSkipCounts,
  laneTestCounts,
  laneEvidenceFailure,
  readLaneTally,
  runCountedLane,
  runEvidenceLane,
} from "../testkit/lanes";

const temporaryDir = mkdtempSync(join(tmpdir(), "embedded-lane-test-"));

afterAll(() => rmSync(temporaryDir, { force: true, recursive: true }));

describe("demo lane sentinel", () => {
  test("passes a run that executed every test the lane holds", () => {
    expect(
      runCountedLane("demo", (reportFile) => {
        writeFileSync(reportFile, JSON.stringify({ numPassedTests: laneTestCounts.demo }));
      }),
    ).toEqual({ commandFailed: false });
  });

  test("fails a run whose tests were rewritten to test.todo", () => {
    const result = runCountedLane("demo", (reportFile) => {
      writeFileSync(reportFile, JSON.stringify({ numTodoTests: laneTestCounts.demo }));
    });
    expect(result.commandFailed).toBe(false);
    expect(result.problem).toContain(`executed 0 of ${laneTestCounts.demo} tests`);
  });

  test("fails a run that skipped, filtered, or deleted tests", () => {
    for (const report of [
      { numPassedTests: laneTestCounts.demo - 1, numPendingTests: 1 },
      { numPassedTests: laneTestCounts.demo - 1 },
      {},
    ]) {
      expect(
        runCountedLane("demo", (reportFile) => {
          writeFileSync(reportFile, JSON.stringify(report));
        }).problem,
      ).toBeDefined();
    }
  });

  test("fails a report whose tests all executed and failed", () => {
    const result = runCountedLane("demo", (reportFile) => {
      writeFileSync(reportFile, JSON.stringify({ numFailedTests: laneTestCounts.demo }));
    });
    expect(result.commandFailed).toBe(false);
    expect(result.problem).toContain(`${laneTestCounts.demo} failing tests`);
  });

  test("fails a run whose runner produced no report", () => {
    const result = runCountedLane("demo", () => {});
    expect(result.commandFailed).toBe(false);
    expect(result.problem).toContain("produced no JSON report");
  });

  test("sets the command exit code from the counted lane outcome", () => {
    const exitCodes: number[] = [];
    runProjectLaneMain(
      projectLane("demo"),
      (reportFile) => {
        writeFileSync(reportFile, JSON.stringify({ numPassedTests: laneTestCounts.demo }));
      },
      (code) => exitCodes.push(code),
    );
    runProjectLaneMain(
      projectLane("demo"),
      (reportFile) => {
        writeFileSync(reportFile, JSON.stringify({ numPassedTests: laneTestCounts.demo }));
        throw new Error("test failure");
      },
      (code) => exitCodes.push(code),
    );
    expect(exitCodes).toEqual([0, 1]);
  });

  test("sets the remote command exit code from its counted lane outcome", () => {
    const exitCodes: number[] = [];
    runProjectLaneMain(
      projectLane("remote"),
      (reportFile) => {
        writeFileSync(reportFile, JSON.stringify({ numPassedTests: laneTestCounts.remote }));
      },
      (code) => exitCodes.push(code),
    );
    runProjectLaneMain(
      projectLane("remote"),
      (reportFile) => {
        writeFileSync(reportFile, JSON.stringify({ numPassedTests: laneTestCounts.remote }));
        throw new Error("test failure");
      },
      (code) => exitCodes.push(code),
    );
    expect(exitCodes).toEqual([0, 1]);
  });

  test("accepts the counted projects", () => {
    expect(projectLane("demo")).toBe("demo");
    expect(projectLane("remote")).toBe("remote");
    expect(() => projectLane("browser")).toThrow('Unknown project lane "browser"');
  });

  test("runs every maintained default project through the generic command", () => {
    expect(defaultProjectLanes).toEqual(defaultProjectNames);
    expect(defaultProjects.map(({ test: project }) => project.name)).toEqual(defaultProjectLanes);
  });
});

describe("default project evidence", () => {
  test("requires a passing, nonempty, unskipped report", () => {
    expect(laneEvidenceFailure("unit", { executed: 1, failed: 0, skipped: 0 })).toBeUndefined();
    expect(laneEvidenceFailure("unit", { executed: 0, failed: 0, skipped: 0 })).toContain(
      "executed no tests",
    );
    expect(laneEvidenceFailure("unit", { executed: 1, failed: 1, skipped: 0 })).toContain(
      "1 failing tests",
    );
    expect(laneEvidenceFailure("unit", { executed: 1, failed: 0, skipped: 1 })).toContain(
      "skipped or deferred 1 tests",
    );
  });

  test("uses the same report runner for default projects", () => {
    expect(
      runEvidenceLane("surface", (reportFile) => {
        writeFileSync(reportFile, JSON.stringify({ numPassedTests: 1 }));
      }),
    ).toEqual({ commandFailed: false });
    expect(
      runEvidenceLane("surface", (reportFile) => {
        writeFileSync(reportFile, JSON.stringify({ numTodoTests: 1 }));
      }).problem,
    ).toContain("executed no tests");
  });

  test("routes default projects through runtime evidence", () => {
    const exitCodes: number[] = [];
    runProjectLaneMain(
      projectLane("unit"),
      (reportFile) => writeFileSync(reportFile, JSON.stringify({ numPassedTests: 1 })),
      (code) => exitCodes.push(code),
    );
    runProjectLaneMain(
      projectLane("runtime"),
      (reportFile) => writeFileSync(reportFile, JSON.stringify({ numPendingTests: 1 })),
      (code) => exitCodes.push(code),
    );
    expect(exitCodes).toEqual([0, 1]);
  });
});

describe("the shortfall every counted lane is read through", () => {
  test("counts a lane that wrote no report as a lane that ran nothing", () => {
    expect(readLaneTally(join(temporaryDir, "absent.json"))).toBeUndefined();
    expect(
      laneShortfall("webkit", { executed: 0, failed: 0, skipped: 0 }, laneTestCounts.webkit, 0),
    ).toContain(`executed 0 of ${laneTestCounts.webkit} tests`);
  });

  test("passes the browser lane only when it ran every test it holds", () => {
    const held = laneTestCounts.browser;
    const skips = laneSkipCounts.browser;
    const ran = { executed: held, failed: 0, skipped: skips };
    expect(laneShortfall("browser", ran, held, skips)).toBeUndefined();
    expect(laneShortfall("browser", { ...ran, executed: held - 1 }, held, skips)).toContain(
      `executed ${held - 1} of ${held} tests`,
    );
    expect(laneShortfall("browser", { ...ran, skipped: skips + 1 }, held, skips)).toContain(
      `(${skips + 1} skipped)`,
    );
    expect(laneShortfall("browser", { ...ran, executed: held + 1 }, held, skips)).toContain(
      `executed ${held + 1} of ${held} tests`,
    );
    expect(laneShortfall("browser", { ...ran, failed: 4 }, held, skips)).toContain(
      "4 failing tests",
    );
  });

  test("passes the replication lane only when it ran its hosted test", () => {
    const held = laneTestCounts.replication;
    expect(
      laneShortfall("replication", { executed: held, failed: 0, skipped: 0 }, held, 0),
    ).toBeUndefined();
    expect(laneShortfall("replication", { executed: 0, failed: 0, skipped: 0 }, held, 0)).toContain(
      `executed 0 of ${held} tests`,
    );
  });

  test("reads the executed total apart from the tests a report held back", () => {
    writeFileSync(
      join(temporaryDir, "report.json"),
      JSON.stringify({ numFailedTests: 4, numPassedTests: 33, numPendingTests: 6 }),
    );
    expect(readLaneTally(join(temporaryDir, "report.json"))).toEqual({
      executed: 37,
      failed: 4,
      skipped: 6,
    });
  });
});
