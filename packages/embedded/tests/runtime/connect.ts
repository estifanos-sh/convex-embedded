/**
 * The connection-status and failure-reporting cluster of `AGENTS.md`, written from the
 * specification rather than from the code.
 *
 * @remarks
 * Every assertion here is derived from the law text alone. Where a test fails, the failure is the
 * deliverable: it is the comparison between the specification and the implementation that the law
 * registry says nothing has been performing.
 *
 * @internal
 */
import { rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { makeFunctionReference } from "convex/server";
import { ConvexError, v, type Infer } from "convex/values";
import { LoroDoc } from "loro-crdt";
import { describe, expect, test } from "vitest";

import { EmbeddedClient } from "../../src/runtime/client";
import type {
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedMutationSettlement,
  EmbeddedReplicationConnectionState,
} from "../../src/runtime/client";
import { loroField, type LoroDocumentStatus, type LoroFieldCapability } from "../../src/crdt/loro";
import type { DiagnosticEvent } from "../../src/runtime/events";
import type { Runner } from "../../src/runtime/runner";
import type { RemoteMutationSettlement, RemoteTick } from "../../src/storage/types";
import { EMBEDDED_ERROR_CODES } from "../../src/lib/error";
import { createConvexEmbeddedClientForTest } from "../../src/node/client";
import { defineFunctions } from "../../src/runtime/functions";
import {
  defineEmbeddedSchema,
  replicatedTable,
  type ReplicatedDataModel,
} from "../../src/schema/define";
import { e } from "../../src/schema/values";
import { getTimerTime } from "../../src/lib/time";
import { nativeModule } from "../testkit/native";

/** The two lifecycles' members, restated from `law:connection-lifecycles` rather than from code. */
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

/** A client whose runtime acquisition rejects: the local-fault half of `law:blocked-vs-error`. */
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
  const client = createConvexEmbeddedClientForTest(
    { modules: {}, path, schema: faultSchema, url: "http://deployment.invalid" },
    nativeModule(),
  );
  await client.open().catch(() => undefined);
  const state = client.connectionState();
  await client.close().catch(() => undefined);
  return state;
}

function emptyTick(): RemoteTick {
  return {
    changedResults: [],
    changedTables: [],
    pullAttempted: 0,
    pullChangesApplied: 0,
    pullDiagnostics: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushFailed: 0,
    pushRebases: 0,
    pushed: 0,
    receiptsPushed: 0,
    received: 0,
    reconnected: false,
    retainedRevisions: [],
    settlements: [],
    rowsApplied: 0,
    sent: 0,
    storeJobs: 0,
  };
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
      ...emptyTick(),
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

const bodyProjection = v.record(v.string(), v.any());
const loroSchema = defineEmbeddedSchema({
  drafts: replicatedTable({
    body: e.loro(bodyProjection),
    title: v.string(),
  }),
});
type LoroDataModel = ReplicatedDataModel<typeof loroSchema>;
const loro = defineFunctions<LoroDataModel>().replicated;

/** Far past the 512 characters `law:cause-shape` bounds a reported cause's message to. */
const REFUSAL = `this device may not publish the draft: ${"detail ".repeat(300)}`;

const drafts = {
  create: loro.mutation({
    args: { title: v.string() },
    handler: (ctx, args) => ctx.db.insert("drafts", { body: {}, title: args.title }),
  }),
  body: loro.query({
    args: { id: v.id("drafts") },
    returns: v.any(),
    handler: async (ctx, args) => {
      const row = await ctx.db.get("drafts", args.id);
      if (row === null) throw new Error("Draft not found.");
      return loroField("drafts", args.id, "body", row.body);
    },
  }),
  bodyApply: loro.mutation({
    args: { id: v.id("drafts"), update: v.bytes() },
    returns: v.null(),
    handler: async (ctx, args) => {
      await ctx.db.loro.apply("drafts", args.id, "body", { update: args.update });
      const row = await ctx.db.get("drafts", args.id);
      const body = row?.body.body;
      // A refusal the application raises deliberately is the one thing `law:loro-verdict` treats as
      // a verdict on the operations, so it is what reaches the handle as a `cause`.
      if (typeof body === "string" && body.includes("!")) throw new ConvexError(REFUSAL);
      return null;
    },
  }),
};

const createDraft = makeFunctionReference<"mutation", { title: string }, string>("drafts:create");
const draftBody = makeFunctionReference<
  "query",
  { id: string },
  LoroFieldCapability<Infer<typeof bodyProjection>>
>("drafts:body");
const draftApply = makeFunctionReference<"mutation", { id: string; update: ArrayBuffer }, null>(
  "drafts:bodyApply",
);

interface Refusal {
  readonly statuses: LoroDocumentStatus[];
  close(): Promise<void>;
}

/**
 * Author text, have the authorizing mutation refuse it with a `ConvexError`, and return every
 * status the handle reported. The caller decides what to assert about the rebind's `cause`.
 */
async function refuseAnEdit(name: string): Promise<Refusal> {
  const path = join(tmpdir(), `convex-embedded-cause-${name}-${crypto.randomUUID()}.sqlite3`);
  const client = createConvexEmbeddedClientForTest(
    { modules: { drafts }, path, schema: loroSchema },
    nativeModule(),
  );
  await client.open();
  const id = await client.mutation(createDraft, { title: name });
  const handle = await client.loro({
    apply: draftApply,
    args: { id },
    capability: draftBody,
    create: () => new LoroDoc(),
  });
  handle.doc.getText("body").insert(0, "kept");
  handle.doc.commit();
  await handle.flush();

  const statuses: LoroDocumentStatus[] = [];
  const stop = handle.onStatus((status) => statuses.push(status));
  handle.doc.getText("body").insert(4, "!");
  handle.doc.commit();
  await handle.flush().catch(() => undefined);
  await settled(statuses);
  return {
    statuses,
    close: async () => {
      stop();
      await handle.close().catch(() => undefined);
      await client.close().catch(() => undefined);
      rmSync(path, { force: true });
    },
  };
}

/** A bounded poll for the refusal; the caller asserts what arrived rather than that it arrived. */
async function settled(statuses: readonly LoroDocumentStatus[]): Promise<void> {
  const started = getTimerTime();
  while (
    !statuses.some((status) => status.state === "rebind") &&
    getTimerTime() - started < 5_000
  ) {
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

function rebindOf(statuses: readonly LoroDocumentStatus[]): LoroDocumentStatus | undefined {
  return statuses.find((status) => status.state === "rebind");
}

describe("two independent connection lifecycles", () => {
  test("law:connection-lifecycles — each lifecycle declares exactly the statuses the law names", () => {
    expect(Object.keys(localMembers).sort()).toEqual([...LOCAL_STATUSES].sort());
    expect(Object.keys(replicationMembers).sort()).toEqual([...REPLICATION_STATUSES].sort());
  });

  test("law:connection-lifecycles — the two member sets overlap only where the law repeats a name", () => {
    const shared = REPLICATION_STATUSES.filter((status) =>
      (LOCAL_STATUSES as readonly string[]).includes(status),
    );
    expect(shared).toEqual(["starting", "closed"]);
  });

  test("law:connection-lifecycles — no remote actor status is published outside the replication lifecycle", async () => {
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

  test("law:connection-lifecycles — a replication transition leaves the local lifecycle alone", async () => {
    const { client, emit } = await replicatingClient();
    try {
      const before = client.connectionState().local;
      emit(remoteEvent("error"));
      emit(remoteEvent("offline"));
      expect(client.connectionState().local).toEqual(before);
    } finally {
      await client.close().catch(() => undefined);
    }
  });
});

describe("blocked and error name different faults", () => {
  test("law:blocked-vs-error — a store that cannot open fails the local lifecycle", async () => {
    const state = await blockedOpen("local");
    expect(state.local).toMatchObject({ error: { code: "EMBEDDED_STORAGE" }, status: "failed" });
  });

  test("law:blocked-vs-error — replication that never ran behind a local fault is blocked", async () => {
    const state = await blockedOpen("blocked");
    expect(state.replication).toMatchObject({
      error: { code: "EMBEDDED_STORAGE" },
      status: "blocked",
    });
  });

  test("law:blocked-vs-error — blocked names the same fault the local lifecycle failed on", async () => {
    const state = await blockedOpen("same");
    const local = state.local.status === "failed" ? state.local.error : undefined;
    const replication =
      state.replication.status === "blocked" ? state.replication.error : undefined;
    expect(local).toBeDefined();
    expect(replication?.code).toBe(local?.code);
    expect(replication?.message).toContain(local?.message ?? "");
  });

  test("law:blocked-vs-error — a replication fault while the runtime is usable is error, never blocked", async () => {
    const { client, emit } = await replicatingClient();
    try {
      emit(remoteEvent("error"));
      expect(client.connectionState().replication.status).toBe("error");
    } finally {
      await client.close().catch(() => undefined);
    }
  });

  test("law:blocked-vs-error — a runtime that never opened is not reported as a replication error", async () => {
    const state = await blockedOpen("noterror");
    expect(state.replication.status).not.toBe("error");
  });

  test("law:blocked-vs-error — a prebuilt runtime whose acquisition rejects fails the local lifecycle", async () => {
    const client = unopenableClient("local durable storage could not open");
    try {
      await expect(client.open()).rejects.toThrow("local durable storage could not open");
      expect(client.connectionState().local.status).toBe("failed");
    } finally {
      await client.close().catch(() => undefined);
    }
  });

  // The deferred platform path above reaches `blocked`; the prebuilt-runtime path a platform
  // adapter uses when it hands the client an already-building runner does not. Replication is left
  // at `starting` for a runtime that will never open, so the fault the law says must be reported as
  // `blocked` is reported as work still in progress. The sibling above holds that the local half of
  // this same construction does report `failed`, so the one assertion here is the replication half.
  test.fails("law:blocked-vs-error — a configured remote whose prebuilt runtime never opened is blocked", async () => {
    const client = unopenableClient("local durable storage could not open");
    await client.open().catch(() => undefined);
    const state = client.connectionState();
    await client.close().catch(() => undefined);
    expect(state.replication.status).toBe("blocked");
  });
});

describe("an error code is a closed disposition", () => {
  test("law:error-code-closed — distinct rejections reach the application under one closed code", async () => {
    const published = await publishedRejections();
    expect(published.map((settlement) => (settlement as { code?: string }).code)).toEqual([
      "EMBEDDED_REJECTED",
      "EMBEDDED_REJECTED",
    ]);
  });

  // `law:error-code-closed` requires that when several distinct conditions settle under one code
  // the code is not widened and the failure carries a `cause` alongside it. The sibling above holds
  // that both rejections arrive under `EMBEDDED_REJECTED`, so the one assertion here is whether the
  // condition that produced each one survives to the application. The durable settlement vector
  // carries `cause`; the public settlement union has no such member, so the two distinct refusals
  // reach the app as the same value.
  test.fails("law:error-code-closed — a rejection settling under a shared code carries its own cause", async () => {
    const published = await publishedRejections();
    expect(published.map((settlement) => (settlement as { cause?: unknown }).cause)).toEqual([
      { message: "the draft is over the plan's word budget" },
      { message: "the draft names a reviewer who has left" },
    ]);
  });

  test("law:error-code-closed — a replication failure reaches the application carrying a code", async () => {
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

  // A closed disposition is closed against a registry, or it is a diagnosis wearing a code's
  // clothes. The sibling above holds that the failure arrives carrying a code at all, so the one
  // assertion here is whether that code is a registered embedded error code.
  test.fails("law:error-code-closed — a replication failure's code is a registered closed disposition", async () => {
    const { client, emit } = await replicatingClient();
    emit(remoteEvent("error"));
    const state = client.connectionState();
    await client.close().catch(() => undefined);
    const code = (state.replication as { error?: { code?: string } }).error?.code ?? "";
    expect(Object.keys(EMBEDDED_ERROR_CODES)).toContain(code);
  });
});

describe("the shape of a reported cause", () => {
  test("law:cause-shape — a refusal reaches the handle under the registered name and no other", async () => {
    const refusal = await refuseAnEdit("naming");
    try {
      const rebind = rebindOf(refusal.statuses);
      expect(rebind?.state).toBe("rebind");
      if (rebind?.state !== "rebind") throw new Error("unreachable");
      expect(Object.keys(rebind).sort()).toEqual(["cause", "discarded", "state"]);
      expect(rebind.cause.message).toContain("may not publish the draft");
    } finally {
      await refusal.close();
    }
  });

  test("law:cause-shape — a cause carries nothing beyond an optional code and a message", async () => {
    const refusal = await refuseAnEdit("shape");
    try {
      const rebind = rebindOf(refusal.statuses);
      expect(rebind?.state).toBe("rebind");
      if (rebind?.state !== "rebind") throw new Error("unreachable");
      const extra = Object.keys(rebind.cause).filter((key) => key !== "code" && key !== "message");
      expect(extra).toEqual([]);
      // A `ConvexError` the application raised carried no error code, so the optional half is absent.
      expect(rebind.cause.code).toBeUndefined();
    } finally {
      await refusal.close();
    }
  });

  test("law:cause-shape — a reported cause's message is truncated to 512 characters", async () => {
    const refusal = await refuseAnEdit("bounded");
    try {
      const rebind = rebindOf(refusal.statuses);
      expect(rebind?.state).toBe("rebind");
      if (rebind?.state !== "rebind") throw new Error("unreachable");
      expect(REFUSAL.length).toBeGreaterThan(512);
      expect(rebind.cause.message.length).toBe(512);
    } finally {
      await refusal.close();
    }
  });
});
