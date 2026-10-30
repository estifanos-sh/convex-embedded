import type {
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
import { EmbeddedClosedError, EmbeddedError, IndeterminateMutationError } from "../lib/error";
import { Signal } from "../lib/signal";
import { Transition } from "../lib/transition";
import { Trace } from "../client/trace";
import { Patch, type WatchPatch } from "../client/patch";
import type { Unheld } from "../../../../docs/spec/queries/watches.yaml";
import {
  deserializeError,
  serializeError,
  type SerializedError,
  type WatchAnswer,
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
  started: boolean;
  stopped: boolean;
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
 * `invoke(path, args)` under its own path, each subscription is one of the core's subscribers, and
 * the worker's token requests are answered from `auth`. How a generation starts and ends is the
 * host's: its subclass spawns links and lets go of them.
 */
export abstract class PortRunner<L extends Link = Link> implements EmbeddedRunner {
  state: "active" | "suspended" | "closed" = "active";
  readonly local = { configured: false };
  protected link: L | undefined;
  /** What ended the current generation, when it was not a suspension. */
  protected error: Error | undefined;
  protected nextId = 1;
  private nextWatchId = 1;
  protected observed = false;
  private readonly pending = new Map<number, PendingRequest>();
  protected readonly watches = new Map<number, Watch>();
  /**
   * The token source the page set last, none for a clear, which answers the worker's token
   * requests and which a worker that replaces the one it told is told; unset before the first.
   */
  private installed: { source: AuthSource | undefined } | undefined;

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
    set: async (source) => {
      this.installed = { source };
      const link = this.current();
      await link.ready;
      await this.request(link, { fresh: true, op: "install", source: source !== undefined });
    },
  };

  flush(): Promise<void> {
    return this.invoke("flush", []);
  }

  hosted(name: string) {
    return this.invoke("hosted", [name]);
  }

  query(ref: FunctionReference, args: Record<string, unknown> = {}, _options: RunOptions = {}) {
    return this.invoke("query", [functionName(ref), args, {}]);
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
      { mutationId: options.mutationId ?? `${this.current().runnerId}:${this.nextId++}` },
    ]);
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
      started: false,
      stopped: false,
    };
    this.watches.set(watchId, watch);
    if (this.link && this.state === "active") this.startWatch(this.link, watchId, watch);
    return () => {
      if (watch.stopped) return;
      this.drop(watchId, watch);
      if (this.link && watch.started) this.closeWatch(this.link, watchId);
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
    watch.started = false;
    void link.ready
      .then(async () => {
        if (watch.stopped || this.link !== link) return;
        watch.started = true;
        await this.request(link, {
          args: watch.args,
          name: watch.name,
          op: "watch.open",
          watchId,
        });
        if (watch.stopped && this.link === link) this.closeWatch(link, watchId);
      })
      .catch((error: unknown) => {
        if (this.link !== link) return;
        this.drop(watchId, watch);
        callSafely(() => watch.onError(error));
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
      if (!watch.stopped) callSafely(() => watch.onError(error));
    }
    this.watches.clear();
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

  /** The runner whose page's provider holds the replication session, if any does. */
  protected owned(_runner: string | undefined): void {}

  /** The worker holds its own lock from now until it dies, where a lock tells its death. */
  protected leased(_link: L): void {}

  protected receive(link: L, message: WorkerResponse): void {
    switch (message.op) {
      case "result":
        return this.settle(message.id, message.error, message.result);
      case "watches":
        return this.land(message.answers);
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

  /** Lands a transition's answers in their watches, which hear them once all have landed. */
  private land(answers: readonly WatchAnswer[]): void {
    const transition = new Transition();
    const info: WatchUpdateInfo = { transition };
    for (const answer of answers) {
      const watch = this.watches.get(answer.watchId);
      if (watch === undefined || watch.stopped) continue;
      if ("error" in answer) {
        const error = deserializeError(answer.error);
        callSafely(() => watch.onError(error, info));
      } else if ("patch" in answer) this.patch(answer.watchId, watch, answer.patch, info);
      else {
        watch.lastValue = answer.value;
        callSafely(() => watch.callback(answer.value, info));
      }
    }
    transition.end(undefined);
  }

  protected drop(watchId: number, watch: Watch): void {
    watch.stopped = true;
    this.watches.delete(watchId);
  }

  /** A patch that misses its path keeps the last answer and opens the watch again for a whole one ({@link Unheld}). */
  private patch(watchId: number, watch: Watch, patch: WatchPatch, info: WatchUpdateInfo): void {
    let value: unknown;
    try {
      value = Patch.apply(watch.lastValue, patch);
    } catch {
      if (watch.lastValue !== undefined && this.link && this.state === "active")
        this.startWatch(this.link, watchId, watch);
      return;
    }
    watch.lastValue = value;
    callSafely(() => watch.callback(value, info));
  }

  /**
   * Hands a new generation of the worker the source this page set, which the one it replaces
   * knew: `fresh` when this page's provider held the replication session there.
   */
  protected reinstate(link: L, fresh: boolean): void {
    const installed = this.installed;
    if (installed === undefined) return;
    void link.ready
      .then(() =>
        this.request(link, { fresh, op: "install", source: installed.source !== undefined }),
      )
      .catch(() => undefined);
  }

  /**
   * Answers a token request from the source the page set now. A request the core made of a
   * source since replaced is answered from the new one, which the core lets go of unread. Each
   * request is answered once, by its id: with the token, or the source's failure.
   */
  private answerAuth(link: L, request: Extract<WorkerResponse, { op: "auth" }>): void {
    const { authRequestId, forceRefreshToken } = request;
    const answer = (frame: Frame) =>
      link.port.postMessage({
        ...frame,
        id: this.nextId++,
      } satisfies WorkerRequest);
    const source = this.installed?.source;
    void Promise.resolve()
      .then(async () => (await source?.token(forceRefreshToken)) ?? null)
      .then(
        (token) => answer({ authRequestId, op: "auth", token }),
        (error) => answer({ authRequestId, error: serializeError(error), op: "auth" }),
      );
  }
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
