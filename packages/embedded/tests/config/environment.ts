/**
 * What the tests read from their environment. `tool test` fills it from the workspace's
 * `.env.local` and the fixture deployment's, and a variable already set wins.
 */
function environmentValue(name: string): string | undefined {
  return process.env[name]?.trim() || undefined;
}

export function fixtureAdminKey(): string {
  const key = environmentValue("CONVEX_EMBEDDED_FIXTURE_ADMIN_KEY");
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
 * lane sets after finding the deployment on another contract. `CONVEX_EMBEDDED_HOSTED=local`
 * admits a private local backend (`convex dev --local-cloud-port`), so a lane can run the hosted
 * tests against its own code without deploying to a shared deployment.
 */
export function hostedRemoteUrl(): string | undefined {
  const hosted = environmentValue("CONVEX_EMBEDDED_HOSTED");
  if (hosted === "off") return undefined;
  const explicit = environmentValue("VITE_CONVEX_URL") ?? environmentValue("CONVEX_URL");
  if (!explicit) return undefined;
  try {
    const url = new URL(explicit);
    const local = url.hostname === "localhost" || url.hostname === "127.0.0.1";
    if (hosted === "local" ? !local : url.protocol !== "https:" || local) {
      return undefined;
    }
    return url.toString().replace(/\/$/, "");
  } catch {
    return undefined;
  }
}

export function fixtureRemoteUrl(): string {
  const url = environmentValue("CONVEX_EMBEDDED_FIXTURE_URL");
  if (!url) {
    throw new Error(
      "The remote lane needs its own fixture deployment. Run `uv run tool generate`, deploy packages/embedded/tests/fixture, then re-run; or set CONVEX_EMBEDDED_FIXTURE_URL for a fixture hosted elsewhere.",
    );
  }
  return url;
}
