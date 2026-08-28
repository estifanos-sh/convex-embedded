import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";

import { fixtureAdminKey } from "../../../../config/env.js";
import { parseEnvFile, rootEnvFile } from "../../../../config/read.js";

const fixtureEnvFile = new URL("packages/embedded/tests/fixture/.env.local", rootEnvFile);

/**
 * The isolated fixture deployment, never the application one.
 *
 * The fixture's own `.env.local` is the default rather than the repository root's, so forgetting to
 * prefix a run cannot aim destructive remote tests at the application deployment. A process
 * override still wins, for CI and for a fixture deployed elsewhere.
 */
export function fixtureRemoteUrl(): string {
  const override = process.env.VITE_CONVEX_URL?.trim() ?? process.env.CONVEX_URL?.trim();
  if (override) return override;
  const fixture = parseEnvFile(fixtureEnvFile);
  const url = fixture.CONVEX_URL?.trim() ?? fixture.VITE_CONVEX_URL?.trim();
  if (!url) {
    throw new Error(
      "The remote lane needs its own fixture deployment. Run `vp run @estifanos-sh/convex-embedded#build:ts`, deploy packages/embedded/tests/fixture, then re-run; or pass VITE_CONVEX_URL for a fixture hosted elsewhere.",
    );
  }
  return url;
}

export { fixtureAdminKey };

/** Refuses to run remote mutations against an application deployment lacking the fixture API. */
// fallow-ignore-next-line unused-export -- Vite loads this default export through globalSetup.
export default async function setup(): Promise<void> {
  const url = fixtureRemoteUrl();
  const contract = makeFunctionReference<
    "query",
    Record<string, never>,
    { fixture: string; version: number }
  >("contract:read");
  let result: { fixture: string; version: number };
  try {
    result = await new ConvexHttpClient(url).query(contract, {});
  } catch (cause) {
    throw new Error(
      `The Convex deployment at ${url} does not expose the embedded test fixture contract. Refusing to run destructive remote tests against an application deployment.`,
      { cause },
    );
  }
  if (
    result.fixture !== "@estifanos-sh/convex-embedded/remote-test-fixture" ||
    result.version !== 1
  ) {
    throw new Error(`The Convex deployment at ${url} returned an incompatible fixture contract.`);
  }
}
