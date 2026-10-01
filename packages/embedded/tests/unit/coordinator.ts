import type { FieldRef } from "../../src/storage/types";
import { FakeOpfs } from "../testkit/fake/opfs";
import { FakePthreads } from "../testkit/fake/pthreads";
import type { RunnerRoute } from "../../src/runtime/runner";
import { until, withRemote } from "../testkit/runtime";
import { describe, expect, test, vi } from "vitest";

import {
  assertSameRuntimeIdentity,
  runtimeScope,
  BundleIdentity,
} from "../../src/browser/identity";
import { CURRENT_STORAGE_BINDING_CONTRACT_ID } from "../../src/storage/contract";
import { CURRENT_WIRE_CONTRACT_ID } from "../../src/contract/wire";
import {
  deserializeError,
  serializeError,
  type InitRequest,
  type ProgramImage,
  type RuntimeIdentity,
  type WorkerResponse,
} from "../../src/browser/protocol";
import { EmbeddedError } from "../../src/lib/error";
import {
  Coordinator,
  type Channels,
  type OpenRuntime,
} from "../../src/browser/coordinator/runtime";
import { Leader } from "../../src/browser/coordinator/leader";
import { Peer } from "../../src/browser/coordinator/peer";
import type { Worker } from "../../src/browser/runtime";
import { RecordingIngress } from "../testkit/ingress";
import { at, first as one, forged, pluck } from "../testkit/value";
import {
  channelName,
  type BroadcastChannelLike,
  type Frame,
  type LockManagerLike,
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
    const foreign = channels.open(channelName(runtimeScope(identity()), "control"));

    foreign.postMessage({ coordinationId: "sha256:old", op: "seek", workerId: "old" });
    await started;

    expect(result(responses, 1)?.error?.embeddedCode).toBe("EMBEDDED_RUNTIME");
    foreign.close();
  });

  test("a worker that hears no term asks once on the control channel, where another build hears it", async () => {
    vi.useFakeTimers();
    try {
      const channels = new ChannelBus();
      const heard: Frame[] = [];
      const old = channels.open(channelName(runtimeScope(identity()), "control"));
      old.addEventListener("message", ({ data }) => heard.push(data));
      const runtime = coordinator("second", [], {
        channels,
        locks: new LockQueue(),
        openRuntime: async () => pendingRemoteRuntime(),
      });
      void runtime.start();
      await vi.advanceTimersByTimeAsync(10);
      expect(heard).toEqual([]);
      await vi.advanceTimersByTimeAsync(10_000);
      expect(heard.map(({ op }) => op)).toEqual(["seek"]);
      old.close();
      await runtime.close();
    } finally {
      vi.useRealTimers();
    }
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
    await until(() => result(responses, 2) !== undefined);
    expect(result(responses, 2)).toEqual({ id: 2, op: "result" });
    expect(opens).toBe(1);
    await runtime.close();
  });

  test("a coordinator refuses a second init and a request after close with typed codes", async () => {
    const responses: WorkerResponse[] = [];
    const runtime = ownerCoordinatorRuntime(responses, async () => pendingRemoteRuntime());
    await runtime.start();

    runtime.handle(initRequest("owner", { id: 2 }));
    expect(result(responses, 2)?.error?.embeddedCode).toBe("EMBEDDED_INVARIANT");

    const closing = runtime.close();
    runtime.handle({ id: 3, op: "observe", runnerId: "owner", spans: false });
    expect(result(responses, 3)?.error?.embeddedCode).toBe("EMBEDDED_CLOSED");
    await closing;
  });

  test("a typed error crosses the worker boundary with its code and name", () => {
    const source = new EmbeddedError("EMBEDDED_RUNTIME", "ownership changed");
    source.name = "ConvexEmbeddedOperationIndeterminateError";
    const crossed = deserializeError(serializeError(source));
    expect(crossed).toMatchObject({
      code: "EMBEDDED_RUNTIME",
      name: "ConvexEmbeddedOperationIndeterminateError",
    });
  });

  test("an owner opens its storage while its own worker lock is being granted", async () => {
    const responses: WorkerResponse[] = [];
    const granted = deferred<void>();
    let opens = 0;
    const runtime = new Coordinator(
      initRequest("owner"),
      bundle,
      { postMessage: (response) => responses.push(response) },
      {
        request: async (_name, callback) => {
          await granted.promise;
          return await callback();
        },
      },
      { open: () => recordingChannel([]) },
      async () => {
        opens += 1;
        return pendingRemoteRuntime();
      },
    );

    const started = runtime.start();
    await new Promise((resolve) => setTimeout(resolve, 0));
    expect(opens).toBe(1);
    expect(result(responses, 1)).toBeUndefined();
    granted.resolve();
    await started;

    expect(result(responses, 1)).toEqual({ id: 1, op: "result", result: false });
    await runtime.close();
  });

  test("the program an owner page compiled reaches the storage runtime, unanswered", async () => {
    const responses: WorkerResponse[] = [];
    const opened = Promise.withResolvers<Promise<ProgramImage | undefined>>();
    const runtime = ownerCoordinatorRuntime(responses, async (_request, _post, program) => {
      opened.resolve(program);
      return pendingRemoteRuntime();
    });
    const image: ProgramImage = {
      metadata: { files: [""], initialPages: 1 },
      module: new WebAssembly.Module(Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0)),
      streamed: true,
    };

    const started = runtime.start();
    runtime.handle({ id: 2, op: "program", program: image, runnerId: "owner" });
    await started;

    expect(await await opened.promise).toBe(image);
    expect(result(responses, 2)).toBeUndefined();
    await runtime.close();
  });

  test("an owner writes its fence while its local modules load and answers once they have", async () => {
    const responses: WorkerResponse[] = [];
    const loaded = Promise.withResolvers<void>();
    const order: string[] = [];
    const runtime = ownerCoordinatorRuntime(responses, async () =>
      withRemote({
        runner: {
          local: { configured: true, ready: loaded.promise.then(() => void order.push("local")) },
          changes: { subscribe: () => () => undefined },
        },
        store: {
          close: async () => undefined,
          leader: {
            fence: {
              write: async () => {
                order.push("fence");
                return String(++nextLeaderFence);
              },
            },
          },
        },
      }),
    );

    const started = runtime.start();
    await until(() => order.includes("fence"));
    expect(result(responses, 1)).toBeUndefined();
    loaded.resolve();
    await started;

    expect(order).toEqual(["fence", "local"]);
    expect(result(responses, 1)).toEqual({ id: 1, op: "result", result: true });
    await runtime.close();
  });

  test("an owner whose local modules fail to load fails its init", async () => {
    const responses: WorkerResponse[] = [];
    const runtime = ownerCoordinatorRuntime(responses, async () =>
      withRemote({
        runner: {
          local: { configured: true, ready: Promise.reject(new Error("local module failed")) },
          changes: { subscribe: () => () => undefined },
        },
        store: {
          close: async () => undefined,
          leader: { fence: { write: async () => String(++nextLeaderFence) } },
        },
      }),
    );

    await runtime.start();

    expect(result(responses, 1)?.error?.message).toContain("local module failed");
  });

  test("a storage runtime opened beside a worker lock that fails is closed", async () => {
    const responses: WorkerResponse[] = [];
    const closed: string[] = [];
    const runtime = new Coordinator(
      initRequest("owner"),
      bundle,
      { postMessage: (response) => responses.push(response) },
      {
        request: async () => {
          await new Promise((resolve) => setTimeout(resolve, 0));
          throw new Error("lock manager unavailable");
        },
      },
      { open: () => recordingChannel([]) },
      async () => testRuntime("owner", closed, async () => undefined),
    );

    await runtime.start();

    expect(result(responses, 1)?.error?.message).toContain("lock manager unavailable");
    await until(() => closed.length > 0);
    expect(closed).toEqual(["owner"]);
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

    await until(() => result(responses, 2) !== undefined);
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

  test("reopens the same storage under a new term after an indeterminate page commit", async () => {
    const responses: WorkerResponse[] = [];
    const closed: string[] = [];
    const paths: string[] = [];
    const leads: Frame[] = [];
    const workers: Worker[] = [];
    const runtime = new Coordinator(
      initRequest("owner"),
      bundle,
      { postMessage: (response) => responses.push(response) },
      { request: async (_name, callback) => await callback() },
      { open: () => recordingChannel(leads) },
      async (request) => {
        paths.push(request.storagePath);
        const worker = testRuntime(`store${workers.length + 1}`, closed, async () => undefined);
        workers.push(worker);
        return worker;
      },
    );

    await runtime.start();
    const first = one(workers);
    first.reopen?.(new Error("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed"));
    await until(() => workers.length === 2 && runtime.state.kind === "leader");

    expect(closed).toEqual(["store1"]);
    expect(paths).toEqual(["documents.db", "documents.db"]);
    const terms = leads.filter((frame) => frame.op === "lead").map((frame) => frame.term.fence);
    expect(terms).toHaveLength(2);
    expect(Number(terms[1])).toBeGreaterThan(Number(terms[0]));
    expect(responses.filter((response) => response.op === "terminal")).toEqual([]);
    await runtime.close();
  });

  test("a watch and a request opened before a reopen are served by the reopened store", async () => {
    const responses: WorkerResponse[] = [];
    const closed: string[] = [];
    const watched: string[] = [];
    const queried: string[] = [];
    const workers: Worker[] = [];
    const runtime = ownerCoordinatorRuntime(responses, async () => {
      const name = `store${workers.length + 1}`;
      const worker = withRemote({
        runner: {
          local: { configured: false },
          query: async () => {
            queried.push(name);
            return name;
          },
          route: async () => ({ execution: "blocked" }),
          watch: () => {
            watched.push(name);
            return () => undefined;
          },
          changes: { subscribe: () => () => undefined },
        },
        store: {
          close: async () => void closed.push(name),
          leader: { fence: { write: async () => String(++nextLeaderFence) } },
        },
      });
      workers.push(worker);
      return worker;
    });

    await runtime.start();
    runtime.handle({
      args: {},
      id: 2,
      name: "documents:read",
      op: "watch.open",
      runnerId: "owner",
      watchId: 1,
    });
    await until(() => watched.length === 1);
    one(workers).reopen?.(
      new Error("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed"),
    );
    runtime.handle({
      args: ["documents:read", {}],
      id: 3,
      op: "call",
      path: "query",
      runnerId: "owner",
    });
    await until(() => workers.length === 2 && runtime.state.kind === "leader");
    await until(() => result(responses, 3) !== undefined);

    expect(closed).toEqual(["store1"]);
    expect(watched).toEqual(["store1", "store2"]);
    expect(queried).toEqual(["store2"]);
    expect(responses.filter((response) => response.op === "result" && response.id === 3)).toEqual([
      { id: 3, op: "result", result: "store2" },
    ]);
    await runtime.close();
  });

  test("a failed reopen after an indeterminate commit ends the runtime with its error", async () => {
    const responses: WorkerResponse[] = [];
    const closed: string[] = [];
    let opens = 0;
    const workers: Worker[] = [];
    const runtime = ownerCoordinatorRuntime(responses, async () => {
      opens += 1;
      if (opens === 2) throw new Error("storage reopen refused");
      const worker = testRuntime(`store${opens}`, closed, async () => undefined);
      workers.push(worker);
      return worker;
    });

    await runtime.start();
    one(workers).reopen?.(
      new Error("[convex-embedded:EMBEDDED_COMMIT_INDETERMINATE] page commit failed"),
    );
    await until(() => responses.some((response) => response.op === "terminal"));

    const terminal = responses.find((response) => response.op === "terminal");
    expect(terminal).toMatchObject({
      error: { message: expect.stringContaining("reopen refused") },
    });
    expect(closed).toEqual(["store1"]);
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
    await until(() => result(responses, 2) !== undefined);
    expect(closed).toEqual(["owner"]);
    expect(workerClosed).toBe(true);
  });

  test("a store close that fails its shutdown sync answers the close request with the error", async () => {
    const responses: WorkerResponse[] = [];
    let workerClosed = false;
    const runtime = ownerCoordinatorRuntime(
      responses,
      async () =>
        testRuntime(
          "owner",
          [],
          async () => undefined,
          undefined,
          Promise.reject(new Error("[convex-embedded:EMBEDDED_STORAGE] deferred sync failed")),
        ),
      () => {
        workerClosed = true;
      },
    );

    await runtime.start();
    runtime.handle({ runnerId: "owner", id: 2, op: "close" });
    await until(() => result(responses, 2) !== undefined);

    expect(result(responses, 2)).toMatchObject({
      error: { message: expect.stringContaining("deferred sync failed") },
    });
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
    for (const channel of ["control", "door"] as const) {
      expect(channelName(runtimeScope(oldIdentity), channel)).toBe(
        channelName(runtimeScope(newIdentity), channel),
      );
    }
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

  // A field read changes nothing, so the next leader answers it again; an upload may have
  // completed on the dead leader, so it is refused rather than run again.
  test("a follower's reset deletes the store once and answers every tab on the fresh one", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const leaderResponses: WorkerResponse[] = [];
    const followerResponses: WorkerResponse[] = [];
    const removed: string[] = [];
    let fence = 7;
    const runtime = () =>
      withRemote({
        runner: {
          local: { configured: false },
          changes: { subscribe: () => () => undefined },
          query: async () => [],
        },
        store: {
          close: async () => undefined,
          leader: { fence: { write: async () => String(++fence) } },
        },
      });
    const remove = async (path: string) => {
      removed.push(path);
      // A deleted store starts its fences over.
      fence = 0;
    };
    const leader = new Coordinator(
      initRequest("first-leader"),
      bundle,
      { postMessage: (response) => leaderResponses.push(response) },
      locks,
      { open: (name) => channels.open(name) },
      async () => runtime(),
      remove,
    );
    const follower = new Coordinator(
      initRequest("second", { storageOwner: false }),
      bundle,
      { postMessage: (response) => followerResponses.push(response) },
      locks,
      { open: (name) => channels.open(name) },
      async () => runtime(),
      remove,
    );
    await leader.start();
    await follower.start();
    expect(follower.state.kind).toBe("follower");

    follower.handle({ id: 9, op: "reset", runnerId: "second" });
    follower.handle({ id: 10, op: "reset", runnerId: "second" });
    leader.handle({ id: 11, op: "reset", runnerId: "first-leader" });
    await until(() => result(followerResponses, 9) !== undefined);
    await until(() => result(followerResponses, 10) !== undefined);
    await until(() => result(leaderResponses, 11) !== undefined);

    expect(result(followerResponses, 9)).toEqual({ id: 9, op: "result" });
    expect(result(followerResponses, 10)).toEqual({ id: 10, op: "result" });
    expect(result(leaderResponses, 11)).toEqual({ id: 11, op: "result" });
    expect(removed).toEqual(["documents.db"]);
    expect(leader.state.kind).toBe("leader");
    expect(follower.state.kind).toBe("follower");
    await follower.close();
    await leader.close();
  });

  test("a leader change re-sends an unanswered field read and refuses an unanswered upload", async () => {
    const channels = new ChannelBus();
    const locks = new LockQueue();
    const leaderResponses: WorkerResponse[] = [];
    const followerResponses: WorkerResponse[] = [];
    const answered: string[] = [];
    const requests = [{ address: { kind: "text", ref: null }, method: "value", args: {} }];
    const runtimeFor = (name: string) =>
      withRemote({
        runner: {
          local: { configured: false },
          changes: { subscribe: () => () => undefined },
          merge: {
            field: () =>
              forged({
                read: async () => {
                  answered.push(name);
                  if (name === "first-old") return await new Promise(() => undefined);
                  return ["read"];
                },
              }),
          },
          upload: async () => await new Promise(() => undefined),
        },
        store: {
          close: async () => undefined,
          leader: { fence: { write: async () => String(++nextLeaderFence) } },
        },
      });
    const old = coordinator("first-old", leaderResponses, {
      channels,
      locks,
      openRuntime: async () => runtimeFor("first-old"),
    });
    const follower = coordinator("second", followerResponses, {
      channels,
      locks,
      openRuntime: async () => runtimeFor("second"),
    });
    await old.start();
    await follower.start();
    expect(follower.state.kind).toBe("follower");

    follower.handle({
      args: [{ field: "body", rowId: "documents:1", table: "documents" }, requests],
      id: 2,
      op: "call",
      path: "merge.field.read",
      runnerId: "second",
    });
    follower.handle({
      args: ["https://upload.example", new Blob(["bytes"])],
      id: 3,
      op: "call",
      path: "upload",
      runnerId: "second",
    });
    await until(() => answered.length === 1);
    expect(answered).toEqual(["first-old"]);

    await old.close();
    const next = coordinator("first-new", [], {
      channels,
      locks,
      openRuntime: async () => runtimeFor("first-new"),
    });
    await next.start();
    await until(() => result(followerResponses, 2) !== undefined);
    await until(() => result(followerResponses, 3) !== undefined);

    expect(result(followerResponses, 2)?.error).toBeUndefined();
    expect(answered).toEqual(["first-old", "first-new"]);
    expect(result(followerResponses, 2)).toEqual({
      id: 2,
      op: "result",
      result: ["read"],
    });
    expect(result(followerResponses, 3)?.error?.name).toBe(
      "ConvexEmbeddedOperationIndeterminateError",
    );
    await follower.close();
    await next.close();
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
