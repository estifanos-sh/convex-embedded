/**
 * Preconditions and per-run paths for the demo durability lane.
 *
 * @remarks
 * The lane's inputs are environmental — a built demo, a reachable deployment — and a lane that
 * discovers a missing input inside a test reports it as one failed assertion among seven rather
 * than as "this lane could not run". Checking them here fails the whole project before any browser
 * starts, and naming the fix in the message is the difference between a red lane someone fixes and
 * a red lane someone deletes.
 *
 * @internal
 */
import { mkdir, rm, stat } from "node:fs/promises";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { inject } from "vite-plus/test";

import { hostedRemoteUrl } from "../../../../config/env.js";
import { laneTestCounts } from "./lanes.js";

const repoRootUrl = new URL("../../../../", import.meta.url);
const demoDistDir = fileURLToPath(new URL("demos/browser/vite/dist/", repoRootUrl));
const witnessDir = fileURLToPath(new URL("packages/embedded/tests/browser/.out/", repoRootUrl));

/** What the demo lane's setup resolved and the tests could not resolve for themselves. */
export interface DemoLaneContext {
  deploymentUrl: string;
  distDir: string;
  expectedTests: number;
  witnessFile: string;
}

/**
 * The context this lane's `globalSetup` provided.
 *
 * `ProvidedContext` lives in a private chunk of vite-plus 0.1.24 and is reachable through no public
 * specifier, so `inject` cannot be typed by augmentation. The cast is confined to this function,
 * which is also the point where a lane running without its setup becomes a named failure instead of
 * an undefined dereference three frames later.
 */
export function demoLaneContext(): DemoLaneContext {
  const provided = inject("demoLane" as never) as DemoLaneContext | undefined;
  if (provided === undefined) {
    throw new Error(
      "The demo lane ran without its globalSetup. Add `tests/testkit/demo.ts` to the demo project's `globalSetup` in `vite/demo.ts`.",
    );
  }
  return provided;
}

interface ProvidingProject {
  provide(key: string, value: unknown): void;
}

// fallow-ignore-next-line unused-export -- Vite loads this default export through globalSetup.
export default async function setup(project: ProvidingProject): Promise<void> {
  const deploymentUrl = hostedRemoteUrl();
  if (!deploymentUrl) {
    throw new Error(
      "The demo lane needs VITE_CONVEX_URL to name a reachable hosted deployment. Set it in the repository root .env.local.",
    );
  }
  try {
    await stat(join(demoDistDir, "index.html"));
  } catch {
    throw new Error(
      `The browser demo is not built at ${demoDistDir}. Run \`vp run build:browser:vite\` before the demo lane.`,
    );
  }

  const witnessFile = join(witnessDir, "demo.jsonl");
  await mkdir(witnessDir, { recursive: true });
  // One file holds exactly one run. A witness spanning runs cannot be read as one timeline.
  await rm(witnessFile, { force: true });

  project.provide("demoLane", {
    deploymentUrl,
    distDir: demoDistDir,
    expectedTests: laneTestCounts.demo,
    witnessFile,
  } satisfies DemoLaneContext);
}
