import { join } from "node:path";

import { v } from "convex/values";
import { describe, expect, test, vi } from "vitest";

import type { EmbeddedClient } from "../../src/runtime/client";
import type {
  EmbeddedConnectionState,
  EmbeddedReplicationConnectionState,
} from "../../src/runtime/connection";
import type { ConnectionFrame } from "../../src/runtime/connection";
import { REMOTE_REPLICATE_ERROR_DELAY_MS, Replication } from "../../src/runtime/replicate";
import type { Span, SpanEvent } from "../../src/runtime/trace";
import { ConvexEmbeddedClient } from "../../src/node/client";
import { defineEmbeddedSchema, replicatedTable } from "../../src/schema/define";
import { emptyRemoteTick, FakeRemote } from "../testkit/fake/remote";
import { FrameRunner, HOSTED, prebuiltClient } from "../testkit/runtime";
import { Scratch } from "../testkit/scratch";

async function replicatingClient(): Promise<{
  client: EmbeddedClient;
  frame: (frame: ConnectionFrame) => void;
}> {
  const runner = new FrameRunner();
  const frame = (frame: ConnectionFrame) => runner.frame(frame);
  const client = prebuiltClient(runner, { hosted: HOSTED });
  await client.open();
  return { client, frame };
}

/** A client whose runtime acquisition rejects: the local-fault half of the rule. */
function unopenableClient(message: string): EmbeddedClient {
  const runner = new FrameRunner();
  return prebuiltClient(
    Object.assign(runner, {
      open: async () => {
        throw new Error(message);
      },
    }),
    { hosted: HOSTED },
  );
}

const faultSchema = defineEmbeddedSchema({ notes: replicatedTable({ title: v.string() }) });

/**
 * A configured deployment plus a store that cannot open: the exact scenario `blocked` names. The
 * parent directory is absent, so the storage lease fails before any replication work could run.
 */
async function blockedOpen(name: string): Promise<EmbeddedConnectionState> {
  const path = join(
    Scratch.path(`convex-embedded-blocked-${name}-${crypto.randomUUID()}`),
    "db.sqlite3",
  );
  const client = new ConvexEmbeddedClient({
    modules: {},
    path,
    schema: faultSchema,
    url: "http://deployment.invalid",
  });
  await client.open().catch(() => undefined);
  const state = client.connection.get();
  await client.close().catch(() => undefined);
  return state;
}

describe("two independent connection lifecycles", () => {
  test("a frame moves only the lifecycle it names", async () => {
    const { client, frame } = await replicatingClient();
    try {
      const before = client.connection.get();
      frame({ replication: { status: "online", sync: "idle" } });
      const after = client.connection.get();
      expect(after.local).toBe(before.local);
      expect(after.replication).toEqual({ status: "online", sync: "idle" });
      frame({ local: { status: "ready", durable: false } });
      expect(client.connection.get()).toEqual({
        local: { status: "ready", durable: false },
        replication: { status: "online", sync: "idle" },
      });
    } finally {
      await client.close().catch(() => undefined);
    }
  });
});

describe("a store's durability is the runtime's to report", () => {
  test("a runtime that opened in memory is reported as not durable once open", async () => {
    const client = prebuiltClient(Object.assign(new FrameRunner(), { durable: false }));
    try {
      await client.open();
      expect(client.connection.get().local).toEqual({ status: "ready", durable: false });
    } finally {
      await client.close().catch(() => undefined);
    }
  });

  test("a runtime that reports nothing opened a durable store", async () => {
    const client = prebuiltClient(new FrameRunner());
    try {
      await client.open();
      expect(client.connection.get().local).toEqual({ status: "ready", durable: true });
    } finally {
      await client.close().catch(() => undefined);
    }
  });
});

describe("blocked and error name different faults", () => {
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

  test("a connected tick is online and pending until the actor reports an empty frontier", async () => {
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
    await loop.stop();
    expect(last()).toEqual({ status: "closed" });
  });

  test("progress after an offline transition does not claim convergence", async () => {
    const { loop, last } = framedLoop();
    loop.tick({ ...emptyRemoteTick(), connected: false });
    loop.tick(emptyRemoteTick());
    expect(last()).toEqual({ status: "offline" });
    await loop.stop();
  });

  test("idle cannot claim synced while the authoritative actor has pending work", async () => {
    const { loop, last } = framedLoop();
    loop.tick({ ...emptyRemoteTick(), pending: { ...EMPTY, inflight: 1, mutations: 1 } });
    expect(last()).toEqual({ status: "online", sync: "queued" });
    await loop.stop();
  });

  test("a desync pull diagnostic surfaces its own code as a replication error", async () => {
    const { loop, last } = framedLoop();
    loop.tick({ ...emptyRemoteTick(), pending: EMPTY, pullDiagnostics: 1, pullError: DESYNC });
    expect(last()).toEqual({
      error: { code: "EMBEDDED_DESYNC", message: DESYNC },
      status: "error",
    });
    await loop.stop();
  });

  test("a pull diagnostic holds until a tick reports none, however many queries stay refused", async () => {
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
    expect(last()).toEqual({ status: "offline" });
    loop.tick({ ...emptyRemoteTick(), pending: refused, connected: true, pullSnapshots: 1 });
    expect(last()).toEqual({ status: "online", sync: "idle" });
    await loop.stop();
  });

  test("a query's refusal never moves the connection", async () => {
    const { loop, last } = framedLoop();
    loop.tick({
      ...emptyRemoteTick(),
      connected: true,
      pending: { ...EMPTY, refused: 1 },
      refusals: [{ resultCacheKey: "result", message: "EMBEDDED_REPLICATION: refused" }],
    });
    expect(last()).toEqual({ status: "online", sync: "idle" });
    await loop.stop();
  });

  // The driver reports a pull diagnostic once and then holds it. A loop that kept backing off for
  // it would starve every other subscription, and the browser watchdog would read that
  // starvation as a wedged instance.
  test("a held pull diagnostic backs off only the tick that reports it", async () => {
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
      await loop.stop();
      vi.useRealTimers();
    }
  });

  test("a tick records every retained revision and settlement as an event on its span", async () => {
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
    await loop.stop();
    expect(events).toMatchObject([
      { attributes: { id: "documents:1", rev: "rev1", table: "documents" }, name: "retained" },
      {
        attributes: { function: "documents:save", mutation: "m1", outcome: "applied" },
        name: "settled",
      },
    ]);
  });
});
