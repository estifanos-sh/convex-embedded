import { failed } from "../client/connection";
import { Trace } from "../client/trace";
import {
  EmbeddedClosedError,
  EmbeddedInvariantError,
  errorMessage,
  storeReopen,
  asError,
} from "../lib/error";
import type { NativeStore } from "../storage/native";
import type { StoreSchema } from "../storage/types";
import { fence as canonicalFence } from "../browser/coordinator/protocol";
import { Leader, type RunnerState } from "../worker/leader";
import { Signal } from "../lib/signal";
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
 * a reset), with requests held until it serves, until `opened` settles; serving them through its
 * leader; failed to open, refusing them with that failure; fenced by the main thread's close,
 * which every close request awaits until `done` settles; or closed. Only the work an `asked` state
 * holds moves it on, and only while it is still the state: a close that fenced it first is final.
 */
type ThreadState =
  | { kind: "parked" }
  | { kind: "asked"; init: InitRequest; runner: RunnerState; opened: Promise<void> }
  | { kind: "live"; init: InitRequest; runner: RunnerState; leader: Leader }
  | { kind: "failed"; init: InitRequest; runner: RunnerState; error: Error }
  | { kind: "fenced"; done: Promise<void>; requests: number[] }
  | { kind: "closed"; error: unknown };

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
  state: ThreadState = { kind: "parked" };
  /** Requests that arrived while the store was opening, answered once it serves. */
  private readonly held: WorkerRequest[] = [];
  private readonly desired = new Map<number, WatchOpen>();
  /** The token source the main thread set last, which a reset's term is handed. */
  private install: Install | undefined;
  /** The highest fence this thread's store wrote: a reset's term rises above it. */
  private fence: string | undefined;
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
        if (this.state.kind !== "parked")
          return this.refuse(
            request.id,
            new EmbeddedInvariantError("Convex embedded worker is already initialized."),
          );
        return this.start(request);
      case "close":
        return this.close(request.id);
      case "keep":
      case "depart":
      case "program":
        return this.refuse(
          request.id,
          new EmbeddedInvariantError(`A Node or Bun worker never handles ${request.op}.`),
        );
    }
    const { runner } = this;
    if (runner !== undefined && request.op === "observe") runner.observed = request.spans;
    if (request.op === "watch.open") this.desired.set(request.watchId, request);
    if (request.op === "watch.close") this.desired.delete(request.watchId);
    if (request.op === "install") this.install = request;
    this.route(request);
  }

  /** The runner the main thread is served as, from its `init` until the close. */
  private get runner(): RunnerState | undefined {
    const { state } = this;
    return state.kind === "asked" || state.kind === "live" || state.kind === "failed"
      ? state.runner
      : undefined;
  }

  private route(request: WorkerRequest): void {
    const { state } = this;
    switch (state.kind) {
      case "parked":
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
      case "asked":
        this.held.push(request);
        return;
      case "failed":
        if (request.op === "reset") return this.reset(request, state);
        return this.refuse(request.id, state.error);
      case "fenced":
      case "closed":
        return this.refuse(request.id, new EmbeddedClosedError());
      case "live":
        if (request.op === "reset") return this.reset(request, state);
        state.leader.handle(state.runner, request);
    }
  }

  private start(init: InitRequest): void {
    const { remote } = init;
    const dialed =
      remote === undefined || remote.offline === true
        ? undefined
        : this.host.dial(remote.url, remote.convexClientHeader);
    if (dialed !== undefined)
      this.performers.dialer.prime(dialed.url, { "Convex-Client": dialed.header });
    const post = (response: WorkerResponse) => this.post(response);
    const runner: RunnerState = {
      client: init.client,
      generation: init.generation,
      attach: { kind: "unattached", gone: new AbortController() },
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
    // `promote` reads the state only after its first await, by which this `asked` is the state.
    const opened = this.promote(init, runner).then(
      (localConfigured) => this.post({ id: init.id, op: "result", result: localConfigured }),
      (error: unknown) => {
        this.failed(init, runner, asError(error));
        this.post({ error: serializeError(error), id: init.id, op: "result" });
      },
    );
    this.state = { kind: "asked", init, runner, opened };
  }

  /**
   * Opens the store and its runtime under a new term and makes its leader the one that serves.
   * Answers whether the application has device-only modules.
   */
  private async promote(init: InitRequest, runner: RunnerState): Promise<boolean> {
    const { host } = this;
    const { bundle } = host;
    const presented = new BundleIdentity(bundle.moduleGraphHash, bundle.schemaHash);
    const identity = init.identity ?? presented.runtime(init.storagePath);
    presented.admit(identity);
    const page: WorkerPage = {
      frame: (frame) => this.post({ frame, op: "connection" }),
      observed: () => runner.observed,
      span: (span) => this.post({ op: "span", span }),
    };
    const pages = new Signal<WorkerPage | undefined>(page);
    const trace = new Trace("worker", {
      upstream: (span) => pages.get()?.span(span),
      observed: () => pages.get()?.observed() === true,
    });
    const opening = trace.open("runtime.open", { runner: "thread" });
    let store: NativeStore | undefined;
    let worker: Worker | undefined;
    let leader: Leader | undefined;
    try {
      opening.event("store-open");
      const opened = await host.open(init.storagePath);
      store = opened;
      opening.event("store-setup");
      page.frame({ local: { status: "unopened" } });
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
      worker = new Worker(trace, pages, local, opened, this.performers, () => undefined);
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
      if (this.state.kind !== "asked") {
        await current.close();
        throw new EmbeddedClosedError();
      }
      this.state = { kind: "live", init, runner, leader: current };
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
  private reset(
    request: Extract<WorkerRequest, { op: "reset" }>,
    state: Extract<ThreadState, { kind: "live" | "failed" }>,
  ): void {
    const opened = this.renew(state).then(
      () => this.post({ id: request.id, op: "result" }),
      (error: unknown) => {
        this.refuse(request.id, asError(error));
        if (this.state.kind === "asked") this.dead(asError(error));
      },
    );
    this.state = { kind: "asked", init: state.init, runner: state.runner, opened };
  }

  private async renew(state: Extract<ThreadState, { kind: "live" | "failed" }>): Promise<void> {
    if (state.kind === "live")
      await state.leader.close().catch((error: unknown) => {
        if (!storeReopen(error)) throw error;
      });
    await this.host.delete(state.init.storagePath);
    if (this.state.kind !== "asked") throw new EmbeddedClosedError();
    if (state.kind === "failed") return this.failed(state.init, state.runner, state.error);
    this.fence = undefined;
    await this.promote(state.init, state.runner);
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

  /**
   * The store could not open: the requests held for it are refused with why. A close that fenced
   * the open first keeps the thread fenced.
   */
  private failed(init: InitRequest, runner: RunnerState, error: Error): void {
    if (this.state.kind !== "asked") return;
    this.state = { kind: "failed", init, runner, error };
    for (const request of this.held.splice(0)) this.route(request);
  }

  private dead(error: Error): void {
    this.post({ error: serializeError(error), op: "terminal" });
    this.shutdown();
  }

  /** The main thread's close: every one, first or later, is answered with the one close's outcome. */
  private close(id: number): void {
    this.shutdown();
    const { state } = this;
    if (state.kind === "fenced") state.requests.push(id);
    else if (state.kind === "closed") this.answer(id, state.error);
  }

  private shutdown(): void {
    const { state } = this;
    if (state.kind === "fenced" || state.kind === "closed") return;
    const requests: number[] = [];
    // `teardown` reads the state only after its first await, by which this fence is the state.
    const done = this.teardown(state, requests);
    this.state = { kind: "fenced", done, requests };
  }

  /**
   * Closes the store, the one an open or reset under way opens included, answers every request
   * still held, and answers each of the main thread's closes with the store close's outcome. Only
   * then does the port close, so the thread's loop empties.
   */
  private async teardown(
    state: Exclude<ThreadState, { kind: "fenced" | "closed" }>,
    requests: number[],
  ): Promise<void> {
    // An open under way sees the fence and closes what it opened before it settles.
    if (state.kind === "asked") await state.opened;
    const leader = state.kind === "live" ? state.leader : undefined;
    const error = await leader?.close().then(
      () => undefined,
      (error: unknown) => error ?? new EmbeddedClosedError(),
    );
    this.state = { kind: "closed", error };
    for (const request of this.held.splice(0)) this.route(request);
    this.desired.clear();
    for (const id of requests) this.answer(id, error);
    this.port.close();
  }

  private answer(id: number, error: unknown): void {
    this.post(
      error === undefined
        ? { id, op: "result" }
        : { error: serializeError(error), id, op: "result" },
    );
  }

  private refuse(id: number, error: Error): void {
    this.post({ error: serializeError(error), id, op: "result" });
  }

  private post(response: WorkerResponse): void {
    this.port.postMessage(response);
  }
}
