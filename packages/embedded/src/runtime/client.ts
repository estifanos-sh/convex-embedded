import { Value as RuntimeValue } from "./value";
import type { Value } from "convex/values";
import { Reference } from "../lib/reference";
import type {
  ArgsAndOptions,
  FunctionArgs,
  FunctionReference,
  FunctionReference_future,
  FunctionReturnType,
  OptionalRestArgs,
} from "convex/server";
import {
  ConvexClient,
  type AuthTokenFetcher,
  type BaseConvexClientOptions,
  type ConnectionState,
  type OptimisticUpdate,
  type QueryOptions,
} from "convex/browser";
import type { ConvexReactClient, MutationOptions, Watch, WatchQueryOptions } from "convex/react";
import type { FunctionReference as RuntimeReference } from "./functions";
import { functionName } from "./service";
import type { Runner, RunnerRoute, Standing } from "./runner";
import type { AuthSource } from "../storage/types";
import type { RunMutationOptions } from "./runner";
import type { StopOnUpdate } from "./watch";
import { Queries, type QuerySource, type QueryWatch } from "./queries";
import { Logger, type ConvexLogger } from "./logger";
import type {
  LocalFunctionArgs,
  LocalFunctionReturns,
  PublicLocalAction,
  PublicLocalMutation,
  PublicLocalQuery,
} from "../local/types";
import {
  EMBEDDED_LOCAL_REFERENCE,
  LOCAL_FUNCTION_PREFIX,
  LOCAL_UNCONFIGURED_ERROR,
  Registration,
} from "../local/registration";
import { fieldPending, storeReopen } from "../lib/error";
import {
  EmbeddedClosedError,
  EmbeddedInvalidArgumentError,
  EmbeddedUnsupportedError,
  EmbeddedHostedDependencyError,
  EmbeddedHostedWriteIndeterminateError,
  EmbeddedOfflineError,
  StoreEndedError,
  reportListenerError,
} from "../lib/error";
import { randomId } from "../lib/random";
import { handle } from "./handle";
import { OtelMirror, type OpenTelemetry } from "./otel";
import { Signal } from "../lib/signal";
import {
  connectionError,
  IDLE_SESSION,
  type ConnectionFrame,
  type EmbeddedConnectionError,
  type EmbeddedConnectionState,
  type EmbeddedReplicationConnectionState,
  type SessionState,
} from "./connection";
import { Trace, type Attributes, type Live, type Span, type SpanEvent } from "./trace";
import { Once } from "../lib/once";

/**
 * One traced unit of client or runtime work.
 *
 * @remarks A span reaches `trace.subscribe` listeners twice: when it opens, without `end`, and
 * again when it closes with its final attributes, events, and error.
 */
export type EmbeddedSpan = Span;

/** A timed point inside an {@link EmbeddedSpan}. */
export type EmbeddedSpanEvent = SpanEvent;

/** Span attributes: primitives and homogeneous primitive arrays, as OpenTelemetry admits them. */
export type EmbeddedSpanAttributes = Attributes;

export type { Watch };

/** @internal */
export type LocalArgs<Fn> =
  LocalFunctionArgs<Fn> extends Record<string, never>
    ? [args?: Record<string, never>]
    : [args: LocalFunctionArgs<Fn>];

/** @internal */
export interface ConvexEmbeddedRemoteOptions {
  /** Value sent in the Convex-Client request header. */
  convexClientHeader?: string;
  url: string;
}

/**
 * A runner another owner built: the client opens it, closes it with the client, and, after a failed open, asks it to reset the local store before opening again.
 * @internal
 */
export interface EmbeddedRunner extends Runner {
  /** Whether its store survives a reload; a runner that never says opened a durable one. */
  readonly durable?: boolean;
  open?(): Promise<void>;
  reset?(): Promise<void>;
}

/** @internal */
export interface EmbeddedClientOptions {
  /** Convex's client options, as the application passed them to its host's client. */
  convex?: BaseConvexClientOptions;
  /** The application's `@opentelemetry/api` module; every span is mirrored into its tracer. */
  otel?: OpenTelemetry;
  hosted?: ConvexEmbeddedRemoteOptions;
  /** The module graph local registrations are stamped with, when the platform pins one. */
  moduleGraphHash?: string;
  runner?: EmbeddedRunner;
}

/** A launched runtime: the runner the client calls, and how its owner lets go of it. @internal */
export interface ClientState {
  close: () => Promise<void>;
  /**
   * Lets go of the store before a reset deletes it: a runner another owner built is only no
   * longer listened to, and a store the client opened is closed.
   */
  release: () => Promise<void>;
  /**
   * Starts the replication session again under the current token provider, where the client
   * replicates in this realm; the new session negotiates the identity and moves the partition.
   */
  restart?: () => void;
  runner: Runner;
}

type FunctionKind = "query" | "mutation" | "action";
type LocalFunction = PublicLocalQuery | PublicLocalMutation | PublicLocalAction;
type LocalRoute = Extract<RunnerRoute, { execution: "local" }>;
const DEVICE_ROUTE: LocalRoute = Object.freeze({ execution: "local", placement: "local" });
/** A reference to a function of `Kind`, either kind Convex's client takes. */
type Ref<Kind extends FunctionKind> = FunctionReference<Kind> | FunctionReference_future<Kind>;
type QueryReference = Ref<"query"> | PublicLocalQuery;

/**
 * Convex's client options a device's client cannot honour, each with why: the replication
 * session's socket is opened by the host where the store runs (a page's worker, Node's and Bun's
 * worker thread, the native host), and its tokens are read by the core, which waits on events
 * and keeps no clock for a token (Principle 3).
 */
const REFUSED: Partial<Record<keyof BaseConvexClientOptions, string>> = {
  webSocketConstructor:
    "the replication socket is opened where the store runs, which a socket made here cannot reach",
  onServerDisconnectError: "the replication session reports its socket's end in its status",
  reportDebugInfoToConvex: "the replication session sends no debug metrics",
  authRefreshTokenLeewaySeconds:
    "the core fetches a token when the deployment asks for one, never on a clock",
  expectAuth: "calls wait for the identity the core admits, not for a first token",
  initialAuthTokenReuse: "the core fetches a token for every connection it authenticates",
};

/**
 * The platform-neutral Convex Embedded client, a drop-in for Convex's `ConvexReactClient`:
 * `ConvexProvider`, the `convex/react` hooks and `ConvexQueryClient` take it as they take
 * Convex's, and every call runs over this client's device runtime and its replication session.
 *
 * Platform entrypoints provide the durable store or the runner over it.
 */
// The merge declares this class a `ConvexReactClient`, whose private fields make that type
// nominal; the class implements every public member Convex's declares.
// oxlint-disable-next-line typescript/no-unsafe-declaration-merging
export interface EmbeddedClient extends ConvexReactClient {}
// oxlint-disable-next-line typescript/no-unsafe-declaration-merging
export class EmbeddedClient implements QuerySource {
  private ended = false;
  // Mutations accepted while open and not yet settled locally or handed to the deployment;
  // `close` lets them commit before the store goes.
  private readonly inflight = new Set<Promise<void>>();
  private opened = false;
  private readonly runnerId = randomId("client");
  private readonly closing = new Once();
  private nextMutationId = 1;
  private readonly localRoutes = new Map<string, LocalRoute>();
  private readonly watches = new Set<QueryWatch>();
  private started!: Promise<ClientState>;
  protected readonly settings: EmbeddedClientOptions;
  protected readonly hosted: ConvexEmbeddedRemoteOptions | undefined;
  private hostedClient: ConvexClient | undefined;
  /**
   * The token provider installed now, numbered by the installs so far: zero until the application
   * first calls `set` or `clear`, when the client runs as the identity the store last accepted.
   */
  protected provider = 0;
  /** What the provider installed now reads its tokens from, and reports `onChange` through. */
  private authSource: AuthSource | undefined;
  private fetchToken: AuthTokenFetcher | undefined;
  private change: ((authenticated: boolean) => void) | undefined;
  /** The provider whose page has yet to make it the shared session's; zero for none. */
  private claiming = 0;
  /** The runner has been handed every install up to the latest. */
  private installing: Promise<void> = Promise.resolve();
  private readonly state = new Signal<EmbeddedConnectionState>(
    Object.freeze({
      local: Object.freeze({ status: "idle" } as const),
      replication: Object.freeze({ status: "disabled" } as const),
      session: IDLE_SESSION,
    }),
    true,
  );
  /** Convex's view of the connection, written whenever one of its facts moves. */
  private readonly convex = new Signal<ConnectionState>(convexState(IDLE_SESSION, undefined), true);
  private readonly queries = new Queries(this);
  private readonly convexOptions: BaseConvexClientOptions;
  private readonly log: ConvexLogger;
  private resetPromise: Promise<void> | undefined;
  private reopening: Promise<void> | undefined;
  // The uncertain commit's error, held against the closing and starting frames of the reopen so
  // it stays visible until the reopened loop reports how the page resolved.
  private uncertain: EmbeddedReplicationConnectionState | undefined;
  // A reopen that could not close the uncertain store leaves it open and untrusted; operations
  // refuse with this failure instead of committing into it.
  private stranded: { error: unknown } | undefined;
  /**
   * The client's own spans and every runtime span published through it. The runner's spans are
   * forwarded only while this trace has a listener: a worker runtime posts each span it produces
   * while observed, so an unwatched client must leave its runner unobserved.
   */
  protected readonly tracer: Trace = new Trace("client", {
    observe: (observed) => this.forward(observed),
  });
  private forwarding: { runner: EmbeddedRunner; stop: (() => void) | undefined } | undefined;

  /** Observes every diagnostic span this client and its runtime produce. */
  readonly trace: { subscribe(listener: (span: Span) => void): () => void } = {
    subscribe: (listener) => this.tracer.subscribe(listener),
  };

  /**
   * Sets the token provider calls and the replication session authenticate with, as Convex's
   * `setAuth`: the core reads its token, admits the identity it names and reports `onChange`
   * once; every call and watch made after waits for that. The core fetches a token when the
   * deployment asks for one and never pauses the session to refresh one, so `onRefreshChange` is
   * never told it is refreshing.
   */
  setAuth(
    fetchToken: AuthTokenFetcher,
    onChange?: (isAuthenticated: boolean) => void,
    _onRefreshChange?: (isRefreshing: boolean) => void,
  ): void {
    this.ensureNotClosed();
    this.hostedClient?.setAuth(fetchToken);
    this.install(fetchToken, onChange);
  }

  /** Clears the token provider, as Convex's `clearAuth`: calls run unauthenticated after it. */
  clearAuth(): void {
    this.ensureNotClosed();
    this.hostedClient?.setAuth(async () => null);
    this.install(undefined, undefined);
  }

  /**
   * Convex's `ConnectionState` of this client: the replication session's socket as the core
   * reports it, with every write the device committed and has not yet settled with the
   * deployment counted as a mutation in flight from its commit (docs/laws/settlement.md).
   */
  connectionState(): ConnectionState {
    return this.convex.get();
  }

  /** Calls `cb` with the next `ConnectionState` each time one of its facts moves. */
  subscribeToConnectionState(cb: (connectionState: ConnectionState) => void): () => void {
    return this.ended ? () => undefined : this.convex.subscribe(cb);
  }

  /** The deployment's URL; a device-only client has none and refuses `EMBEDDED_OFFLINE`. */
  get url(): string {
    if (this.hosted === undefined) throw new EmbeddedOfflineError();
    return this.hosted.url;
  }

  /** The logger the client's `logger` and `verbose` options name, as Convex's client resolves it. */
  get logger(): ConvexLogger {
    return this.log;
  }

  /**
   * What only the package's own adapters reach: the upload path, the device's own connection
   * state, and the store as the devtools panel sees it. Every store read and write waits for the
   * local runtime to be ready, so a panel mounted before `client.open()` settles once it does.
   */
  readonly [handle] = {
    connection: {
      get: (): EmbeddedConnectionState => this.state.get(),
      subscribe: (listener: (state: EmbeddedConnectionState) => void): (() => void) =>
        this.ended ? () => undefined : this.state.subscribe(listener),
    },
    upload: (url: string, blob: Blob): Promise<{ storageId: string }> => this.upload(url, blob),
    store: {
      schema: () => this.ready((runner) => runner.schema.read()),
      rows: (table: string, cursor: string | null) =>
        this.ready(async (runner) => runner.rows.read(table, cursor, this.madeAs)),
      write: (table: string, id: string, fields: Record<string, unknown>) =>
        this.ready(async (runner) => runner.rows.write(table, id, fields, this.madeAs)),
      remove: (table: string, id: string) =>
        this.ready(async (runner) => runner.rows.delete(table, id, this.madeAs)),
      clear: () => this.ready(async (runner) => runner.rows.clear(this.madeAs)),
    },
  };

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
    this.convexOptions = convex;
    this.log = Logger.resolve(convex);
    this.settings = options;
    this.hosted = options.hosted;
    this.state.subscribe(() => this.converge());
    if (options.otel) {
      const mirror = new OtelMirror(options.otel);
      this.tracer.subscribe((span) => mirror.span(span));
    }
  }

  /**
   * Opens the local runtime and, when configured, starts hosted replication.
   *
   * @returns Resolves after durable storage and the local runtime are ready.
   */
  open(): Promise<void> {
    return this.start();
  }

  private async start(): Promise<void> {
    if (this.ended) throw new EmbeddedClosedError();
    if (this.opened) {
      await this.started;
      return;
    }
    this.opened = true;
    this.apply({
      local: { status: "starting" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
    });
    this.started = Promise.resolve().then(() => {
      if (this.ended) throw new EmbeddedClosedError();
      return this.launch();
    });
    void this.started.then(
      () => this.apply(this.readyFrame),
      (error) => this.failLocalStart(error),
    );
    await this.started;
  }

  /**
   * Executes a query locally when its placement permits, otherwise on the hosted deployment.
   *
   * @typeParam Query Query reference or public local query declaration.
   * @param query Callable query reference.
   * @param args Query arguments when required by `query`.
   * @returns The query's materialized result.
   * @throws {@link EmbeddedOfflineError} when hosted execution is required but unavailable.
   */
  query<Query extends Ref<"query">>(
    query: Query,
    ...args: OptionalRestArgs<Query>
  ): Promise<FunctionReturnType<Query>>;
  query<Query extends PublicLocalQuery>(
    query: Query,
    ...args: LocalArgs<Query>
  ): LocalFunctionReturns<Query>;
  async query(query: QueryReference, ...args: [Record<string, Value>?]): Promise<unknown> {
    const runner = await this.runner();
    const target = reference(query, runner.local.configured);
    const name = functionName(target);
    const checked = this.args(args[0]);
    return await this.record("query", name, checked, async (live) => {
      const route = await this.route(runner, name, checked, "query");
      live.set({ route: route.execution });
      if (route.execution === "hosted") {
        return this.runHosted((client) =>
          client.query(Reference.make<FunctionReference<"query">>(name), route.args),
        );
      }
      try {
        return await runner.query(target, checked, this.madeAs);
      } catch (error) {
        if (!fieldPending(error)) throw error;
        return await this.loaded(query, checked);
      }
    });
  }

  /**
   * The query's first answer once every collaborative field it reads has reached the device: its
   * watch's page discloses each field the device holds only as a manifest, and loads it while
   * connected; offline the watch answers `EMBEDDED_FIELD_PENDING`.
   */
  private async loaded(
    query: QueryReference,
    args: Record<string, Value | undefined>,
  ): Promise<unknown> {
    const watch = this.queries.watch(query, args);
    return await new Promise((resolve, reject) => {
      const stop = watch.onUpdate(() => {
        try {
          const value = watch.localQueryResult();
          if (value === undefined) return;
          stop();
          resolve(value);
        } catch (error) {
          stop();
          reject(error);
        }
      });
    });
  }

  /**
   * Executes a mutation locally when its placement permits, otherwise on the hosted deployment.
   *
   * @typeParam Mutation Mutation reference or public local mutation declaration.
   * @param mutation Callable mutation reference.
   * @param args Mutation arguments when required by `mutation`.
   * @returns The mutation's result after local commit or hosted completion.
   * @throws {@link EmbeddedOfflineError} when hosted execution is required but unavailable.
   */
  mutation<Mutation extends Ref<"mutation">>(
    mutation: Mutation,
    ...argsAndOptions: ArgsAndOptions<Mutation, MutationOptions<FunctionArgs<Mutation>>>
  ): Promise<FunctionReturnType<Mutation>>;
  mutation<Mutation extends PublicLocalMutation>(
    mutation: Mutation,
    ...args: LocalArgs<Mutation>
  ): LocalFunctionReturns<Mutation>;
  async mutation(
    mutation: Ref<"mutation"> | PublicLocalMutation,
    ...argsAndOptions: [Record<string, Value>?, MutationOptions<Record<string, Value>>?]
  ): Promise<unknown> {
    const [args, options] = argsAndOptions;
    let settle!: () => void;
    const settled = new Promise<void>((resolve) => {
      settle = resolve;
    });
    this.inflight.add(settled);
    try {
      return await this.mutate(mutation, args, options?.optimisticUpdate, settle);
    } finally {
      settle();
      this.inflight.delete(settled);
    }
  }

  /**
   * A mutation the deployment runs lays its optimistic update over the client's queries until it
   * returns, as Convex's client does; one the device commits answers its watches with the commit
   * itself, so its update is not run (docs/laws/settlement.md, "Optimistic updates").
   */
  private async mutate(
    mutation: Ref<"mutation"> | PublicLocalMutation,
    arg: Record<string, Value> | undefined,
    optimisticUpdate: OptimisticUpdate<Record<string, Value>> | undefined,
    handedOff: () => void,
  ): Promise<unknown> {
    const runner = await this.runner();
    const target = reference(mutation, runner.local.configured);
    const name = functionName(target);
    const checked = this.args(arg);
    return await this.record("mutation", name, checked, async (live) => {
      const route = await this.route(runner, name, checked, "mutation");
      live.set({ route: route.execution });
      if (route.execution === "hosted") {
        handedOff();
        const lift =
          optimisticUpdate === undefined
            ? undefined
            : this.queries.apply(optimisticUpdate, arg ?? {});
        try {
          return await this.runHosted(
            (client) =>
              client.mutation(Reference.make<FunctionReference<"mutation">>(name), route.args),
            "mutation",
          );
        } finally {
          lift?.();
        }
      }
      const options: RunMutationOptions = { ...this.madeAs, parent: live.id };
      if (route.placement === "replicated") {
        options.mutationId = `${this.runnerId}:${this.nextMutationId++}`;
        options.pushCall = { fn: name, rngSeed: randomId("rng") };
      }
      return runner.mutation(target, checked, options);
    });
  }

  /**
   * Executes a local action on the device, otherwise a Convex action on the hosted deployment,
   * sent once on the core's replication session as Convex's client sends it.
   *
   * @typeParam Action Hosted action reference or public local action declaration.
   * @param action Callable action reference.
   * @param args Action arguments when required by `action`.
   * @returns The action's result.
   * @throws {@link EmbeddedOfflineError} when a hosted action has no deployment, or none reachable,
   * to run on.
   */
  action<Action extends Ref<"action">>(
    action: Action,
    ...args: OptionalRestArgs<Action>
  ): Promise<FunctionReturnType<Action>>;
  action<Action extends PublicLocalAction>(
    action: Action,
    ...args: LocalArgs<Action>
  ): LocalFunctionReturns<Action>;
  async action(
    action: Ref<"action"> | PublicLocalAction,
    ...args: [Record<string, Value>?]
  ): Promise<unknown> {
    const runner = await this.runner();
    const target = reference(action, runner.local.configured);
    const name = functionName(target);
    const checked = this.args(args[0]);
    return await this.record("action", name, checked, async () =>
      runner.action(target, checked, this.madeAs),
    );
  }

  /** Stores a blob behind a local upload URL a mutation minted with `generateUploadUrl`. */
  private async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    const runner = await this.runner();
    return this.record("upload", "storage.upload", { url }, async (live) => {
      live.set({ size: blob.size, content_type: blob.type || undefined });
      const result = await runner.upload(url, blob, this.madeAs);
      live.set({ storage_id: result.storageId });
      return result;
    });
  }

  /**
   * Convex's `watchQuery`: a stateless watch of a query. The client subscribes the query once
   * however many watches listen, and any watch of the same query reads its latest result while
   * one listens: online the deployment's copy once it landed, offline the store's
   * (docs/laws/pages.md). Watching opens the client if it was not opened.
   *
   * @typeParam Query Query reference or public local query declaration.
   * @param query Callable query reference.
   * @param argsAndOptions Query arguments when required by `query`, then Convex's
   * `WatchQueryOptions`, whose `journal` the device has no use for: the core pins a page's end for
   * as long as its query is subscribed.
   * @returns A watch whose listeners are called after each new result.
   */
  watchQuery<Query extends Ref<"query">>(
    query: Query,
    ...argsAndOptions: ArgsAndOptions<Query, WatchQueryOptions>
  ): Watch<FunctionReturnType<Query>>;
  watchQuery<Query extends PublicLocalQuery>(
    query: Query,
    ...argsAndOptions: [...LocalArgs<Query>, WatchQueryOptions?]
  ): Watch<Awaited<LocalFunctionReturns<Query>>>;
  watchQuery(
    query: QueryReference,
    ...argsAndOptions: [Record<string, Value>?, WatchQueryOptions?]
  ): Watch<unknown> {
    this.ensureNotClosed();
    return this.queries.watch(query, argsAndOptions[0] ?? {});
  }

  /**
   * Convex's `prewarmQuery`: subscribes the query so a component that reads it next finds its
   * result. The subscription ends on the query's first answer, not after Convex's five seconds:
   * no wait here ends on elapsed time (Principle 3), so `extendSubscriptionFor` is refused.
   */
  prewarmQuery<Query extends Ref<"query">>(
    queryOptions: QueryOptions<Query> & { extendSubscriptionFor?: number },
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

  /**
   * The paginated watch Convex's `usePaginatedQuery_experimental` reads, which splits and merges
   * pages in Convex's client; the device's pages are the core's (docs/laws/pages.md), read through
   * `usePaginatedQuery`.
   * @internal
   */
  watchPaginatedQuery(): never {
    throw new EmbeddedUnsupportedError(
      "usePaginatedQuery_experimental is unsupported by Convex Embedded; use usePaginatedQuery.",
    );
  }

  /**
   * Closes the local runtime, replication transport, field handles, and active watchers.
   *
   * @returns Resolves after owned runtime resources have stopped, or rejects with the failure that
   * kept one from stopping cleanly, such as a store's failed shutdown sync. Repeated calls share
   * this result.
   */
  close(): Promise<void> {
    return this.closing.run(() => this.shutdown());
  }

  /**
   * Makes every write the client committed before the call durable: the store's log is synced,
   * in the browser by the tab that leads the store, so a power cut after it resolves drops none
   * of them. A store with nothing appended since its last sync syncs nothing, and one running in
   * memory (`durable: false`) resolves at once.
   *
   * @returns Resolves once those writes are synced.
   * @throws {@link EmbeddedError} `EMBEDDED_COMMIT_INDETERMINATE` when the sync fails, which ends
   * the store instance, and `EMBEDDED_STORE_ENDED` once the client or its store has ended.
   */
  async flush(): Promise<void> {
    if (this.ended) throw new StoreEndedError();
    if (!this.opened) return;
    const { runner } = await this.current();
    await runner.flush();
  }

  private async shutdown(): Promise<void> {
    this.ended = true;
    this.uncertain = undefined;
    this.apply({
      local: { status: "closed" },
      replication: { status: "closed" },
      session: IDLE_SESSION,
    });
    for (const watch of this.watches) watch.stop();
    // A runner whose open failed was never adopted, so nothing but this close reaches it.
    const { runner } = this.settings;
    return (
      this.opened
        ? // A reopen in flight replaces `started`; the store to close is the one it leaves open.
          (this.reopening ?? Promise.resolve())
            .then(() => this.started)
            .then(
              async ({ close }) => {
                await Promise.allSettled(this.inflight);
                await Promise.all([close(), this.hostedClient?.close()]);
              },
              () => runner?.close?.(),
            )
        : Promise.resolve()
            .then(() => runner?.close?.())
            .then(() => this.hostedClient?.close())
    ).then(() => undefined);
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }

  /** Subscribes `watch` on the runner or the hosted client; the unsubscriber is what it returns. @internal */
  subscribe(
    watch: QueryWatch,
    query: QueryReference,
    args: Record<string, unknown>,
    publish: (value: unknown, error: unknown) => void,
  ): Promise<StopOnUpdate> {
    this.ensureNotClosed();
    if (!this.opened) this.start().catch(() => undefined);
    this.watches.add(watch);
    return this.current().then(
      async ({ runner }) => {
        await this.installing;
        const target = reference(query, runner.local.configured);
        const name = functionName(target);
        const route = await this.route(runner, name, args, "query");
        const stop =
          route.execution === "hosted"
            ? this.requireHostedClient().onUpdate(
                Reference.make<FunctionReference<"query">>(name),
                route.args,
                (value) => publish(value, undefined),
                (error) => publish(undefined, error),
              )
            : runner.watch(
                target,
                args,
                (value) => publish(value, undefined),
                (error) => publish(undefined, error),
                this.madeAs,
              );
        return () => {
          this.watches.delete(watch);
          stop();
        };
      },
      (error: unknown) => {
        this.watches.delete(watch);
        throw error;
      },
    );
  }

  /**
   * Deletes this client's whole local store, its outbox of unsent writes with it, and opens it
   * again empty with the same options: every write not yet synced, every local table, every
   * revision only this device holds, and every file not yet uploaded is gone. Meant for a store
   * whose outbox the client cannot read (`EMBEDDED_STORE_INCOMPATIBLE`); a store of another layout
   * needs none, since open empties it and replays its outbox. It works whenever it is called; calls
   * made while it runs wait for the fresh store.
   *
   * @returns Resolves once the empty store is open. Concurrent calls share one reset.
   * @throws {@link EmbeddedClosedError} after `close`.
   */
  reset(): Promise<void> {
    if (this.resetPromise !== undefined) return this.resetPromise;
    const erasing = this.erase();
    this.resetPromise = erasing.finally(() => {
      this.resetPromise = undefined;
    });
    this.reopening = erasing.catch(() => undefined);
    return this.resetPromise;
  }

  private async erase(): Promise<void> {
    if (this.ended) throw new EmbeddedClosedError();
    await this.reopening;
    const watches = Array.from(this.watches);
    const { runner } = this.settings;
    const wasOpen = this.opened;
    if (runner?.reset !== undefined && wasOpen) {
      // A live runner resets with every tab of its scope and reopens the store itself; the calls
      // and watches it holds wait for the fresh store there.
      const live = await this.started.then(
        () => true,
        () => false,
      );
      if (live) {
        await runner.reset();
        this.localRoutes.clear();
        return;
      }
    }
    if (wasOpen) {
      const state = await this.started.catch(() => undefined);
      await Promise.allSettled(this.inflight);
      await Promise.all(watches.map((watch) => watch.detach()));
      await state?.release();
    }
    await this.delete();
    this.stranded = undefined;
    this.uncertain = undefined;
    this.localRoutes.clear();
    if (this.ended) throw new EmbeddedClosedError();
    if (!wasOpen) return this.start();
    this.apply({
      local: { status: "starting" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
    });
    this.started = this.launch();
    try {
      await this.started;
    } catch (error) {
      this.failLocalStart(error);
      throw error;
    }
    this.apply(this.readyFrame);
    for (const watch of watches) watch.attach();
  }

  /**
   * Recovers from a page commit whose outcome the store could not report. The store is closed and
   * reopened through the same source, which keeps its path and identity partition; the fresh
   * store resolves the uncertain page against its durable receipt before replication resumes.
   * Nothing is deleted: a reopen that fails leaves the store as it was and blocks replication.
   */
  protected reopen(): void {
    if (this.ended || this.reopening !== undefined) return;
    this.uncertain = this.state.get().replication;
    this.reopening = (async () => {
      const watches = Array.from(this.watches);
      try {
        const state = await this.started;
        await Promise.allSettled(this.inflight);
        await Promise.all(watches.map((watch) => watch.detach()));
        // An ended store answers its own close with its end, which is the reopen this is.
        await state.close().catch((error: unknown) => {
          if (!storeReopen(error)) throw error;
        });
        if (this.ended) return;
        this.started = this.launch();
        await this.started;
      } catch (error) {
        this.uncertain = undefined;
        this.stranded = { error };
        if (this.ended) return;
        this.apply({
          local: { error: connectionError(error, "EMBEDDED_RUNTIME"), status: "failed" },
          replication: {
            error: connectionError(error, "EMBEDDED_RUNTIME", "Embedded store failed to reopen"),
            status: "blocked",
          },
        });
        return;
      }
      if (this.ended) return;
      this.apply(this.readyFrame);
      for (const watch of watches) watch.attach();
    })().finally(() => {
      this.reopening = undefined;
    });
  }

  /** The client's state once any reopen in flight has finished. */
  private async current(): Promise<ClientState> {
    await this.reopening;
    if (this.stranded !== undefined) throw this.stranded.error;
    return await this.started;
  }

  /**
   * A call's arguments as this client hands them on: checked, every absent field left out. A page
   * posts them to its worker, whose structured clone is the copy the handler runs on, so they are
   * shared as they are.
   */
  protected args(args: Record<string, Value> | undefined): Record<string, Value | undefined> {
    return RuntimeValue.object(args ?? {}, 1, "share");
  }

  protected async launch(): Promise<ClientState> {
    const { runner } = this.settings;
    if (runner === undefined)
      throw new EmbeddedInvalidArgumentError("The embedded client has no runner or store.");
    await runner.open?.();
    return this.adopt(runner);
  }

  /** Deletes the local store, which no runtime of this client holds. */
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
    // A page's runner negotiates in its worker's session, which takes only the provider installed
    // now: a claim that failed (offline, or against the session of a replaced provider) is made
    // again once replication runs.
    const stops = [
      runner.connection?.subscribe((frame) => {
        this.apply(frame);
        if (
          frame.replication?.status === "online" &&
          this.claiming !== 0 &&
          this.claiming === this.provider
        )
          this.claim("fresh");
      }),
      runner.remote?.handoff?.subscribe((handoff) => {
        if (handoff !== undefined) this.claim(handoff === "owned" ? "fresh" : "held");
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
      await this.reinstall(runner);
      return {
        close: async () => {
          stop();
          await runner.close?.();
        },
        release: async () => stop(),
        runner,
      };
    } catch (error) {
      stop();
      throw error;
    }
  }

  // Argument and result images are only rendered when someone observes the trace.
  private async record<T>(
    kind: "query" | "mutation" | "action" | "upload",
    name: string,
    args: unknown,
    run: (live: Live) => Promise<T>,
  ): Promise<T> {
    const observed = this.tracer.observed;
    return this.tracer.span(
      `client.${kind}`,
      { function: name, ...(observed ? { args: debugText(args) } : {}) },
      async (live) => {
        const result = await run(live);
        if (observed) live.set({ result_size: debugText(result).length });
        return result;
      },
    );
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

  /** Applies one ordered connection frame; a closed client accepts only its closing frame. */
  protected apply(frame: ConnectionFrame): void {
    const current = this.state.get();
    const local = frame.local ?? current.local;
    let replication = frame.replication ?? current.replication;
    const session = frame.session ?? current.session;
    if (this.uncertain !== undefined && frame.replication !== undefined) {
      const { status } = frame.replication;
      if (status === "closed" || status === "starting") replication = this.uncertain;
      else this.uncertain = undefined;
    }
    if (this.ended && (local.status !== "closed" || replication.status !== "closed")) return;
    const next = Object.freeze({
      local: Object.freeze(local),
      replication: Object.freeze(replication),
      session: Object.freeze(session),
    });
    if (!RuntimeValue.equal(current, next)) this.state.write(next);
  }

  private get readyFrame(): ConnectionFrame {
    return { local: { durable: this.settings.runner?.durable ?? true, status: "ready" } };
  }

  private failLocalStart(cause: unknown): void {
    const error = connectionError(cause, "EMBEDDED_RUNTIME");
    this.apply({ local: { error, status: "failed" } });
    this.blockReplication(
      connectionError(cause, "EMBEDDED_RUNTIME", "Embedded runtime failed to start"),
    );
  }

  private blockReplication(error: EmbeddedConnectionError): void {
    if (this.state.get().replication.status !== "starting") return;
    this.apply({ replication: { error, status: "blocked" } });
  }

  /** The runner once the client is open; a call made before `open` opens it, as Convex's client connects on first use. */
  private async runner(): Promise<Runner> {
    this.ensureNotClosed();
    if (!this.opened) this.start().catch(() => undefined);
    const { runner } = await this.current();
    await this.installing;
    return runner;
  }

  private ensureNotClosed(): void {
    if (this.ended) throw new EmbeddedClosedError();
  }

  // A route that resolved local once stays local: placement is a property of the function. A
  // hosted route blocked on a local id waits for the remote turn that maps it, however long that
  // takes, and fails once no pending write can map it.
  private async route(
    runner: Runner,
    name: string,
    args: Record<string, unknown>,
    kind: "query" | "mutation",
  ): Promise<Extract<RunnerRoute, { execution: "local" | "hosted" }>> {
    // The runtime routes every `local/` name to the device registry, which runs it or refuses it.
    if (name.startsWith(LOCAL_FUNCTION_PREFIX)) return DEVICE_ROUTE;
    const key = `${kind}:${name}`;
    const cached = this.localRoutes.get(key);
    if (cached) return cached;
    while (true) {
      let wake: (() => void) | undefined;
      const changed = new Promise<void>((resolve) => {
        wake = resolve;
      });
      // Read before the route: a turn consumed while it runs has already moved the count.
      const turn = runner.turns.get();
      const stopTurns = runner.turns.subscribe(() => wake?.());
      const stopChanges = runner.changes.subscribe(() => wake?.());
      try {
        const route = await runner.route(name, args, kind, this.madeAs);
        if (route.execution === "local") this.localRoutes.set(key, route);
        if (route.execution === "unmapped") throw new EmbeddedHostedDependencyError();
        if (route.execution !== "blocked") return route;
        if (!this.hosted) throw new EmbeddedOfflineError();
        if (runner.turns.get() === turn) await changed;
      } finally {
        stopTurns();
        stopChanges();
      }
    }
  }

  // A hosted call waits as Convex's client does: for its reply, which that client resends a
  // mutation for across reconnects. Only this client's close ends it sooner, and a write it ends is
  // indeterminate: the deployment may have committed it.
  private async runHosted(
    run: (client: ConvexClient) => Promise<unknown>,
    write?: "mutation",
  ): Promise<unknown> {
    const client = this.requireHostedClient();
    let stop: (() => void) | undefined;
    const closed = new Promise<never>((_, reject) => {
      const ended = (state: EmbeddedConnectionState): void => {
        if (state.local.status !== "closed") return;
        reject(
          write === undefined
            ? new EmbeddedClosedError()
            : new EmbeddedHostedWriteIndeterminateError(
                `Hosted ${write} did not return a definitive result before the client closed.`,
              ),
        );
      };
      stop = this.state.subscribe(ended);
      ended(this.state.get());
    });
    try {
      return await Promise.race([run(client), closed]);
    } finally {
      stop?.();
    }
  }

  private requireHostedClient(): ConvexClient {
    if (this.hostedClient) return this.hostedClient;
    if (!this.hosted) throw new EmbeddedOfflineError();
    const { skipConvexDeploymentUrlCheck, unsavedChangesWarning, verbose } = this.convexOptions;
    const client = new ConvexClient(this.hosted.url, {
      logger: this.log,
      ...(skipConvexDeploymentUrlCheck === undefined ? {} : { skipConvexDeploymentUrlCheck }),
      ...(unsavedChangesWarning === undefined ? {} : { unsavedChangesWarning }),
      ...(verbose === undefined ? {} : { verbose }),
    });
    if (this.fetchToken) client.setAuth(this.fetchToken);
    this.hostedClient = client;
    client.subscribeToConnectionState(() => this.converge());
    return client;
  }

  /** Writes Convex's view of the connection where one of its facts moved. */
  private converge(): void {
    const next = convexState(this.state.get().session, this.hostedClient?.connectionState());
    if (JSON.stringify(next) !== JSON.stringify(this.convex.get())) this.convex.write(next);
  }

  /**
   * Installs the token provider `fetchToken` names (Convex's `setAuth`), or none (`clearAuth`),
   * under the next number. The core reads its token, admits the identity it names and reports
   * `onChange` once; every call and watch made as it waits for that. What the client ran as is
   * withdrawn the moment this is called.
   */
  private install(
    fetchToken: AuthTokenFetcher | undefined,
    change: ((authenticated: boolean) => void) | undefined,
  ): void {
    const replaces = this.provider === 0 ? undefined : this.provider;
    const previous = this.change;
    const provider = this.provider + 1;
    this.provider = provider;
    this.fetchToken = fetchToken;
    this.change = change;
    this.authSource =
      fetchToken === undefined
        ? undefined
        : {
            token: async (forceRefreshToken) => (await fetchToken({ forceRefreshToken })) ?? null,
            change: (authenticated) => {
              try {
                change?.(authenticated);
              } catch (error) {
                reportListenerError(error);
              }
            },
          };
    if (!this.opened) {
      if (fetchToken === undefined) previous?.(false);
      return;
    }
    this.claiming = provider;
    const source = this.authSource;
    const installed = this.installing
      .catch(() => undefined)
      .then(async () => {
        const { restart, runner } = await this.current();
        await runner.identity.install(provider, source, replaces, this.hosted !== undefined);
        restart?.();
      });
    this.installing = installed;
    installed.then(
      () => this.claim("fresh"),
      () => undefined,
    );
    for (const watch of Array.from(this.watches)) watch.restart();
  }

  /**
   * Installs the provider the application set before the runtime launched, on the runtime it
   * launched: a new store has installed none.
   */
  protected async reinstall(runner: Runner): Promise<void> {
    if (this.provider === 0) return;
    await runner.identity.install(
      this.provider,
      this.authSource,
      undefined,
      this.hosted !== undefined,
    );
    this.claiming = this.provider;
    this.claim("fresh");
  }

  /**
   * Makes this page's provider the one the replication session of a store several pages share
   * authenticates with, where the runner is a page's over a worker: the session negotiates the
   * identity, which the core admits. A claim another page outranks, or a session that cannot
   * reach the deployment, is made again once replication runs.
   */
  private claim(standing: Standing): void {
    const provider = this.provider;
    if (this.hosted === undefined || provider === 0 || this.ended) return;
    void this.current()
      .then(async ({ restart, runner }) => {
        if (restart !== undefined || runner.remote === undefined) return;
        await runner.remote.claim(standing, provider);
        if (this.claiming === provider) this.claiming = 0;
      })
      .catch(() => undefined);
  }

  /** What a call made now is made as: the provider installed, none before the first. */
  protected get madeAs(): { provider?: number } {
    return this.provider === 0 ? {} : { provider: this.provider };
  }
}

/**
 * Convex's `ConnectionState` of the replication session, with what the deployment's functions the
 * client runs on its own Convex client have in flight counted beside the session's.
 */
function convexState(session: SessionState, hosted: ConnectionState | undefined): ConnectionState {
  const oldest = [
    session.timeOfOldestInflightRequest,
    hosted?.timeOfOldestInflightRequest?.getTime(),
  ]
    .filter((time) => typeof time === "number")
    .reduce<number | null>((least, time) => (least === null || time < least ? time : least), null);
  return {
    hasInflightRequests: session.hasInflightRequests || (hosted?.hasInflightRequests ?? false),
    isWebSocketConnected: session.isWebSocketConnected,
    timeOfOldestInflightRequest: oldest === null ? null : new Date(oldest),
    hasEverConnected: session.hasEverConnected,
    connectionCount: session.connectionCount,
    connectionRetries: session.connectionRetries,
    inflightMutations: session.inflightMutations + (hosted?.inflightMutations ?? 0),
    inflightActions: session.inflightActions + (hosted?.inflightActions ?? 0),
  };
}

function reference(
  ref: Ref<FunctionKind> | LocalFunction,
  localConfigured: boolean,
): RuntimeReference {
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

function debugText(value: unknown): string {
  try {
    return JSON.stringify(RuntimeValue.convexJson(RuntimeValue.check(value)));
  } catch {
    return JSON.stringify(String(value));
  }
}
