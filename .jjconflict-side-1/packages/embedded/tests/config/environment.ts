import { environmentValue } from "../../../../config/workspace.ts";
import { deploymentUrl } from "../../../../config/deployment.ts";

const fixtureEnvFile = new URL("../fixture/.env.local", import.meta.url);

export function convexDeployment(): string | undefined {
  return environmentValue("CONVEX_DEPLOYMENT");
}

export function fixtureAdminKey(): string {
  const key = environmentValue("CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY", fixtureEnvFile);
  if (!key) {
    throw new Error(
      "Run Convex from packages/embedded/tests/fixture so its local admin key is available to the authorization test.",
    );
  }
  return key;
}

/**
 * The HTTPS deployment the hosted browser tests replicate through, or `undefined` when there is
 * none — or when `CONVEX_EMBEDDED_HOSTED=off` holds the configured one back, which the browser
 * lane sets after finding the deployment on another contract.
 */
export function hostedRemoteUrl(): string | undefined {
  if (environmentValue("CONVEX_EMBEDDED_HOSTED") === "off") return undefined;
  const explicit = deploymentUrl() || undefined;
  if (!explicit) return undefined;
  try {
    const url = new URL(explicit);
    if (url.protocol !== "https:" || url.hostname === "localhost" || url.hostname === "127.0.0.1") {
      return undefined;
    }
    return url.toString().replace(/\/$/, "");
  } catch {
    return undefined;
  }
}

export function fixtureRemoteUrl(): string {
  const url =
    environmentValue("VITE_CONVEX_URL", fixtureEnvFile) ??
    environmentValue("CONVEX_URL", fixtureEnvFile);
  if (!url) {
    throw new Error(
      "The remote lane needs its own fixture deployment. Run `vp run @estifanos-sh/convex-embedded#build:ts`, deploy packages/embedded/tests/fixture, then re-run; or pass VITE_CONVEX_URL for a fixture hosted elsewhere.",
    );
  }
  return url;
}
