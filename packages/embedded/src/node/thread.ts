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
import type { Served } from "../../../../docs/spec/runtime/thread.yaml";
import type { Erased, Fenced, Hosted, Queued, Shut } from "../../../../docs/spec/runtime/node.yaml";

/** {@link Hosted} */
export interface ThreadHost {
  /** {@link Hosted} */
  readonly path: string;
  readonly bundle: ThreadBundle;
  schema(): Promise<StoreSchema>;
  /** {@link Hosted} */
  open(path: string): Promise<NativeStore>;
  /** {@link Hosted} */
  delete(path: string): Promise<void>;
  /** {@link Hosted} */
  dial(deployment: string, header?: string): Dialed | undefined;
  readonly performers: Performers;
}

/** {@link Hosted} */
export interface ThreadPort {
  on(event: "message", listener: (request: WorkerRequest) => void): void;
  postMessage(response: WorkerResponse): void;
  close(): void;
}

type WatchOpen = Extract<WorkerRequest, { op: "watch.open" }>;
type Install = Extract<WorkerRequest, { op: "install" }>;

/** {@link Served} */
type ThreadState =
  | { kind: "parked" }
  | { kind: "asked"; init: InitRequest; runner: RunnerState; opened: Promise<void> }
  | { kind: "live"; init: InitRequest; runner: RunnerState; leader: Leader }
  | { kind: "failed"; init: InitRequest; runner: RunnerState; error: Error }
  | { kind: "fenced"; done: Promise<void>; requests: number[] }
  | { kind: "closed"; error: unknown };

/** {@link Fenced} {@link Shut} {@link Served} */
export class Thread {
  state: ThreadState = { kind: "parked" };
  /** {@link Queued} */
  private readonly held: WorkerRequest[] = [];
  private readonly desired = new Map<number, WatchOpen>();
  /** {@link Queued} */
  private install: Install | undefined;
  /** {@link Fenced} */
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
    if (runner !== undefined && request.op === "observe") {
      runner.observed = request.spans;
      if (this.state.kind === "live") this.state.leader.runtime.trace.moved();
    }
    if (request.op === "watch.open") this.desired.set(request.watchId, request);
    if (request.op === "watch.close") this.desired.delete(request.watchId);
    if (request.op === "install") this.install = request;
    this.route(request);
  }

  /** {@link Fenced} */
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
    // docs/spec/runtime/node.yaml, Deferred
    const opened = this.promote(init, runner).then(
      (localConfigured) => this.post({ id: init.id, op: "result", result: localConfigured }),
      (error: unknown) => {
        this.failed(init, runner, asError(error));
        this.post({ error: serializeError(error), id: init.id, op: "result" });
      },
    );
    this.state = { kind: "asked", init, runner, opened };
  }

  /** {@link Fenced} */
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
        trace.close(opening, Trace.failure(error));
        page.frame(failed(error));
        if (worker === undefined) this.performers.dialer.close();
        await (worker?.close() ?? store?.close())?.catch(() => undefined);
      }
      throw error;
    }
  }

  /** {@link Queued} */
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

  /** {@link Erased} */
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

  /** {@link Erased} */
  private async erase(id: number): Promise<void> {
    try {
      await this.host.delete(this.host.path);
    } catch (error) {
      return this.refuse(id, asError(error));
    }
    this.post({ id, op: "result" });
  }

  /** {@link Queued} */
  private failed(init: InitRequest, runner: RunnerState, error: Error): void {
    if (this.state.kind !== "asked") return;
    this.state = { kind: "failed", init, runner, error };
    for (const request of this.held.splice(0)) this.route(request);
  }

  private dead(error: Error): void {
    this.post({ error: serializeError(error), op: "terminal" });
    this.shutdown();
  }

  /** {@link Shut} */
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
    // docs/spec/runtime/node.yaml, Deferred
    const done = this.teardown(state, requests);
    this.state = { kind: "fenced", done, requests };
  }

  /** {@link Shut} */
  private async teardown(
    state: Exclude<ThreadState, { kind: "fenced" | "closed" }>,
    requests: number[],
  ): Promise<void> {
    // docs/spec/runtime/node.yaml, Deferred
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
