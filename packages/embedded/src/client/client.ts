import { Value as RuntimeValue } from "./value";
import type { Value } from "convex/values";
import type {
  ArgsAndOptions,
  FunctionArgs,
  FunctionReference,
  FunctionReference_future,
  FunctionReturnType,
  OptionalRestArgs,
} from "convex/server";
import type {
  AuthTokenFetcher,
  BaseConvexClientOptions,
  ConnectionState,
  QueryOptions,
} from "convex/browser";
import type { ConvexReactClient, MutationOptions, Watch, WatchQueryOptions } from "convex/react";
import type { FunctionReference as RuntimeReference } from "./functions";
import { functionName, pinned } from "./service";
import type { Report, Runner } from "./runner";
import type { KeysReport } from "../storage/call";
import type { AuthSource, UploadBody } from "../storage/types";
import type { StopOnUpdate } from "./watch";
import type { Transition } from "../lib/transition";
import { Queries, type QuerySource } from "./queries";
import { Claims } from "./claims";
import { Update, type Unsubscribe } from "./update";
import type { QueryWatch } from "./query-watch";
import { Lines } from "./lines";
import { Logger, type ConvexLogger } from "./logger";
import {
  EMBEDDED_LOCAL_REFERENCE,
  LOCAL_UNCONFIGURED_ERROR,
  Registration,
} from "../local/registration";
import {
  EmbeddedClosedError,
  EmbeddedInvalidArgumentError,
  EmbeddedInvariantError,
  EmbeddedUnsupportedError,
  EmbeddedOfflineError,
  reportListenerError,
  StoreHeldError,
} from "../lib/error";
import { DeploymentUrl } from "../lib/deployment";
import { handle } from "./handle";
import { OtelMirror, type OpenTelemetry } from "./otel";
import { Signal, type Source } from "../lib/signal";
import {
  connectionError,
  IDLE_SESSION,
  type ConnectionFrame,
  type EmbeddedConnectionError,
  type EmbeddedConnectionState,
  type PausedState,
  type PeersState,
  type ProtocolState,
  type SessionState,
} from "./connection";
import type { Peers } from "../storage/peer";
import { Reported } from "./reported";
import type { Refetch } from "../../../../docs/spec/sync/auth/switch.yaml";
import type { Admitted } from "../../../../docs/spec/runtime/kernel.yaml";
import type { Observed } from "../../../../docs/spec/sync/peers.yaml";
import type { Experimental } from "../../../../docs/spec/queries/pagination.yaml";
import type { Online } from "../../../../docs/spec/queries/watches.yaml";
import type { Plain } from "../../../../docs/spec/mutations/optimistic.yaml";
import type { Stranded } from "../../../../docs/spec/runtime/tabs.yaml";
import type { Logged } from "../../../../docs/spec/mutations/settlement.yaml";
import type {
  Convex,
  Facts,
  Failed,
  Inflight,
  Paused,
  Protocol,
} from "../../../../docs/spec/sync/status.yaml";
import type { Waits } from "../../../../docs/spec/storage/opfs.md";
import type { Clear } from "../../../../docs/spec/sync/auth/partitions.yaml";
import type { Client } from "../../../../docs/spec/storage/lifecycle.yaml";
import type {
  Acted,
  Closed,
  Console,
  Copied,
  Detached,
  Erased,
  Flushed,
  Internal,
  Mirrored,
  Mutated,
  Opened,
  Persisted,
  Presented,
  Queried,
  Reports,
  Revived,
  Sides,
  Signed,
  Surface,
  Traced,
  Uploaded,
  Watched,
} from "../../../../docs/spec/runtime/client.yaml";
import type { Signal as Observable } from "../../../../docs/engineering/shape.yaml";
import type { Prewarm, Socket } from "../../../../docs/spec/errors/unsupported.yaml";
import { Trace, type Attributes, type Span, type SpanEvent, type SpanFailure } from "./trace";
import { KEYS } from "../runtime/keys";
import { Invites } from "./invites";
import { Subscription } from "../lib/subscription";
import { UnsavedPrompt } from "./unsaved";

/** {@link Presented} */
const INVITE = `${KEYS}:invite`;

/** {@link Traced} */
export type EmbeddedSpan = Span;

/** {@link Traced} */
export type EmbeddedSpanEvent = SpanEvent;

/** {@link Traced} */
export type EmbeddedSpanFailure = SpanFailure;

/** {@link Traced} */
export type EmbeddedSpanAttributes = Attributes;

export type { Watch };

/** {@link Surface} */
export interface ConvexEmbeddedRemoteOptions {
  /** {@link Refetch} */
  authRefreshTokenLeewaySeconds?: number | undefined;
  /** {@link Surface} */
  convexClientHeader?: string;
  url: string;
}

/** {@link Opened} */
export interface EmbeddedRunner extends Runner {
  open?(): Promise<void>;
  reset?(): Promise<void>;
  /** {@link Revived} {@link Observable} */
  readonly woken?: Source<number>;
  /** {@link Revived} */
  readonly held?: boolean;
  /** {@link Persisted} */
  readonly persisted: Pick<Signal<boolean>, "get" | "subscribe">;
  forgo?(): void;
}

/** {@link Surface} */
export interface EmbeddedClientOptions {
  /** {@link Surface} {@link Console} */
  convex?: ConvexOptions;
  /** {@link Mirrored} */
  otel?: OpenTelemetry;
  hosted?: ConvexEmbeddedRemoteOptions;
  runner?: EmbeddedRunner;
}

/** {@link Opened} */
export interface ClientState {
  close: () => Promise<void>;
  /** {@link Erased} */
  release: () => Promise<void>;
  runner: Runner;
  /** {@link Persisted} */
  persisted: Pick<Signal<boolean>, "get" | "subscribe">;
}

type FunctionKind = "query" | "mutation" | "action";
/** {@link Surface} */
type Ref<Kind extends FunctionKind> = FunctionReference<Kind> | FunctionReference_future<Kind>;
type QueryReference = Ref<"query">;

/** {@link Socket} */
const REFUSED = {
  webSocketConstructor:
    "the replication socket is opened where the store runs, which a socket made here cannot reach",
  onServerDisconnectError: "the replication session reports its socket's end in its status",
  reportDebugInfoToConvex: "the replication session sends no debug metrics",
  expectAuth: "calls wait for the identity the core admits, not for a first token",
  initialAuthTokenReuse: "the core fetches a token for every connection it authenticates",
} as const satisfies Partial<Record<keyof BaseConvexClientOptions, string>>;

/** {@link Socket} */
export type ConvexOptions = Omit<BaseConvexClientOptions, keyof typeof REFUSED>;

// docs/engineering/lexicon.yaml, Client
/** {@link Surface} */
// oxlint-disable-next-line typescript/no-unsafe-declaration-merging -- docs/spec/runtime/client.yaml, Surface
export interface EmbeddedClient extends ConvexReactClient {}
// oxlint-disable-next-line typescript/no-unsafe-declaration-merging -- docs/spec/runtime/client.yaml, Surface
export class EmbeddedClient implements QuerySource {
  private life: Life = { kind: "unopened" };
  // docs/spec/runtime/client.yaml, Mutated; docs/spec/runtime/client.yaml, Closed
  private readonly inflight = new Set<Promise<void>>();
  private readonly watches = new Set<QueryWatch>();
  protected readonly settings: EmbeddedClientOptions;
  protected readonly hosted: ConvexEmbeddedRemoteOptions | undefined;
  /** {@link Signed} {@link Admitted} */
  private installed: { source: AuthSource | undefined; account: boolean } | undefined;
  /** {@link Signed} */
  private reporting: AuthSource | undefined;
  /** {@link Admitted} */
  private switched = false;
  /** {@link Admitted} */
  private account: string | undefined;
  /** {@link Signed} */
  private installing: Promise<void> = Promise.resolve();
  private readonly state = new Signal<EmbeddedConnectionState>(
    Object.freeze({
      local: Object.freeze({ status: "idle" } as const),
      replication: Object.freeze({ status: "disabled" } as const),
      session: IDLE_SESSION,
      protocol: "current",
      failure: null,
      paused: null,
    }),
    true,
  );
  /** {@link Sides} {@link Convex} */
  private readonly convex = new Signal<ConnectionState>(convexState(IDLE_SESSION), true);
  /** {@link Reports} {@link Observed} */
  private readonly reported = new Reported();
  private readonly keys = new Signal<KeysReport | undefined>(undefined);
  /** {@link Presented} */
  private readonly invites = new Invites();
  private readonly observers: Record<Report, number> = { peers: 0, keys: 0 };
  private readonly protocolState = new Signal<ProtocolState>("current", true);
  private readonly failureState = new Signal<EmbeddedConnectionError | null>(null, true);
  private readonly pausedState = new Signal<PausedState>(null, true);
  /** {@link Signed} */
  private held: string | undefined;
  private readonly queries = new Queries(this);
  private readonly unsaved: UnsavedPrompt;
  private readonly log: ConvexLogger;
  private readonly lines: Lines;
  private restart: Restart = { kind: "idle" };
  /** {@link Traced} */
  protected readonly tracer: Trace = new Trace("client", {
    observe: (observed) => this.forward(observed),
  });
  private forwarding: { runner: EmbeddedRunner; stop: (() => void) | undefined } | undefined;

  /** {@link Traced} */
  readonly trace: { subscribe(listener: (span: Span) => void): () => void } = {
    subscribe: (listener) => this.tracer.subscribe(listener),
  };

  /** {@link Signed} */
  setAuth(
    fetchToken: AuthTokenFetcher,
    onChange?: (isAuthenticated: boolean) => void,
    _onRefreshChange?: (isRefreshing: boolean) => void,
  ): void {
    this.ensureNotClosed();
    this.install(fetchToken, onChange);
  }

  /** {@link Signed} */
  clearAuth(): void {
    this.ensureNotClosed();
    this.install(undefined, undefined);
  }

  /** {@link Signed} */
  getAuth(): { token: string; decoded: Record<string, unknown> } | undefined {
    const token = this.held;
    return token === undefined ? undefined : { token, decoded: Claims.decode(token) ?? {} };
  }

  /** {@link Sides} {@link Inflight} */
  connectionState(): ConnectionState {
    return this.convex.get();
  }

  /** {@link Sides} {@link Surface} */
  subscribeToConnectionState(cb: (connectionState: ConnectionState) => void): () => void {
    return this.listen(this.convex, cb);
  }

  /** {@link Protocol} */
  protocol(): ProtocolState {
    return this.protocolState.get();
  }

  /** {@link Protocol} */
  subscribeToProtocol(cb: (protocol: ProtocolState) => void): () => void {
    return this.listen(this.protocolState, cb);
  }

  /** {@link Sides} {@link Failed} */
  failure(): EmbeddedConnectionError | null {
    return this.failureState.get();
  }

  /** {@link Failed} */
  subscribeToFailure(cb: (failure: EmbeddedConnectionError | null) => void): () => void {
    return this.listen(this.failureState, cb);
  }

  /** {@link Paused} */
  paused(): PausedState {
    return this.pausedState.get();
  }

  /** {@link Paused} */
  subscribeToPaused(cb: (paused: PausedState) => void): () => void {
    return this.listen(this.pausedState, cb);
  }

  /** {@link Reports} {@link Observed} */
  peers(): PeersState | undefined {
    return this.reported.rooms.get();
  }

  /** {@link Reports} */
  subscribeToPeers(cb: (peers: PeersState | undefined) => void): () => void {
    return this.ended ? () => undefined : this.observe("peers", this.reported.rooms.subscribe(cb));
  }

  /** {@link Surface} */
  get url(): string {
    // docs/spec/errors/unsupported.yaml, Url
    if (this.hosted === undefined) throw new EmbeddedOfflineError();
    return this.hosted.url;
  }

  /** {@link Console} */
  get logger(): ConvexLogger {
    return this.log;
  }

  /** {@link Internal} */
  readonly [handle] = {
    connection: {
      get: (): EmbeddedConnectionState => this.state.get(),
      subscribe: (listener: (state: EmbeddedConnectionState) => void): (() => void) =>
        this.listen(this.state, listener),
    },
    upload: (url: string, body: UploadBody, contentType?: string): Promise<{ storageId: string }> =>
      this.upload(url, body, contentType),
    store: {
      schema: () => this.ready((runner) => runner.schema.read()),
      rows: (table: string, cursor: string | null) =>
        this.ready(async (runner) => runner.rows.read(table, cursor)),
      write: (table: string, id: string, fields: Record<string, unknown>) =>
        this.ready(async (runner) => runner.rows.write(table, id, fields)),
      remove: (table: string, id: string) =>
        this.ready(async (runner) => runner.rows.delete(table, id)),
      clear: () => this.clear(),
    },
    // docs/spec/runtime/client.yaml, Reports
    peers: {
      get: (): Peers | undefined => this.reported.peers.get(),
      subscribe: (listener: (peers: Peers | undefined) => void): (() => void) =>
        this.observe("peers", this.reported.peers.subscribe(listener)),
    },
    keys: {
      get: (): KeysReport | undefined => this.keys.get(),
      subscribe: (listener: (keys: KeysReport | undefined) => void): (() => void) =>
        this.observe("keys", this.keys.subscribe(listener)),
    },
    // docs/spec/runtime/client.yaml, Presented
    invites: {
      get: (): string | undefined => this.invites.links.get(),
      subscribe: (listener: (link: string | undefined) => void): (() => void) =>
        this.invites.links.subscribe(listener),
    },
  };

  private listen<T>(signal: Signal<T>, cb: (value: T) => void): () => void {
    return this.ended ? () => undefined : signal.subscribe(cb);
  }

  /** {@link Reports} */
  private observe(report: Report, stop: () => void): () => void {
    if (this.ended) {
      stop();
      return () => undefined;
    }
    const tell = (on: boolean) =>
      void this.ready((runner) => runner.report(report, on)).catch(() => undefined);
    if (this.observers[report]++ === 0) tell(true);
    return new Subscription(() => {
      stop();
      if (--this.observers[report] === 0) tell(false);
    }).stop;
  }

  private async ready<T>(call: (runner: Runner) => Promise<T>): Promise<T> {
    const { state } = this;
    let { status } = state.get().local;
    if (status !== "ready" && status !== "closed") {
      status = await new Promise((resolve) => {
        const stop = state.subscribe(({ local }) => {
          if (local.status !== "ready" && local.status !== "closed") return;
          stop();
          resolve(local.status);
        });
      });
    }
    if (status === "closed") throw new EmbeddedClosedError();
    return call(await this.runner());
  }

  constructor(options: EmbeddedClientOptions) {
    const convex = options.convex ?? {};
    for (const [option, why] of Object.entries(REFUSED)) {
      const given: unknown = Reflect.get(convex, option);
      if (given !== undefined && given !== false)
        throw new EmbeddedUnsupportedError(`Convex's \`${option}\` option is unsupported: ${why}.`);
    }
    if (options.hosted !== undefined && convex.skipConvexDeploymentUrlCheck !== true)
      DeploymentUrl.decode(options.hosted.url);
    this.log = Logger.resolve(convex);
    this.lines = new Lines(this.log);
    this.unsaved = new UnsavedPrompt(
      convex.unsavedChangesWarning,
      () => this.inflight.size > 0 || this.convex.get().inflightMutations > 0,
    );
    this.settings = options;
    this.hosted = options.hosted;
    this.state.subscribe(() => this.converge());
    options.runner?.woken?.subscribe(() => this.revive());
    if (options.otel) {
      const mirror = new OtelMirror(options.otel);
      this.tracer.subscribe((span) => mirror.span(span));
    }
  }

  /** {@link Opened} */
  open(): Promise<void> {
    return this.start();
  }

  private async start(): Promise<void> {
    if (this.ended) throw new EmbeddedClosedError();
    await (this.launched ?? this.begin());
  }

  /** {@link Opened} */
  private begin(): Promise<ClientState> {
    const started = Promise.resolve().then(() => {
      if (this.ended) throw new EmbeddedClosedError();
      return this.launch();
    });
    this.life = { kind: "open", started };
    this.apply({
      local: { status: "unopened" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "unopened" },
      failure: null,
    });
    void started.then(
      (state) => this.apply(this.readyFrame(state)),
      (error) => this.failLocalStart(error),
    );
    return started;
  }

  private get ended(): boolean {
    return this.life.kind === "fenced" || this.life.kind === "closed";
  }

  private get launched(): Promise<ClientState> | undefined {
    const { life } = this;
    return life.kind === "open" || life.kind === "fenced" ? life.started : undefined;
  }

  private get opened(): boolean {
    return this.launched !== undefined;
  }

  private get started(): Promise<ClientState> {
    const { launched } = this;
    if (launched === undefined)
      throw new EmbeddedInvariantError("the client's runtime was read before it opened");
    return launched;
  }

  private get restarted(): Promise<void> | undefined {
    return this.restart.kind === "idle" ? undefined : this.restart.done.catch(() => undefined);
  }

  /** {@link Queried} */
  query<Query extends Ref<"query">>(
    query: Query,
    ...args: OptionalRestArgs<Query>
  ): Promise<FunctionReturnType<Query>>;
  async query(query: QueryReference, ...args: [Record<string, Value>?]): Promise<unknown> {
    const [runner, ...call] = await this.called(query, args[0]);
    return await runner.query(...call);
  }

  /** {@link Mutated} */
  mutation<Mutation extends Ref<"mutation">>(
    mutation: Mutation,
    ...argsAndOptions: ArgsAndOptions<Mutation, MutationOptions<FunctionArgs<Mutation>>>
  ): Promise<FunctionReturnType<Mutation>>;
  async mutation(
    mutation: Ref<"mutation">,
    ...argsAndOptions: [Record<string, Value>?, MutationOptions<Record<string, Value>>?]
  ): Promise<unknown> {
    const [args, options] = argsAndOptions;
    const named = pinned(mutation);
    const update = options?.optimisticUpdate;
    const lift = update === undefined ? undefined : this.queries.apply(update, args ?? {});
    let settle!: () => void;
    const settled = new Promise<void>((resolve) => {
      settle = resolve;
    });
    this.inflight.add(settled);
    try {
      return await this.mutate(named, args, lift, settle);
    } finally {
      settle();
      this.inflight.delete(settled);
    }
  }

  /** {@link Mutated} {@link Plain} */
  private async mutate(
    mutation: RuntimeReference,
    arg: Record<string, Value> | undefined,
    lift: ((transition?: Transition) => void) | undefined,
    handedOff: () => void,
  ): Promise<unknown> {
    let runner: Runner;
    let target: RuntimeReference;
    let checked: Record<string, Value | undefined>;
    try {
      checked = this.args(arg);
      runner = this.writer() ?? (await this.runner());
      target = reference(mutation, runner.local.configured);
    } catch (error) {
      lift?.();
      throw error;
    }
    const name = functionName(target);
    const invite = name === INVITE;
    if (invite) this.invites.ask();
    let result: unknown;
    try {
      const answered = runner.mutation(
        target,
        checked,
        lift === undefined
          ? { took: handedOff }
          : { settled: (_outcome, transition) => lift(transition), took: handedOff },
      );
      answered.catch(() => undefined);
      if ((runner.hosted(name) ?? (await this.runner()).hosted(name)) === true) handedOff();
      result = await answered;
      return result;
    } finally {
      if (invite) this.invites.answer(result);
    }
  }

  /** {@link Acted} */
  action<Action extends Ref<"action">>(
    action: Action,
    ...args: OptionalRestArgs<Action>
  ): Promise<FunctionReturnType<Action>>;
  async action(action: Ref<"action">, ...args: [Record<string, Value>?]): Promise<unknown> {
    const [runner, ...call] = await this.called(action, args[0]);
    return await runner.action(...call);
  }

  /** {@link Uploaded} */
  private async upload(
    url: string,
    body: UploadBody,
    contentType?: string,
  ): Promise<{ storageId: string }> {
    const runner = await this.runner();
    return runner.upload(url, body, contentType === undefined ? undefined : { contentType });
  }

  /** {@link Watched} {@link Online} */
  watchQuery<Query extends Ref<"query">>(
    query: Query,
    ...argsAndOptions: ArgsAndOptions<Query, WatchQueryOptions>
  ): Watch<FunctionReturnType<Query>>;
  watchQuery(
    query: QueryReference,
    ...argsAndOptions: [Record<string, Value>?, WatchQueryOptions?]
  ): Watch<unknown> {
    this.ensureNotClosed();
    return this.queries.watch(query, argsAndOptions[0] ?? {});
  }

  /** {@link Watched} */
  onUpdate<Query extends Ref<"query">>(
    query: Query,
    args: FunctionArgs<Query>,
    callback: (result: FunctionReturnType<Query>) => unknown,
    onError?: (error: Error) => unknown,
  ): Unsubscribe<FunctionReturnType<Query>> {
    return new Update(this.watchQuery(query, args), () => this.current(), callback, onError).handle;
  }

  /** {@link Watched} {@link Prewarm} */
  prewarmQuery<Query extends Ref<"query">>(
    queryOptions: QueryOptions<Query> & { extendSubscriptionFor?: never },
  ): void {
    if (queryOptions.extendSubscriptionFor !== undefined) {
      throw new EmbeddedUnsupportedError(
        "prewarmQuery's `extendSubscriptionFor` is unsupported: a prewarmed query is held until its first answer.",
      );
    }
    const watch = this.queries.watch(queryOptions.query, queryOptions.args ?? {});
    const stop = watch.onUpdate(() => {
      try {
        if (watch.localQueryResult() === undefined) return;
      } catch {}
      stop();
    });
  }

  /** {@link Watched} {@link Experimental} */
  watchPaginatedQuery(): never {
    throw new EmbeddedUnsupportedError(
      "usePaginatedQuery_experimental is unsupported by Convex Embedded; use usePaginatedQuery.",
    );
  }

  /** {@link Closed} */
  close(): Promise<void> {
    const { life } = this;
    if (life.kind === "fenced") return life.done;
    if (life.kind === "closed") return Promise.resolve();
    const started = this.launched;
    const done = Promise.withResolvers<void>();
    this.life = { kind: "fenced", started, done: done.promise };
    new Promise<void>((resolve) => {
      this.unsaved.close();
      this.apply({
        local: { status: "closed" },
        replication: { status: "closed" },
        session: IDLE_SESSION,
        protocol: "current",
        failure: null,
        paused: null,
      });
      for (const watch of this.watches) watch.end();
      resolve(this.drain(started));
    })
      .then(() => {
        this.life = { kind: "closed" };
      })
      .then(done.resolve, done.reject);
    return done.promise;
  }

  /** {@link Flushed} */
  async flush(): Promise<void> {
    if (this.ended) throw new EmbeddedClosedError();
    if (!this.opened) return;
    const { runner } = await this.current();
    await runner.flush();
  }

  private drain(started: Promise<ClientState> | undefined): Promise<void> {
    // docs/spec/runtime/client.yaml, Opened
    const { runner } = this.settings;
    if (started === undefined)
      return Promise.resolve()
        .then(() => runner?.close?.())
        .then(() => undefined);
    // docs/spec/runtime/client.yaml, Closed
    runner?.forgo?.();
    return (this.restarted ?? Promise.resolve())
      .then(() => this.started)
      .then(
        async ({ close }) => {
          await Promise.allSettled(this.inflight);
          await close();
        },
        () => runner?.close?.(),
      )
      .then(() => undefined);
  }

  // docs/engineering/shape.yaml, Lifecycle
  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }

  /** {@link Detached} {@link Waits} */
  subscribe(
    watch: QueryWatch,
    query: QueryReference,
    args: Record<string, unknown>,
    publish: (value: unknown, error: unknown, transition: Transition | undefined) => void,
  ): Promise<StopOnUpdate> {
    this.ensureNotClosed();
    if (!this.opened) void this.begin();
    this.watches.add(watch);
    return this.current().then(
      async ({ runner }) => {
        await this.installing;
        const target = reference(query, runner.local.configured);
        const stop = runner.watch(
          target,
          args,
          (value, info) => publish(value, undefined, info?.transition),
          (error, info) => publish(undefined, error, info?.transition),
        );
        return () => {
          this.watches.delete(watch);
          stop();
        };
      },
      (error: unknown) => {
        // docs/spec/runtime/client.yaml, Detached
        if (StoreHeldError.decode(error) !== undefined) return () => this.watches.delete(watch);
        this.watches.delete(watch);
        throw error;
      },
    );
  }

  /** {@link Erased} {@link Clear} */
  async clear(): Promise<void> {
    const runner = await this.runner();
    await runner.rows.clear();
  }

  /** {@link Erased} */
  reset(): Promise<void> {
    if (this.restart.kind === "reset") return this.restart.done;
    const { runner } = this.settings;
    const erasing =
      runner?.reset !== undefined &&
      !this.ended &&
      this.restart.kind === "idle" &&
      this.state.get().local.status === "ready"
        ? runner.reset()
        : this.erase();
    const done: Promise<void> = erasing.finally(() => {
      if (this.restart.kind === "reset" && this.restart.done === done)
        this.restart = { kind: "idle" };
    });
    this.restart = { kind: "reset", done };
    return done;
  }

  private async erase(): Promise<void> {
    if (this.ended) throw new EmbeddedClosedError();
    await this.restarted;
    const watches = Array.from(this.watches);
    const { runner } = this.settings;
    const wasOpen = this.opened;
    if (runner?.reset !== undefined && wasOpen) {
      // docs/spec/runtime/client.yaml, Erased
      const live = await this.started.then(
        () => true,
        () => false,
      );
      if (live) {
        await runner.reset();
        return;
      }
    }
    if (wasOpen) {
      const state = await this.started.catch(() => undefined);
      runner?.forgo?.();
      await Promise.allSettled(this.inflight);
      await Promise.all(watches.map((watch) => watch.detach()));
      await state?.release();
    }
    await this.delete();
    if (this.ended) throw new EmbeddedClosedError();
    if (!wasOpen) return this.start();
    await this.relaunch(watches);
  }

  /** {@link Revived} */
  private revive(): void {
    if (this.ended || !this.opened || this.restart.kind !== "idle") return;
    const watches = Array.from(this.watches);
    const done: Promise<void> = (async () => {
      const state = await this.started.catch(() => undefined);
      await Promise.all(watches.map((watch) => watch.detach()));
      await state?.release();
      await this.relaunch(watches);
    })()
      .catch(() => undefined)
      .then(() => {
        if (this.restart.kind === "revive" && this.restart.done === done)
          this.restart = { kind: "idle" };
      });
    this.restart = { kind: "revive", done };
  }

  private async relaunch(watches: readonly QueryWatch[]): Promise<void> {
    this.apply({
      local: { status: "unopened" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "unopened" },
      failure: null,
    });
    const started = this.launch();
    const { life } = this;
    if (life.kind === "fenced") this.life = { ...life, started };
    else if (life.kind !== "closed") this.life = { kind: "open", started };
    let state: ClientState;
    try {
      state = await started;
    } catch (error) {
      this.failLocalStart(error);
      throw error;
    }
    this.apply(this.readyFrame(state));
    for (const watch of watches) watch.attach();
  }

  /** {@link Erased} */
  private async current(): Promise<ClientState> {
    if (this.settings.runner?.held === true) this.revive();
    await this.restarted;
    return await this.started;
  }

  /** {@link Copied} */
  private async called(
    ref: Ref<FunctionKind>,
    args: Record<string, Value> | undefined,
  ): Promise<[Runner, RuntimeReference, Record<string, Value | undefined>]> {
    const named = pinned(ref);
    const checked = this.args(args);
    const runner = await this.runner();
    return [runner, reference(named, runner.local.configured), checked];
  }

  /** {@link Copied} */
  private args(args: Record<string, Value> | undefined): Record<string, Value | undefined> {
    this.ensureNotClosed();
    return RuntimeValue.object(args === undefined ? {} : args, 1, "freeze");
  }

  protected async launch(): Promise<ClientState> {
    const { runner } = this.settings;
    if (runner === undefined)
      throw new EmbeddedInvalidArgumentError("The embedded client has no runner or store.");
    return this.adopt(runner);
  }

  /** {@link Erased} */
  protected async delete(): Promise<void> {
    const { runner } = this.settings;
    if (runner?.reset === undefined)
      throw new EmbeddedUnsupportedError("This embedded runtime cannot reset its local store.");
    await runner.reset();
  }

  private async adopt(runner: EmbeddedRunner): Promise<ClientState> {
    const forwarding: NonNullable<typeof this.forwarding> = { runner, stop: undefined };
    this.forwarding = forwarding;
    this.forward(this.tracer.observed);
    const stops = [
      runner.connection?.subscribe((frame) => this.apply(frame)),
      runner.persisted.subscribe((persisted) => {
        if (this.state.get().local.status === "ready")
          this.apply({ local: { status: "ready", persisted } });
      }),
    ];
    const stop = (): void => {
      forwarding.stop?.();
      forwarding.stop = undefined;
      if (this.forwarding === forwarding) this.forwarding = undefined;
      for (const stop of stops) stop?.();
    };
    try {
      if (this.ended) throw new EmbeddedClosedError();
      // docs/spec/runtime/client.yaml, Opened
      await runner.open?.();
      return {
        close: async () => {
          stop();
          await runner.close?.();
        },
        release: async () => stop(),
        runner,
        persisted: runner.persisted,
      };
    } catch (error) {
      stop();
      // docs/spec/runtime/client.yaml, Closed
      throw this.ended ? new EmbeddedClosedError() : error;
    }
  }

  private forward(observed: boolean): void {
    const forwarding = this.forwarding;
    if (forwarding === undefined || forwarding.runner.trace === this.tracer) return;
    if (!observed) {
      forwarding.stop?.();
      forwarding.stop = undefined;
      return;
    }
    forwarding.stop ??= forwarding.runner.trace.subscribe((span) => this.tracer.publish(span));
  }

  /** {@link Console} {@link Logged} */
  protected apply(frame: ConnectionFrame): void {
    for (const { functionName, code, message, mutationId } of frame.refused ?? [])
      this.log.error(`[CONVEX M(${functionName})] ${code}: ${message} (mutation ${mutationId})`);
    for (const { logged } of frame.logs ?? []) this.lines.print(logged);
    if (frame.peers !== undefined) this.reported.take(frame.peers);
    if (frame.keys !== undefined) this.keys.write(frame.keys);
    if (frame.invite !== undefined) this.invites.frame(frame.invite);
    const current = this.state.get();
    // docs/spec/runtime/client.yaml, Sides; docs/spec/sync/status.yaml, Hosts
    const local =
      frame.local === undefined ||
      (frame.local.status === "ready" && current.local.status === "failed")
        ? current.local
        : frame.local;
    const replication = frame.replication ?? current.replication;
    const session = frame.session ?? current.session;
    const protocol = frame.protocol ?? current.protocol;
    const failure = frame.failure === undefined ? current.failure : frame.failure;
    const paused = frame.paused === undefined ? current.paused : frame.paused;
    if (this.ended && (local.status !== "closed" || replication.status !== "closed")) return;
    const next = Object.freeze({
      local: Object.freeze(local),
      replication: Object.freeze(replication),
      session: Object.freeze(session),
      protocol,
      failure,
      paused,
    });
    this.state.write(next);
  }

  /** {@link Persisted} */
  private readyFrame({ persisted }: ClientState): ConnectionFrame {
    return { local: { status: "ready", persisted: persisted.get() } };
  }

  /** {@link Failed} */
  private failLocalStart(cause: unknown): void {
    if (this.ended) return;
    const error = connectionError(cause, "EMBEDDED_RUNTIME");
    const stopped = connectionError(cause, "EMBEDDED_RUNTIME", "Embedded runtime failed to start");
    this.apply({ local: { error, status: "failed" }, failure: stopped });
    this.blockReplication(stopped);
  }

  private blockReplication(error: EmbeddedConnectionError): void {
    if (this.state.get().replication.status !== "unopened") return;
    this.apply({ replication: { error, status: "blocked" } });
  }

  /** {@link Surface} {@link Opened} */
  private async runner(): Promise<Runner> {
    this.ensureNotClosed();
    if (!this.opened) void this.begin();
    const { runner } = await this.current();
    await this.installing;
    return runner;
  }

  /** {@link Stranded} */
  private writer(): Runner | undefined {
    this.ensureNotClosed();
    const { runner } = this.settings;
    if (runner === undefined) return undefined;
    if (!this.opened) void this.begin();
    else if (runner.held === true) this.revive();
    return runner;
  }

  private ensureNotClosed(): void {
    if (this.ended) throw new EmbeddedClosedError();
  }

  /** {@link Sides} */
  private converge(): void {
    const { session, protocol, failure, paused } = this.state.get();
    this.convex.write(convexState(session));
    this.protocolState.write(protocol);
    this.failureState.write(failure);
    this.pausedState.write(this.installed?.account === true ? "account" : paused);
  }

  /** {@link Signed} */
  private install(
    fetchToken: AuthTokenFetcher | undefined,
    change: ((authenticated: boolean) => void) | undefined,
  ): void {
    this.switched ||= this.installed !== undefined;
    const source: AuthSource | undefined =
      fetchToken === undefined
        ? undefined
        : {
            sourced: () => (this.switched ? "again" : "opening"),
            token: async (forceRefreshToken) => (await fetchToken({ forceRefreshToken })) ?? null,
            take: (token) => {
              if (this.installed?.source !== source) return;
              this.held = token ?? undefined;
              const { iss, sub } = (token === null ? undefined : Claims.decode(token)) ?? {};
              const account =
                typeof iss === "string" && typeof sub === "string" ? `${iss} ${sub}` : undefined;
              if (account === undefined) return;
              this.switched ||= this.account !== undefined && this.account !== account;
              this.account = account;
            },
            change: (reported) => {
              if (reported.kind === "account") {
                if (this.installed?.source !== source) return;
                this.installed = { source, account: reported.waits };
                this.converge();
                return;
              }
              const { authenticated } = reported;
              if (!authenticated && this.installed?.source === source) this.held = undefined;
              if (this.reporting !== source) return;
              if (!authenticated && this.installed?.source === source)
                this.install(undefined, undefined);
              try {
                change?.(authenticated);
              } catch (error) {
                reportListenerError(error);
              }
            },
          };
    this.installed = { source, account: false };
    this.reporting = undefined;
    this.held = undefined;
    this.converge();
    const { runner } = this.settings;
    const opened = this.opened;
    if (!opened) void this.begin();
    if (runner !== undefined) {
      this.installing = this.hand(runner, source);
      return;
    }
    if (!opened) return;
    const installed = this.installing
      .catch(() => undefined)
      .then(async () => {
        const { runner } = await this.current();
        await this.hand(runner, source);
      });
    this.installing = installed;
  }

  /** {@link Signed} */
  protected async reinstall(runner: Runner): Promise<void> {
    if (this.installed === undefined) return;
    await this.hand(runner, this.installed.source);
  }

  private async hand(runner: Runner, source: AuthSource | undefined): Promise<void> {
    await runner.identity.set(source);
    if (this.installed?.source === source) this.reporting = source;
  }
}

/** {@link Client} */
type Life =
  | { kind: "unopened" }
  | { kind: "open"; started: Promise<ClientState> }
  | { kind: "fenced"; started: Promise<ClientState> | undefined; done: Promise<void> }
  | { kind: "closed" };

type Restart =
  | { kind: "idle" }
  | { kind: "reset"; done: Promise<void> }
  | { kind: "revive"; done: Promise<void> };

/** {@link Sides} {@link Facts} */
function convexState(session: SessionState): ConnectionState {
  const oldest = session.timeOfOldestInflightRequest;
  return {
    hasInflightRequests: session.hasInflightRequests,
    isWebSocketConnected: session.isWebSocketConnected,
    timeOfOldestInflightRequest: oldest === null ? null : new Date(oldest),
    hasEverConnected: session.hasEverConnected,
    connectionCount: session.connectionCount,
    connectionRetries: session.connectionRetries,
    inflightMutations: session.inflightMutations,
    inflightActions: session.inflightActions,
  };
}

function reference(ref: RuntimeReference, localConfigured: boolean): RuntimeReference {
  const local = Registration.decode(ref);
  if (local === undefined) return ref;
  const name = local[EMBEDDED_LOCAL_REFERENCE];
  if (name === undefined) {
    throw new EmbeddedInvalidArgumentError(
      localConfigured
        ? "This device-only function is not registered under the configured local directories, or the embedded client has not finished starting."
        : LOCAL_UNCONFIGURED_ERROR,
    );
  }
  return name;
}
