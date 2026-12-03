import { failed } from "../client/connection";
import { Trace } from "../client/trace";
import {
  EmbeddedClosedError,
  EmbeddedInvariantError,
  errorMessage,
  storeReopen,
} from "../lib/error";
import { Once } from "../lib/once";
import type { NativeStore } from "../storage/native";
import type { StoreSchema } from "../storage/types";
import { fence as canonicalFence } from "../browser/coordinator/protocol";
import { Leader, type RunnerState } from "../worker/leader";
import { asError } from "../worker/port";
import {
  serializeError,
  type Held,
  type InitRequest,
  type WorkerRequest,
  type WorkerResponse,
} from "../worker/protocol";
import { PrimedDialer } from "../worker/dialer";
import { Worker, type Performers, type Primed, type WorkerPage } from "../worker/runtime";
import type { Dialed } from "../storage/artifact";
import type { ThreadBundle } from "./host";
import { BundleIdentity } from "../worker/identity";
import type { Worker as WorkerLaw } from "../../../../docs/spec/runtime/thread.yaml";

/** What a Node or Bun host gives the thread that runs its store. */
export interface ThreadHost {
  /** The store's path, which the thread holds open from its `init` to its close. */
  readonly path: string;
  readonly bundle: ThreadBundle;
  schema(): Promise<StoreSchema>;
  /** Opens the store at `path` on the addon this thread loaded. */
  open(path: string): Promise<NativeStore>;
  /** Deletes the store at `path`, which no store of this thread holds open. */
  delete(path: string): Promise<void>;
  /** Where the core dials `deployment` under `header`, or none for one it refuses. */
  dial(deployment: string, header?: string): Dialed | undefined;
  readonly performers: Performers;
}

/** The thread's side of its port to the main thread (`parentPort`). */
export interface ThreadPort {
  on(event: "message", listener: (request: WorkerRequest) => void): void;
  postMessage(response: WorkerResponse): void;
  close(): void;
}

type WatchOpen = Extract<WorkerRequest, { op: "watch.open" }>;
type Install = Extract<WorkerRequest, { op: "install" }>;

/**
 * Where the thread is: waiting for the main thread's `init`; opening its store (the first open, or
 * a reset), with requests held until it serves; serving them through its leader; failed to open,
 * refusing them with that failure; or closed.
 */
type ThreadState =
  | { kind: "waiting" }
  | { kind: "opening"; init: InitRequest }
  | { kind: "serving"; init: InitRequest; leader: Leader }
  | { kind: "failed"; init: InitRequest; error: Error }
  | { kind: "closed" };

/**
 * The worker thread a Node or Bun client runs its store in: the device's whole runtime, its
 * handlers, its store reads and writes and its replication, off the application's main thread,
 * which reaches it only through its port ({@link WorkerLaw}). It serves one runner, the
 * main thread's, through one leader of the store's term, the browser worker's serving layer, and
 * holds every watch the main thread asked for, so a reset hands the next leader each one. It ends
 * only on the main thread's `close`, answered once the store closed; its loop then empties and the
 * thread exits.
 */
export class Thread {
  state: ThreadState = { kind: "waiting" };
  private runner: RunnerState | undefined;
  /** Requests that arrived while the store was opening, answered once it serves. */
  private readonly held: WorkerRequest[] = [];
  private readonly desired = new Map<number, WatchOpen>();
  /** The token source the main thread set last, which a reset's term is handed. */
  private install: Install | undefined;
  /** The highest fence this thread's store wrote: a reset's term rises above it. */
  private fence: string | undefined;
  private readonly closing = new Once();
  private closeRequestId: number | undefined;
  private readonly performers: Primed;

  constructor(
    private readonly port: ThreadPort,
    private readonly host: ThreadHost,
  ) {
    this.performers = {
      dialer: new PrimedDialer(host.performers.dialer),
      transfer: host.performers.transfer,
    };
    port.on("message", (request) => this.handle(request));
  }

  private handle(request: WorkerRequest): void {
    switch (request.op) {
      case "init":
        if (this.state.kind !== "waiting")
          return this.refuse(
            request.id,
            new EmbeddedInvariantError("Convex embedded worker is already initialized."),
          );
        void this.start(request);
        return;
      case "close":
        // A teardown under way answers it with its own outcome.
        this.closeRequestId = request.id;
        void this.shutdown();
        return;
      case "keep":
      case "depart":
      case "program":
        return this.refuse(
          request.id,
          new EmbeddedInvariantError(`A Node or Bun worker never handles ${request.op}.`),
        );
    }
    if (this.runner !== undefined && request.op === "observe") this.runner.observed = request.spans;
    if (request.op === "watch.open") this.desired.set(request.watchId, request);
    if (request.op === "watch.close") this.desired.delete(request.watchId);
    if (request.op === "install") this.install = request;
    this.route(request);
  }

  private route(request: WorkerRequest): void {
    const { state, runner } = this;
    switch (state.kind) {
      case "waiting":
        if (request.op === "reset") {
          void this.erase(request.id);
          return;
        }
        return this.refuse(
          request.id,
          new EmbeddedInvariantError(
            `Convex embedded worker has not been initialized for ${request.op}.`,
          ),
        );
      case "opening":
        this.held.push(request);
        return;
      case "failed":
        if (request.op === "reset") {
          void this.reset(request);
          return;
        }
        return this.refuse(request.id, state.error);
      case "closed":
        return this.refuse(request.id, new EmbeddedClosedError());
      case "serving":
        if (request.op === "reset") {
          void this.reset(request);
          return;
        }
        if (runner !== undefined) state.leader.handle(runner, request);
    }
  }

  private async start(init: InitRequest): Promise<void> {
    const { remote } = init;
    const dialed =
      remote === undefined || remote.offline === true
        ? undefined
        : this.host.dial(remote.url, remote.convexClientHeader);
    if (dialed !== undefined)
      this.performers.dialer.prime(dialed.url, { "Convex-Client": dialed.header });
    const post = (response: WorkerResponse) => this.post(response);
    this.runner = {
      client: init.client,
      generation: init.generation,
      gone: new AbortController(),
      hidden: false,
      id: init.runnerId,
      observed: false,
      post,
      remoteConfigured: init.remote !== undefined,
      landing: new Map(),
      framing: new Map(),
      watches: new Map(),
      sessions: 0,
      observers: { peers: 0, keys: 0 },
    };
    this.state = { kind: "opening", init };
    let localConfigured: boolean;
    try {
      localConfigured = await this.promote(init);
    } catch (error) {
      this.failed(init, asError(error));
      this.post({ error: serializeError(error), id: init.id, op: "result" });
      return;
    }
    this.post({ id: init.id, op: "result", result: localConfigured });
  }

  /**
   * Opens the store and its runtime under a new term and makes its leader the one that serves.
   * Answers whether the application has device-only modules.
   */
  private async promote(init: InitRequest): Promise<boolean> {
    const { host } = this;
    const runner = this.runner;
    if (runner === undefined) throw new EmbeddedInvariantError("The thread has no runner.");
    const { bundle } = host;
    const presented = new BundleIdentity(bundle.moduleGraphHash, bundle.schemaHash);
    const identity = init.identity ?? presented.runtime(init.storagePath);
    presented.admit(identity);
    let worker: Worker | undefined;
    const page: WorkerPage = {
      frame: (frame) => this.post({ frame, op: "connection" }),
      observed: () => runner.observed,
      span: (span) => this.post({ op: "span", span }),
    };
    const pageOf = () => worker?.page ?? page;
    const trace = new Trace("worker", {
      upstream: (span) => pageOf().span(span),
      observed: () => pageOf().observed(),
    });
    const opening = trace.open("runtime.open", { runner: "thread" });
    let store: NativeStore | undefined;
    let leader: Leader | undefined;
    try {
      opening.event("store-open");
      const opened = await host.open(init.storagePath);
      store = opened;
      opening.event("store-setup");
      page.frame({ local: { status: "starting" } });
      const local = await Worker.runner(
        opened,
        { ...bundle, storeSchema: () => host.schema() },
        trace,
        init.remote !== undefined,
        () => opening.event("store-setup"),
      );
      const fence = canonicalFence(await opened.scope.fence.write(this.fence, init.runnerId));
      if (fence === undefined)
        throw new EmbeddedInvariantError("The store returned a non-canonical leader fence.");
      this.fence = fence;
      await local.local.ready;
      worker = new Worker(trace, page, local, opened, this.performers, () => undefined);
      opening.event("ready");
      trace.close(opening);
      page.frame({ local: { status: "ready" } });
      const current = new Leader(
        worker,
        { fence, leaderId: init.runnerId },
        { identity, storagePath: init.storagePath },
        {
          dead: (error) => this.dead(error),
          attend: (client) => current.lost(client),
        },
      );
      leader = current;
      if (this.closing.started) {
        await current.close();
        throw new EmbeddedClosedError();
      }
      this.state = { kind: "serving", init, leader: current };
      if (init.remote !== undefined) current.ensureRemote(init.remote);
      await current.attach(runner, this.carry(), { carries: false, held: false, reset: false });
      return local.local.configured;
    } catch (error) {
      if (leader === undefined) {
        opening.event("degraded", { kind: "failed", error: errorMessage(error) });
        trace.close(opening, error);
        page.frame(failed(error));
        if (worker === undefined) this.performers.dialer.close();
        await (worker?.close() ?? store?.close())?.catch(() => undefined);
      }
      throw error;
    }
  }

  /**
   * What a term this thread opens is handed: the source the main thread set, every watch it
   * holds open, then every request that arrived while the store opened, none of them sent.
   */
  private carry(): Held[] {
    const held = new Set(this.held.splice(0));
    const carried: Held[] = [];
    if (this.install !== undefined && !held.has(this.install))
      carried.push({ request: this.install, sent: false });
    for (const watch of this.desired.values())
      if (!held.has(watch)) carried.push({ request: watch, sent: false });
    for (const request of held) carried.push({ request, sent: false });
    return carried;
  }

  /**
   * Deletes the store and, when one was open, opens it again empty, then answers: the main
   * thread's calls and watches wait for the fresh store. A failed open's store is only deleted;
   * the main thread opens it again.
   */
  private async reset(request: Extract<WorkerRequest, { op: "reset" }>): Promise<void> {
    const { state } = this;
    if (state.kind !== "serving" && state.kind !== "failed") return;
    this.state = { kind: "opening", init: state.init };
    try {
      if (state.kind === "serving")
        await state.leader.close().catch((error: unknown) => {
          if (!storeReopen(error)) throw error;
        });
      await this.host.delete(state.init.storagePath);
      if (state.kind === "failed") {
        this.failed(state.init, state.error);
        this.post({ id: request.id, op: "result" });
        return;
      }
      this.fence = undefined;
      await this.promote(state.init);
    } catch (error) {
      this.refuse(request.id, asError(error));
      return this.dead(asError(error));
    }
    this.post({ id: request.id, op: "result" });
  }

  /** Deletes the store of a thread that never opened it: a client whose open failed resets it. */
  private async erase(id: number): Promise<void> {
    try {
      await this.host.delete(this.host.path);
    } catch (error) {
      return this.refuse(id, asError(error));
    }
    this.post({ id, op: "result" });
  }

  /** The store could not open: the requests held for it are refused with why. */
  private failed(init: InitRequest, error: Error): void {
    this.state = { kind: "failed", init, error };
    for (const request of this.held.splice(0)) this.route(request);
  }

  private dead(error: Error): void {
    this.post({ error: serializeError(error), op: "terminal" });
    void this.shutdown();
  }

  private shutdown(): Promise<void> {
    return this.closing.run(() => this.teardown());
  }

  /**
   * Closes the store, answers every request still held, and answers the main thread's close with
   * the store close's outcome. Only then does the port close, so the thread's loop empties.
   */
  private async teardown(): Promise<void> {
    const { state } = this;
    this.state = { kind: "closed" };
    const leader = state.kind === "serving" ? state.leader : undefined;
    const closed = await leader?.close().then(
      () => undefined,
      (error: unknown) => ({ error }),
    );
    for (const request of this.held.splice(0)) this.route(request);
    this.desired.clear();
    if (this.closeRequestId !== undefined)
      this.post(
        closed === undefined
          ? { id: this.closeRequestId, op: "result" }
          : { error: serializeError(closed.error), id: this.closeRequestId, op: "result" },
      );
    this.port.close();
  }

  private refuse(id: number, error: Error): void {
    this.post({ error: serializeError(error), id, op: "result" });
  }

  private post(response: WorkerResponse): void {
    this.port.postMessage(response);
  }
}
