import { tmpdir } from "node:os";
import { join } from "node:path";

import { v } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import type { EmbeddedClient } from "../../src/runtime/client";
import type {
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedReplicationConnectionState,
} from "../../src/runtime/client";
import { connectionError, type ConnectionFrame } from "../../src/runtime/connection";
import { REMOTE_REPLICATE_ERROR_DELAY_MS, Replication } from "../../src/runtime/replicate";
import type { Span, SpanEvent } from "../../src/runtime/trace";
import type { RemoteMutationSettlement } from "../../src/storage/types";
import { EMBEDDED_ERROR_CODES } from "../../src/lib/error";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { emptyRemoteTick, FakeRemote } from "../testkit/fake/remote";
import { nativeModule } from "../testkit/native";
import { FrameRunner, HOSTED, prebuiltClient } from "../testkit/runtime";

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

async function replicatingClient(): Promise<{
  client: EmbeddedClient;
  frame: (frame: ConnectionFrame) => void;
}> {
  const runner = new FrameRunner();
  const frame = (frame: ConnectionFrame) => runner.frame(frame);
  const client = prebuiltClient({ runner }, { hosted: HOSTED });
  await client.open();
  return { client, frame };
}

const REPLICATION_FAULT: ConnectionFrame = {
  replication: {
    error: connectionError("the replication transport failed", "EMBEDDED_REPLICATION"),
    status: "error",
  },
};

/** A client whose runtime acquisition rejects: the local-fault half of the rule. */
function unopenableClient(message: string): EmbeddedClient {
  return prebuiltClient(Promise.reject(new Error(message)), { hosted: HOSTED });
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
  const state = client.connection.get();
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
 * Settle two rejections that share one closed code and differ only in the condition that produced
 * them, and collect the `settled` events the `remote.tick` span carries.
 */
function settledRejections(): SpanEvent[] {
  const runner = new FrameRunner();
  const { trace } = runner;
  const events: SpanEvent[] = [];
  trace.subscribe((span) => {
    if (span.name === "remote.tick" && span.end !== undefined) events.push(...span.events);
  });
  const loop = new Replication(
    new FakeRemote(),
    runner,
    async () => undefined,
    () => undefined,
    {
      paused: () => true,
    },
  );
  loop.tick({
    ...emptyRemoteTick(),
    settlements: [
      rejection("m1", "the draft is over the plan's word budget"),
      rejection("m2", "the draft names a reviewer who has left"),
    ],
  });
  loop.stop();
  return events;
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

  test("a frame moves only the lifecycle it names", async () => {
    const { client, frame } = await replicatingClient();
    try {
      const before = client.connection.get();
      frame({ replication: { status: "online", sync: "idle" } });
      const after = client.connection.get();
      expect(after.local).toBe(before.local);
      expect(after.replication).toEqual({ status: "online", sync: "idle" });
      frame({ local: { status: "ready", persistence: "temporary" } });
      expect(client.connection.get()).toEqual({
        local: { status: "ready", persistence: "temporary" },
        replication: { status: "online", sync: "idle" },
      });
    } finally {
      await client.close().catch(() => undefined);
    }
  });
});

describe("blocked and error name different faults", () => {
  test("a replication fault while the runtime is usable is error, never blocked", async () => {
    const { client, frame } = await replicatingClient();
    try {
      frame(REPLICATION_FAULT);
      expect(client.connection.get().replication.status).toBe("error");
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
      expect(client.connection.get().local.status).toBe("failed");
    } finally {
      await client.close().catch(() => undefined);
    }
  });

  test("a configured remote whose prebuilt runtime never opened is blocked", async () => {
    const client = unopenableClient("local durable storage could not open");
    await client.open().catch(() => undefined);
    const state = client.connection.get();
    await client.close().catch(() => undefined);
    expect(state.replication.status).toBe("blocked");
  });
});

describe("an error code is a closed disposition", () => {
  test("distinct rejections settle under one closed code, each carrying its own cause", () => {
    expect(
      settledRejections().map((event) => ({
        cause: event.attributes?.cause,
        code: event.attributes?.code,
        name: event.name,
      })),
    ).toEqual([
      {
        cause: "the draft is over the plan's word budget",
        code: "EMBEDDED_REJECTED",
        name: "settled",
      },
      {
        cause: "the draft names a reviewer who has left",
        code: "EMBEDDED_REJECTED",
        name: "settled",
      },
    ]);
  });

  test("a replication failure reaches the application carrying a code", async () => {
    const { client, frame } = await replicatingClient();
    try {
      frame(REPLICATION_FAULT);
      const state = client.connection.get();
      expect(state.replication).toMatchObject({
        error: { code: expect.any(String) },
        status: "error",
      });
    } finally {
      await client.close().catch(() => undefined);
    }
  });

  test("a replication failure's code is a registered closed disposition", async () => {
    const { client, frame } = await replicatingClient();
    frame(REPLICATION_FAULT);
    const state = client.connection.get();
    await client.close().catch(() => undefined);
    const code = (state.replication as { error?: { code?: string } }).error?.code ?? "";
    expect(Object.keys(EMBEDDED_ERROR_CODES)).toContain(code);
  });
});

describe("the replication loop frames its own lifecycle", () => {
  const EMPTY = { inflight: 0, mutations: 0, refused: 0, scope: 0, settlements: 0, uploads: 0 };
  const DESYNC =
    "EMBEDDED_DESYNC: the deployment's disclosed members cannot be resolved by this replica: documents srv1";

  function framedLoop(remote = new FakeRemote()) {
    const runner = new FrameRunner();
    const frames: EmbeddedReplicationConnectionState[] = [];
    const loop = new Replication(
      remote,
      runner,
      async () => undefined,
      (frame) => {
        if (frame.replication) frames.push(frame.replication);
      },
      { paused: () => true },
    );
    return { frames, loop, last: () => frames.at(-1) };
  }

  test("a connected tick is online and pending until the actor reports an empty frontier", () => {
    const { loop, last } = framedLoop();
    expect(last()).toEqual({ status: "starting" });
    loop.tick({ ...emptyRemoteTick(), connected: true });
    expect(last()).toEqual({ status: "online", sync: "queued" });
    loop.tick(emptyRemoteTick());
    expect(last()).toEqual({ status: "online", sync: "queued" });
    loop.tick({ ...emptyRemoteTick(), pending: EMPTY });
    expect(last()).toEqual({ status: "online", sync: "idle" });
    loop.tick({ ...emptyRemoteTick(), connected: true });
    expect(last()).toEqual({ status: "online", sync: "idle" });
    loop.stop();
    expect(last()).toEqual({ status: "closed" });
  });

  test("progress after an offline transition does not claim convergence", () => {
    const { loop, last } = framedLoop();
    loop.tick({ ...emptyRemoteTick(), connected: false });
    loop.tick(emptyRemoteTick());
    expect(last()).toEqual({ status: "offline" });
    loop.stop();
  });

  test("idle cannot claim synced while the authoritative actor has pending work", () => {
    const { loop, last } = framedLoop();
    loop.tick({ ...emptyRemoteTick(), pending: { ...EMPTY, inflight: 1, mutations: 1 } });
    expect(last()).toEqual({ status: "online", sync: "queued" });
    loop.stop();
  });

  test("a desync pull diagnostic surfaces its own code as a replication error", () => {
    const { loop, last } = framedLoop();
    loop.tick({ ...emptyRemoteTick(), pending: EMPTY, pullDiagnostics: 1, pullError: DESYNC });
    expect(last()).toEqual({
      error: { code: "EMBEDDED_DESYNC", message: DESYNC },
      status: "error",
    });
    loop.stop();
  });

  test("a pull diagnostic survives reconnects while a subscription stays refused", () => {
    const { loop, last } = framedLoop();
    const refused = { ...EMPTY, refused: 1 };
    const failed = {
      error: { code: "EMBEDDED_REPLICATION", message: "snapshot could not be applied" },
      status: "error",
    };
    loop.tick({
      ...emptyRemoteTick(),
      pending: refused,
      pullDiagnostics: 1,
      pullError: "snapshot could not be applied",
    });
    expect(last()).toEqual(failed);
    loop.tick({ ...emptyRemoteTick(), pending: refused, connected: false });
    loop.tick({ ...emptyRemoteTick(), pending: refused, connected: true, pullSnapshots: 1 });
    expect(last()).toEqual(failed);
    loop.tick({ ...emptyRemoteTick(), pending: EMPTY, connected: true });
    expect(last()).toEqual({ status: "online", sync: "idle" });
    loop.stop();
  });

  // The driver reports a refusal once and then holds it out of the owed scope. A loop that kept
  // backing off for it would starve every other subscription, and the browser watchdog would read
  // that starvation as a wedged instance.
  test("a held refusal backs off only the tick that reports it", async () => {
    vi.useFakeTimers();
    const runner = new FrameRunner();
    const { trace } = runner;
    const refused = { ...EMPTY, refused: 1 };
    const spans: Span[] = [];
    trace.subscribe((span) => {
      if (span.name === "remote.tick" && span.end !== undefined) spans.push(span);
    });
    const frames: EmbeddedReplicationConnectionState[] = [];
    let pulls = 0;
    const remote = new FakeRemote();
    remote.pull = async () => {
      pulls += 1;
      return pulls === 1
        ? {
            ...emptyRemoteTick(),
            pending: refused,
            pullDiagnostics: 1,
            pullError: "apply failed",
          }
        : { ...emptyRemoteTick(), connected: true, pending: refused };
    };
    const loop = new Replication(
      remote,
      runner,
      async () => undefined,
      (frame) => {
        if (frame.replication) frames.push(frame.replication);
      },
    );
    try {
      await vi.advanceTimersByTimeAsync(0);
      expect(frames.at(-1)).toMatchObject({ status: "error" });
      expect(spans.at(-1)?.attributes).toHaveProperty("next_run_at");
      await vi.advanceTimersByTimeAsync(REMOTE_REPLICATE_ERROR_DELAY_MS);
      expect(pulls).toBe(2);
      expect(spans.at(-1)?.attributes).not.toHaveProperty("next_run_at");
      loop.wake();
      await vi.advanceTimersByTimeAsync(0);
      expect(pulls).toBe(3);
    } finally {
      loop.stop();
      vi.useRealTimers();
    }
  });

  test("a tick records every conflict and settlement as an event on its span", () => {
    const runner = new FrameRunner();
    const { trace } = runner;
    const events: SpanEvent[] = [];
    trace.subscribe((span) => {
      if (span.name === "remote.tick" && span.end !== undefined) events.push(...span.events);
    });
    const loop = new Replication(
      new FakeRemote(),
      runner,
      async () => undefined,
      () => undefined,
      {
        paused: () => true,
      },
    );
    loop.tick({
      ...emptyRemoteTick(),
      retainedRevisions: [{ id: "documents:1", revId: "rev1", table: "documents" }],
      settlements: [
        {
          functionName: "documents:save",
          mutationId: "m1",
          outcome: "applied",
          retainedRevisions: [],
        },
      ],
    });
    loop.stop();
    expect(events).toMatchObject([
      { attributes: { id: "documents:1", rev: "rev1", table: "documents" }, name: "conflict" },
      {
        attributes: { function: "documents:save", mutation: "m1", outcome: "applied" },
        name: "settled",
      },
    ]);
  });
});
