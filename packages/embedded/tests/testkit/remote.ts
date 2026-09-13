import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { join } from "node:path";

import { ConvexEmbeddedClient } from "../../src/node/client.js";
import { fixtureRemoteUrl } from "../config/environment.js";

export { fixtureAdminKey, fixtureRemoteUrl } from "../config/environment.js";

type ClientOptions = ConstructorParameters<typeof ConvexEmbeddedClient>[0];

export async function openFixtureRemoteClient<Client extends { open(): Promise<void> }>(
  ClientClass: new (options: ClientOptions) => Client,
  directory: string,
  modules: ClientOptions["modules"],
  schema: ClientOptions["schema"],
): Promise<Client> {
  const client = new ClientClass({
    modules,
    path: join(directory, "embedded.sqlite3"),
    schema,
    url: fixtureRemoteUrl(),
  });
  await client.open();
  return client;
}

export async function pullLive<Result>(
  client: ConvexHttpClient,
  args: Record<string, unknown>,
): Promise<Result> {
  const pull = makeFunctionReference<
    "query",
    { request: { kind: "live" } & Record<string, unknown> },
    unknown
  >("embedded:pull");
  const result = await client.query(pull, { request: { kind: "live", ...args } });
  if (!result || typeof result !== "object" || !("members" in result)) {
    throw new Error("Pull did not return a live result.");
  }
  return result as Result;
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
