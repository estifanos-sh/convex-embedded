import { tmpdir } from "node:os";
import { join } from "node:path";

import { v } from "convex/values";
import { describe, expect, test } from "vitest";

import { EmbeddedClient } from "../../src/runtime/client";
import type {
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedMutationSettlement,
  EmbeddedReplicationConnectionState,
} from "../../src/runtime/client";
import type { DiagnosticEvent } from "../../src/runtime/events";
import type { Runner } from "../../src/runtime/runner";
import type { RemoteMutationSettlement, RemoteTick } from "../../src/storage/types";
import { EMBEDDED_ERROR_CODES } from "../../src/lib/error";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { nativeModule } from "../testkit/native";
import { emptyRemoteTick } from "../testkit/runtime";

/** The two lifecycles' members, restated from the rule rather than from code. */
const LOCAL_STATUSES = ["idle", "starting", "ready", "failed", "closed"] as const;
const REPLICATION_STATUSES = [
  "disabled",
  "starting",
  "offline",
  "online",
  "blocked",
  "error",
  "closed",
] as const;

/**
 * The declared unions, keyed exhaustively. `Record<…["status"], true>` makes the compiler the
 * enforcing half of the member pin: a status added to or removed from either lifecycle fails to
 * typecheck here, which is the only place a union's membership can be observed at all.
 */
const localMembers: Record<EmbeddedLocalConnectionState["status"], true> = {
  closed: true,
  failed: true,
  idle: true,
  ready: true,
  starting: true,
};
const replicationMembers: Record<EmbeddedReplicationConnectionState["status"], true> = {
  blocked: true,
  closed: true,
  disabled: true,
  error: true,
  offline: true,
  online: true,
  starting: true,
};

/** Every remote-actor status the diagnostic stream can carry into the connection mapper. */
const REMOTE_STATUSES = [
  "starting",
  "started",
  "connected",
  "tick",
  "idle",
  "offline",
  "error",
  "closed",
] as const;

interface EventRunner {
  readonly runner: Runner;
  readonly emit: (event: DiagnosticEvent) => void;
}

/** A runner that owns nothing but the diagnostic channel the client maps to connection state. */
function eventRunner(): EventRunner {
  let listener: ((event: DiagnosticEvent) => void) | undefined;
  const runner = {
    identity: { read: async () => undefined, write: async () => undefined },
    invalidate: () => undefined,
    remote: { identity: { read: async () => undefined } },
    rerunResults: () => undefined,
    subscribeEvents: (next: (event: DiagnosticEvent) => void) => {
      listener = next;
      return () => {
        listener = undefined;
      };
    },
    subscribeRemoteSettlements: () => () => undefined,
  } as unknown as Runner;
  return {
    runner,
    emit: (event) => listener?.(event),
  };
}

async function replicatingClient(): Promise<{ client: EmbeddedClient; emit: EventRunner["emit"] }> {
  const { runner, emit } = eventRunner();
  const client = new EmbeddedClient({ eagerRunner: runner, remoteConfigured: true, runner });
  await Promise.resolve();
  return { client, emit };
}

function remoteEvent(status: (typeof REMOTE_STATUSES)[number]): DiagnosticEvent {
  return {
    at: 1,
    attempt: 1,
    ...(status === "error" ? { error: "the replication transport failed" } : {}),
    status,
    type: "remote",
  };
}

/** A client whose runtime acquisition rejects: the local-fault half of the rule. */
function unopenableClient(message: string): EmbeddedClient {
  const eagerRunner = {
    subscribeEvents: () => () => undefined,
    subscribeRemoteSettlements: () => () => undefined,
  } as unknown as Runner;
  const runner = Promise.reject(new Error(message));
  runner.catch(() => undefined);
  return new EmbeddedClient({ eagerRunner, remoteConfigured: true, runner });
}

const faultSchema = defineEmbeddedSchema({ notes: replicatedTable({ title: v.string() }) });

/**
 * A configured deployment plus a store that cannot open: the exact scenario `blocked` names. The
 * parent directory is absent, so the storage lease fails before any replication work could run.
 */
async function blockedOpen(name: string): Promise<EmbeddedConnectionState> {
  const path = join(
    tmpdir(),
    `convex-embedded-blocked-${name}-${crypto.randomUUID()}`,
    "db.sqlite3",
  );
  const client = new ConvexEmbeddedClient({
    modules: {},
    path,
    schema: faultSchema,
    url: "http://deployment.invalid",
    native: nativeModule(),
  });
  await client.open().catch(() => undefined);
  const state = client.connectionState();
  await client.close().catch(() => undefined);
  return state;
}

function rejection(mutationId: string, message: string): RemoteMutationSettlement {
  return {
    cause: { message },
    code: "EMBEDDED_REJECTED",
    functionName: "drafts:publish",
    mutationId,
    outcome: "rejected",
    retainedRevisions: [],
  };
}

/**
 * Publish two rejections that share one closed code and differ only in the condition that produced
 * them, and collect what the application receives.
 */
async function publishedRejections(): Promise<EmbeddedMutationSettlement[]> {
  const { runner } = eventRunner();
  const client = new EmbeddedClient({ eagerRunner: runner, runner });
  const published: EmbeddedMutationSettlement[] = [];
  const stop = client.subscribeToMutationSettlements((settlement) => published.push(settlement));
  await Promise.resolve();
  (
    client as unknown as { processRemoteTick(tick: RemoteTick, runner: Runner): void }
  ).processRemoteTick(
    {
      ...emptyRemoteTick(),
      settlements: [
        rejection("m1", "the draft is over the plan's word budget"),
        rejection("m2", "the draft names a reviewer who has left"),
      ],
    },
    runner,
  );
  stop();
  await client.close().catch(() => undefined);
  return published;
}

describe("two independent connection lifecycles", () => {
  test("each lifecycle declares exactly the statuses the law names", () => {
    expect(Object.keys(localMembers).sort()).toEqual([...LOCAL_STATUSES].sort());
    expect(Object.keys(replicationMembers).sort()).toEqual([...REPLICATION_STATUSES].sort());
  });

  test("the two member sets overlap only where the law repeats a name", () => {
    const shared = REPLICATION_STATUSES.filter((status) =>
      (LOCAL_STATUSES as readonly string[]).includes(status),
    );
    expect(shared).toEqual(["starting", "closed"]);
  });

  test("no remote actor status is published outside the replication lifecycle", async () => {
    const observed: string[] = [];
    for (const status of REMOTE_STATUSES) {
      const { client, emit } = await replicatingClient();
      try {
        emit(remoteEvent(status));
        const state = client.connectionState();
        observed.push(state.replication.status);
        expect(state.local.status in localMembers).toBe(true);
      } finally {
        await client.close().catch(() => undefined);
      }
    }
    expect(observed.filter((status) => !(status in replicationMembers))).toEqual([]);
  });
});

describe("blocked and error name different faults", () => {
  test("a replication fault while the runtime is usable is error, never blocked", async () => {
    const { client, emit } = await replicatingClient();
    try {
      emit(remoteEvent("error"));
      expect(client.connectionState().replication.status).toBe("error");
    } finally {
      await client.close().catch(() => undefined);
    }
  });

  test("a runtime that never opened is not reported as a replication error", async () => {
    const state = await blockedOpen("noterror");
    expect(state.replication.status).not.toBe("error");
  });

  test("a prebuilt runtime whose acquisition rejects fails the local lifecycle", async () => {
    const client = unopenableClient("local durable storage could not open");
    try {
      await expect(client.open()).rejects.toThrow("local durable storage could not open");
      expect(client.connectionState().local.status).toBe("failed");
    } finally {
      await client.close().catch(() => undefined);
    }
  });

  test("a configured remote whose prebuilt runtime never opened is blocked", async () => {
    const client = unopenableClient("local durable storage could not open");
    await client.open().catch(() => undefined);
    const state = client.connectionState();
    await client.close().catch(() => undefined);
    expect(state.replication.status).toBe("blocked");
  });
});

describe("an error code is a closed disposition", () => {
  test("distinct rejections reach the application under one closed code, each carrying its own cause", async () => {
    const published = await publishedRejections();
    expect(
      published.map((settlement) =>
        settlement.outcome === "rejected"
          ? { cause: settlement.cause, code: settlement.code }
          : settlement.outcome,
      ),
    ).toEqual([
      { cause: { message: "the draft is over the plan's word budget" }, code: "EMBEDDED_REJECTED" },
      { cause: { message: "the draft names a reviewer who has left" }, code: "EMBEDDED_REJECTED" },
    ]);
  });

  test("a replication failure reaches the application carrying a code", async () => {
    const { client, emit } = await replicatingClient();
    try {
      emit(remoteEvent("error"));
      const state = client.connectionState();
      expect(state.replication).toMatchObject({
        error: { code: expect.any(String) },
        status: "error",
      });
    } finally {
      await client.close().catch(() => undefined);
    }
  });

  test("a replication failure's code is a registered closed disposition", async () => {
    const { client, emit } = await replicatingClient();
    emit(remoteEvent("error"));
    const state = client.connectionState();
    await client.close().catch(() => undefined);
    const code = (state.replication as { error?: { code?: string } }).error?.code ?? "";
    expect(Object.keys(EMBEDDED_ERROR_CODES)).toContain(code);
  });
});
