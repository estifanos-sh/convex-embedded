import type {
  Report,
  Runner,
  RunnerCall,
  RunnerPath,
  RunMutationOptions,
  RunOptions,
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
import type { AuthSource } from "../storage/types";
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
import type { Taken, Unheld } from "../../../../docs/spec/queries/watches.yaml";
import type { Device } from "../../../../docs/spec/fields/base.yaml";
import type {
  Carried,
  Receipt,
  Stranded,
  Suspended,
  Tokens,
  Failover,
  Page,
} from "../../../../docs/spec/runtime/tabs.yaml";
import { randomId } from "../lib/random";
import {
  deserializeError,
  serializeError,
  type Held,
  type SerializedError,
  type WatchAnswer,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";

/** What the worker posts that the page lands in its watches and names in its mutations. */
type Heard = Extract<WorkerResponse, { op: "landed" | "watches" }>;

/** Where a page posts its frames: the worker it runs over. */
export interface Port {
  postMessage(message: WorkerRequest): void;
}

export type LinkState =
  | { kind: "unsent" }
  | { kind: "sent" }
  | { kind: "ended"; error: Error }
  | { kind: "promoted"; error: Error; next: Link };

/** One worker generation as the page holds it: its port, its runner id, and its open. */
export interface Link {
  /**
   * {@link Receipt}: the mutations whose answers the page took from this worker and has yet to
   * tell it of, which the page's next frame to it carries.
   */
  acknowledged?: string[];
  state: LinkState;
  ready: Promise<void>;
  readonly runnerId: string;
  readonly port: Port;
}

interface PendingRequest {
  reject(error: unknown, carried?: boolean): void;
  link: Link | undefined;
  /** {@link Suspended} */
  readonly kept: boolean;
  mutationId: string | undefined;
  posted: boolean;
  request: WorkerRequest;
  resolve(value: unknown): void;
}

/**
 * One subscription of the page's across its worker. The core shares one watch among every
 * subscriber of a query and hands each one its answers in commit order, so the page keeps only
 * the answer it was handed last, which the next one's edits apply to.
 */
export interface Watch {
  args: Record<string, unknown>;
  callback: OnUpdateCallback;
  lastValue: unknown;
  name: string;
  onError: OnUpdateErrorCallback;
  options: RunOptions;
  /**
   * Unopened until its `watch.open` is posted, asked until the worker answers it, opened from
   * then, and stopped once its subscriber lets go: only an opened watch's unsubscriber closes it,
   * and an asked one is closed by the answer that ends its wait.
   */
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

/**
 * The runner a page holds over the worker that runs its store, on every host that runs the device
 * in a worker (a browser page, Node's or Bun's main thread): every method crosses as
 * `invoke(path, args)` under its own path, each subscription is one of the core's subscribers, and
 * the worker's token requests are answered from `auth`. How a generation starts and ends is the
 * host's: its subclass spawns links and lets go of them.
 */
export abstract class PortRunner<L extends Link = Link> implements EmbeddedRunner {
  protected state: RunnerState<L> = { kind: "unopened" };
  readonly local = { configured: false };
  protected nextId = 1;
  /** A page's client, until a page that lost its lock while it lived takes another. */
  protected client = randomId("client");
  private nextWatchId = 1;
  protected observed = false;
  private readonly pending = new Map<number, PendingRequest>();
  /** {@link Taken}: the page's posted mutations no turn of the core is known to have taken. */
  private readonly untaken = new Set<PendingRequest>();
  /** {@link Taken}: what the worker posted while one of them was untaken, in order. */
  private behind: { link: L; message: Heard }[] = [];
  protected readonly watches = new Map<number, Watch>();
  /** The landing of the last answers this page was handed, which its mutations name ({@link Device}). */
  private landed: number | undefined;
  /**
   * The token source the page set last, none for a clear, which answers the worker's token
   * requests and which a worker that replaces the one it told is told; unset before the first.
   */
  private installed: { source: AuthSource | undefined; taken: boolean } | undefined;
  /** What `identity.set` awaits while no worker can take its source: the next init's answer. */
  private reinstalled: PromiseWithResolvers<void> | undefined;

  /**
   * One port call, answered by the worker's runner. The frame around the result crossed the
   * worker boundary typed by this build; the value inside is the port's own. It settles by its
   * answer or by its worker's end, however long it takes.
   */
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
      this.installing(source);
      const link = this.serving;
      const waiting = Promise.withResolvers<void>();
      if (link === undefined) this.park(waiting);
      else this.post(this.installation(link, true, waiting));
      return waiting.promise;
    },
  };

  flush(): Promise<void> {
    return this.invoke("flush", []);
  }

  share(open: boolean): Promise<void> {
    return this.invoke("share", [open]);
  }

  report(report: Report, on: boolean): Promise<void> {
    return this.invoke("report", [report, on]);
  }

  abstract hosted(name: string): boolean | undefined;

  query(ref: FunctionReference, args: Record<string, unknown> = {}, _options: RunOptions = {}) {
    return this.invoke("query", [functionName(ref), args, {}]);
  }

  /** {@link Stranded} */
  mutation(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    _options: RunMutationOptions = {},
  ): Promise<unknown> {
    const mutationId = `${this.client}:${this.nextId}`;
    const { landed } = this;
    const options = landed === undefined ? { mutationId } : { landed, mutationId };
    const path = functionName(ref);
    return this.keep(
      { args: [path, args, options], op: "call", path: "mutation" },
      mutationId,
      (refuse) => this.stage(mutationId, path, args, refuse),
    );
  }

  /**
   * {@link Stranded}: the host keeps the call's frame from its call until the call is decided, and
   * refuses a call whose frame it cannot keep: at once by throwing, or by `refuse` before it posts.
   */
  protected stage(
    _mutationId: string,
    _path: string,
    _args: Record<string, unknown>,
    _refuse: (error: Error) => void,
  ): void {}

  protected unstage(_mutationId: string): void {}

  /**
   * Keeps a mutation that may already have run, as an ended page's frame carried under its
   * client's receipt: it reaches the next worker sent ({@link Suspended}).
   */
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
    staging?: (refuse: (error: Error) => void) => void,
    sent = false,
  ): Promise<unknown> {
    return new Promise((resolve, reject) => {
      this.ensureOpen();
      const { state } = this;
      if (state.kind === "failed" && !this.carries(state.error, state)) throw state.error;
      const request: WorkerRequest = { ...frame, id: this.nextId++ };
      staging?.((error) => {
        const refused = this.pending.get(request.id);
        if (refused === undefined) return;
        this.forget(refused);
        reject(error);
      });
      const link =
        state.kind === "live" && this.ended(state.link) === undefined ? state.link : undefined;
      const pending: PendingRequest = {
        kept: true,
        link,
        mutationId,
        posted: sent,
        reject,
        request,
        resolve,
      };
      this.pending.set(request.id, pending);
      if (link !== undefined && link === this.serving) this.post(pending);
    });
  }

  protected get serving(): L | undefined {
    const { state } = this;
    return state.kind === "live" && state.link.state.kind === "sent" ? state.link : undefined;
  }

  /** What ended `link`, once it is disposed. */
  protected ended(link: Link): Error | undefined {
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

  upload(url: string, blob: Blob, _options: RunOptions = {}) {
    return this.invoke("upload", [url, blob, {}]);
  }

  readonly schema: Runner["schema"] = { read: () => this.invoke("schema.read", []) };

  readonly rows: Runner["rows"] = {
    read: (table, cursor) => this.invoke("rows.read", [table, cursor, {}]),
    write: (table, id, fields) => this.invoke("rows.write", [table, id, fields, {}]),
    delete: (table, id) => this.invoke("rows.delete", [table, id, {}]),
    clear: () => this.invoke("rows.clear", [{}]),
  };

  /** One trace across worker generations; the worker forwards its spans while anyone listens. */
  readonly trace = new Trace("page", {
    observe: (observed) => {
      this.observed = observed;
      if (this.link) this.observe(this.link);
    },
  });

  readonly changes = this.trace.commits;

  readonly connection = new Signal<ConnectionFrame>({});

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

  /** Lets go of the generation's worker, once its frames reach this runner no more. */
  protected abstract release(link: L, error: Error): void;

  /**
   * Ends the current generation at once, without a closing handshake: a frozen or hidden page,
   * or a generation that already failed.
   */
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

  protected observe(link: L): void {
    void link.ready
      .then(() => this.send(link, { op: "observe", spans: this.observed }))
      .catch(() => undefined);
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

  /** The worker answered the watch's open on `link`: a watch stopped meanwhile is closed now. */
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
      const pending: PendingRequest = {
        kept: false,
        link,
        mutationId: undefined,
        posted: false,
        reject,
        request,
        resolve,
      };
      this.pending.set(request.id, pending);
      if (!queued || link.state.kind === "sent") this.post(pending);
    });
  }

  private post(pending: PendingRequest): void {
    pending.posted = true;
    if (pending.mutationId !== undefined) this.untaken.add(pending);
    try {
      if (pending.link !== undefined) this.deliver(pending.link, pending.request);
    } catch (error) {
      this.forget(pending);
      pending.reject(error);
    }
  }

  /** {@link Taken}: a request no answer will come for leaves what holds the page's answers. */
  private forget(pending: PendingRequest): void {
    this.pending.delete(pending.request.id);
    this.untaken.delete(pending);
    if (pending.link !== undefined) this.catchUp(pending.link);
  }

  /** Resolves with the generation that opened, following a promotion that replaced `link` first. */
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
        each = state.next as L;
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

  /** The generation died: it is let go of, and every watch hears why. */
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

  /**
   * Ends the generation: every request still waiting on it settles, a posted mutation as
   * indeterminate, since the worker may have run it, unless the next generation takes it
   * ({@link Suspended}).
   */
  private dispose(link: L, error: Error, carry: boolean, moved: boolean): void {
    link.state = { kind: "ended", error };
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

  /**
   * A rejection decides nothing but an unposted call the page's own close settles: a posted one
   * may have run, so its frame stays for whoever next holds its client ({@link Stranded}).
   */
  private reject(pending: PendingRequest, error: Error, carried: boolean): void {
    this.forget(pending);
    if (
      pending.mutationId !== undefined &&
      !pending.posted &&
      error instanceof EmbeddedError &&
      error.code === "EMBEDDED_CLOSED"
    )
      this.unstage(pending.mutationId);
    pending.reject(
      pending.mutationId !== undefined && pending.posted ? new IndeterminateMutationError() : error,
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
      install.posted = true;
      held.push({ request: install.request, sent: false });
    }
    for (const pending of this.pending.values()) {
      const { op } = pending.request;
      if (pending.link !== link || !(pending.kept || op === "reset" || op === "call")) continue;
      held.push({ request: pending.request, sent: pending.posted });
      pending.posted = true;
      if (pending.mutationId !== undefined) this.untaken.add(pending);
    }
    return held;
  }

  /** The init is posted: the install an init did not carry (`fresh` given), then all queued. */
  protected sent(link: L, fresh?: boolean): void {
    if (fresh !== undefined) {
      this.adopt(link);
      const install = this.reinstall(link, fresh);
      if (install !== undefined) this.post(install);
    }
    if (link.state.kind === "unsent") link.state = { kind: "sent" };
    for (const pending of this.pending.values())
      if (pending.link === link && !pending.posted) this.post(pending);
  }

  /** {@link Tokens} */
  private reinstall(link: L, fresh: boolean): PendingRequest | undefined {
    if (this.installed === undefined) return undefined;
    const waiting = this.reinstalled ?? Promise.withResolvers<void>();
    this.reinstalled = undefined;
    return this.installation(link, fresh || !this.installed.taken, waiting);
  }

  private installation(
    link: L,
    fresh: boolean,
    waiting: PromiseWithResolvers<void>,
  ): PendingRequest {
    const installed = this.installed;
    const request: WorkerRequest = {
      fresh,
      id: this.nextId++,
      op: "install",
      source: installed?.source !== undefined,
    };
    const pending: PendingRequest = {
      kept: false,
      link,
      mutationId: undefined,
      posted: false,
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

  /**
   * Takes another client for this page, its old one's mutations leaving its runner: whoever carries
   * the old client answers them, each settled by the outcome here ({@link Carried}).
   */
  protected rotate(): Map<string, { resolve(value: unknown): void; reject(error: unknown): void }> {
    const old = `${this.client}:`;
    this.client = randomId("client");
    const orphans = new Map<
      string,
      { resolve(value: unknown): void; reject(error: unknown): void }
    >();
    const links = new Set<Link>();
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

  /** Settles every request no worker holds, asked before `before` when it is given. */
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

  /** The runner whose page's provider holds the replication session, if any does. */
  protected owned(_runner: string | undefined): void {}

  protected get acknowledges(): boolean {
    return false;
  }

  /** The worker attached to a term. */
  protected attached(): void {}

  /** The page set `source`, none to sign out: the calls after it run as whom it yields. */
  protected installing(_source: AuthSource | undefined): void {}

  /** The installed source yielded `token`, which the worker is handed in this task. */
  protected tokened(_token: string | null): void {}

  /** The token source the page set last. */
  protected get source(): AuthSource | undefined {
    return this.installed?.source;
  }

  /** A coordinator of this page heard a term fenced at `fence`. */
  protected fenced(_fence: string): void {}

  /** The core asks this page to tell it once `client` ended, its frames carried. */
  protected attend(_client: string): void {}

  /** The worker holds its own lock from now until it dies, where a lock tells its death. */
  protected leased(_link: L): void {}

  /**
   * Posts `request` to `link`'s worker carrying the mutations the page acknowledges to it
   * ({@link Receipt}): no frame of its own tells the worker of an answer taken.
   */
  protected deliver(link: Link, request: WorkerRequest): void {
    const { acknowledged } = link;
    link.acknowledged = undefined;
    link.port.postMessage(acknowledged === undefined ? request : { ...request, acknowledged });
  }

  /**
   * Lands what the worker posted, a transition's frames in their order; each mutation they decided
   * is acknowledged by the page's next frame to that worker ({@link Receipt}).
   */
  protected receive(link: L, message: WorkerResponse): void {
    switch (message.op) {
      case "frames":
        for (const frame of message.frames) this.receive(link, frame);
        return;
      case "result": {
        const decided = this.settle(link, message.id, message.error, message.result);
        if (decided !== undefined && this.acknowledges) (link.acknowledged ??= []).push(decided);
        return;
      }
      case "landed":
      case "watches":
        if (this.awaits(link)) this.behind.push({ link, message });
        else this.heard([message]);
        return;
      case "taken": {
        const pending = this.pending.get(message.id);
        if (pending !== undefined) this.untaken.delete(pending);
        return this.catchUp(link);
      }
      case "span":
        return this.trace.publish(message.span);
      case "connection":
        return this.connection.write(message.frame);
      case "auth":
        return this.answerAuth(link, message);
      case "identity":
        return this.installed?.source?.change(message.authenticated);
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

  /**
   * An answer that decides its call (its result, or its run's own error) removes its frame, and only
   * then is acknowledged, its mutation's id answered; one that decides nothing (closed,
   * indeterminate, a runtime's or a store's failure) keeps both ({@link Stranded}).
   */
  private settle(
    link: L,
    id: number,
    error: SerializedError | undefined,
    result: unknown,
  ): string | undefined {
    const pending = this.pending.get(id);
    if (!pending) return undefined;
    this.pending.delete(id);
    this.untaken.delete(pending);
    this.catchUp(link);
    const failure = error === undefined ? undefined : deserializeError(error);
    const decided = pending.mutationId !== undefined && PortRunner.decides(failure);
    if (decided && pending.mutationId !== undefined) this.unstage(pending.mutationId);
    if (failure !== undefined) pending.reject(failure);
    else pending.resolve(result);
    return decided ? pending.mutationId : undefined;
  }

  private static decides(failure: Error | undefined): boolean {
    if (failure === undefined) return true;
    const code = failure instanceof EmbeddedError ? failure.code : undefined;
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

  /** {@link Receipt}: the mutations whose receipts must stay, which `keep` names. */
  protected awaited(): string[] {
    const mutationIds: string[] = [];
    for (const { mutationId } of this.pending.values())
      if (mutationId !== undefined) mutationIds.push(mutationId);
    return mutationIds;
  }

  /** A `keep` names every receipt that stays, so it acknowledges whatever answers the page took. */
  private sweep(link: L): void {
    link.acknowledged = undefined;
    link.port.postMessage({ id: this.nextId++, mutationIds: this.awaited(), op: "keep" });
  }

  /** {@link Taken}: whether a mutation `link` carries may be missing from what it posts now. */
  private awaits(link: Link): boolean {
    for (const pending of this.untaken) if (pending.link === link) return true;
    return false;
  }

  /** {@link Taken}: hands the page what `link` posted while it held, once nothing it carries is untaken. */
  private catchUp(link: Link): void {
    if (this.behind.length === 0 || this.awaits(link)) return;
    const caught = this.behind.filter((each) => each.link === link);
    this.behind = this.behind.filter((each) => each.link !== link);
    this.heard(caught.map(({ message }) => message));
  }

  /** Lands what the worker posted: the landing the page names next, and its watches' answers. */
  private heard(messages: readonly Heard[]): void {
    const answers: WatchAnswer[] = [];
    for (const message of messages) {
      if (message.landed !== undefined) this.landed = message.landed;
      if (message.op === "watches") answers.push(...message.answers);
    }
    if (answers.length > 0) this.land(answers);
  }

  /**
   * Lands transitions' answers in their watches, which hear them once all have landed, each its
   * last: held transitions land together, and a watch hears none of the answers before its last.
   */
  private land(answers: readonly WatchAnswer[]): void {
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
    transition.end(undefined);
  }

  protected drop(watchId: number, watch: Watch): void {
    watch.state = "stopped";
    this.watches.delete(watchId);
  }

  /**
   * A patch that misses its path keeps the last answer and opens the watch again for a whole one
   * ({@link Unheld}), answering whether it landed.
   */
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

  /**
   * Answers a token request from the source the page set now. A request the core made of a
   * source since replaced is answered from the new one, which the core lets go of unread. Each
   * request is answered once, by its id: with the token, or the source's failure.
   */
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
          if (source === this.installed?.source) this.tokened(token);
          answer({ authRequestId, op: "auth", token });
        },
        (error) => answer({ authRequestId, error: serializeError(error), op: "auth" }),
      );
  }
}
