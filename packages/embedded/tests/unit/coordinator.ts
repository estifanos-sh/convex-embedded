import type { FieldRef } from "../../src/storage/types";
import { withRemote } from "../testkit/runtime";
import { describe, expect, test, vi } from "vitest";

import {
  assertSameRuntimeIdentity,
  runtimeScope,
  setEmbeddedIdentity,
} from "../../src/browser/identity";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { getTimerTime } from "../../src/lib/time";
import type { ConnectionFrame } from "../../src/runtime/connection";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import {
  WorkerCommand,
  WorkerEvent,
  type RuntimeIdentity,
  type WorkerResponse,
} from "../../src/browser/protocol";
import { createCoordinatorRuntime } from "../../src/browser/coordinator/runtime";
import type { CoordinatorEnv } from "../../src/browser/coordinator/env";
import { attachFollower, LeaderRuntime } from "../../src/browser/coordinator/leader";
import { createRemoteTransport, type WorkerState } from "../../src/browser/runtime";
import { createRecordingIngress } from "../testkit/ingress";
import { leader as fakeLeader } from "../testkit/fake";
import { at, fields, first as one, forged, pluck } from "../testkit/value";
import {
  controlChannelName,
  ControlOp,
  BrowserCoordinationContractId,
  controlMessage,
  foreignOp,
  peerMessage,
  workerRequest,
  PeerOp,
  RejectCode,
  type BroadcastChannelLike,
  type LockManagerLike,
  type PeerMessage,
  workerChannelName,
} from "../../src/browser/coordinator/protocol";

function testLeader(runtime: WorkerState): LeaderRuntime {
  return new LeaderRuntime({
    epoch: "leader",
    fence: "1",
    identity: identity(),
    runtime,
    scope: runtimeScope(identity()),
    storagePath: "documents.db",
  });
}

function testClient(responses: WorkerResponse[]) {
  return {
    activeMutations: 0,
    id: "runner",
    observed: false,
    post: (response: WorkerResponse) => responses.push(response),
    remoteConfigured: true,
    watches: new Map(),
    workerId: "worker",
  };
}

function ownerCoordinatorRuntime(
  responses: WorkerResponse[],
  openRuntime: CoordinatorEnv["openRuntime"],
  closeSelf: () => void = () => undefined,
) {
  return createCoordinatorRuntime(
    {
      runnerId: "owner",
      id: 1,
      identity: identity(),
      op: WorkerCommand.Init,
      storagePath: "documents.db",
      storageOwner: true,
    },
    {
      assertCapabilities: () => undefined,
      channels: { open: () => recordingChannel([]) },
      closeSelf,
      locks: { request: async (_name, callback) => await callback() },
      openRuntime,
      postLocal: (response) => responses.push(response),
      randomId: (prefix) => `${prefix}-owner`,
    },
  );
}

describe("browser deployment coordination", () => {
  test("accepts only runner-addressed coordination frames", () => {
    const control = {
      coordinationId: BrowserCoordinationContractId,
      clientId: "old-runner",
      identity: identity(),
      op: ControlOp.SeekLeader,
      scope: "scope",
      storagePath: "documents.db",
      workerId: "worker",
    };
    const peer = {
      coordinationId: BrowserCoordinationContractId,
      clientId: "old-runner",
      identity: identity(),
      leaderEpoch: "leader",
      leaderFence: "1",
      op: PeerOp.Attach,
      scope: "scope",
      storagePath: "documents.db",
      workerId: "worker",
    };

    expect(controlMessage(control)).toBeUndefined();
    expect(peerMessage(peer)).toBeUndefined();
    expect(
      workerRequest({ clientId: "old-runner", id: 1, op: WorkerCommand.Close }),
    ).toBeUndefined();
    expect(workerRequest({ runnerId: "runner", id: 1, op: WorkerCommand.Close })).toBeDefined();
    expect(
      peerMessage({
        coordinationId: BrowserCoordinationContractId,
        runnerId: "runner",
        identity: identity(),
        leaderEpoch: "leader",
        leaderFence: "1",
        op: PeerOp.Attach,
        remote: {
          authFetchToken: false,
          clientId: "legacy-client",
          contractId: "contract",
          moduleGraphHash: "modules",
          schemaHash: "schema",
          url: "https://example.convex.cloud",
        },
        scope: "scope",
        storagePath: "documents.db",
        workerId: "worker",
      }),
    ).toBeUndefined();
  });

  test("fails closed for any private coordination operation without this contract", () => {
    for (const op of [...Object.values(ControlOp), ...Object.values(PeerOp)]) {
      expect(foreignOp({ op })).toBe(op);
      expect(foreignOp({ coordinationId: "sha256:old", op })).toBe(op);
      expect(foreignOp({ coordinationId: 1, op })).toBe(op);
    }
    expect(foreignOp({ op: 999 })).toBe(999);
    expect(foreignOp({ type: "unrelated" })).toBeUndefined();
    expect(
      foreignOp({
        coordinationId: BrowserCoordinationContractId,
        op: PeerOp.Attach,
      }),
    ).toBeUndefined();
  });

  test("opens storage only after the page grants ownership", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const responses: WorkerResponse[] = [];
    let opens = 0;
    const runtime = createCoordinatorRuntime(
      {
        runnerId: "follower",
        id: 1,
        identity: identity(),
        op: WorkerCommand.Init,
        storagePath: "documents.db",
        storageOwner: false,
      },
      {
        assertCapabilities: () => undefined,
        channels: { open: () => recordingChannel([]) },
        closeSelf: () => undefined,
        locks: {
          request: async (_name, callback) => await callback(),
        },
        openRuntime: async () => {
          opens += 1;
          return pendingRemoteRuntime();
        },
        postLocal: (response) => responses.push(response),
        randomId: (prefix) => `${prefix}-follower`,
      },
    );

    const started = runtime.start();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(opens).toBe(0);
    runtime.handle({ runnerId: "follower", id: 2, op: WorkerCommand.StorageOwnerWrite });
    await started;

    expect(result(responses, 1)).toEqual({ id: 1, op: WorkerEvent.Result, result: false });
    await waitUntil(() => result(responses, 2) !== undefined);
    expect(result(responses, 2)).toEqual({ id: 2, op: WorkerEvent.Result });
    expect(opens).toBe(1);
    await runtime.close();
  });

  test("routes native field pending reads through the local coordinator", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const responses: WorkerResponse[] = [];
    const mergeFieldHasPending = vi.fn(async () => false);
    const opened: unknown[] = [];
    const worker = withRemote({
      opfs: { closeAll: () => undefined },
      runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
      stops: new Map(),
      store: {
        close: async () => undefined,
        leader: { fence: { write: async () => String(++nextLeaderFence) } },
        merge: {
          field: (at: FieldRef) => {
            opened.push(at);
            return forged({ has: mergeFieldHasPending });
          },
        },
      },
    });
    const runtime = ownerCoordinatorRuntime(responses, async () => worker);

    await runtime.start();
    runtime.handle({
      runnerId: "owner",
      field: "body",
      id: 2,
      op: WorkerCommand.MergeFieldHasPending,
      rowId: "documents:1",
      table: "documents",
    });

    await waitUntil(() => result(responses, 2) !== undefined);
    expect(mergeFieldHasPending).toHaveBeenCalledOnce();
    expect(opened).toEqual([{ field: "body", rowId: "documents:1", table: "documents" }]);
    expect(result(responses, 2)).toEqual({ id: 2, op: WorkerEvent.Result, result: false });
    await runtime.close();
  });

  test("cleans an opened runtime when durable fence allocation fails", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const responses: WorkerResponse[] = [];
    const closed: string[] = [];
    const runtime = ownerCoordinatorRuntime(responses, async () =>
      withRemote({
        opfs: { closeAll: () => closed.push("opfs") },
        pthreads: { terminateAll: () => closed.push("pthreads") },
        runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
        stops: new Map(),
        store: {
          close: async () => closed.push("store"),
          leader: {
            fence: {
              write: async () => {
                throw new Error("This storage binding does not support durable leader fencing.");
              },
            },
          },
          remote: { close: async () => closed.push("remote") },
        },
      }),
    );

    await runtime.start();

    expect(result(responses, 1)?.error?.message).toContain("durable leader fencing");
    expect(closed).toEqual(["remote", "store", "pthreads", "opfs"]);
  });

  test("unowned runtime teardown cancels wakes armed by remote close", async () => {
    vi.useFakeTimers();
    try {
      setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
      const responses: WorkerResponse[] = [];
      const ingress = createRecordingIngress();
      const closed: string[] = [];
      const transport = createRemoteTransport(
        30_000,
        () => undefined,
        ingress,
        () => undefined,
        async () => ({ storageId: "" }),
      );
      const runtime = ownerCoordinatorRuntime(responses, async () => {
        transport.armWake({ delayMs: 10 });
        return withRemote(
          {
            opfs: { closeAll: () => undefined },
            runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
            stops: new Map(),
            store: {
              close: async () => closed.push("store"),
              remote: {
                close: async () => {
                  transport.armWake({ delayMs: 10 });
                  closed.push("remote");
                },
              },
            },
          },
          { transport: transport },
        );
      });

      await runtime.start();
      vi.advanceTimersByTime(10);

      expect(ingress.signals).toEqual([]);
      expect(closed).toEqual(["remote", "store"]);
    } finally {
      vi.useRealTimers();
    }
  });

  test("leader teardown cancels wakes armed by remote close", async () => {
    vi.useFakeTimers();
    try {
      const ingress = createRecordingIngress();
      const transport = createRemoteTransport(
        30_000,
        () => undefined,
        ingress,
        () => undefined,
        async () => ({ storageId: "" }),
      );
      const runtime = withRemote(
        {
          opfs: { closeAll: () => undefined },
          runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
          stops: new Map(),
          store: {
            close: async () => undefined,
            remote: {
              close: async () => transport.armWake({ delayMs: 10 }),
            },
          },
        },
        { transport: transport },
      );
      transport.armWake({ delayMs: 10 });

      const leader = testLeader(runtime);
      await leader.close();
      await leader.close();
      vi.advanceTimersByTime(10);

      expect(ingress.signals).toEqual([]);
    } finally {
      vi.useRealTimers();
    }
  });

  test("acknowledges close only after the storage runtime has closed", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const responses: WorkerResponse[] = [];
    const closed: string[] = [];
    const closeReady = deferred<void>();
    let workerClosed = false;
    const runtime = ownerCoordinatorRuntime(
      responses,
      async () =>
        testRuntime(
          "owner",
          closed,
          async () => undefined,
          async () => undefined,
          closeReady.promise,
        ),
      () => {
        workerClosed = true;
      },
    );

    await runtime.start();
    runtime.handle({ runnerId: "owner", id: 2, op: WorkerCommand.Close });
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
        opfs: { closeAll: () => undefined },
        runner: {
          local: { configured: false },
          remote: {
            identity: { read: async () => Promise.reject(new Error("offline")) },
            scope: { write: async () => undefined },
          },
          changes: { subscribe: () => () => undefined },
        },
        stops: new Map(),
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
      runnerId: "runner",
      id: 1,
      op: WorkerCommand.RemoteIdentityRead,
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
      opfs: { closeAll: () => undefined },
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
      stops: new Map(),
      store: { close: async () => undefined },
    });
    const leader = testLeader(runtime);
    const runner = testClient(responses);
    leader.addLocalRunner(runner);

    await leader.handle(runner, {
      args: { prefix: "run" },
      id: 1,
      name: "documents:read",
      op: WorkerCommand.WatchStart,
      runnerId: "runner",
      watchId: 1,
    });
    await leader.handle(runner, {
      id: 2,
      op: WorkerCommand.WatchStop,
      runnerId: "runner",
      watchId: 1,
    });

    expect(scopeAtStop).toBe(true);
    await leader.close();
  });

  test("acknowledges local readiness while remote startup remains pending", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const responses: WorkerResponse[] = [];
    let acceptInit: (() => void) | undefined;
    const initAccepted = new Promise<void>((resolve) => {
      acceptInit = resolve;
    });
    const runtime = createCoordinatorRuntime(
      {
        runnerId: "runner",
        id: 1,
        identity: identity(),
        op: WorkerCommand.Init,
        remote: {
          authFetchToken: false,
          moduleGraphHash: "modules",
          contractId: CURRENT_WIRE_CONTRACT_ID,
          schemaHash: "schema",
          url: "https://pending.convex.cloud",
        },
        storagePath: "documents.db",
      },
      {
        assertCapabilities: () => undefined,
        channels: { open: () => recordingChannel([]) },
        closeSelf: () => undefined,
        locks: {
          request: async (_name, callback) => await callback(),
        },
        openRuntime: async () => pendingRemoteRuntime(),
        postLocal: (response) => {
          responses.push(response);
          if (response.op === WorkerEvent.Result && response.id === 1) acceptInit?.();
        },
        randomId: (prefix) => `${prefix}-fixed`,
      },
    );

    const started = runtime.start();
    await initAccepted;

    expect(responses).toContainEqual({ id: 1, op: WorkerEvent.Result, result: false });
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

  test("rejects an asymmetric setup admission identity", () => {
    const withSetup = identity({
      setupGraphHash: "graph-a",
      setupReference: "local/setup:setup",
    });

    expect(() => assertSameRuntimeIdentity(withSetup, identity())).toThrow(/setup action/);
    expect(() => assertSameRuntimeIdentity(identity(), withSetup)).toThrow(/setup action/);
  });

  test("rejects a different deployment without disturbing the existing owner's runners", () => {
    const oldIdentity = identity({ moduleGraphHash: "old" });
    const newIdentity = identity({ moduleGraphHash: "new" });
    const ownerMessages: WorkerResponse[] = [];
    const followerMessages: unknown[] = [];
    const leader = fakeLeader({
      runners: new Map([
        [
          "owner",
          {
            activeMutations: 0,
            id: "owner",
            observed: false,
            post: (message: WorkerResponse) => ownerMessages.push(message),
            remoteConfigured: false,
            watches: new Map(),
            workerId: "worker-old",
          },
        ],
      ]),
      followers: new Map(),
      identity: oldIdentity,
      leaderEpoch: "leader-old",
      leaderFence: "0",
      scope: runtimeScope(oldIdentity),
      storagePath: "convex-embedded-documents.db",
    });
    const channel = recordingChannel(followerMessages);
    let openedChannel: string | undefined;

    attachFollower(
      leader,
      {
        runnerId: "runner-new",
        identity: newIdentity,
        leaderEpoch: "leader-old",
        leaderFence: "0",
        op: PeerOp.Attach,
        coordinationId: BrowserCoordinationContractId,
        scope: runtimeScope(newIdentity),
        storagePath: leader.storagePath,
        workerId: "worker-new",
      },
      (name) => {
        openedChannel = name;
        return channel;
      },
      () => undefined,
    );

    expect(followerMessages).toEqual([
      expect.objectContaining({
        code: RejectCode.DeploymentMismatch,
        error: expect.objectContaining({
          message: expect.stringContaining("Close or reload all tabs"),
          name: "ConvexEmbeddedDeploymentMismatchError",
        }),
        op: PeerOp.Rejected,
      }),
    ]);
    expect(openedChannel).toBe(workerChannelName(runtimeScope(newIdentity), "worker-new"));
    expect(ownerMessages).toEqual([]);
  });

  test("sends the current remote snapshot after a follower is attached", () => {
    const messages: unknown[] = [];
    const runtime = remoteRuntime();
    const leader = new LeaderRuntime({
      epoch: "leader-incarnation",
      fence: "1",
      identity: identity(),
      runtime,
      scope: "scope",
      storagePath: "documents.db",
    });
    runtime.remote.eventGeneration = 3;
    runtime.remote.eventSequence = 3;
    runtime.remote.emit("connected", { generation: 3 });

    leader.attachFollower(
      {
        runnerId: "runner",
        identity: identity(),
        leaderEpoch: "leader-incarnation",
        leaderFence: "1",
        op: PeerOp.Attach,
        coordinationId: BrowserCoordinationContractId,
        remote: {
          authFetchToken: false,
          moduleGraphHash: "modules",
          contractId: CURRENT_WIRE_CONTRACT_ID,
          schemaHash: "schema",
          url: "https://fixture.convex.cloud",
        },
        scope: "scope",
        storagePath: "documents.db",
        workerId: "follower",
      },
      () => recordingChannel(messages),
      () => undefined,
      "owner",
    );

    expect(pluck(messages, "op")).toEqual([PeerOp.Attached, PeerOp.Response]);
    expect(at(messages, 1, "response")).toEqual({
      frame: {
        fence: { generation: 3, incarnation: "leader-incarnation", leader: "1", sequence: 4 },
        replication: { status: "online", sync: "queued" },
      },
      op: WorkerEvent.Connection,
    });
  });

  test("forwards spans only to runners that listen and settlements only to remote runners", () => {
    const listenerResponses: WorkerResponse[] = [];
    const quietResponses: WorkerResponse[] = [];
    const localResponses: WorkerResponse[] = [];
    const runtime = remoteRuntime();
    const leader = new LeaderRuntime({
      epoch: "leader-incarnation",
      fence: "1",
      identity: identity(),
      runtime,
      scope: "scope",
      storagePath: "documents.db",
    });
    const runner = (id: string, responses: WorkerResponse[], remoteConfigured = true) => ({
      activeMutations: 0,
      id,
      observed: false,
      post: (response: WorkerResponse) => responses.push(response),
      remoteConfigured,
      watches: new Map(),
      workerId: id,
    });
    const listener = runner("listener", listenerResponses);
    leader.addLocalRunner(listener);
    leader.addLocalRunner(runner("quiet", quietResponses));
    leader.addLocalRunner(runner("local", localResponses, false));
    void leader.handle(listener, {
      id: 1,
      observe: true,
      op: WorkerCommand.TraceObserve,
      runnerId: "listener",
    });
    expect(listenerResponses).toEqual([{ id: 1, op: WorkerEvent.Result }]);
    expect(runtime.page?.observed()).toBe(true);

    const live = runtime.trace.open("storage.author", { table: "documents" });
    runtime.trace.close(live);
    runtime.page?.settled(true);
    runtime.page?.frame({ local: { persistence: "durable", status: "ready" } });

    expect(pluck(listenerResponses, "op")).toEqual([
      WorkerEvent.Result,
      WorkerEvent.Span,
      WorkerEvent.Span,
      WorkerEvent.Settled,
      WorkerEvent.Connection,
    ]);
    expect(pluck(quietResponses, "op")).toEqual([WorkerEvent.Settled, WorkerEvent.Connection]);
    expect(pluck(localResponses, "op")).toEqual([WorkerEvent.Connection]);
    expect(at(listenerResponses, 2, "span")).toMatchObject({
      attributes: { table: "documents" },
      end: expect.any(Number),
      name: "storage.author",
    });

    runtime.remote.emit("offline");
    expect(pluck(localResponses, "op")).toEqual([WorkerEvent.Connection]);
    expect(quietResponses.at(-1)).toEqual({
      frame: {
        fence: { generation: 0, incarnation: "leader-incarnation", leader: "1", sequence: 1 },
        replication: { status: "offline" },
      },
      op: WorkerEvent.Connection,
    });
  });

  test("promotes one follower and replays an unresolved request after leader death", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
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
      args: {},
      runnerId: "second",
      id: 2,
      name: "documents:read",
      op: WorkerCommand.Query,
    });
    await waitUntil(() => firstQueries === 1);
    expect(opened).toEqual(["first"]);

    const closeFirst = first.close();
    await Promise.resolve();
    expect(opened).toEqual(["first"]);
    firstClose.resolve();
    await closeFirst;
    second.handle({ runnerId: "second", id: 99, op: WorkerCommand.StorageOwnerWrite });
    await waitUntil(() => opened.length === 2);
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(secondResponses).toContainEqual({
      id: 2,
      op: WorkerEvent.Result,
      result: "second-result",
    });
    expect(opened).toEqual(["first", "second"]);
    expect(closed).toEqual(["first"]);

    firstQuery.resolve("late-first-result");
    await Promise.resolve();
    expect(result(secondResponses, 2)?.result).toBe("second-result");
    expect(
      secondResponses.filter((response) => response.op === WorkerEvent.Result && response.id === 2),
    ).toHaveLength(1);

    await second.close();
    expect(closed).toEqual(["first", "second"]);
  });

  test("releases a terminal leader lease and promotes a follower with its pending request", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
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
      args: {},
      runnerId: "second-terminal",
      id: 2,
      name: "documents:read",
      op: WorkerCommand.Query,
    });
    await waitUntil(() => firstQueries === 1);

    firstRuntime.recovery?.reportThreadError();
    await waitUntil(() => firstResponses.some((response) => response.op === WorkerEvent.Terminal));
    await waitUntil(() => firstDisposedAtTerminal);
    second.handle({ runnerId: "second-terminal", id: 99, op: WorkerCommand.StorageOwnerWrite });
    await waitUntil(() => opened.length === 2);
    await waitUntil(() => result(secondResponses, 2)?.result === "second-result");

    expect(closed).toEqual([]);
    firstQuery.resolve("late-first-result");
    await Promise.resolve();
    expect(
      secondResponses.filter((response) => response.op === WorkerEvent.Result && response.id === 2),
    ).toHaveLength(1);

    await second.close();
    expect(closed).toEqual(["second"]);
  });

  test("accepts sequence one from the new leader incarnation after an owner handoff", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const handoffOrder: string[] = [];
    channels.onSend = (message) => {
      if (
        at(message, "op") === ControlOp.BroadcastLeader &&
        at(message, "leaderId") === "worker-second-incarnation"
      ) {
        handoffOrder.push("barrier");
      }
    };
    const firstResponses: WorkerResponse[] = [];
    const secondResponses: WorkerResponse[] = [];
    const firstRuntime = remoteRuntime();
    const secondRuntime = remoteRuntime(handoffOrder);
    fields(at(secondRuntime.store, "leader", "fence")).write = async () => {
      handoffOrder.push("fence");
      return "10";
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
    second.handle({ runnerId: "second", id: 99, op: WorkerCommand.StorageOwnerWrite });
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

    expect(oldFence.incarnation).toBe("leader-first-incarnation");
    expect(nextFence.incarnation).toBe("leader-second-incarnation");
    expect(Number(nextFence.leader)).toBeGreaterThan(Number(oldFence.leader));

    // A delayed peer frame from the retired leader cannot reattach this worker or settle a
    // request after the replacement owner has allocated its higher durable term.
    const stalePeer = channels.open(
      workerChannelName(runtimeScope(identity()), "worker-second-incarnation"),
    );
    stalePeer.postMessage({
      leaderEpoch: "leader-first-incarnation",
      leaderFence: oldFence.leader,
      leaderId: "first-incarnation",
      op: PeerOp.Attached,
      coordinationId: BrowserCoordinationContractId,
    } satisfies PeerMessage);
    stalePeer.postMessage({
      leaderEpoch: "leader-first-incarnation",
      leaderFence: oldFence.leader,
      op: PeerOp.Response,
      coordinationId: BrowserCoordinationContractId,
      response: { id: 777, op: WorkerEvent.Result, result: "late-first-result" },
    } satisfies PeerMessage);
    await Promise.resolve();
    expect(result(secondResponses, 777)).toBeUndefined();
    stalePeer.close();
    await second.close();
  });

  test("does not repeat a hosted action after leader death loses its result", async () => {
    setEmbeddedIdentity({ moduleGraphHash: "modules", schemaHash: "schema" });
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const opened: string[] = [];
    const closed: string[] = [];
    const action = deferred<unknown>();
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
            return null;
          },
        );
      },
    });

    await first.start();
    await second.start();
    second.handle({
      args: {},
      runnerId: "second-action",
      id: 2,
      kind: "action",
      name: "email:send",
      op: WorkerCommand.Route,
    });
    await waitUntil(() => firstActions === 1);

    await first.close();
    second.handle({ runnerId: "second-action", id: 99, op: WorkerCommand.StorageOwnerWrite });
    await waitUntil(() => opened.length === 2);
    await waitUntil(() => result(secondResponses, 2)?.error !== undefined);
    expect(result(secondResponses, 2)?.error?.name).toBe(
      "ConvexEmbeddedOperationIndeterminateError",
    );
    expect(secondActions).toBe(0);

    action.resolve("late-action-result");
    await Promise.resolve();
    expect(secondActions).toBe(0);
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
      opfs: { closeAll: () => undefined },
      runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
      stops: new Map(),
      store: {
        close: async () => undefined,
        merge: { change: { list: mergeChangeList } },
      },
    });
    const leader = new LeaderRuntime({
      epoch: "leader",
      fence: "1",
      identity: identity(),
      runtime,
      scope: runtimeScope(identity()),
      storagePath: "documents.db",
    });
    const runner = {
      local: { configured: false },
      activeMutations: 0,
      id: "runner",
      observed: false,
      post: (response: WorkerResponse) => responses.push(response),
      remoteConfigured: false,
      watches: new Map(),
      workerId: "worker",
    };

    await leader.handle(runner, {
      runnerId: "runner",
      cursor: "sealed-change",
      field: "body",
      id: 1,
      limit: 2,
      op: WorkerCommand.MergeFieldChangeList,
      rowId: "documents:1",
      table: "documents",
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
      opfs: { closeAll: () => undefined },
      runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
      stops: new Map(),
      store: {
        close: async () => undefined,
        merge: {
          field: (at: FieldRef) => {
            opened.push(at);
            return forged({ author: execute });
          },
        },
      },
    });
    const leader = testLeader(runtime);
    const runner = testClient(responses);
    leader.addLocalRunner(runner);
    const plan = '{"commands":[],"result":{"type":"null"}}';
    await leader.handle(runner, {
      field: "body",
      id: 1,
      kind: "doc",
      op: WorkerCommand.MergeFieldAuthorExecute,
      plan,
      rowId: "documents:1",
      runnerId: "runner",
      table: "documents",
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

function coordinator(
  workerId: string,
  responses: WorkerResponse[],
  options: {
    channels: ChannelBus;
    closeSelf?: () => void;
    locks: LockQueue;
    openRuntime: () => Promise<WorkerState>;
    remote?: boolean;
  },
) {
  return createCoordinatorRuntime(
    {
      runnerId: workerId,
      id: 1,
      identity: identity(),
      op: WorkerCommand.Init,
      remote: options.remote
        ? {
            authFetchToken: false,
            moduleGraphHash: "modules",
            contractId: CURRENT_WIRE_CONTRACT_ID,
            schemaHash: "schema",
            url: "https://fixture.convex.cloud",
          }
        : undefined,
      storagePath: "documents.db",
      storageOwner: workerId.startsWith("first"),
    },
    {
      assertCapabilities: () => undefined,
      channels: { open: (name) => options.channels.open(name) },
      clearTimer: clearTimeout,
      closeSelf: options.closeSelf ?? (() => undefined),
      locks: options.locks,
      openRuntime: options.openRuntime,
      postLocal: (response) => responses.push(response),
      randomId: (prefix) => `${prefix}-${workerId}`,
      setTimer: setTimeout,
      timeouts: {
        attachTimeoutMs: 100,
        forwardAckTimeoutMs: 100,
        helloIntervalMs: 1,
        leaderRecoveryTimeoutMs: 100,
      },
    },
  );
}

function testRuntime(
  name: string,
  closed: string[],
  query: () => Promise<unknown>,
  route: () => Promise<unknown> = query,
  closeReady: Promise<void> = Promise.resolve(),
): WorkerState {
  return withRemote({
    closed: false,
    opfs: { closeAll: () => undefined },
    runner: {
      local: { configured: false },
      query,
      route,
      changes: { subscribe: () => () => undefined },
    },
    stops: new Map(),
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
): Extract<WorkerResponse, { op: typeof WorkerEvent.Result }> | undefined {
  return responses.find(
    (response): response is Extract<WorkerResponse, { op: typeof WorkerEvent.Result }> =>
      response.op === WorkerEvent.Result && response.id === id,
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
  onSend?: (message: unknown) => void;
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

  send(sender: ChannelEndpoint, message: unknown): void {
    this.onSend?.(message);
    for (const endpoint of this.channels.get(sender.name) ?? []) {
      if (endpoint !== sender) endpoint.receive(message);
    }
  }
}

class ChannelEndpoint implements BroadcastChannelLike {
  private readonly listeners = new Set<(event: { data: unknown }) => void>();

  constructor(
    readonly name: string,
    private readonly bus: ChannelBus,
  ) {}

  addEventListener(_type: "message", callback: (event: { data: unknown }) => void): void {
    this.listeners.add(callback);
  }

  close(): void {
    this.bus.close(this);
    this.listeners.clear();
  }

  postMessage(message: unknown): void {
    this.bus.send(this, message);
  }

  receive(message: unknown): void {
    for (const listener of this.listeners) listener({ data: message });
  }

  removeEventListener(_type: "message", callback: (event: { data: unknown }) => void): void {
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
      queue?.shift();
      if (!queue?.length) this.queues.delete(name);
      else void this.run(name, one(queue));
    }
  }
}

function pendingRemoteRuntime(): WorkerState {
  return withRemote({
    opfs: { closeAll: () => undefined },
    remoteReady: new Promise<void>(() => undefined),
    runner: { local: { configured: false }, changes: { subscribe: () => () => undefined } },
    stops: new Map(),
    store: {
      close: async () => undefined,
      leader: { fence: { write: async () => String(++nextLeaderFence) } },
      remote: { close: async () => undefined },
    },
  });
}

function remoteRuntime(order?: string[]): WorkerState {
  const state = withRemote({
    closed: false,
    opfs: { closeAll: () => undefined },
    runner: {
      local: { configured: false },
      route: async () => undefined,
      query: async () => undefined,
      remote: { scope: { write: async () => undefined } },
      changes: { subscribe: () => () => undefined },
    },
    stops: new Map(),
    store: {
      close: async () => undefined,
      leader: { fence: { write: async () => String(++nextLeaderFence) } },
      binding: {
        remoteIngress: createRecordingIngress(),
        remoteRun: async () => new Promise<void>(() => undefined),
      },
      remote: {
        close: async () => undefined,
        identity: async () => ({ identity: null, identityKey: "unauthenticated" }),
        pull: async () => new Promise(() => undefined),
        start: async () => {
          order?.push("remote");
        },
      },
    },
  });
  return state;
}

type Fenced = ConnectionFrame & { fence: NonNullable<ConnectionFrame["fence"]> };

function fenced(responses: WorkerResponse[]): Fenced[] {
  return responses.flatMap((response) => {
    if (response.op !== WorkerEvent.Connection) return [];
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

function recordingChannel(messages: unknown[]): BroadcastChannelLike {
  return {
    addEventListener: () => undefined,
    close: () => undefined,
    postMessage: (message) => messages.push(message),
    removeEventListener: () => undefined,
  };
}

let nextLeaderFence = 0;
