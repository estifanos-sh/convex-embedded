import type { Handoff, Runner, RunnerCall, RunnerPath, Standing } from "../runtime/runner";
import type { RunMutationOptions } from "../runtime/mutation";
import type { RunOptions } from "../runtime/execute";
import type { Committed, StopOnUpdate } from "../runtime/watch";
import { functionName } from "../runtime/service";
import { failed, type ConnectionFrame } from "../runtime/connection";
import type { EmbeddedRunner } from "../runtime/client";
import type { AuthSource } from "../storage/types";
import type { FunctionReference } from "../runtime/functions";
import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvariantError,
  IndeterminateMutationError,
} from "../lib/error";
import { Signal } from "../lib/signal";
import { Trace } from "../runtime/trace";
import { Patch, type WatchPatch } from "../runtime/patch";
import { Value } from "../runtime/value";
import {
  deserializeError,
  serializeError,
  type SerializedError,
  type WorkerRequest,
  type WorkerResponse,
} from "./protocol";

/** Where a page posts its frames: the worker it runs over. */
export interface Port {
  postMessage(message: WorkerRequest): void;
}

/** One worker generation as the page holds it: its port, its runner id, and its open. */
export interface Link {
  /** What ended the generation, once it is disposed. */
  ended?: Error;
  ready: Promise<void>;
  readonly runnerId: string;
  readonly port: Port;
}

interface PendingRequest {
  reject(error: unknown): void;
  link: Link;
  request: WorkerRequest;
  resolve(value: unknown): void;
}

interface Subscriber {
  callback(value: unknown): void;
  onError(error: unknown): void;
}

/**
 * One query the page watches across its worker, however many of the page's subscribers ask for
 * it: each answer crosses once and is handed to every subscriber here.
 */
export interface Watch {
  args: Record<string, unknown>;
  key: string;
  lastValue: unknown;
  /** Whether the watch has answered: its first answer stands whatever sequence it was read at. */
  answered?: boolean;
  /** The error the worker last answered, which a subscriber joining since hears. */
  failed?: { error: unknown };
  name: string;
  options: RunOptions;
  started: boolean;
  stopped: boolean;
  subscribers: Set<Subscriber>;
}

export type Frame = WorkerRequest extends infer R
  ? R extends WorkerRequest
    ? Omit<R, "id">
    : never
  : never;

const mutation = (request: WorkerRequest): boolean =>
  request.op === "call" && request.path === "mutation";

/**
 * The runner a page holds over the worker that runs its store, on every host that runs the device
 * in a worker (a browser page, Node's or Bun's main thread): every method crosses as
 * `invoke(path, args)` under its own path, one watch per query is shared by its subscribers, and
 * the worker's token requests are answered from `auth`. How a generation starts and ends is the
 * host's: its subclass spawns links and lets go of them.
 */
export abstract class PortRunner<L extends Link = Link> implements EmbeddedRunner {
  state: "active" | "suspended" | "closed" = "active";
  readonly local = { configured: false };
  protected link: L | undefined;
  /** What ended the current generation, when it was not a suspension. */
  protected error: Error | undefined;
  protected uncertain: IndeterminateMutationError | undefined;
  protected nextId = 1;
  private nextWatchId = 1;
  protected observed = false;
  /** Whether the worker opened its store in memory, which dies with it. */
  protected memory = false;
  private readonly pending = new Map<number, PendingRequest>();
  protected readonly watches = new Map<number, Watch>();
  /** The id of the watch each query is shared under, by name, arguments and provider. */
  protected readonly shared = new Map<string, number>();
  /** The commit of the newest mutation resolved here: no later answer is read before it. */
  private written: Committed | undefined;
  /** What answers the worker's token requests, by the page's number for the provider. */
  private readonly sources = new Map<number, AuthSource>();
  /** The provider just replaced, which the worker may still report signed out. */
  private retired: AuthSource | undefined;
  private retiredProvider = 0;
  /** The provider the page installed last, which a worker that replaces the one it told is told. */
  private installed: { hosted: boolean; provider: number; source: boolean } | undefined;

  /**
   * One port call, answered by the worker's runner. The frame around the result crossed the
   * worker boundary typed by this build; the value inside is the port's own. It settles by its
   * answer or by its worker's end, however long it takes; a mutation posted to the worker settles
   * indeterminate when the worker ends unanswered, since the worker may have run it.
   */
  async invoke<P extends RunnerPath>(
    path: P,
    args: RunnerCall<P>["args"],
  ): Promise<RunnerCall<P>["result"]> {
    const link = this.current();
    await link.ready;
    const result = await this.request(link, { args, op: "call", path });
    return result as RunnerCall<P>["result"];
  }

  readonly identity: Runner["identity"] = {
    read: () => this.invoke("identity.read", []),
    install: async (provider, source, replaces, hosted) => {
      this.retired = undefined;
      if (replaces !== undefined) {
        this.retired = this.sources.get(replaces);
        this.retiredProvider = replaces;
        this.sources.delete(replaces);
      }
      if (source !== undefined) this.sources.set(provider, source);
      this.installed = { hosted, provider, source: source !== undefined };
      const link = this.current();
      await link.ready;
      await this.request(link, {
        hosted,
        op: "install",
        provider,
        source: source !== undefined,
        ...(replaces === undefined ? {} : { replaces }),
      });
    },
  };

  readonly remote = {
    identity: {
      read: () => this.invoke("remote.identity.read", []),
      claim: (standing: Standing, provider: number) =>
        this.invoke("remote.identity.claim", [standing, provider]),
    },
    handoff: new Signal<Handoff | undefined>(undefined),
    scope: { write: () => this.invoke("remote.scope.write", []) },
  };

  flush(): Promise<void> {
    return this.invoke("flush", []);
  }

  route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
    options: RunOptions = {},
  ) {
    return this.invoke("route", [functionName(ref), args, kind, provided(options)]);
  }

  query(ref: FunctionReference, args: Record<string, unknown> = {}, options: RunOptions = {}) {
    return this.invoke("query", [functionName(ref), args, provided(options)]);
  }

  async mutation(
    ref: FunctionReference,
    args: Record<string, unknown> = {},
    options: RunMutationOptions = {},
  ): Promise<unknown> {
    const name = functionName(ref);
    return await this.invoke("mutation", [
      name,
      args,
      {
        ...provided(options),
        mutationId: options.mutationId ?? `${this.current().runnerId}:${this.nextId++}`,
        ...(options.pushCall === undefined ? {} : { pushCall: options.pushCall }),
      },
    ]);
  }

  action(ref: FunctionReference, args: Record<string, unknown> = {}, options: RunOptions = {}) {
    return this.invoke("action", [functionName(ref), args, provided(options)]);
  }

  upload(url: string, blob: Blob, options: RunOptions = {}) {
    return this.invoke("upload", [url, blob, provided(options)]);
  }

  readonly schema: Runner["schema"] = { read: () => this.invoke("schema.read", []) };

  readonly rows: Runner["rows"] = {
    read: (table, cursor, options = {}) =>
      this.invoke("rows.read", [table, cursor, provided(options)]),
    write: (table, id, fields, options = {}) =>
      this.invoke("rows.write", [table, id, fields, provided(options)]),
    delete: (table, id, options = {}) => this.invoke("rows.delete", [table, id, provided(options)]),
    clear: (options = {}) => this.invoke("rows.clear", [provided(options)]),
  };

  /** One trace across worker generations; the worker forwards its spans while anyone listens. */
  readonly trace = new Trace("page", {
    observe: (observed) => {
      this.observed = observed;
      if (this.link) this.observe(this.link);
    },
  });

  readonly changes = this.trace.commits;

  readonly turns = new Signal<number>(0);

  readonly connection = new Signal<ConnectionFrame>({});

  get durable(): boolean {
    return !this.memory;
  }

  invalidate(): void {}

  rerun(): void {}

  watch(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: (value: unknown) => void,
    onError: (error: unknown) => void = () => undefined,
    options: RunOptions = {},
  ): StopOnUpdate {
    this.ensureOpen();
    const name = functionName(ref);
    const key = JSON.stringify({
      args: Value.json(Value.object(args, 1)),
      name,
      provider: options.provider ?? null,
    });
    const subscriber: Subscriber = { callback, onError };
    const sharedId = this.shared.get(key);
    let watchId = sharedId ?? 0;
    let watch = sharedId === undefined ? undefined : this.watches.get(sharedId);
    if (watch === undefined) {
      watchId = this.nextWatchId++;
      watch = {
        args,
        key,
        lastValue: undefined,
        name,
        options,
        started: false,
        stopped: false,
        subscribers: new Set([subscriber]),
      };
      this.watches.set(watchId, watch);
      this.shared.set(key, watchId);
      if (this.link && this.state === "active") this.startWatch(this.link, watchId, watch);
    } else {
      const joined = watch;
      joined.subscribers.add(subscriber);
      queueMicrotask(() => {
        if (!joined.subscribers.has(subscriber) || joined.stopped) return;
        if (joined.failed !== undefined) callSafely(() => onError(joined.failed?.error));
        else if (joined.answered === true) callSafely(() => callback(joined.lastValue));
      });
    }
    const held = watch;
    const id = watchId;
    return () => {
      if (!held.subscribers.delete(subscriber) || held.subscribers.size > 0) return;
      this.drop(id, held);
      if (this.link && held.started) this.closeWatch(this.link, id);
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
  protected terminate(error: Error): void {
    const link = this.link;
    this.link = undefined;
    if (link) this.dispose(link, error);
  }

  protected observe(link: L): void {
    void link.ready
      .then(() => this.send(link, { op: "observe", spans: this.observed }))
      .catch(() => undefined);
  }

  protected startWatch(link: L, watchId: number, watch: Watch): void {
    watch.lastValue = undefined;
    watch.failed = undefined;
    watch.started = false;
    void link.ready
      .then(async () => {
        if (watch.stopped || this.link !== link) return;
        watch.started = true;
        await this.request(link, {
          args: watch.args,
          name: watch.name,
          op: "watch.open",
          ...(watch.options.provider === undefined ? {} : { provider: watch.options.provider }),
          watchId,
        });
        if (watch.stopped && this.link === link) this.closeWatch(link, watchId);
      })
      .catch((error: unknown) => {
        if (this.link !== link) return;
        this.drop(watchId, watch);
        this.fan(watch, (subscriber) => subscriber.onError(error));
      });
  }

  protected closeWatch(link: L, watchId: number): void {
    void link.ready
      .then(() => this.send(link, { op: "watch.close", watchId }))
      .catch(() => undefined);
  }

  protected send(link: L, frame: Frame): Promise<unknown> {
    return this.request(link, frame);
  }

  protected request(link: L, frame: Frame): Promise<unknown> {
    if (link.ended) return Promise.reject(link.ended);
    return new Promise((resolve, reject) => {
      const request: WorkerRequest = { ...frame, id: this.nextId++ };
      const pending: PendingRequest = { link, reject, request, resolve };
      this.pending.set(request.id, pending);
      try {
        link.port.postMessage(request);
      } catch (error) {
        this.pending.delete(request.id);
        reject(error);
      }
    });
  }

  protected current(): L {
    this.ensureOpen();
    if (this.error) throw this.error;
    if (!this.link || this.state !== "active") {
      throw new EmbeddedError("EMBEDDED_RUNTIME", "ConvexEmbeddedClient runtime is suspended.");
    }
    return this.link;
  }

  protected ensureOpen(): void {
    if (this.state === "closed") throw new EmbeddedClosedError();
  }

  /** The generation died: it is let go of, and every watch hears why. */
  protected fail(link: L, error: Error): void {
    if (this.link !== link) return;
    this.error = error;
    this.terminate(error);
    for (const watch of this.watches.values()) {
      if (watch.stopped) continue;
      this.fan(watch, (subscriber) => subscriber.onError(error));
    }
    this.watches.clear();
    this.shared.clear();
  }

  /**
   * Ends the generation: every request still waiting on it settles, a posted mutation as
   * indeterminate, since the worker may have run it.
   */
  protected dispose(link: L, error: Error): void {
    link.ended = error;
    this.release(link, error);
    for (const [id, pending] of this.pending) {
      if (pending.link !== link) continue;
      this.pending.delete(id);
      pending.reject(mutation(pending.request) ? new IndeterminateMutationError() : error);
    }
  }

  /** The leader of the term a frame came from, where pages share one store through it. */
  protected lead(_leader: string | undefined): void {}

  /** The page whose claim holds the session of `leader`'s term, where pages share one store. */
  protected owned(_leader: string, _runner: string | undefined): void {}

  /** The worker holds its own lock from now until it dies, where a lock tells its death. */
  protected leased(_link: L): void {}

  protected receive(link: L, message: WorkerResponse): void {
    switch (message.op) {
      case "result":
        if (message.at !== undefined) this.write(message.at);
        return this.settle(message.id, message.error, message.result);
      case "watch.value":
        if (this.stale(message.watchId, message.at)) return;
        return this.deliver(message.watchId, message.value);
      case "watch.patch":
        if (this.stale(message.watchId, message.at)) return;
        return this.patch(message.watchId, message.patch);
      case "watch.error": {
        const watch = this.watches.get(message.watchId);
        if (watch === undefined || watch.stopped) return;
        const error = deserializeError(message.error);
        watch.failed = { error };
        this.fan(watch, (subscriber) => subscriber.onError(error));
        return;
      }
      case "span":
        return this.trace.publish(message.span);
      case "connection": {
        this.lead(message.frame.fence?.incarnation);
        const local = message.frame.local;
        if (local?.status === "ready" && !local.durable) this.memory = true;
        this.connection.write(message.frame);
        if (message.frame.turned === true) this.turns.write(this.turns.get() + 1);
        const replication = message.frame.replication;
        if (
          replication?.status === "error" &&
          replication.error.code === "EMBEDDED_COMMIT_INDETERMINATE"
        ) {
          const error = new IndeterminateMutationError(replication.error.message);
          this.uncertain = error;
          this.connection.write(failed(error));
          this.fail(link, error);
        }
        return;
      }
      case "auth":
        return this.answerAuth(link, message);
      case "identity":
        return (
          this.sources.get(message.provider) ??
          (message.provider === this.retiredProvider ? this.retired : undefined)
        )?.change(message.authenticated);
      case "owner":
        return this.owned(message.leader, message.runner);
      case "leased":
        return this.leased(link);
      case "terminal":
        return this.fail(link, deserializeError(message.error));
    }
  }

  private settle(id: number, error: SerializedError | undefined, result: unknown): void {
    const pending = this.pending.get(id);
    if (!pending) return;
    this.pending.delete(id);
    if (error) pending.reject(deserializeError(error));
    else pending.resolve(result);
  }

  /**
   * Whether an answer was read before a write this page already saw resolve. The worker posts every
   * answer a write changed before that write's result, so one arriving after it is a broken
   * ordering: the watch fails rather than show what the write replaced.
   */
  private stale(watchId: number, at: Committed | undefined): boolean {
    const watch = this.watches.get(watchId);
    const written = this.written;
    if (!watch?.answered || at === undefined || written === undefined) return false;
    // Another runtime over the store counts its own sequence; its answers follow what it read.
    if (at.run !== written.run || at.seq >= written.seq) return false;
    if (!watch.stopped) {
      const error = new EmbeddedInvariantError(
        `A watch answer read at commit ${at.seq} arrived after a write committed at ${written.seq}.`,
      );
      this.fan(watch, (subscriber) => subscriber.onError(error));
    }
    return true;
  }

  private write(at: Committed): void {
    const written = this.written;
    if (written === undefined || written.run !== at.run || written.seq < at.seq) this.written = at;
  }

  private deliver(watchId: number, value: unknown): void {
    const watch = this.watches.get(watchId);
    if (!watch || watch.stopped) return;
    watch.answered = true;
    watch.failed = undefined;
    watch.lastValue = value;
    this.fan(watch, (subscriber) => subscriber.callback(value));
  }

  /** Takes a watch out of the page's watches and the query's share. */
  protected drop(watchId: number, watch: Watch): void {
    watch.stopped = true;
    this.watches.delete(watchId);
    if (this.shared.get(watch.key) === watchId) this.shared.delete(watch.key);
  }

  /** Hands an answer to each subscriber; one that throws keeps it from none of the others. */
  private fan(watch: Watch, call: (subscriber: Subscriber) => void): void {
    for (const subscriber of Array.from(watch.subscribers)) callSafely(() => call(subscriber));
  }

  private patch(watchId: number, patch: WatchPatch): void {
    const watch = this.watches.get(watchId);
    if (!watch || watch.stopped) return;
    try {
      const value = Patch.apply(watch.lastValue, patch);
      watch.answered = true;
      watch.failed = undefined;
      watch.lastValue = value;
      this.fan(watch, (subscriber) => subscriber.callback(value));
    } catch (error) {
      this.fan(watch, (subscriber) => subscriber.onError(error));
    }
  }

  /**
   * Hands a new generation of the worker the provider this page installed: the one it replaces
   * knew nothing of it.
   */
  protected reinstate(link: L): void {
    const installed = this.installed;
    if (installed === undefined) return;
    void link.ready
      .then(() => this.request(link, { op: "install", ...installed }))
      .catch(() => undefined);
  }

  /**
   * Answers a token request from the provider it names, and refuses one for a provider the page
   * has since replaced: a session authenticates only as the identity it was started for, so the
   * writes its partition holds are never pushed under the next. Each request is answered once, by
   * its id: with the token, the provider's failure, or `replaced`.
   */
  private answerAuth(link: L, request: Extract<WorkerResponse, { op: "auth" }>): void {
    const { authRequestId, forceRefreshToken, provider } = request;
    const answer = (frame: Frame) =>
      link.port.postMessage({
        ...frame,
        id: this.nextId++,
      } satisfies WorkerRequest);
    const source = this.sources.get(provider);
    if (source === undefined) {
      answer({ authRequestId, op: "auth", replaced: true });
      return;
    }
    void Promise.resolve()
      .then(async () => await source.token(forceRefreshToken))
      .then(
        (token) =>
          answer(
            this.sources.get(provider) === source
              ? { authRequestId, op: "auth", provider, token }
              : { authRequestId, op: "auth", replaced: true },
          ),
        (error) => answer({ authRequestId, error: serializeError(error), op: "auth" }),
      );
  }
}

/** The options a call crosses with: the token provider it was made as, when it was made as one. */
function provided(options: { provider?: number }): { provider?: number } {
  return options.provider === undefined ? {} : { provider: options.provider };
}

/** `error` as an `Error`, typed when it was not one. */
export function asError(error: unknown): Error {
  return error instanceof Error ? error : new EmbeddedError("EMBEDDED_RUNTIME", String(error));
}

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}
