import { Value as RuntimeValue } from "./value";
import type { Value } from "convex/values";
import { Reference } from "../lib/reference";
import type {
  FunctionReference,
  FunctionReference_future,
  FunctionReturnType,
  OptionalRestArgs,
  UserIdentity,
} from "convex/server";
import { ConvexClient, type AuthTokenFetcher } from "convex/browser";
import type { FunctionReference as RuntimeReference } from "./functions";
import { functionName } from "./service";
import type { Runner, RunnerRoute, Standing } from "./runner";
import type { LocalModuleMap, ModuleMap } from "./registry";
import type { RunMutationOptions } from "./mutation";
import type { RunOptions } from "./execute";
import type { StopOnUpdate } from "./watch";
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
  Local,
} from "../local/internal";
import { fieldPending, storeReopen } from "../lib/error";
import {
  EmbeddedClosedError,
  EmbeddedInvalidArgumentError,
  EmbeddedUnsupportedError,
  EmbeddedNotOpenError,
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
import { decodeTokenSubject } from "./token";
import { EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import {
  connectionError,
  type ConnectionFrame,
  type EmbeddedConnectionError,
  type EmbeddedConnectionState,
  type EmbeddedReplicationConnectionState,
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

/**
 * A reactive local-query result.
 *
 * @typeParam T The query result value.
 * @remarks A watcher holds the latest locally materialized result. It does not make an
 * independent hosted subscription and callbacks only signal that callers should read again.
 */
export interface Watch<T> {
  /** Registers an invalidation listener and returns an idempotent unsubscriber. */
  onUpdate(callback: () => void): () => void;

  /** Returns the most recently materialized local result, or `undefined` before the first value. */
  localQueryResult(): T | undefined;
}

/**
 * Application function modules available to the embedded runtime.
 *
 * @remarks Node and Bun clients receive this map from their platform adapter. Browser and Expo
 * applications normally receive an equivalent generated graph from their bundler integration.
 */
export type ConvexModules = ModuleMap;

/**
 * Lazily loaded local function modules available to the embedded runtime.
 *
 * @remarks Each loader resolves a device-only module on demand. The map must match the graph hash
 * recorded by the generated embedded artifact.
 */
export type ConvexLocalModules = LocalModuleMap;

/** @internal */
export type LocalArgs<Fn> =
  LocalFunctionArgs<Fn> extends Record<string, never>
    ? [args?: Record<string, never>]
    : [args: LocalFunctionArgs<Fn>];

/** The hosted identity a client negotiated, shared with the runtime that owns the store. @internal */
export class EmbeddedAuthState {
  fetchToken?: AuthTokenFetcher;
  /**
   * Which token provider `fetchToken` is: every `set` and `clear` installs a new one. A
   * replication session is bound to the provider of its first token and is refused any other's,
   * so it never authenticates as an identity it was not started for.
   */
  provider = 0;
  onChange?: (isAuthenticated: boolean) => void;
  identity: UserIdentity | null = null;
}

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
  /** The application's `@opentelemetry/api` module; every span is mirrored into its tracer. */
  otel?: OpenTelemetry;
  authState?: EmbeddedAuthState;
  hosted?: ConvexEmbeddedRemoteOptions;
  /** The device-only modules the client bundles. */
  localModules?: ConvexLocalModules;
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
 * The platform-neutral Convex Embedded client lifecycle and query surface.
 *
 * Platform entrypoints provide the durable store or the runner over it.
 */
export class EmbeddedClient {
  private closed = false;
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
  protected readonly options: EmbeddedClientOptions;
  protected readonly authState: EmbeddedAuthState;
  protected readonly hosted: ConvexEmbeddedRemoteOptions | undefined;
  private hostedClient: ConvexClient | undefined;
  protected authGeneration = 0;
  /** The generation whose identity the client runs as; -1 while none is settled. */
  protected acceptedAuthGeneration = -1;
  /** The generation whose page has yet to make its provider the shared session's; -1 for none. */
  private claiming = -1;
  /** The generation whose provider named no one, or whose token the deployment refused. */
  private refused = -1;
  /** What `onChange` last reported for the provider installed now. */
  private reported: boolean | undefined;
  /** Written on every provider change and every admission, so a wait on either can end. */
  private readonly identities = new Signal<void>(undefined);
  protected identityReady: Promise<void> = Promise.resolve();
  private identityRefresh: { generation: number; promise: Promise<boolean> } | undefined;
  private readonly state = new Signal<EmbeddedConnectionState>(
    Object.freeze({
      local: Object.freeze({ status: "idle" } as const),
      replication: Object.freeze({ status: "disabled" } as const),
    }),
    true,
  );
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

  /** The local-runtime and hosted-replication state, readable and observable. */
  readonly connection: {
    get(): EmbeddedConnectionState;
    subscribe(listener: (state: EmbeddedConnectionState) => void): () => void;
  } = {
    get: () => this.state.get(),
    subscribe: (listener) => (this.closed ? () => undefined : this.state.subscribe(listener)),
  };

  /** Hosted authentication: `set` installs a token provider, `clear` removes it. */
  readonly auth: {
    set(fetchToken: AuthTokenFetcher, onChange?: (isAuthenticated: boolean) => void): void;
    clear(): void;
  } = {
    set: (fetchToken, onChange) => {
      this.ensureNotClosed();
      this.authState.fetchToken = fetchToken;
      this.authState.onChange = onChange;
      this.hostedClient?.setAuth(fetchToken);
      this.transition();
    },
    clear: () => {
      this.ensureNotClosed();
      this.authState.fetchToken = undefined;
      this.authState.onChange?.(false);
      this.authState.onChange = undefined;
      this.hostedClient?.setAuth(async () => null);
      this.transition();
    },
  };

  /**
   * What only the package's own adapters reach: the upload path and the store as the devtools
   * panel sees it. Every store read and write waits for the local runtime to be ready, so a panel
   * mounted before `client.open()` settles once it does.
   */
  readonly [handle] = {
    upload: (url: string, blob: Blob): Promise<{ storageId: string }> => this.upload(url, blob),
    store: {
      schema: () => this.ready((runner) => runner.schema.read()),
      rows: (table: string, cursor: string | null) =>
        this.ready(async (runner) => runner.rows.read(table, cursor, await this.admitted())),
      write: (table: string, id: string, fields: Record<string, unknown>) =>
        this.ready(async (runner) => runner.rows.write(table, id, fields, await this.admitted())),
      remove: (table: string, id: string) =>
        this.ready(async (runner) => runner.rows.delete(table, id, await this.admitted())),
      clear: () => this.ready(async (runner) => runner.rows.clear(await this.admitted())),
    },
  };

  private async ready<T>(call: (runner: Runner) => Promise<T>): Promise<T> {
    const { connection } = this;
    let { status } = connection.get().local;
    if (status !== "ready" && status !== "closed") {
      status = await new Promise((resolve) => {
        const stop = connection.subscribe(({ local }) => {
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
    this.options = options;
    this.authState = options.authState ?? new EmbeddedAuthState();
    this.hosted = options.hosted;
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
    if (this.closed) throw new EmbeddedClosedError();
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
      if (this.closed) throw new EmbeddedClosedError();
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
        return await runner.query(target, checked, { auth: await this.currentAuth() });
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
  private async loaded(query: QueryReference, args: Record<string, unknown>): Promise<unknown> {
    const watch = new QueryWatch(this, query, args);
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
    ...args: OptionalRestArgs<Mutation>
  ): Promise<FunctionReturnType<Mutation>>;
  mutation<Mutation extends PublicLocalMutation>(
    mutation: Mutation,
    ...args: LocalArgs<Mutation>
  ): LocalFunctionReturns<Mutation>;
  async mutation(
    mutation: Ref<"mutation"> | PublicLocalMutation,
    ...args: [Record<string, Value>?]
  ): Promise<unknown> {
    let settle!: () => void;
    const settled = new Promise<void>((resolve) => {
      settle = resolve;
    });
    this.inflight.add(settled);
    try {
      return await this.mutate(mutation, args[0], settle);
    } finally {
      settle();
      this.inflight.delete(settled);
    }
  }

  private async mutate(
    mutation: Ref<"mutation"> | PublicLocalMutation,
    arg: Record<string, Value> | undefined,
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
        return this.runHosted(
          (client) =>
            client.mutation(Reference.make<FunctionReference<"mutation">>(name), route.args),
          "mutation",
        );
      }
      const options: RunMutationOptions = { auth: await this.currentAuth(), parent: live.id };
      if (route.placement === "replicated") {
        options.mutationId = `${this.runnerId}:${this.nextMutationId++}`;
        options.pushCall = { fn: name, rngSeed: randomId("rng") };
      }
      return runner.mutation(target, checked, options);
    });
  }

  /**
   * Executes a local action on the device, otherwise a Convex action on the hosted deployment.
   *
   * @typeParam Action Hosted action reference or public local action declaration.
   * @param action Callable action reference.
   * @param args Action arguments when required by `action`.
   * @returns The action's result.
   * @throws {@link EmbeddedOfflineError} when a hosted action has no deployment to run on.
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
    return await this.record("action", name, checked, async (live) => {
      const route = await this.route(runner, name, checked, "action");
      live.set({ route: route.execution });
      if (route.execution === "local") {
        return runner.action(target, checked, { auth: await this.currentAuth() });
      }
      return this.runHosted(
        (client) => client.action(Reference.make<FunctionReference<"action">>(name), route.args),
        "action",
      );
    });
  }

  /** Stores a blob behind a local upload URL a mutation minted with `generateUploadUrl`. */
  private async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    const runner = await this.runner();
    return this.record("upload", "storage.upload", { url }, async (live) => {
      live.set({ size: blob.size, content_type: blob.type || undefined });
      const result = await runner.upload(url, blob, { auth: await this.currentAuth() });
      live.set({ storage_id: result.storageId });
      return result;
    });
  }

  /**
   * Creates a reusable local-result watcher for a query.
   *
   * @typeParam Query Query reference or public local query declaration.
   * @param query Callable query reference.
   * @param args Query arguments when required by `query`.
   * @returns A watcher whose result is updated after each local invalidation.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened.
   */
  watch<Query extends Ref<"query">>(
    query: Query,
    ...args: OptionalRestArgs<Query>
  ): Watch<FunctionReturnType<Query>>;
  watch<Query extends PublicLocalQuery>(
    query: Query,
    ...args: LocalArgs<Query>
  ): Watch<Awaited<LocalFunctionReturns<Query>>>;
  watch(query: QueryReference, ...args: [Record<string, Value>?]): Watch<unknown> {
    this.ensureOpen();
    // A watch holds its arguments while it lives, so it holds a frozen copy no caller holds.
    return new QueryWatch(this, query, RuntimeValue.object(args[0] ?? {}, 1, "freeze"));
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
    if (this.closed) throw new StoreEndedError();
    if (!this.opened) return;
    const { runner } = await this.current();
    await runner.flush();
  }

  private async shutdown(): Promise<void> {
    this.closed = true;
    this.uncertain = undefined;
    this.apply({ local: { status: "closed" }, replication: { status: "closed" } });
    for (const watch of this.watches) watch.stop();
    // A runner whose open failed was never adopted, so nothing but this close reaches it.
    const { runner } = this.options;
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
    this.ensureOpen();
    this.watches.add(watch);
    return this.current().then(async ({ runner }) => {
      const auth = await this.currentAuth();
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
              { auth },
            );
      return () => {
        this.watches.delete(watch);
        stop();
      };
    });
  }

  /**
   * Deletes this client's whole local store, and opens it again empty with the same options: every
   * write not yet synced, every local table, every revision only this device holds, and every file
   * not yet uploaded is gone. Meant for a store the client cannot open
   * (`EMBEDDED_STORE_INCOMPATIBLE`), it works whenever it is called; calls made while it runs wait
   * for the fresh store.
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
    if (this.closed) throw new EmbeddedClosedError();
    await this.reopening;
    const watches = Array.from(this.watches);
    const { runner } = this.options;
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
    if (this.closed) throw new EmbeddedClosedError();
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
    if (this.closed || this.reopening !== undefined) return;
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
        if (this.closed) return;
        this.started = this.launch();
        await this.started;
      } catch (error) {
        this.uncertain = undefined;
        this.stranded = { error };
        if (this.closed) return;
        this.apply({
          local: { error: connectionError(error, "EMBEDDED_RUNTIME"), status: "failed" },
          replication: {
            error: connectionError(error, "EMBEDDED_RUNTIME", "Embedded store failed to reopen"),
            status: "blocked",
          },
        });
        return;
      }
      if (this.closed) return;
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

  /** Opens the runtime the client calls: here the runner another owner built. */
  /**
   * A call's arguments as this client hands them on: checked, every absent field left out. A page
   * posts them to its worker, whose structured clone is the copy the handler runs on, so they are
   * shared as they are.
   */
  protected args(args: Record<string, Value> | undefined): Record<string, Value | undefined> {
    return RuntimeValue.object(args ?? {}, 1, "share");
  }

  protected async launch(): Promise<ClientState> {
    const { runner } = this.options;
    if (runner === undefined)
      throw new EmbeddedInvalidArgumentError("The embedded client has no runner or store.");
    await runner.open?.();
    return this.adopt(runner);
  }

  /** Deletes the local store, which no runtime of this client holds. */
  protected async delete(): Promise<void> {
    const { runner } = this.options;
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
    // again once replication runs. Every move of the shared store's partition is judged here.
    const stops = [
      runner.connection?.subscribe((frame) => {
        this.apply(frame);
        if (
          this.hosted !== undefined &&
          frame.replication?.status === "online" &&
          this.claiming === this.authGeneration
        )
          void this.refreshIdentity(this.authGeneration, "fresh");
      }),
      runner.remote?.partition?.subscribe(() => void this.verify().catch(() => undefined)),
      runner.remote?.handoff?.subscribe((handoff) => {
        const generation = this.authGeneration;
        if (handoff === undefined || this.hosted === undefined || generation === 0) return;
        const standing =
          handoff === "owned"
            ? "fresh"
            : this.acceptedAuthGeneration === generation
              ? "held"
              : "standby";
        void this.refreshIdentity(generation, standing);
      }),
    ];
    const stop = (): void => {
      forwarding.stop?.();
      forwarding.stop = undefined;
      if (this.forwarding === forwarding) this.forwarding = undefined;
      for (const stop of stops) stop?.();
    };
    try {
      if (this.closed) throw new EmbeddedClosedError();
      this.identify(runner, this.hosted !== undefined);
      if (this.hosted !== undefined && this.authGeneration === 0)
        void this.refreshRunnerIdentity(runner, 0, undefined);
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
    if (this.uncertain !== undefined && frame.replication !== undefined) {
      const { status } = frame.replication;
      if (status === "closed" || status === "starting") replication = this.uncertain;
      else this.uncertain = undefined;
    }
    if (this.closed && (local.status !== "closed" || replication.status !== "closed")) return;
    const next = Object.freeze({
      local: Object.freeze(local),
      replication: Object.freeze(replication),
    });
    if (!RuntimeValue.equal(current, next)) this.state.write(next);
  }

  private get readyFrame(): ConnectionFrame {
    return { local: { durable: this.options.runner?.durable ?? true, status: "ready" } };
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

  private async runner(): Promise<Runner> {
    this.ensureOpen();
    const { runner } = await this.current();
    await this.currentAuth();
    return runner;
  }

  private ensureOpen(): void {
    this.ensureNotClosed();
    if (!this.opened) throw new EmbeddedNotOpenError();
  }

  private ensureNotClosed(): void {
    if (this.closed) throw new EmbeddedClosedError();
  }

  // A route that resolved local once stays local: placement is a property of the function. A
  // hosted route blocked on a local id waits for the remote turn that maps it, however long that
  // takes, and fails once no pending write can map it.
  private async route(
    runner: Runner,
    name: string,
    args: Record<string, unknown>,
    kind: FunctionKind,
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
        const route = await runner.route(name, args, kind, await this.admitted());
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
  // mutation for across reconnects and fails an action with once its connection was lost. Only
  // this client's close ends it sooner, and a write it ends is indeterminate: the deployment may
  // have committed it.
  private async runHosted(
    run: (client: ConvexClient) => Promise<unknown>,
    write?: "mutation" | "action",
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
    const client = new ConvexClient(this.hosted.url, {
      logger: false,
      unsavedChangesWarning: false,
    });
    if (this.authState.fetchToken) client.setAuth(this.authState.fetchToken);
    this.hostedClient = client;
    return client;
  }

  /**
   * One path for `set` and `clear`. The identity the client ran as is withdrawn at once: every
   * call, upload and watch waits for the next to be admitted, every watch drops what it answered,
   * and the session bound to the replaced provider is restarted.
   */
  private transition(): void {
    this.authState.provider += 1;
    this.authState.identity = null;
    this.acceptedAuthGeneration = -1;
    this.reported = undefined;
    const generation = ++this.authGeneration;
    this.identities.write(undefined);
    if (!this.opened) return;
    const settling = this.current().then(({ restart, runner }) => {
      restart?.();
      return this.settle(runner, generation, restart === undefined && this.hosted !== undefined);
    });
    this.identityReady = this.admission(generation, settling);
    for (const watch of this.watches) watch.restart();
  }

  /**
   * The identity a launched store runs as: the one it last accepted until the application
   * installs or clears a provider, and after that, the one the change settles.
   */
  protected identify(runner: Runner, direct: boolean): void {
    const generation = this.authGeneration;
    this.authState.identity = null;
    this.acceptedAuthGeneration = -1;
    const settling =
      generation === 0
        ? runner.identity.read().then((cached) => {
            this.admit(generation, cached?.identity ?? null);
          })
        : this.settle(runner, generation, direct);
    this.identityReady = this.admission(generation, settling);
  }

  /**
   * Settles the identity `generation` runs as. A provider whose token names no one, as Convex's
   * client judges it (a null token, then a null forced refresh), is signed out, and signed out is
   * the unauthenticated partition, known offline. Any other provider's identity is the
   * deployment's answer, which moves the store to its partition; before it comes, the identity the
   * store holds stands only when the provider's token names that identity's issuer and subject, so
   * a start under the same user runs offline and any other provider waits for the deployment.
   * `direct` negotiates here, in a page's claim on its worker's shared session; an in-process
   * session negotiates when it attaches.
   */
  private async settle(runner: Runner, generation: number, direct: boolean): Promise<void> {
    const { fetchToken } = this.authState;
    if (generation !== this.authGeneration) return;
    // A page's `clear` claims the shared session too, or it would go on negotiating the identity
    // of the page that held it.
    if (direct) {
      this.claiming = generation;
      void this.refreshIdentity(generation, "fresh");
    }
    if (fetchToken !== undefined) {
      const token = await this.token(fetchToken);
      if (generation !== this.authGeneration) return;
      if (token !== null) {
        const identity = (await runner.identity.read())?.identity ?? null;
        if (identity !== null && EmbeddedClient.names(token, identity)) {
          this.admit(generation, identity);
          return;
        }
        if (this.hosted === undefined && generation === this.authGeneration) {
          throw new EmbeddedOfflineError(
            "The token provider names an identity this device has not accepted, and no deployment is configured to accept it.",
          );
        }
        return;
      }
      this.refused = generation;
    }
    await runner.identity.write(EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY);
    this.admit(generation, null);
  }

  /** The provider's token, `null` when it names no one, or `undefined` when it cannot say now. */
  private async token(fetchToken: AuthTokenFetcher): Promise<string | null | undefined> {
    try {
      return (
        (await fetchToken({ forceRefreshToken: false })) ??
        (await fetchToken({ forceRefreshToken: true })) ??
        null
      );
    } catch {
      return undefined;
    }
  }

  private static names(token: string | undefined, identity: UserIdentity): boolean {
    const named = decodeTokenSubject(token);
    return named?.issuer === identity.issuer && named.subject === identity.subject;
  }

  /**
   * Judges a move of a store several pages share. Until it installs or clears a provider, a page
   * runs as whatever identity the store holds; after, only while the store holds its own: the one
   * its token names, signed out for no provider, or signed out once its provider was refused. A
   * page whose identity the store left waits, its watches loading, until the store returns to it
   * or its next provider change settles.
   */
  private async verify(): Promise<void> {
    const generation = this.authGeneration;
    const { runner } = await this.current();
    const identity = (await runner.identity.read())?.identity ?? null;
    if (generation !== this.authGeneration) return;
    const { fetchToken } = this.authState;
    const own =
      generation === 0 ||
      (identity === null
        ? fetchToken === undefined || this.refused === generation
        : fetchToken !== undefined &&
          EmbeddedClient.names((await this.token(fetchToken)) ?? undefined, identity));
    if (own) this.admit(generation, identity);
    else this.withdraw(generation);
  }

  private withdraw(generation: number): void {
    if (generation !== this.authGeneration || this.acceptedAuthGeneration !== generation) return;
    this.acceptedAuthGeneration = -1;
    this.authState.identity = null;
    this.identityReady = this.admission(generation, new Promise<void>(() => undefined));
    for (const watch of this.watches) watch.restart();
  }

  /** Resolves once `generation` is admitted or replaced, and rejects if settling it failed. */
  private admission(generation: number, settling: Promise<void>): Promise<void> {
    const ready = new Promise<void>((resolve, reject) => {
      const settled = () =>
        this.acceptedAuthGeneration === generation || this.authGeneration !== generation;
      if (settled()) {
        resolve();
        return;
      }
      const stop = this.identities.subscribe(() => {
        if (!settled()) return;
        stop();
        resolve();
      });
      settling.catch((error: unknown) => {
        stop();
        reject(error);
      });
    });
    ready.catch(() => undefined);
    return ready;
  }

  /**
   * Runs the client as `identity` for `generation`. `onChange` reports as Convex's `setAuth` does:
   * `true` once an identity is admitted, `false` once the provider is refused, each once per
   * provider; a provider still waiting for the deployment (offline) reports nothing.
   */
  private admit(generation: number, identity: UserIdentity | null): boolean {
    if (generation !== this.authGeneration) return false;
    const moved =
      this.acceptedAuthGeneration === generation &&
      this.authState.identity?.tokenIdentifier !== identity?.tokenIdentifier;
    this.authState.identity = identity;
    this.acceptedAuthGeneration = generation;
    this.identities.write(undefined);
    if (moved) for (const watch of this.watches) watch.restart();
    const authenticated = identity !== null;
    if (this.reported !== authenticated) {
      this.reported = authenticated;
      this.authState.onChange?.(authenticated);
    }
    return true;
  }

  /** `claim`: the standing a page claims its worker's shared session with, or none to read. */
  protected refreshIdentity(generation: number, claim: Standing | undefined): Promise<boolean> {
    if (claim === undefined && this.acceptedAuthGeneration === generation)
      return Promise.resolve(true);
    if (this.identityRefresh?.generation === generation) return this.identityRefresh.promise;
    const promise = this.current()
      .then(({ runner }) => this.refreshRunnerIdentity(runner, generation, claim))
      .finally(() => {
        if (this.identityRefresh?.promise === promise) this.identityRefresh = undefined;
      });
    this.identityRefresh = { generation, promise };
    return promise;
  }

  /**
   * Admits the identity a session negotiated under this client's own provider: its in-process
   * session, or the shared one a page's `claim` made its own. One that names no one while a
   * provider is installed is the deployment refusing that provider's token.
   */
  protected async refreshRunnerIdentity(
    runner: Runner,
    generation: number,
    claim: Standing | undefined,
  ): Promise<boolean> {
    if (generation !== this.authGeneration) return false;
    try {
      const identity =
        claim === undefined
          ? runner.remote?.identity.read()
          : runner.remote?.identity.claim(claim, this.authState.provider);
      const accepted = await identity;
      if (accepted === undefined || generation !== this.authGeneration) return false;
      if (accepted.identity === null && this.authState.fetchToken !== undefined)
        this.refused = generation;
      if (!this.admit(generation, accepted.identity)) return false;
      if (claim !== undefined && this.claiming === generation) this.claiming = -1;
      return true;
    } catch {
      return false;
    }
  }

  /** What the store's devtools window runs as: the identity the client runs as. */
  private async admitted(): Promise<RunOptions> {
    return { auth: await this.currentAuth() };
  }

  /** The identity the client runs as, once the latest provider change is settled. */
  private async currentAuth(): Promise<UserIdentity | null> {
    let ready: Promise<void>;
    do {
      ready = this.identityReady;
      await ready;
    } while (ready !== this.identityReady);
    return this.authState.identity;
  }
}

/**
 * One query's reactive local result: the runner or hosted subscription it holds while anyone
 * listens, and the latest value or error it delivered.
 */
class QueryWatch implements Watch<unknown> {
  private value: unknown;
  private error: unknown;
  private readonly callbacks = new Set<() => void>();
  private subscription: Promise<StopOnUpdate> | undefined;
  private detached = false;
  private generation = 0;

  constructor(
    private readonly client: EmbeddedClient,
    private readonly query: QueryReference,
    private readonly args: Record<string, unknown>,
  ) {}

  onUpdate(callback: () => void): () => void {
    this.subscription ??= this.open();
    this.callbacks.add(callback);
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      this.callbacks.delete(callback);
      if (this.callbacks.size === 0) this.stop();
    };
  }

  localQueryResult(): unknown {
    if (this.error) throw this.error;
    return this.value;
  }

  /**
   * Takes the subscription off the runner that is about to close, keeping its listeners. Nothing
   * is delivered until `attach` subscribes it on the runner the client reopened.
   */
  async detach(): Promise<void> {
    const previous = this.subscription;
    if (previous === undefined) return;
    this.subscription = undefined;
    this.detached = true;
    this.generation += 1;
    await previous.then((stop) => stop()).catch(() => undefined);
  }

  /**
   * Withdraws what the watch answered under an identity the client no longer runs as: its
   * listeners read loading, and it subscribes again under the identity settled next.
   */
  restart(): void {
    const previous = this.subscription;
    this.generation += 1;
    if (previous === undefined && this.value === undefined && this.error === undefined) return;
    this.value = undefined;
    this.error = undefined;
    // The replaced subscription stops before the next one starts: its stop takes the watch off
    // the client, which the next subscription puts it back on.
    if (previous !== undefined) {
      this.subscription = previous
        .then((stop) => stop())
        .catch(() => undefined)
        .then(() => this.open());
    }
    this.notify();
  }

  /** Subscribes a detached watch on the client's current runner. */
  attach(): void {
    if (!this.detached) return;
    this.detached = false;
    if (this.callbacks.size === 0) return;
    this.subscription = this.open();
  }

  // Each subscription publishes under its own generation, so a runner that is closing cannot
  // deliver a late result into the subscription that replaced it.
  private open(): Promise<StopOnUpdate> {
    const generation = ++this.generation;
    const publish = (value: unknown, error: unknown) => {
      if (generation === this.generation) this.publish(value, error);
    };
    return this.client.subscribe(this, this.query, this.args, publish).catch((error: unknown) => {
      publish(undefined, error);
      return () => undefined;
    });
  }

  /** Ends the subscription; a value that lands afterwards is not delivered. */
  stop(): void {
    const { subscription } = this;
    this.subscription = undefined;
    this.generation += 1;
    this.callbacks.clear();
    void subscription?.then((stop) => stop());
  }

  private publish(value: unknown, error: unknown): void {
    if (this.subscription === undefined) return;
    this.value = value;
    this.error = error;
    this.notify();
  }

  private notify(): void {
    for (const callback of Array.from(this.callbacks)) {
      try {
        callback();
      } catch (error) {
        reportListenerError(error);
      }
    }
  }
}

function reference(
  ref: Ref<FunctionKind> | LocalFunction,
  localConfigured: boolean,
): RuntimeReference {
  const local = Local.decode(ref);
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
