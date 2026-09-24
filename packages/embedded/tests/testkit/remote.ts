import { ConvexHttpClient } from "convex/browser";
import type { UserIdentityAttributes } from "convex/server";
import { makeFunctionReference } from "convex/server";

import { fixtureRemoteUrl } from "../config/environment.js";

export { fixtureAdminKey, fixtureRemoteUrl } from "../config/environment.js";

// Convex strips its admin-auth method from the published declarations; the fixture's operator
// calls need it to run internal functions and to act as an identity.
declare module "convex/browser" {
  interface ConvexHttpClient {
    setAdminAuth(token: string, actingAsIdentity?: UserIdentityAttributes): void;
  }
}

export default async function setup(): Promise<void> {
  const url = fixtureRemoteUrl();
  const contract = makeFunctionReference<"query", Record<string, never>, { fixture: string }>(
    "contract:read",
  );
  let result: { fixture: string };
  try {
    result = await new ConvexHttpClient(url).query(contract, {});
  } catch (cause) {
    throw new Error(
      `The Convex deployment at ${url} does not expose the embedded test fixture contract. Refusing to run destructive remote tests against an application deployment.`,
      { cause },
    );
  }
  if (result.fixture !== "@estifanos-sh/convex-embedded/remote-test-fixture") {
    throw new Error(`The Convex deployment at ${url} returned an incompatible fixture contract.`);
  }
}
