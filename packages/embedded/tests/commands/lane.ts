import { execFileSync } from "node:child_process";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { workspaceVp } from "../../../../config/workspace.ts";
import { defaultProjectNames } from "../config/projects.ts";
import { laneSkipCounts, runCountedLane, runEvidenceLane } from "../testkit/lanes.ts";

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
export const defaultProjectLanes = defaultProjectNames;
/** Opt-in lanes: run only when named, and held to the same no-skip evidence rule. */
const optInProjectLanes = ["cost"] as const;
type EvidenceProjectLane =
  | (typeof defaultProjectLanes)[number]
  | (typeof optInProjectLanes)[number];
type CountedProjectLane = Extract<keyof typeof laneSkipCounts, "demo" | "remote">;
type ProjectLane = CountedProjectLane | EvidenceProjectLane;

function isCountedProjectLane(lane: ProjectLane): lane is CountedProjectLane {
  return lane === "demo" || lane === "remote";
}

export function projectLane(value: string | undefined): ProjectLane {
  if (
    value === "demo" ||
    value === "remote" ||
    defaultProjectLanes.some((lane) => lane === value) ||
    optInProjectLanes.some((lane) => lane === value)
  ) {
    return value as ProjectLane;
  }
  throw new Error(
    `Unknown project lane ${JSON.stringify(value)}. Use unit, demo-unit, storage, runtime, server, surface, cost, demo, or remote.`,
  );
}

export function runProjectLaneMain(
  lane: ProjectLane,
  command?: (reportFile: string) => void,
  setExitCode: (code: number) => void = (code) => {
    process.exitCode = code;
  },
): void {
  const run = command ?? ((reportFile) => runProjectLane(lane, reportFile));
  const result = isCountedProjectLane(lane)
    ? runCountedLane(lane, run)
    : runEvidenceLane(lane, run);
  if (result.problem !== undefined) console.error(result.problem);
  setExitCode(result.problem !== undefined || result.commandFailed ? 1 : 0);
}

function runProjectLane(project: ProjectLane, reportFile: string): void {
  const runtimeArgs = project === "runtime" ? ["--maxWorkers=1"] : [];
  execFileSync(
    workspaceVp(),
    [
      "test",
      "run",
      "--config",
      "tests/vite.config.ts",
      "--project",
      project,
      "--reporter=default",
      "--reporter=json",
      `--outputFile.json=${reportFile}`,
      ...runtimeArgs,
    ],
    { cwd: packageDir, stdio: "inherit" },
  );
}

if (process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  runProjectLaneMain(projectLane(process.argv[2]));
}
