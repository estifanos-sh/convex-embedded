import type {
  Outcome,
  Report,
  Runner,
  RunnerCall,
  RunnerPath,
  RunMutationOptions,
  RunOptions,
  UploadOptions,
} from "../client/runner";
import type {
  OnUpdateCallback,
  OnUpdateErrorCallback,
  StopOnUpdate,
  WatchUpdateInfo,
} from "../client/watch";
import { functionName } from "../client/service";
import type { ConnectionFrame } from "../client/connection";
import type { EmbeddedRunner } from "../client/client";
import type { AuthSource, UploadBody } from "../storage/types";
import type { Sourced } from "../storage/call";
import type { FunctionReference } from "../client/functions";
import {
  asError,
  callSafely,
  EmbeddedClosedError,
  EmbeddedError,
  IndeterminateMutationError,
} from "../lib/error";
import { Signal } from "../lib/signal";
import { Transition } from "../lib/transition";
import { Trace } from "../client/trace";
import { Patch, type WatchPatch } from "../client/patch";
import type {
  Taken,
  Transition as TransitionLaw,
  Unheld,
} from "../../../../docs/spec/queries/watches.yaml";
import type { Device } from "../../../../docs/spec/fields/base.yaml";
import type { Plain } from "../../../../docs/spec/mutations/optimistic.yaml";
import type { Terminated } from "../../../../docs/spec/storage/opfs.md";
import type {
  Carried,
  Failover,
  Handoff,
  Leave,
  Page,
  Receipt,
  Stranded,
  Suspended,
  Tokens,
} from "../../../../docs/spec/runtime/tabs.yaml";
import type {
  Patched,
  Persisted,
  Port as PortLaw,
  Relayed,
  Signed,
  Subscribed,
  Traced,
} from "../../../../docs/spec/runtime/client.yaml";
import { randomId } from "../lib/random";
import {
  deserializeError,
  serializeError,
  type Held,
  type SerializedError,
  type WatchAnswer,
  type WorkerFrame,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";

/** {@link Subscribed} */
type Heard = Extract<WorkerResponse, { op: "landed" | "watches" }>;

/** {@link PortLaw} */
export interface Port {
  postMessage(message: WorkerRequest): void;
}

export type LinkState<L = BaseLink> =
  | { kind: "unsent" }
  | { kind: "sent" }
  | { kind: "ended"; error: Error }
  | { kind: "promoted"; error: Error; next: L };

export interface BaseLink {
  /** {@link Receipt} */
  acknowledged?: string[];
  ready: Promise<void>;
  readonly runnerId: string;
  readonly port: Port;
  /** {@link Reports} */
  readonly reported: Record<Report, boolean>;
}

export interface TypedLink<L extends BaseLink> extends BaseLink {
  state: LinkState<L>;
}

/** {@link Page} */
export interface Link extends TypedLink<Link> {}

interface PendingRequest<L> {
  reject(error: unknown, carried?: boolean): void;
  link: L | undefined;
  /** {@link Suspended} */
  readonly kept: boolean;
  mutationId: string | undefined;
  /** {@link Taken} */
  took: (() => void) | undefined;
  /** {@link Quota} */
  phase: "unstaged" | "staged" | "posted";
  request: WorkerRequest;
  resolve(value: unknown): void;
  /** {@link Plain} */
  settled?: Settled | undefined;
}

type Settled = (outcome: Outcome, transition?: Transition) => void;

/** {@link TransitionLaw} {@link Plain} */
interface Turn {
  readonly heard: readonly Heard[];
  readonly settlements: readonly ((transition?: Transition) => void)[];
}

/** {@link Subscribed} */
export interface Watch {
  args: Record<string, unknown>;
  callback: OnUpdateCallback;
  lastValue: unknown;
  name: string;
  onError: OnUpdateErrorCallback;
  options: RunOptions;
  /** {@link Subscribed} */
  state: "unopened" | "asked" | "opened" | "stopped";
}

/** {@link Suspended}; {@link Failover}; {@link Page} */
export type RunnerState<L> =
  | { kind: "unopened" }
  | { kind: "live"; link: L; forgone: boolean }
  | { kind: "failed"; error: Error; forgone: boolean }
  | { kind: "suspended"; forgone: boolean }
  | { kind: "fenced"; link: L | undefined; forgone: boolean; done: Promise<void> }
  | { kind: "closed" };

export type Frame = WorkerRequest extends infer R
  ? R extends WorkerRequest
    ? Omit<R, "id">
    : never
  : never;

/** {@link PortLaw} {@link Relayed} */
export abstract class PortRunner<L extends TypedLink<L> = Link> implements EmbeddedRunner {
  protected state: RunnerState<L> = { kind: "unopened" };
  readonly local = { configured: false };
  protected nextId = 1;
  /** {@link Carried} */
  protected client = randomId("client");
  private nextWatchId = 1;
  protected observed = false;
  /** {@link Reports} */
  private readonly reports: Record<Report, boolean> = { keys: false, peers: false };
  private readonly pending = new Map<number, PendingRequest<L>>();
  /** {@link Taken} */
  private readonly untaken = new Set<PendingRequest<L>>();
  /** {@link Taken} */
  private behind: { link: L; turn: Turn }[] = [];
  protected readonly watches = new Map<number, Watch>();
  /** {@link Device} */
  protected landed: number | undefined;
  /** {@link Signed} {@link Suspended} */
  private installed: { source: AuthSource | undefined; taken: boolean; sent?: Sourced } | undefined;
  /** {@link Signed} */
  private reinstalled: PromiseWithResolvers<void> | undefined;

  /** {@link PortLaw} */
  async invoke<P extends RunnerPath>(
    path: P,
    args: RunnerCall<P>["args"],
  ): Promise<RunnerCall<P>["result"]> {
    const link = await this.opened(this.current());
    const result = await this.request(link, { args, op: "call", path });
    return result as RunnerCall<P>["result"];
  }

  readonly identity: Runner["identity"] = {
    read: () => this.invoke("identity.read", []),
    set: (source) => {
      this.ensureOpen();
      this.installed = { source, taken: false };
      const link = this.serving;
      const waiting = Promise.withResolvers<void>();
      if (link === undefined) this.park(waiting);
      else this.post(this.installation(link, true, waiting));
      this.installing(source);
      return waiting.promise;
    },
  };

  flush(): Promise<void> {
    return this.invoke("flush", []);
  }

  /** {@link Reports} */
  report(report: Report, on: boolean): Promise<void> {
    this.reports[report] = on;
    const { link } = this;
    return link === undefined ? Promise.resolve() : this.tell(link);
  }

  abstract hosted(name: string): boolean | undefined;

  query(ref: FunctionReference, args: Record<string, unknown> = {}, _options: RunOptions = {}) {
    return this.invoke("query", [functionName(ref), args, {}]);
  }

  /** {@link Stranded} */
  mutation(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    { settled, took }: RunMutationOptions = {},
  ): Promise<unknown> {
    const mutationId = `${this.client}:${this.nextId}`;
    const { landed } = this;
    const options = landed === undefined ? { mutationId } : { landed, mutationId };
    const path = functionName(ref);
    return this.keep(
      { args: [path, args, options], op: "call", path: "mutation" },
      mutationId,
      (staged) => this.stage(mutationId, path, args, staged),
      false,
      settled,
      took,
    );
  }

  /** {@link Stranded} */
  protected stage(
    _mutationId: string,
    _path: string,
    _args: Record<string, unknown>,
    staged: (refused: Error | undefined) => void,
  ): void {
    staged(undefined);
  }

  protected unstage(_mutationId: string): void {}

  /** {@link Suspended} */
  protected replay(
    mutationId: string,
    path: string,
    args: Record<string, unknown>,
  ): Promise<unknown> {
    return this.keep(
      { args: [path, args, { mutationId }], op: "call", path: "mutation" },
      mutationId,
      undefined,
      true,
    );
  }

  /** {@link Suspended} */
  private keep(
    frame: Frame,
    mutationId?: string,
    staging?: (staged: (refused: Error | undefined) => void) => void,
    sent = false,
    settled?: Settled,
    took?: () => void,
  ): Promise<unknown> {
    return new Promise((resolve, reject) => {
      const { state } = this;
      try {
        this.ensureOpen();
        if (state.kind === "failed" && !this.carries(state.error, state)) throw state.error;
      } catch (error) {
        settled?.({ error });
        throw error;
      }
      const request: WorkerRequest = { ...frame, id: this.nextId++ };
      const link =
        state.kind === "live" && this.ended(state.link) === undefined ? state.link : undefined;
      const pending: PendingRequest<L> = {
        kept: true,
        link,
        mutationId,
        took,
        phase: sent ? "posted" : staging === undefined ? "staged" : "unstaged",
        reject: (error: unknown) => {
          PortRunner.hear(pending, { error });
          reject(error);
        },
        request,
        resolve: (value: unknown) => {
          PortRunner.hear(pending, { value });
          resolve(value);
        },
        settled,
      };
      this.pending.set(request.id, pending);
      if (mutationId !== undefined) this.untaken.add(pending);
      staging?.((refused) => {
        if (this.pending.get(request.id) !== pending) return;
        if (refused !== undefined) {
          this.forget(pending);
          pending.reject(refused);
          return;
        }
        pending.phase = "staged";
        if (pending.link !== undefined && pending.link === this.serving) this.post(pending);
      });
      if (pending.phase === "staged" && link !== undefined && link === this.serving)
        this.post(pending);
    });
  }

  protected get serving(): L | undefined {
    const { state } = this;
    return state.kind === "live" && state.link.state.kind === "sent" ? state.link : undefined;
  }

  /** {@link Page} */
  protected ended(link: L): Error | undefined {
    const { state } = link;
    return state.kind === "ended" || state.kind === "promoted" ? state.error : undefined;
  }

  protected get link(): L | undefined {
    const { state } = this;
    return state.kind === "live" || state.kind === "fenced" ? state.link : undefined;
  }

  protected get live(): L | undefined {
    return this.state.kind === "live" ? this.state.link : undefined;
  }

  private get forgone(): boolean {
    const { state } = this;
    switch (state.kind) {
      case "live":
      case "failed":
      case "suspended":
        return state.forgone;
      case "fenced":
        return state.forgone;
      case "unopened":
        return false;
      case "closed":
        return true;
    }
  }

  action(ref: FunctionReference, args: Record<string, unknown> = {}, _options: RunOptions = {}) {
    return this.invoke("action", [functionName(ref), args, {}]);
  }

  upload(url: string, body: UploadBody, options: UploadOptions = {}) {
    const { contentType } = options;
    return this.invoke(
      "upload",
      contentType === undefined ? [url, body] : [url, body, { contentType }],
    );
  }

  readonly schema: Runner["schema"] = { read: () => this.invoke("schema.read", []) };

  readonly rows: Runner["rows"] = {
    read: (table, cursor) => this.invoke("rows.read", [table, cursor, {}]),
    write: (table, id, fields) => this.invoke("rows.write", [table, id, fields, {}]),
    delete: (table, id) => this.invoke("rows.delete", [table, id, {}]),
    clear: () => this.invoke("rows.clear", [{}]),
  };

  /** {@link Traced} */
  readonly trace = new Trace("page", {
    observe: (observed) => {
      this.observed = observed;
      if (this.link) this.observe(this.link);
    },
  });

  readonly changes = this.trace.commits;

  readonly connection = new Signal<ConnectionFrame>({});

  /** {@link Persisted} */
  abstract readonly persisted: Pick<Signal<boolean>, "get" | "subscribe">;

  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError: OnUpdateErrorCallback = () => undefined,
    options: RunOptions = {},
  ): StopOnUpdate {
    this.ensureOpen();
    const watchId = this.nextWatchId++;
    const watch: Watch = {
      args,
      callback,
      lastValue: undefined,
      name: functionName(ref),
      onError,
      options,
      state: "unopened",
    };
    this.watches.set(watchId, watch);
    const live = this.live;
    if (live !== undefined) this.startWatch(live, watchId, watch);
    return () => {
      const { state } = watch;
      if (state === "stopped") return;
      this.drop(watchId, watch);
      if (this.link && state === "opened") this.closeWatch(this.link, watchId);
    };
  }

  abstract open(): Promise<void>;

  abstract reset(): Promise<void>;

  abstract close(): Promise<void>;

  [Symbol.asyncDispose](): Promise<void> {
    return this.close();
  }

  /** {@link Leave} */
  protected abstract release(link: L, error: Error): void;

  /** {@link Leave} */
  protected terminate(error: Error, next: RunnerState<L>, moved = false): void {
    const link = this.link;
    const carry = !this.forgone && (moved || this.carries(error, next));
    this.state = next;
    if (link) this.dispose(link, error, carry, moved);
  }

  protected let(link: L, error: Error): void {
    const { state } = this;
    if (state.kind === "live" && state.link === link) this.state = { kind: "unopened" };
    else if (state.kind === "fenced" && state.link === link)
      this.state = { ...state, link: undefined };
    else return;
    this.dispose(link, error, !this.forgone && this.carries(error, this.state), false);
  }

  /** {@link Traced} {@link Reports} */
  protected linked(link: L, configured: unknown): void {
    this.local.configured = configured === true;
    this.observe(link);
  }

  /** {@link Traced} {@link Reports} */
  protected observe(link: L): void {
    void link.ready
      .then(() => this.send(link, { op: "observe", spans: this.observed }))
      .catch(() => undefined);
    void this.tell(link).catch(() => undefined);
  }

  /** {@link Reports} */
  private async tell(link: L): Promise<void> {
    await link.ready;
    for (const report of ["peers", "keys"] as const) {
      const on = this.reports[report];
      if (this.link !== link || link.reported[report] === on) continue;
      link.reported[report] = on;
      await this.request(link, { args: [report, on], op: "call", path: "report" });
    }
  }

  protected startWatch(link: L, watchId: number, watch: Watch): void {
    if (watch.state === "stopped") return;
    watch.lastValue = undefined;
    watch.state = "unopened";
    void link.ready
      .then(async () => {
        if (watch.state === "stopped" || this.link !== link) return;
        watch.state = "asked";
        await this.request(link, {
          args: watch.args,
          name: watch.name,
          op: "watch.open",
          watchId,
        });
        this.answered(link, watchId, watch);
      })
      .catch((error: unknown) => {
        if (this.link !== link) return;
        this.drop(watchId, watch);
        callSafely(() => watch.onError(error));
      });
  }

  /** {@link Subscribed} */
  private answered(link: L, watchId: number, watch: Watch): void {
    if (this.link !== link) return;
    if (watch.state === "stopped") this.closeWatch(link, watchId);
    else watch.state = "opened";
  }

  protected closeWatch(link: L, watchId: number): void {
    void link.ready
      .then(() => this.send(link, { op: "watch.close", watchId }))
      .catch(() => undefined);
  }

  protected send(link: L, frame: Frame): Promise<unknown> {
    return this.request(link, frame);
  }

  protected request(link: L, frame: Frame, queued = false): Promise<unknown> {
    const ended = this.ended(link);
    if (ended !== undefined) return Promise.reject(ended);
    return new Promise((resolve, reject) => {
      const request: WorkerRequest = { ...frame, id: this.nextId++ };
      const pending: PendingRequest<L> = {
        kept: false,
        link,
        mutationId: undefined,
        took: undefined,
        phase: "staged",
        reject,
        request,
        resolve,
      };
      this.pending.set(request.id, pending);
      if (!queued || link.state.kind === "sent") this.post(pending);
    });
  }

  private post(pending: PendingRequest<L>): void {
    pending.phase = "posted";
    try {
      if (pending.link !== undefined) this.deliver(pending.link, pending.request);
    } catch (error) {
      this.forget(pending);
      pending.reject(error);
    }
  }

  /** {@link Taken} */
  private forget(pending: PendingRequest<L>): void {
    this.pending.delete(pending.request.id);
    this.untaken.delete(pending);
    if (pending.link !== undefined) this.catchUp(pending.link);
  }

  /** {@link Failover} */
  protected async opened(link: L): Promise<L> {
    let each = link;
    for (;;) {
      try {
        await each.ready;
        return each;
      } catch (error) {
        const { state } = each;
        if (
          state.kind !== "promoted" ||
          this.state.kind === "fenced" ||
          this.state.kind === "closed"
        )
          throw error;
        each = state.next;
      }
    }
  }

  protected current(): L {
    this.ensureOpen();
    const { state } = this;
    if (state.kind === "failed") throw state.error;
    if (state.kind !== "live")
      throw new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient runtime is suspended.");
    return state.link;
  }

  protected ensureOpen(): void {
    if (this.state.kind === "fenced" || this.state.kind === "closed")
      throw new EmbeddedClosedError();
  }

  /** {@link Page} */
  protected fail(link: L, error: Error): void {
    const { state } = this;
    if (state.kind === "fenced" && state.link === link)
      return this.terminate(error, { ...state, link: undefined });
    if (state.kind !== "live" || state.link !== link) return;
    this.terminate(error, { kind: "failed", error, forgone: this.forgone });
    for (const watch of this.watches.values()) {
      if (watch.state !== "stopped") callSafely(() => watch.onError(error));
    }
    this.watches.clear();
  }

  /** {@link Handoff} {@link Suspended} */
  private dispose(link: L, error: Error, carry: boolean, moved: boolean): void {
    link.state = { kind: "ended", error };
    for (const { turn } of this.behind.filter((each) => each.link === link))
      for (const settlement of turn.settlements) settlement();
    this.behind = this.behind.filter((each) => each.link !== link);
    this.release(link, error);
    for (const pending of this.pending.values()) {
      if (
        pending.link !== link ||
        (carry &&
          (pending.kept ||
            (moved && (pending.request.op === "call" || pending.request.op === "reset"))))
      )
        continue;
      this.reject(pending, error, carry);
    }
  }

  /** {@link Stranded}, {@link Terminated} */
  private reject(pending: PendingRequest<L>, error: Error, carried: boolean): void {
    this.forget(pending);
    if (
      pending.mutationId !== undefined &&
      pending.phase !== "posted" &&
      error instanceof EmbeddedError &&
      error.data.code === "EMBEDDED_CLOSED"
    )
      this.unstage(pending.mutationId);
    pending.reject(
      pending.mutationId !== undefined && pending.phase === "posted"
        ? new IndeterminateMutationError()
        : error,
      carried,
    );
  }

  protected carries(_error: Error, _state: RunnerState<L>): boolean {
    return false;
  }

  protected adopt(link: L): void {
    for (const pending of this.pending.values())
      if (pending.link === undefined || this.ended(pending.link) !== undefined) pending.link = link;
  }

  /** {@link Suspended} */
  protected handed(link: L, fresh: boolean): Held[] {
    this.adopt(link);
    const held: Held[] = [];
    const install = this.reinstall(link, fresh);
    if (install !== undefined) {
      install.phase = "posted";
      held.push({ request: install.request, sent: false });
    }
    for (const pending of this.pending.values()) {
      const { op } = pending.request;
      if (
        pending.link !== link ||
        pending.phase === "unstaged" ||
        !(pending.kept || op === "reset" || op === "call")
      )
        continue;
      held.push({ request: pending.request, sent: pending.phase === "posted" });
      pending.phase = "posted";
      if (pending.mutationId !== undefined) this.untaken.add(pending);
    }
    return held;
  }

  /** {@link Signed} */
  protected sent(link: L, fresh?: boolean): void {
    if (fresh !== undefined) {
      this.adopt(link);
      const install = this.reinstall(link, fresh);
      if (install !== undefined) this.post(install);
    }
    if (link.state.kind === "unsent") link.state = { kind: "sent" };
    for (const pending of this.pending.values())
      if (pending.link === link && pending.phase === "staged") this.post(pending);
  }

  /** {@link Tokens} */
  private reinstall(link: L, fresh: boolean): PendingRequest<L> | undefined {
    if (this.installed === undefined) return undefined;
    const waiting = this.reinstalled ?? Promise.withResolvers<void>();
    this.reinstalled = undefined;
    return this.installation(link, fresh || !this.installed.taken, waiting);
  }

  private installation(
    link: L,
    fresh: boolean,
    waiting: PromiseWithResolvers<void>,
  ): PendingRequest<L> {
    const installed = this.installed;
    const named = installed?.source?.sourced() ?? "none";
    // docs/spec/runtime/kernel.yaml, Admitted
    const source = installed?.taken === true && named === "opening" ? "again" : named;
    if (installed !== undefined) installed.sent = source;
    const request: WorkerRequest = { fresh, id: this.nextId++, op: "install", source };
    const pending: PendingRequest<L> = {
      kept: false,
      link,
      mutationId: undefined,
      took: undefined,
      phase: "staged",
      reject: (error: unknown, carried?: boolean) => {
        const { state } = this;
        if (
          state.kind !== "fenced" &&
          state.kind !== "closed" &&
          (carried ?? (!this.forgone && this.carries(asError(error), state)))
        )
          this.park(waiting);
        else waiting.reject(error);
      },
      request,
      resolve: () => {
        if (installed !== undefined) installed.taken = true;
        waiting.resolve();
      },
    };
    this.pending.set(request.id, pending);
    return pending;
  }

  private park(waiting: PromiseWithResolvers<void>): void {
    const parked = this.reinstalled;
    if (parked === undefined) this.reinstalled = waiting;
    else parked.promise.then(waiting.resolve, waiting.reject);
  }

  /** {@link Carried} */
  protected rotate(): Map<string, { resolve(value: unknown): void; reject(error: unknown): void }> {
    const old = `${this.client}:`;
    this.client = randomId("client");
    const orphans = new Map<
      string,
      { resolve(value: unknown): void; reject(error: unknown): void }
    >();
    const links = new Set<L>();
    for (const [id, pending] of this.pending) {
      if (pending.mutationId?.startsWith(old) !== true) continue;
      this.pending.delete(id);
      this.untaken.delete(pending);
      if (pending.link !== undefined) links.add(pending.link);
      orphans.set(pending.mutationId, pending);
    }
    for (const link of links) this.catchUp(link);
    return orphans;
  }

  forgo(): void {
    const { state } = this;
    if (
      state.kind === "live" ||
      state.kind === "failed" ||
      state.kind === "suspended" ||
      state.kind === "fenced"
    )
      this.state = { ...state, forgone: true };
    this.abandon(new EmbeddedClosedError());
  }

  /** {@link Handoff} */
  protected abandon(error: Error, before = Number.POSITIVE_INFINITY): void {
    const carried = !this.forgone && this.carries(error, this.state);
    for (const pending of this.pending.values())
      if (
        pending.request.id < before &&
        (pending.link === undefined || this.ended(pending.link) !== undefined)
      )
        this.reject(pending, error, carried);
    if (before === Number.POSITIVE_INFINITY) {
      this.reinstalled?.reject(error);
      this.reinstalled = undefined;
    }
  }

  /** {@link Persisted} */
  private framed({ local, ...frame }: WorkerFrame): ConnectionFrame {
    if (local?.status === "ready")
      return { ...frame, local: { status: "ready", persisted: this.persisted.get() } };
    return local === undefined ? frame : { ...frame, local };
  }

  /** {@link Relayed} */
  protected owned(_runner: string | undefined): void {}

  protected get acknowledges(): boolean {
    return false;
  }

  /** {@link Receipt} */
  protected attached(): void {}

  /** {@link Signed} */
  protected installing(_source: AuthSource | undefined): void {}

  /** {@link Signed} */
  protected tokened(_token: string | null, _forced: boolean): void {}

  /** {@link Stamped} */
  protected untokened(_error: Error): void {}

  /** {@link Signed} */
  protected get source(): AuthSource | undefined {
    return this.installed?.source;
  }

  /** {@link Failover} */
  protected fenced(_fence: string): void {}

  /** {@link Carried} */
  protected attend(_client: string): void {}

  /** {@link Leave} */
  protected leased(_link: L): void {}

  /** {@link Receipt} */
  protected deliver(link: L, request: WorkerRequest): void {
    const { acknowledged } = link;
    link.acknowledged = undefined;
    link.port.postMessage(acknowledged === undefined ? request : { ...request, acknowledged });
  }

  /** {@link Receipt} {@link TransitionLaw} */
  protected receive(link: L, message: WorkerResponse): void {
    switch (message.op) {
      case "frames":
        return this.turn(link, message.frames);
      case "result":
      case "landed":
      case "watches":
        return this.turn(link, [message]);
      case "taken": {
        const pending = this.pending.get(message.id);
        if (pending !== undefined) this.untaken.delete(pending);
        pending?.took?.();
        return this.catchUp(link);
      }
      case "span":
        return this.trace.publish(message.span);
      case "connection":
        return this.connection.write(this.framed(message.frame));
      case "auth":
        return this.answerAuth(link, message);
      case "identity":
        return this.installed?.source?.change(message.reported);
      case "owner":
        return this.owned(message.runner);
      case "leased":
        return this.leased(link);
      case "attached":
        this.sweep(link);
        return this.attached();
      case "attend":
        return this.attend(message.client);
      case "fence":
        return this.fenced(message.fence);
      case "terminal":
        return this.fail(link, deserializeError(message.error));
    }
  }

  /** {@link Receipt} {@link TransitionLaw} {@link Plain} {@link Taken} */
  private turn(link: L, frames: readonly WorkerResponse[]): void {
    const heard: Heard[] = [];
    const settlements: Turn["settlements"][number][] = [];
    const took: WorkerResponse[] = [];
    for (const frame of frames) {
      if (frame.op === "landed" || frame.op === "watches") heard.push(frame);
      else if (frame.op === "taken") took.push(frame);
      else if (frame.op !== "result") this.receive(link, frame);
      else {
        const decided = this.settle(frame.id, frame.error, frame.result, settlements);
        if (decided !== undefined && this.acknowledges) (link.acknowledged ??= []).push(decided);
      }
    }
    if (heard.length > 0 || settlements.length > 0) {
      const turn: Turn = { heard, settlements };
      this.behind.push({ link, turn });
    }
    this.catchUp(link);
    for (const frame of took) this.receive(link, frame);
  }

  /** {@link Stranded} {@link Receipt} {@link Plain} */
  private settle(
    id: number,
    error: SerializedError | undefined,
    result: unknown,
    settlements: Turn["settlements"][number][],
  ): string | undefined {
    const pending = this.pending.get(id);
    if (!pending) return undefined;
    this.pending.delete(id);
    this.untaken.delete(pending);
    const failure = error === undefined ? undefined : deserializeError(error);
    const decided = pending.mutationId !== undefined && PortRunner.decides(failure);
    if (decided && pending.mutationId !== undefined) this.unstage(pending.mutationId);
    const { settled } = pending;
    pending.settled = undefined;
    if (settled !== undefined)
      settlements.push((transition) =>
        settled(failure === undefined ? { value: result } : { error: failure }, transition),
      );
    if (failure !== undefined) pending.reject(failure);
    else pending.resolve(result);
    return decided ? pending.mutationId : undefined;
  }

  /** {@link Plain} */
  private static hear<L>(pending: PendingRequest<L>, outcome: Outcome): void {
    const { settled } = pending;
    pending.settled = undefined;
    settled?.(outcome);
  }

  private static decides(failure: Error | undefined): boolean {
    if (failure === undefined) return true;
    const code = failure instanceof EmbeddedError ? failure.data.code : undefined;
    return (
      code === undefined ||
      !(
        code === "EMBEDDED_CLOSED" ||
        code === "EMBEDDED_COMMIT_INDETERMINATE" ||
        code === "EMBEDDED_HOSTED_INDETERMINATE" ||
        code === "EMBEDDED_RUNTIME" ||
        code === "EMBEDDED_STORAGE" ||
        code === "EMBEDDED_STORE_ENDED"
      )
    );
  }

  /** {@link Receipt} */
  protected awaited(): string[] {
    const mutationIds: string[] = [];
    for (const { mutationId } of this.pending.values())
      if (mutationId !== undefined) mutationIds.push(mutationId);
    return mutationIds;
  }

  /** {@link Receipt} */
  private sweep(link: L): void {
    link.acknowledged = undefined;
    link.port.postMessage({ id: this.nextId++, mutationIds: this.awaited(), op: "keep" });
  }

  /** {@link Taken} */
  private awaits(link: L): boolean {
    for (const pending of this.untaken)
      if (pending.link === undefined || pending.link === link) return true;
    return false;
  }

  /** {@link Taken} */
  private catchUp(link: L): void {
    if (this.behind.length === 0 || this.awaits(link)) return;
    const caught = this.behind.filter((each) => each.link === link);
    this.behind = this.behind.filter((each) => each.link !== link);
    const { landed } = this;
    this.heard(caught.map(({ turn }) => turn));
    // docs/spec/runtime/kernel.yaml, Acked
    if (this.landed !== undefined && this.landed !== landed)
      link.port.postMessage({ id: this.nextId++, landed: this.landed, op: "applied" });
  }

  /** {@link Subscribed} {@link Device} {@link Plain} */
  private heard(turns: readonly Turn[]): void {
    const answers: WatchAnswer[] = [];
    const settlements: Turn["settlements"][number][] = [];
    for (const turn of turns) {
      for (const message of turn.heard) {
        if (message.landed !== undefined) this.landed = message.landed;
        if (message.op === "watches") answers.push(...message.answers);
      }
      settlements.push(...turn.settlements);
    }
    if (answers.length > 0 || settlements.length > 0) this.land(answers, settlements);
  }

  /** {@link Subscribed} {@link TransitionLaw} {@link Plain} */
  private land(answers: readonly WatchAnswer[], settlements: Turn["settlements"][number][]): void {
    const transition = new Transition();
    const info: WatchUpdateInfo = { transition };
    const heard = new Map<Watch, Error | undefined>();
    for (const answer of answers) {
      const watch = this.watches.get(answer.watchId);
      if (watch === undefined || watch.state === "stopped") continue;
      if ("error" in answer) heard.set(watch, deserializeError(answer.error));
      else if ("value" in answer) {
        watch.lastValue = answer.value;
        heard.set(watch, undefined);
      } else if (this.patch(answer.watchId, watch, answer.patch)) heard.set(watch, undefined);
    }
    for (const [watch, error] of heard) {
      if (watch.state === "stopped") continue;
      if (error === undefined) callSafely(() => watch.callback(watch.lastValue, info));
      else callSafely(() => watch.onError(error, info));
    }
    for (const settlement of settlements) settlement(transition);
    transition.end(undefined);
  }

  protected drop(watchId: number, watch: Watch): void {
    watch.state = "stopped";
    this.watches.delete(watchId);
  }

  /** {@link Patched} {@link Unheld} */
  private patch(watchId: number, watch: Watch, patch: WatchPatch): boolean {
    try {
      watch.lastValue = Patch.apply(watch.lastValue, patch);
      return true;
    } catch {
      const live = this.live;
      if (watch.lastValue !== undefined && live !== undefined)
        this.startWatch(live, watchId, watch);
      return false;
    }
  }

  /** {@link Signed} */
  private answerAuth(link: L, request: Extract<WorkerResponse, { op: "auth" }>): void {
    const { authRequestId, forceRefreshToken } = request;
    const answer = (frame: Frame) =>
      this.deliver(link, {
        ...frame,
        id: this.nextId++,
      } satisfies WorkerRequest);
    const source = this.installed?.source;
    void Promise.resolve()
      .then(async () => (await source?.token(forceRefreshToken)) ?? null)
      .then(
        (token) => {
          source?.take(token);
          if (source === this.installed?.source) this.tokened(token, forceRefreshToken);
          answer({ authRequestId, op: "auth", token });
          // docs/spec/runtime/kernel.yaml, Admitted
          const installed = this.installed;
          if (installed?.sent === "opening" && installed.source?.sourced() === "again") {
            const install = this.reinstall(link, false);
            if (install !== undefined) this.post(install);
          }
        },
        (error) => {
          if (source === this.installed?.source) this.untokened(asError(error));
          answer({ authRequestId, error: serializeError(error), op: "auth" });
        },
      );
  }
}
