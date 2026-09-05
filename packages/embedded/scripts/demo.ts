/**
 * Runs the demo durability lane and refuses a run that executed fewer tests than the lane holds.
 *
 * A lane whose preconditions are environmental can shrink instead of breaking — a filter typo, a
 * dropped `include` entry, a stray `.skip` — and a shrunken green lane is indistinguishable from a
 * passing one in CI. The JSON reporter is read here so "the lane did not actually run" is a
 * non-zero exit rather than a quiet success.
 */
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { laneSkipCounts, laneTestCounts } from "../tests/testkit/lanes.ts";
import { laneShortfall, readLaneTally } from "./lane.ts";
import { workspaceVp } from "../../../config/build.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const reportDir = mkdtempSync(join(tmpdir(), "embedded-demo-"));
const reportFile = join(reportDir, "demo.json");

let failed = false;
try {
  execFileSync(
    workspaceVp(),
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

const tally = readLaneTally(reportFile);
rmSync(reportDir, { force: true, recursive: true });

if (tally === undefined) {
  console.error(
    `The demo lane produced no JSON report at ${reportFile}, so its test count could not be checked.`,
  );
  process.exit(1);
}
const shortfall = laneShortfall("demo", tally, laneTestCounts.demo, laneSkipCounts.demo);
if (shortfall !== undefined) {
  console.error(shortfall);
  process.exit(1);
}
if (failed) process.exit(1);
