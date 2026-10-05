import { ConvexHttpClient } from "convex/browser";
import type { FunctionArgs, FunctionReturnType, UserIdentityAttributes } from "convex/server";
import { makeFunctionReference } from "convex/server";

import { fixtureRemoteUrl } from "../config/environment.js";
import { api } from "../fixture/convex/_generated/api";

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

type Open = Extract<FunctionArgs<typeof api.embedded.page>["request"], { kind: "open" }>;
type Answer = Extract<
  FunctionReturnType<typeof api.embedded.page>,
  { pages: unknown }
>["pages"][number];
export type PageRows = Extract<Answer, { members: unknown }>;

/**
 * The rows `embedded:page` answers when a fresh replica opens a query's first page at the
 * deployment's epoch, the replica's pages released after. A handler's throw is thrown here.
 */
export async function openPage(
  client: ConvexHttpClient,
  request: Omit<Open, "kind" | "replicaId" | "epoch">,
): Promise<PageRows> {
  return await holdPage(client, request, async (page) => page);
}

/** `during` the page a fresh replica opens holds, the replica's pages released after. */
export async function holdPage<T>(
  client: ConvexHttpClient,
  request: Omit<Open, "kind" | "replicaId" | "epoch">,
  during: (page: PageRows, held: { replicaId: string; epoch: number }) => Promise<T>,
): Promise<T> {
  const replicaId = crypto.randomUUID().replaceAll("-", "");
  const { runtime } = request;
  let epoch = 0;
  let answered = await client.mutation(api.embedded.page, {
    request: { kind: "open", replicaId, epoch, ...request },
  });
  if ("code" in answered) {
    epoch = answered.epoch;
    answered = await client.mutation(api.embedded.page, {
      request: { kind: "open", replicaId, epoch, ...request },
    });
  }
  try {
    if ("code" in answered) throw new Error(`The page epoch moved twice: ${answered.epoch}.`);
    if (!("pages" in answered)) throw new Error("The page open was answered as a hold.");
    const [first] = answered.pages;
    if (first !== undefined && "refused" in first) throw new Error(first.refused);
    if (first === undefined || !("members" in first)) throw new Error("The page answered no rows.");
    return await during(first, { replicaId, epoch });
  } finally {
    await client.mutation(api.embedded.page, {
      request: { kind: "remove", replicaId, epoch, runtime },
    });
  }
}
