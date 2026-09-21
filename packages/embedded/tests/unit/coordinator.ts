import type { FieldRef } from "../../src/storage/types";
import { FakeOpfs } from "../testkit/fake/opfs";
import { FakePthreads } from "../testkit/fake/pthreads";
import type { RunnerRoute } from "../../src/runtime/runner";
import { withRemote } from "../testkit/runtime";
import { describe, expect, test, vi } from "vitest";

import {
  assertSameRuntimeIdentity,
  runtimeScope,
  BundleIdentity,
} from "../../src/browser/identity";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { getTimerTime } from "../../src/lib/time";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import type {
  InitRequest,
  RuntimeIdentity,
  WorkerFrame,
  WorkerResponse,
} from "../../src/browser/protocol";
import {
  Coordinator,
  type Channels,
  type OpenRuntime,
} from "../../src/browser/coordinator/runtime";
import { Leader } from "../../src/browser/coordinator/leader";
import { Peer } from "../../src/browser/coordinator/peer";
import type { Worker } from "../../src/browser/runtime";
import { RecordingIngress } from "../testkit/ingress";
import { at, fields, first as one, forged, pluck } from "../testkit/value";
import {
  controlChannelName,
  BrowserCoordinationContractId,
  type BroadcastChannelLike,
  type Frame,
  type LockManagerLike,
  workerName,
} from "../../src/browser/coordinator/protocol";

const bundle = new BundleIdentity("modules", "schema");

function testLeader(runtime: Worker, leaderId = "owner"): Leader {
  return new Leader(
    runtime,
    { fence: "1", leaderId },
    { identity: identity(), storagePath: "documents.db" },
    () => undefined,
  );
}

function testClient(responses: WorkerResponse[]) {
  return {
    activeMutations: 0,
    id: "runner",
    observed: false,
    post: (response: WorkerResponse) => responses.push(response),
    remoteConfigured: true,
    watches: new Map(),
  };
}

function initRequest(runnerId: string, overrides: Partial<InitRequest> = {}): InitRequest {
  return {
    runnerId,
    id: 1,
    identity: identity(),
    op: "init",
    storagePath: "documents.db",
    storageOwner: true,
    ...overrides,
  };
}

function ownerCoordinatorRuntime(
  responses: WorkerResponse[],
  openRuntime: OpenRuntime,
  closeSelf: () => void = () => undefined,
) {
  return new Coordinator(
    initRequest("owner"),
    bundle,
    { close: closeSelf, postMessage: (response) => responses.push(response) },
    { request: async (_name, callback) => await callback() },
    { open: () => recordingChannel([]) },
    openRuntime,
  );
}

describe("browser deployment coordination", () => {
  test("fails closed when another build coordinates on the same scope", async () => {
    const channels = new ChannelBus();
    const responses: WorkerResponse[] = [];
    const runtime = coordinator("second", responses, {
      channels,
      locks: new LockQueue(),
      openRuntime: async () => pendingRemoteRuntime(),
    });
    const started = runtime.start();
    const foreign = channels.open(controlChannelName("documents"));

    foreign.postMessage({ coordinationId: "sha256:old", op: "seek", workerId: "old" });
    await started;

    expect(result(responses, 1)?.error?.message).toContain("incompatible Convex Embedded runtime");
    foreign.close();
  });

  test("opens storage only after the page grants ownership", async () => {
    const responses: WorkerResponse[] = [];
    let opens = 0;
    const runtime = new Coordinator(
      initRequest("follower", { storageOwner: false }),
      bundle,
      { postMessage: (response) => responses.push(response) },
      { request: async (_name, callback) => await callback() },
      { open: () => recordingChannel([]) },
      async () => {
        opens += 1;
        return pendingRemoteRuntime();
      },
    );

    const started = runtime.start();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(opens).toBe(0);
    runtime.handle({ runnerId: "follower", id: 2, op: "owner" });
    await started;

    expect(result(responses, 1)).toEqual({ id: 1, op: "result", result: false });
    await waitUntil(() => result(responses, 2) !== undefined);
    expect(result(responses, 2)).toEqual({ id: 2, op: "result" });
    expect(opens).toBe(1);
    await runtime.close();
  });

  test("routes native field pending reads through the local coordinator", async () => {
    const responses: WorkerResponse[] = [];
    const mergeFieldHasPending = vi.fn(async () => false);
    const opened: unknown[] = [];
    const worker = withRemote({
      runner: {
        local: { configured: false },
        changes: { subscribe: () => () => undefined },
        merge: {
          field: (at: FieldRef) => {
            opened.push(at);
            return forged({ has: mergeFieldHasPending });
          },
        },
      },
      store: {
        close: async () => undefined,
        leader: { fence: { write: async () => String(++nextLeaderFence) } },
      },
    });
    const runtime = ownerCoordinatorRuntime(responses, async () => worker);

    await runtime.start();
    runtime.handle({
      args: [{ field: "body", rowId: "documents:1", table: "documents" }],
      id: 2,
      op: "call",
      path: "merge.field.has",
      runnerId: "owner",
    });

    await waitUntil(() => result(responses, 2) !== undefined);
    expect(mergeFieldHasPending).toHaveBeenCalledOnce();
    expect(opened).toEqual([{ field: "body", rowId: "documents:1", table: "documents" }]);
    expect(result(responses, 2)).toEqual({ id: 2, op: "result", result: false });
    await runtime.close();
  });

  test("cleans an opened runtime when durable fence allocation fails", async () => {
    const responses: WorkerResponse[] = [];
    const closed: string[] = [];
    const runtime = ownerCoordinatorRuntime(responses, async () =>
      withRemote({
        opfs: new FakeOpfs({ close: () => void closed.push("opfs") }),
        pthreads: new FakePthreads({ close: () => void closed.push("pthreads") }),
        runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
        store: {
          close: async () => void closed.push("store"),
          leader: {
            fence: {
              write: async () => {
                throw new Error("This storage binding does not support durable leader fencing.");
              },
            },
          },
          remote: { close: async () => void closed.push("remote") },
        },
      }),
    );

    await runtime.start();

    expect(result(responses, 1)?.error?.message).toContain("durable leader fencing");
    expect(closed).toEqual(["remote", "store", "pthreads", "opfs"]);
  });

  test("acknowledges close only after the storage runtime has closed", async () => {
    const responses: WorkerResponse[] = [];
    const closed: string[] = [];
    const closeReady = deferred<void>();
    let workerClosed = false;
    const runtime = ownerCoordinatorRuntime(
      responses,
      async () =>
        testRuntime("owner", closed, async () => undefined, undefined, closeReady.promise),
      () => {
        workerClosed = true;
      },
    );

    await runtime.start();
    runtime.handle({ runnerId: "owner", id: 2, op: "close" });
    await Promise.resolve();
    expect(result(responses, 2)).toBeUndefined();
    expect(workerClosed).toBe(false);

    closeReady.resolve();
    await waitUntil(() => result(responses, 2) !== undefined);
    expect(closed).toEqual(["owner"]);
    expect(workerClosed).toBe(true);
  });

  test("failed identity negotiation resets replication before another remote turn", async () => {
    const responses: WorkerResponse[] = [];
    let resets = 0;
    const runtime = withRemote(
      {
        runner: {
          local: { configured: false },
          remote: {
            identity: { read: async () => Promise.reject(new Error("offline")) },
            scope: { write: async () => undefined },
          },
          changes: { subscribe: () => () => undefined },
        },
        store: { close: async () => undefined, remote: { close: async () => undefined } },
      },
      {
        reset: async () => {
          resets += 1;
        },
      },
    );
    const leader = testLeader(runtime);
    const runner = testClient(responses);

    await leader.handle(runner, {
      args: [],
      id: 1,
      op: "call",
      path: "remote.identity.read",
      runnerId: "runner",
    });

    expect(resets).toBe(1);
    expect(result(responses, 1)?.error?.message).toBe("offline");
    await leader.close();
  });

  /**
   * Stopping a shared watch is what reclaims its retained result entry, and the runner reclaims one
   * only for a watch it still reads as remote-scoped. A retained result is a durable ownership edge
   * — while one exists no later pull page may remove a row it disclosed — so a watch whose last
   * remote subscriber is dropped before the stop strands its entry and pins those rows for the
   * store's life.
   */
  test("stops a shared watch while it still reads as remote-scoped", async () => {
    const responses: WorkerResponse[] = [];
    let scopeAtStop: boolean | undefined;
    let stopped: (() => void) | undefined;
    const runtime = withRemote({
      runner: {
        local: { configured: false },
        watch: (
          _name: string,
          _args: unknown,
          _callback: unknown,
          _onError: unknown,
          options: { remoteScope?: () => boolean },
        ) => {
          stopped = () => {
            scopeAtStop = options.remoteScope?.();
          };
          return () => stopped?.();
        },
        remote: { scope: { write: async () => undefined } },
        changes: { subscribe: () => () => undefined },
      },
      store: { close: async () => undefined },
    });
    const leader = testLeader(runtime);
    const runner = testClient(responses);
    leader.attach(runner);

    await leader.handle(runner, {
      args: { prefix: "run" },
      id: 1,
      name: "documents:read",
      op: "watch.open",
      runnerId: "runner",
      watchId: 1,
    });
    await leader.handle(runner, {
      id: 2,
      op: "watch.close",
      runnerId: "runner",
      watchId: 1,
    });

    expect(scopeAtStop).toBe(true);
    await leader.close();
  });

  test("acknowledges local readiness while remote startup remains pending", async () => {
    const responses: WorkerResponse[] = [];
    let acceptInit: (() => void) | undefined;
    const initAccepted = new Promise<void>((resolve) => {
      acceptInit = resolve;
    });
    const runtime = new Coordinator(
      initRequest("runner", { remote: remoteInit("https://pending.convex.cloud") }),
      bundle,
      {
        postMessage: (response) => {
          responses.push(response);
          if (response.op === "result" && response.id === 1) acceptInit?.();
        },
      },
      { request: async (_name, callback) => await callback() },
      { open: () => recordingChannel([]) },
      async () => pendingRemoteRuntime(),
    );

    const started = runtime.start();
    await initAccepted;

    expect(responses).toContainEqual({ id: 1, op: "result", result: false });
    await started;
    await runtime.close();
  });

  test("discovers every deployment through one physical browser-storage scope", () => {
    const oldIdentity = identity({ moduleGraphHash: "old", packageVersion: "1.0.0" });
    const newIdentity = identity({ moduleGraphHash: "new", packageVersion: "2.0.0" });

    expect(runtimeScope(oldIdentity)).toBe(runtimeScope(newIdentity));
    expect(controlChannelName(oldIdentity.storageId)).toBe(
      controlChannelName(newIdentity.storageId),
    );
  });

  test("a setup action mismatch is part of browser runtime ownership", () => {
    const current = identity({ setupGraphHash: "graph-a", setupReference: "local/setup:setup" });
    expect(() =>
      assertSameRuntimeIdentity(
        identity({ setupGraphHash: "graph-b", setupReference: "local/setup:setup" }),
        current,
      ),
    ).toThrow(/setup action/);
    expect(() =>
      assertSameRuntimeIdentity(
        identity({ setupGraphHash: "graph-a", setupReference: "local/setup:other" }),
        current,
      ),
    ).toThrow(/setup action/);
  });

  test("rejects a different deployment without disturbing the existing owner's runners", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const ownerResponses: WorkerResponse[] = [];
    const followerResponses: WorkerResponse[] = [];
    const owner = coordinator("first-old", ownerResponses, {
      channels,
      locks,
      openRuntime: async () => remoteRuntime(),
    });
    const follower = new Coordinator(
      initRequest("second-new", {
        identity: identity({ moduleGraphHash: "new" }),
        storageOwner: false,
      }),
      new BundleIdentity("new", "schema"),
      { postMessage: (response) => followerResponses.push(response) },
      locks,
      { open: (name) => channels.open(name) },
      async () => remoteRuntime(),
    );

    await owner.start();
    await follower.start();

    expect(result(followerResponses, 1)?.error).toMatchObject({
      message: expect.stringContaining("Close or reload all tabs"),
      name: "ConvexEmbeddedDeploymentMismatchError",
    });
    expect(ownerResponses).toEqual([{ id: 1, op: "result", result: false }]);
    await owner.close();
  });

  test("refuses a follower whose remote configuration differs from the owner's", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const ownerResponses: WorkerResponse[] = [];
    const followerResponses: WorkerResponse[] = [];
    const owner = coordinator("first-remote", ownerResponses, {
      channels,
      locks,
      openRuntime: async () => remoteRuntime(),
      remote: true,
    });
    const follower = coordinator("second-remote", followerResponses, {
      channels,
      locks,
      openRuntime: async () => remoteRuntime(),
      remote: "https://other.convex.cloud",
    });

    await owner.start();
    await follower.start();

    expect(result(followerResponses, 1)?.error?.message).toContain(
      "different remote configuration",
    );
    await owner.close();
  });

  test("sends the current remote snapshot after a follower is attached", () => {
    const messages: Frame[] = [];
    const runtime = remoteRuntime();
    const leader = testLeader(runtime, "leader-incarnation");
    runtime.remote.eventGeneration = 3;
    runtime.remote.eventSequence = 3;
    runtime.remote.emit("connected", { generation: 3 });

    leader.admit(
      {
        identity: identity(),
        op: "attach",
        remote: remoteInit(),
        storagePath: "documents.db",
        term: leader.term,
        workerId: "follower",
      },
      new Peer(recordingChannel(messages)),
    );

    expect(pluck(messages, "op")).toEqual(["attached", "response"]);
    expect(at(messages, 1, "response")).toEqual({
      frame: {
        fence: { generation: 3, incarnation: "leader-incarnation", leader: "1", sequence: 4 },
        replication: { status: "online", sync: "queued" },
      },
      op: "connection",
    });
  });

  test("forwards spans only to runners that listen and settlements only to remote runners", () => {
    const listenerResponses: WorkerResponse[] = [];
    const quietResponses: WorkerResponse[] = [];
    const localResponses: WorkerResponse[] = [];
    const runtime = remoteRuntime();
    const leader = testLeader(runtime, "leader-incarnation");
    const runner = (id: string, responses: WorkerResponse[], remoteConfigured = true) => ({
      activeMutations: 0,
      id,
      observed: false,
      post: (response: WorkerResponse) => responses.push(response),
      remoteConfigured,
      watches: new Map(),
    });
    const listener = runner("listener", listenerResponses);
    leader.attach(listener);
    leader.attach(runner("quiet", quietResponses));
    leader.attach(runner("local", localResponses, false));
    void leader.handle(listener, {
      id: 1,
      op: "observe",
      runnerId: "listener",
      spans: true,
    });
    expect(listenerResponses).toEqual([{ id: 1, op: "result" }]);
    expect(runtime.page?.observed()).toBe(true);

    const live = runtime.trace.open("storage.author", { table: "documents" });
    runtime.trace.close(live);
    runtime.page?.settled(true);
    runtime.page?.frame({ local: { persistence: "durable", status: "ready" } });

    expect(pluck(listenerResponses, "op")).toEqual([
      "result",
      "span",
      "span",
      "settled",
      "connection",
    ]);
    expect(pluck(quietResponses, "op")).toEqual(["settled", "connection"]);
    expect(pluck(localResponses, "op")).toEqual(["connection"]);
    expect(at(listenerResponses, 2, "span")).toMatchObject({
      attributes: { table: "documents" },
      end: expect.any(Number),
      name: "storage.author",
    });

    runtime.remote.emit("offline");
    expect(pluck(localResponses, "op")).toEqual(["connection"]);
    expect(quietResponses.at(-1)).toEqual({
      frame: {
        fence: { generation: 0, incarnation: "leader-incarnation", leader: "1", sequence: 1 },
        replication: { status: "offline" },
      },
      op: "connection",
    });
  });

  test("promotes one follower and replays an unresolved request after leader death", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const opened: string[] = [];
    const closed: string[] = [];
    let firstQueries = 0;
    const firstQuery = deferred<unknown>();
    const firstClose = deferred<void>();
    const firstResponses: WorkerResponse[] = [];
    const secondResponses: WorkerResponse[] = [];

    const first = coordinator("first", firstResponses, {
      channels,
      locks,
      openRuntime: async () => {
        opened.push("first");
        return testRuntime(
          "first",
          closed,
          () => {
            firstQueries += 1;
            return firstQuery.promise;
          },
          undefined,
          firstClose.promise,
        );
      },
    });
    const second = coordinator("second", secondResponses, {
      channels,
      locks,
      openRuntime: async () => {
        opened.push("second");
        return testRuntime("second", closed, async () => "second-result");
      },
    });

    await first.start();
    await second.start();
    expect(opened).toEqual(["first"]);

    second.handle({
      args: ["documents:read", {}, {}],
      id: 2,
      op: "call",
      path: "query",
      runnerId: "second",
    });
    await waitUntil(() => firstQueries === 1);
    expect(opened).toEqual(["first"]);

    const closeFirst = first.close();
    await Promise.resolve();
    expect(opened).toEqual(["first"]);
    firstClose.resolve();
    await closeFirst;
    second.handle({ runnerId: "second", id: 99, op: "owner" });
    await waitUntil(() => opened.length === 2);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(secondResponses).toContainEqual({
      id: 2,
      op: "result",
      result: "second-result",
    });
    expect(opened).toEqual(["first", "second"]);
    expect(closed).toEqual(["first"]);

    firstQuery.resolve("late-first-result");
    await Promise.resolve();
    expect(result(secondResponses, 2)?.result).toBe("second-result");
    expect(
      secondResponses.filter((response) => response.op === "result" && response.id === 2),
    ).toHaveLength(1);

    await second.close();
    expect(closed).toEqual(["first", "second"]);
  });

  test("releases a terminal leader lease and promotes a follower with its pending request", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const opened: string[] = [];
    const closed: string[] = [];
    let firstDisposedAtTerminal = false;
    const firstQuery = deferred<unknown>();
    let firstQueries = 0;
    const firstResponses: WorkerResponse[] = [];
    const secondResponses: WorkerResponse[] = [];
    const firstRuntime = testRuntime("first", closed, () => {
      firstQueries += 1;
      return firstQuery.promise;
    });
    const first = coordinator("first-terminal", firstResponses, {
      channels,
      closeSelf: () => {
        firstDisposedAtTerminal = true;
      },
      locks,
      openRuntime: async () => {
        opened.push("first");
        return firstRuntime;
      },
    });
    const second = coordinator("second-terminal", secondResponses, {
      channels,
      locks,
      openRuntime: async () => {
        opened.push("second");
        return testRuntime("second", closed, async () => "second-result");
      },
    });

    await first.start();
    await second.start();
    second.handle({
      args: ["documents:read", {}, {}],
      id: 2,
      op: "call",
      path: "query",
      runnerId: "second-terminal",
    });
    await waitUntil(() => firstQueries === 1);

    firstRuntime.recovery?.crashed();
    await waitUntil(() => firstResponses.some((response) => response.op === "terminal"));
    await waitUntil(() => firstDisposedAtTerminal);
    second.handle({ runnerId: "second-terminal", id: 99, op: "owner" });
    await waitUntil(() => opened.length === 2);
    await waitUntil(() => result(secondResponses, 2)?.result === "second-result");

    expect(closed).toEqual([]);
    firstQuery.resolve("late-first-result");
    await Promise.resolve();
    expect(
      secondResponses.filter((response) => response.op === "result" && response.id === 2),
    ).toHaveLength(1);

    await second.close();
    expect(closed).toEqual(["second"]);
  });

  test("a leader that dies without a word loses its lock, and the follower replays to its successor", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const opened: string[] = [];
    const firstEndpoints: BroadcastChannelLike[] = [];
    const firstQuery = deferred<unknown>();
    let firstQueries = 0;
    const firstResponses: WorkerResponse[] = [];
    const secondResponses: WorkerResponse[] = [];
    const first = coordinator("first-silent", firstResponses, {
      channels: {
        open: (name) => {
          const endpoint = channels.open(name);
          firstEndpoints.push(endpoint);
          return endpoint;
        },
      },
      locks,
      openRuntime: async () => {
        opened.push("first");
        return testRuntime("first", [], () => {
          firstQueries += 1;
          return firstQuery.promise;
        });
      },
    });
    const second = coordinator("second-silent", secondResponses, {
      channels,
      locks,
      openRuntime: async () => {
        opened.push("second");
        return testRuntime("second", [], async () => "second-result");
      },
    });

    await first.start();
    await second.start();
    second.handle({
      args: ["documents:read", {}, {}],
      id: 2,
      op: "call",
      path: "query",
      runnerId: "second-silent",
    });
    await waitUntil(() => firstQueries === 1);

    // The worker is gone: its channels go quiet and the browser drops its lock, with no message.
    for (const endpoint of firstEndpoints) endpoint.close();
    locks.abandon(workerName(runtimeScope(identity()), "first-silent"));
    second.handle({ runnerId: "second-silent", id: 99, op: "owner" });
    await waitUntil(() => result(secondResponses, 2)?.result === "second-result");

    expect(opened).toEqual(["first", "second"]);
    firstQuery.resolve("late-first-result");
    await Promise.resolve();
    expect(
      secondResponses.filter((response) => response.op === "result" && response.id === 2),
    ).toHaveLength(1);
    await second.close();
  });

  test("accepts sequence one from the new leader incarnation after an owner handoff", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const handoffOrder: string[] = [];
    channels.onSend = (message) => {
      if (message.op === "lead" && message.term.leaderId === "second-incarnation") {
        handoffOrder.push("barrier");
      }
    };
    const firstResponses: WorkerResponse[] = [];
    const secondResponses: WorkerResponse[] = [];
    const firstRuntime = remoteRuntime();
    const secondRuntime = remoteRuntime(handoffOrder);
    fields(at(secondRuntime.store, "leader", "fence")).write = async () => {
      handoffOrder.push("fence");
      return String((nextLeaderFence += 100));
    };
    const first = coordinator("first-incarnation", firstResponses, {
      channels,
      locks,
      openRuntime: async () => firstRuntime,
      remote: true,
    });
    const second = coordinator("second-incarnation", secondResponses, {
      channels,
      locks,
      openRuntime: async () => secondRuntime,
      remote: true,
    });

    await first.start();
    await second.start();
    firstRuntime.remote.eventGeneration = 1;
    firstRuntime.remote.eventSequence = 98;
    firstRuntime.remote.emit("connected", { generation: 1 });
    await waitUntil(() => fenced(secondResponses).some((frame) => frame.fence.sequence === 99));
    const oldFence = one(
      fenced(secondResponses).filter((frame) => frame.fence.sequence === 99),
    ).fence;

    await first.close();
    second.handle({ runnerId: "second", id: 99, op: "owner" });
    await waitUntil(() => secondRuntime.term !== undefined);
    await waitUntil(() => handoffOrder.includes("remote"));
    expect(handoffOrder.indexOf("fence")).toBeLessThan(handoffOrder.indexOf("barrier"));
    expect(handoffOrder.indexOf("barrier")).toBeLessThan(handoffOrder.indexOf("remote"));
    secondRuntime.remote.eventGeneration = 1;
    secondRuntime.remote.eventSequence = 0;
    secondRuntime.remote.emit("offline", { generation: 1 });
    const offlineAtOne = (frame: Fenced) =>
      frame.fence.sequence === 1 && frame.replication?.status === "offline";
    await waitUntil(() => fenced(secondResponses).some(offlineAtOne));
    const nextFence = one(fenced(secondResponses).filter(offlineAtOne)).fence;

    expect(oldFence.incarnation).toBe("first-incarnation");
    expect(nextFence.incarnation).toBe("second-incarnation");
    expect(Number(nextFence.leader)).toBeGreaterThan(Number(oldFence.leader));

    // A delayed peer frame from the retired leader cannot reattach this worker or settle a
    // request after the replacement owner has allocated its higher durable term.
    const stale = channels.open(workerName(runtimeScope(identity()), "second-incarnation"));
    const term = { fence: oldFence.leader, leaderId: "first-incarnation" };
    stale.postMessage({
      coordinationId: BrowserCoordinationContractId,
      localConfigured: false,
      op: "attached",
      term,
    });
    stale.postMessage({
      coordinationId: BrowserCoordinationContractId,
      op: "response",
      response: { id: 777, op: "result", result: "late-first-result" },
      term,
    });
    await Promise.resolve();
    expect(result(secondResponses, 777)).toBeUndefined();
    stale.close();
    await second.close();
  });

  test("routes a call again after leader death, since a route runs nothing", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const opened: string[] = [];
    const closed: string[] = [];
    const action = deferred<RunnerRoute>();
    let firstActions = 0;
    let secondActions = 0;
    const firstResponses: WorkerResponse[] = [];
    const secondResponses: WorkerResponse[] = [];
    const first = coordinator("first-action", firstResponses, {
      channels,
      locks,
      openRuntime: async () => {
        opened.push("first");
        return testRuntime(
          "first",
          closed,
          async () => null,
          () => {
            firstActions += 1;
            return action.promise;
          },
        );
      },
    });
    const second = coordinator("second-action", secondResponses, {
      channels,
      locks,
      openRuntime: async () => {
        opened.push("second");
        return testRuntime(
          "second",
          closed,
          async () => null,
          async () => {
            secondActions += 1;
            return { execution: "blocked" };
          },
        );
      },
    });

    await first.start();
    await second.start();
    second.handle({
      args: ["email:send", {}, "action"],
      id: 2,
      op: "call",
      path: "route",
      runnerId: "second-action",
    });
    await waitUntil(() => firstActions === 1);

    await first.close();
    second.handle({ runnerId: "second-action", id: 99, op: "owner" });
    await waitUntil(() => opened.length === 2);
    await waitUntil(() => result(secondResponses, 2) !== undefined);
    expect(result(secondResponses, 2)).toEqual({
      id: 2,
      op: "result",
      result: { execution: "blocked" },
    });
    expect(secondActions).toBe(1);

    action.resolve({ execution: "blocked" });
    await Promise.resolve();
    expect(
      secondResponses.filter((response) => response.op === "result" && response.id === 2),
    ).toHaveLength(1);
    await second.close();
  });

  test("routes change journal pages through the browser leader", async () => {
    const responses: WorkerResponse[] = [];
    const mergeChangeList = vi.fn(async () => ({
      page: [{ type: "reset", version: "9" }],
      isDone: true,
      continueCursor: "",
    }));
    const runtime = withRemote({
      runner: {
        local: { configured: false },
        changes: { subscribe: () => () => undefined },
        merge: { change: { list: mergeChangeList } },
      },
      store: { close: async () => undefined },
    });
    const leader = testLeader(runtime);
    const runner = { ...testClient(responses), remoteConfigured: false };

    await leader.handle(runner, {
      args: [
        { field: "body", rowId: "documents:1", table: "documents" },
        { cursor: "sealed-change", limit: 2 },
      ],
      id: 1,
      op: "call",
      path: "merge.change.list",
      runnerId: "runner",
    });

    expect(mergeChangeList).toHaveBeenCalledWith(
      { field: "body", rowId: "documents:1", table: "documents" },
      { cursor: "sealed-change", limit: 2 },
    );
    expect(result(responses, 1)?.result).toEqual({
      page: [{ type: "reset", version: "9" }],
      isDone: true,
      continueCursor: "",
    });
    await leader.close();
  });

  test("browser field author executes one copied plan without a retained reservation", async () => {
    const responses: WorkerResponse[] = [];
    const opened: unknown[] = [];
    const execute = vi.fn(async (kind: string, plan: string) => {
      expect(kind).toBe("doc");
      expect(plan).toBe('{"commands":[],"result":{"type":"null"}}');
      return {
        groupId: { bytes: Uint8Array.of(3), key: "cg_group" },
        result: { created: { bytes: Uint8Array.of(4), key: "ci_container" } },
        update: Uint8Array.of(5),
      };
    });
    const runtime = withRemote({
      runner: {
        local: { configured: false },
        changes: { subscribe: () => () => undefined },
        merge: {
          field: (at: FieldRef) => {
            opened.push(at);
            return forged({ author: execute });
          },
        },
      },
      store: { close: async () => undefined },
    });
    const leader = testLeader(runtime);
    const runner = testClient(responses);
    leader.attach(runner);
    const plan = '{"commands":[],"result":{"type":"null"}}';
    await leader.handle(runner, {
      args: [{ field: "body", rowId: "documents:1", table: "documents" }, "doc", plan],
      id: 1,
      op: "call",
      path: "merge.field.author",
      runnerId: "runner",
    });
    expect(execute).toHaveBeenCalledOnce();
    expect(opened).toEqual([{ table: "documents", rowId: "documents:1", field: "body" }]);
    expect(result(responses, 1)?.result).toEqual({
      groupId: { bytes: Uint8Array.of(3), key: "cg_group" },
      result: { created: { bytes: Uint8Array.of(4), key: "ci_container" } },
      update: Uint8Array.of(5),
    });
    await leader.close();
  });
});

function remoteInit(url = "https://fixture.convex.cloud") {
  return {
    authFetchToken: false,
    moduleGraphHash: "modules",
    contractId: CURRENT_WIRE_CONTRACT_ID,
    schemaHash: "schema",
    url,
  };
}

function coordinator(
  workerId: string,
  responses: WorkerResponse[],
  options: {
    channels: Channels;
    closeSelf?: () => void;
    locks: LockQueue;
    openRuntime: () => Promise<Worker>;
    remote?: boolean | string;
  },
) {
  return new Coordinator(
    initRequest(workerId, {
      remote: options.remote
        ? remoteInit(typeof options.remote === "string" ? options.remote : undefined)
        : undefined,
      storageOwner: workerId.startsWith("first"),
    }),
    bundle,
    { close: options.closeSelf, postMessage: (response) => responses.push(response) },
    options.locks,
    { open: (name) => options.channels.open(name) },
    options.openRuntime,
  );
}

function testRuntime(
  name: string,
  closed: string[],
  query: () => Promise<unknown>,
  route: () => Promise<RunnerRoute> = async () => ({ execution: "blocked" }),
  closeReady: Promise<void> = Promise.resolve(),
): Worker {
  return withRemote({
    runner: {
      local: { configured: false },
      query,
      route,
      changes: { subscribe: () => () => undefined },
    },
    store: {
      close: async () => {
        await closeReady;
        closed.push(name);
      },
      leader: { fence: { write: async () => String(++nextLeaderFence) } },
    },
  });
}

function result(
  responses: WorkerResponse[],
  id: number,
): Extract<WorkerResponse, { op: "result" }> | undefined {
  return responses.find(
    (response): response is Extract<WorkerResponse, { op: "result" }> =>
      response.op === "result" && response.id === id,
  );
}

async function waitUntil(predicate: () => boolean): Promise<void> {
  const deadline = getTimerTime() + 2_000;
  while (!predicate()) {
    if (getTimerTime() >= deadline) throw new Error("Timed out waiting for coordinator state.");
    await new Promise((resolve) => setTimeout(resolve, 1));
  }
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((next) => {
    resolve = next;
  });
  return { promise, resolve };
}

class ChannelBus {
  onSend?: (message: Frame) => void;
  private readonly channels = new Map<string, Set<ChannelEndpoint>>();

  open(name: string): BroadcastChannelLike {
    const endpoint = new ChannelEndpoint(name, this);
    const channels = this.channels.get(name) ?? new Set();
    channels.add(endpoint);
    this.channels.set(name, channels);
    return endpoint;
  }

  close(endpoint: ChannelEndpoint): void {
    this.channels.get(endpoint.name)?.delete(endpoint);
  }

  send(sender: ChannelEndpoint, message: Frame): void {
    this.onSend?.(message);
    for (const endpoint of this.channels.get(sender.name) ?? []) {
      if (endpoint !== sender) endpoint.receive(message);
    }
  }
}

class ChannelEndpoint implements BroadcastChannelLike {
  private readonly listeners = new Set<(event: { data: Frame }) => void>();

  constructor(
    readonly name: string,
    private readonly bus: ChannelBus,
  ) {}

  addEventListener(_type: "message", callback: (event: { data: Frame }) => void): void {
    this.listeners.add(callback);
  }

  close(): void {
    this.bus.close(this);
    this.listeners.clear();
  }

  postMessage(message: Frame): void {
    this.bus.send(this, message);
  }

  receive(message: Frame): void {
    for (const listener of this.listeners) listener({ data: message });
  }

  removeEventListener(_type: "message", callback: (event: { data: Frame }) => void): void {
    this.listeners.delete(callback);
  }
}

class LockQueue implements LockManagerLike {
  private readonly queues = new Map<
    string,
    Array<{
      callback: () => unknown;
      reject: (error: unknown) => void;
      resolve: (value: unknown) => void;
    }>
  >();

  request<T>(name: string, callback: () => T | Promise<T>): Promise<T> {
    return new Promise<T>((resolve, reject) => {
      const queue = this.queues.get(name) ?? [];
      queue.push({ callback, reject, resolve: (value) => resolve(forged(value)) });
      this.queues.set(name, queue);
      if (queue.length === 1) void this.run(name, one(queue));
    });
  }

  /** The holder of `name` died: the browser releases the lock to the next in line. */
  abandon(name: string): void {
    const queue = this.queues.get(name);
    if (queue === undefined) return;
    queue.shift();
    if (!queue.length) this.queues.delete(name);
    else void this.run(name, one(queue));
  }

  private async run(
    name: string,
    entry: {
      callback: () => unknown;
      reject: (error: unknown) => void;
      resolve: (value: unknown) => void;
    },
  ): Promise<void> {
    try {
      entry.resolve(await entry.callback());
    } catch (error) {
      entry.reject(error);
    } finally {
      const queue = this.queues.get(name);
      if (queue?.[0] === entry) {
        queue.shift();
        if (!queue.length) this.queues.delete(name);
        else void this.run(name, one(queue));
      }
    }
  }
}

function pendingRemoteRuntime(): Worker {
  return withRemote({
    runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
    store: {
      close: async () => undefined,
      leader: { fence: { write: async () => String(++nextLeaderFence) } },
      remote: { close: async () => undefined },
    },
  });
}

function remoteRuntime(order?: string[]): Worker {
  const state = withRemote({
    runner: {
      local: { configured: false },
      route: async () => ({ execution: "local", placement: "local" }),
      query: async () => undefined,
      remote: { scope: { write: async () => undefined } },
      changes: { subscribe: () => () => undefined },
    },
    store: {
      close: async () => undefined,
      leader: { fence: { write: async () => String(++nextLeaderFence) } },
      binding: {
        remoteIngress: new RecordingIngress(),
        remoteRun: async () => new Promise<void>(() => undefined),
      },
      remote: {
        close: async () => undefined,
        identity: async () => ({
          identity: null,
          identityKey: "unauthenticated",
          contractId: "test",
        }),
        pull: async () => new Promise(() => undefined),
        start: async () => {
          order?.push("remote");
        },
      },
    },
  });
  return state;
}

type Fenced = WorkerFrame & { fence: NonNullable<WorkerFrame["fence"]> };

function fenced(responses: WorkerResponse[]): Fenced[] {
  return responses.flatMap((response) => {
    if (response.op !== "connection") return [];
    const { fence } = response.frame;
    return fence === undefined ? [] : [{ ...response.frame, fence }];
  });
}

function identity(overrides: Partial<RuntimeIdentity> = {}): RuntimeIdentity {
  return {
    moduleGraphHash: "modules",
    packageVersion: "0.0.0",
    contractId: CURRENT_WIRE_CONTRACT_ID,
    schemaHash: "schema",
    storageId: "documents",
    storageBindingId: CURRENT_STORAGE_BINDING_CONTRACT_ID,
    ...overrides,
  };
}

function recordingChannel(messages: Frame[]): BroadcastChannelLike {
  return {
    addEventListener: () => undefined,
    close: () => undefined,
    postMessage: (message) => messages.push(message),
    removeEventListener: () => undefined,
  };
}

let nextLeaderFence = 0;
