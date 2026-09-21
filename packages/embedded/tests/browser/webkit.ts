import { ConvexHttpClient } from "convex/browser";
import { makeFunctionReference } from "convex/server";
import { afterEach, describe, expect, test } from "vitest";

import { getTimerTime } from "../../src/lib/time";
import { read as readTime } from "../testkit/time";

declare const __CONVEX_EMBEDDED_HOSTED_URL__: string | null;

/** A test that replicates through the configured deployment; without one it is skipped. */
const hosted = test.skipIf(!__CONVEX_EMBEDDED_HOSTED_URL__?.trim());

function hostedRemoteUrl(): string {
  const url = __CONVEX_EMBEDDED_HOSTED_URL__?.trim();
  if (!url) throw new Error("Set VITE_CONVEX_URL before running the hosted WebKit tests.");
  return url;
}

interface ConnectionState {
  local:
    | { status: "starting" | "ready" | "closed" }
    | { error: { message: string }; status: "failed" };
  replication:
    | { status: "disabled" | "starting" | "offline" | "closed" }
    | { status: "online"; sync: "queued" | "idle" }
    | { error: { message: string }; status: "error" };
}

interface SmokeClient {
  close(): Promise<void>;
  connection: { get(): ConnectionState };
  mutation(
    name: typeof createDocument,
    args: { slug?: string; title?: string; updatedAt?: number },
  ): Promise<{ _id: string }>;
  open(): Promise<void>;
  query(
    name: ReturnType<typeof makeFunctionReference>,
    args: Record<string, unknown>,
  ): Promise<unknown>;
  watch(
    name: ReturnType<typeof makeFunctionReference>,
    args: Record<string, unknown>,
  ): { onUpdate(callback: () => void): () => void };
}

const listDocuments = makeFunctionReference<
  "query",
  { limit?: number; prefix?: string },
  unknown[]
>("documents:read");
const createDocument = makeFunctionReference<
  "mutation",
  { slug?: string; title?: string; updatedAt?: number },
  { _id: string }
>("documents:write");
const removeDocument = makeFunctionReference<"mutation", { id: string }, null>("documents:del");

const INITIAL_PULL_DEADLINE_MS = 20_000;

const clients = new Set<SmokeClient>();

afterEach(async () => {
  await Promise.all([...clients].map((client) => client.close().catch(() => undefined)));
  clients.clear();
});

function isolate(label: string): void {
  localStorage.setItem(
    "convex-embedded.storageId",
    `${label}-${getTimerTime()}-${Math.random().toString(36).slice(2)}`,
  );
}

async function settle(client: SmokeClient): Promise<ConnectionState> {
  const deadline = getTimerTime() + 20_000;
  let state = client.connection.get();
  while (
    getTimerTime() < deadline &&
    (state.local.status === "starting" ||
      state.replication.status === "starting" ||
      (state.replication.status === "online" && state.replication.sync === "queued"))
  ) {
    await new Promise((resolve) => setTimeout(resolve, 50));
    state = client.connection.get();
  }
  return state;
}

describe("webkit runtime smoke", () => {
  hosted(
    "never boots into a silent empty store: failures are surfaced",
    async () => {
      const url = hostedRemoteUrl();
      isolate("webkit-smoke");
      const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/browser");
      const convex = new ConvexEmbeddedClient({ url }) as unknown as SmokeClient;
      clients.add(convex);

      await convex.open().catch(() => undefined);

      let queryError: unknown;
      const rows = await convex.query(listDocuments, {}).catch((error: unknown) => {
        queryError = error;
        return undefined;
      });

      const state = await settle(convex);

      if (state.local.status === "ready") {
        expect(["online", "offline", "error"]).toContain(state.replication.status);
        expect(Array.isArray(rows)).toBe(true);
        return;
      }

      expect(state.local.status).toBe("failed");
      if (state.local.status !== "failed") throw new Error("Expected a failed local state.");
      expect(typeof state.local.error.message).toBe("string");
      expect(state.local.error.message.length).toBeGreaterThan(0);
      expect(state.replication.status).not.toBe("starting");
      expect(queryError).toBeDefined();
    },
    40_000,
  );

  // The document has to pre-exist on the remote, and only an Embedded client can author the
  // initial causal state of `documents.body`, so the seed is a replicated mutation from a separate
  // client rather than a hosted insert, which the deployment refuses with `EMBEDDED_UNSUPPORTED`.
  hosted(
    "initial pull delivers pre-existing documents from the remote",
    async () => {
      const url = hostedRemoteUrl();
      const hosted = new ConvexHttpClient(url);
      const marker = `webkit-pull-${getTimerTime()}-${Math.random().toString(36).slice(2)}`;
      const { ConvexEmbeddedClient } = await import("@estifanos-sh/convex-embedded/browser");
      isolate("webkit-pull-author");
      const author = new ConvexEmbeddedClient({ url }) as unknown as SmokeClient;
      clients.add(author);
      await author.open();
      await author.mutation(createDocument, {
        slug: marker,
        title: marker,
        updatedAt: readTime(),
      });
      const created = await replicated(hosted, marker);
      await author.close();
      clients.delete(author);
      try {
        isolate("webkit-pull");
        const convex = new ConvexEmbeddedClient({ url }) as unknown as SmokeClient;
        clients.add(convex);

        await convex.open();

        const args = { limit: 1, prefix: marker };
        const stop = convex.watch(listDocuments, args).onUpdate(() => undefined);

        const startedAt = getTimerTime();
        let count = 0;
        while (getTimerTime() - startedAt < INITIAL_PULL_DEADLINE_MS && count < 1) {
          await new Promise((resolve) => setTimeout(resolve, 200));
          const rows = await convex.query(listDocuments, args).catch(() => [] as unknown[]);
          count = (rows as unknown[]).length;
        }
        const elapsed = getTimerTime() - startedAt;
        stop();

        const state = await settle(convex);
        if (state.local.status !== "ready") {
          throw new Error(
            `webkit store did not open (persistent OPFS context required): ${state.local.status === "failed" ? state.local.error.message : state.local.status}`,
          );
        }
        expect(state.replication).toEqual({ status: "online", sync: "idle" });
        expect(count).toBe(1);
        expect(elapsed).toBeLessThan(INITIAL_PULL_DEADLINE_MS);
      } finally {
        await hosted.mutation(removeDocument, { id: created._id });
      }
    },
    90_000,
  );
});

/** The seeded row's hosted identity, which only its author's push can mint. */
async function replicated(hosted: ConvexHttpClient, marker: string): Promise<{ _id: string }> {
  const deadline = getTimerTime() + 30_000;
  while (getTimerTime() < deadline) {
    const rows = (await hosted.query(listDocuments, { limit: 1, prefix: marker })) as Array<{
      _id: string;
    }>;
    if (rows[0]) return rows[0];
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
  throw new Error(`The seeding Embedded client never replicated ${marker} to the deployment.`);
}
