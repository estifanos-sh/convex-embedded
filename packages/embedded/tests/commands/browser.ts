import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { laneShortfall, laneSkipCounts, laneTestCounts, readLaneTally } from "../testkit/lanes.ts";
import { workspaceVp } from "../../../../config/workspace.ts";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { deploymentUrl } from "../../../../config/deployment.ts";
import { convexDeployment } from "../config/environment.ts";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/generated.ts";

const pull = makeFunctionReference<
  "query",
  { request: { kind: "identity"; contractIds: string[] } },
  { identity: unknown; identityKey: string; contractId?: string }
>("embedded:pull");

const packageDir = resolve(dirname(fileURLToPath(import.meta.url)), "../..");
const testConfig = ["--config", "tests/vite.config.ts"];
const reportDir = mkdtempSync(join(tmpdir(), "embedded-browser-"));
const failures: string[] = [];

await verifyDeployment();
build(workspaceVp(), ["pack"]);
build("node", ["scripts/wasm.ts"]);

runLane("browser", laneTestCounts.browser, laneSkipCounts.browser, ["--project", "browser"]);
runLane("webkit", laneTestCounts.webkit, laneSkipCounts.webkit, ["--project", "webkit"]);
runLane("replication", laneTestCounts.replication, laneSkipCounts.replication, [
  "--project",
  "replication",
]);

rmSync(reportDir, { force: true, recursive: true });
if (failures.length > 0) {
  console.error(`\nThe browser gate lanes reported ${failures.length} failures:`);
  for (const failure of failures) console.error(`  - ${failure}`);
  process.exit(1);
}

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

async function verifyDeployment(): Promise<void> {
  const remoteUrl = deploymentUrl();
  if (!remoteUrl) {
    throw new Error("VITE_CONVEX_URL must select the deployment used by hosted browser tests.");
  }

  const url = new URL(remoteUrl);
  if (url.protocol !== "https:") {
    throw new Error(`Hosted browser tests require an HTTPS Convex URL, received ${remoteUrl}.`);
  }
  const deployment = convexDeployment();
  if (deployment) verifyDeploymentUrl(deployment, url);

  const identity = await new ConvexHttpClient(url.origin).query(pull, {
    request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
  });
  if (identity.contractId !== CURRENT_WIRE_CONTRACT_ID) {
    const received = identity.contractId ?? "missing";
    throw new Error(
      `Embedded deployment mismatch at ${url.origin}: client contract ${CURRENT_WIRE_CONTRACT_ID}, deployment contract ${received}. Deploy this revision before running hosted browser tests.`,
    );
  }

  console.log(
    `Verified Embedded deployment ${url.origin} at contract ${CURRENT_WIRE_CONTRACT_ID}.`,
  );
}

function verifyDeploymentUrl(deployment: string, url: URL): void {
  const name = deployment.includes(":")
    ? deployment.slice(deployment.indexOf(":") + 1)
    : deployment;
  if (!url.hostname.startsWith(`${name}.`)) {
    throw new Error(
      `CONVEX_DEPLOYMENT ${deployment} does not match VITE_CONVEX_URL ${url.origin}.`,
    );
  }
}
