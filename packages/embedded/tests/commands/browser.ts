import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import {
  laneHostedCounts,
  laneShortfall,
  laneSkipCounts,
  laneTestCounts,
  readLaneTally,
} from "../testkit/lanes.ts";
import { workspaceVp } from "../../../../config/workspace.ts";

import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { ConvexError } from "convex/values";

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

/**
 * Without a deployment on this contract the lanes run their device-only tests and skip the
 * hosted ones; the skip count is then exactly the hosted count, so a device-only test that is
 * held back still fails the lane.
 */
const unhosted = await verifyDeployment();
if (unhosted !== undefined) {
  console.warn(`\nHosted browser tests are skipped: ${unhosted}`);
}
build(workspaceVp(), ["pack"]);
build("node", ["scripts/wasm.ts"]);
build("node", ["scripts/wasm.ts", "--testkit"]);

for (const lane of ["browser", "webkit"] as const) {
  const hosted = unhosted === undefined ? 0 : laneHostedCounts[lane];
  runLane(lane, laneTestCounts[lane] - hosted, laneSkipCounts[lane] + hosted, ["--project", lane]);
}

for (const lane of ["paged-chromium", "paged-webkit"] as const) {
  runLane(lane, laneTestCounts[lane], 0, ["--project", lane]);
}

rmSync(reportDir, { force: true, recursive: true });
if (unhosted !== undefined) {
  const hosted = Object.values(laneHostedCounts).reduce((sum, count) => sum + count, 0);
  console.warn(
    `\n${hosted} hosted browser tests did not run: ${unhosted} Set VITE_CONVEX_URL to a deployment at contract ${CURRENT_WIRE_CONTRACT_ID} to run them.`,
  );
}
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
      {
        cwd: packageDir,
        env: {
          ...cleanTaskEnv(),
          ...(unhosted === undefined ? {} : { CONVEX_EMBEDDED_HOSTED: "off" }),
        },
        stdio: "inherit",
      },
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

/** Why the hosted tests cannot run against the configured deployment, or `undefined`. */
async function verifyDeployment(): Promise<string | undefined> {
  const remoteUrl = deploymentUrl();
  if (!remoteUrl) return "VITE_CONVEX_URL names no deployment.";

  const url = new URL(remoteUrl);
  if (url.protocol !== "https:") {
    return `hosted browser tests need an HTTPS Convex URL, received ${remoteUrl}.`;
  }
  const deployment = convexDeployment();
  if (deployment) verifyDeploymentUrl(deployment, url);

  let contractId: string | undefined;
  try {
    const identity = await new ConvexHttpClient(url.origin).query(pull, {
      request: { kind: "identity", contractIds: [CURRENT_WIRE_CONTRACT_ID] },
    });
    contractId = identity.contractId;
  } catch (error) {
    contractId = mismatchedContract(error);
    if (contractId === undefined) throw error;
  }
  if (contractId !== CURRENT_WIRE_CONTRACT_ID) {
    return `the deployment at ${url.origin} is at contract ${contractId ?? "missing"}, this revision at ${CURRENT_WIRE_CONTRACT_ID}.`;
  }

  console.log(
    `Verified Embedded deployment ${url.origin} at contract ${CURRENT_WIRE_CONTRACT_ID}.`,
  );
  return undefined;
}

/** The contract a deployment refusing this build's identity request reported holding. */
function mismatchedContract(error: unknown): string | undefined {
  if (!(error instanceof ConvexError)) return undefined;
  const data: unknown = error.data;
  if (typeof data !== "object" || data === null || !("code" in data) || !("expected" in data)) {
    return undefined;
  }
  if (data.code !== "EMBEDDED_PROTOCOL_MISMATCH" || !Array.isArray(data.expected)) {
    return undefined;
  }
  const [contract]: unknown[] = data.expected;
  return typeof contract === "string" ? contract : "unknown";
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
