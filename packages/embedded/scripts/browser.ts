/**
 * Runs the `browser` and `webkit` gate lanes and refuses a run that shrank one or skipped one.
 *
 * @remarks
 * `execFileSync` throws, so the first failing step used to cancel every step after it. With
 * `tests/browser/runtime.ts` red at step one, that hid `memory.ts`, `stress.ts`, `protocol.ts`, and
 * the entire `webkit` lane, none of which had ever executed here. A gate lane that cannot be
 * reached cannot fail, which is the defect `law:lane-counts` exists to remove, so every lane runs
 * and the failures are reported together at the end.
 *
 * Each lane runs as its whole project rather than as a list of files: a filter is one more way a
 * lane can quietly hold less than it holds, and the count read back from the JSON report is what
 * proves it did not.
 */
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { laneSkipCounts, laneTestCounts } from "../tests/testkit/lanes.ts";
import { verifyDeployment } from "./deployment.ts";
import { laneShortfall, readLaneTally } from "./lane.ts";
import { workspaceVp } from "../../../config/build.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const testConfig = ["--config", "vite/tests.ts"];
const reportDir = mkdtempSync(join(tmpdir(), "embedded-browser-"));
const failures: string[] = [];

await verifyDeployment();
build(workspaceVp(), ["pack"]);
build("node", ["scripts/wasm.ts"]);

runLane("browser", laneTestCounts.browser, laneSkipCounts.browser, ["--project", "browser"]);
runLane("webkit", laneTestCounts.webkit, laneSkipCounts.webkit, ["--project", "webkit"]);

rmSync(reportDir, { force: true, recursive: true });
if (failures.length > 0) {
  console.error(`\nThe browser gate lanes reported ${failures.length} failures:`);
  for (const failure of failures) console.error(`  - ${failure}`);
  process.exit(1);
}

/** A prerequisite every lane below reads, so its failure is the one that still stops the run. */
function build(command: string, args: string[]): void {
  execFileSync(command, args, { cwd: packageDir, env: cleanTaskEnv(), stdio: "inherit" });
}

function runLane(lane: string, held: number, skips: number, project: string[]): void {
  const report = join(reportDir, `${lane}.json`);
  let exited = false;
  try {
    execFileSync(
      workspaceVp(),
      [
        "test",
        "run",
        ...testConfig,
        ...project,
        "--reporter=default",
        "--reporter=json",
        `--outputFile.json=${report}`,
      ],
      { cwd: packageDir, env: cleanTaskEnv(), stdio: "inherit" },
    );
  } catch {
    exited = true;
  }

  const tally = readLaneTally(report);
  if (tally === undefined) {
    failures.push(
      `The ${lane} lane wrote no JSON report, so nothing establishes that it ran at all.`,
    );
    return;
  }
  const shortfall = laneShortfall(lane, tally, held, skips);
  if (shortfall !== undefined) failures.push(shortfall);
  if (tally.failed > 0) {
    failures.push(`The ${lane} lane failed ${tally.failed} of the ${tally.executed} tests it ran.`);
  } else if (exited) {
    failures.push(`The ${lane} lane exited non-zero with no failing test.`);
  }
}

function cleanTaskEnv(): NodeJS.ProcessEnv {
  const env = { ...process.env };
  for (const key of Object.keys(env)) {
    if (key.startsWith("VITE_TASK")) delete env[key];
  }
  return env;
}
