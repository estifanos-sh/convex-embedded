import { Value as RuntimeValue } from "./value";
import type { Value } from "convex/values";
import { Reference } from "../lib/reference";
import type { StorageBackend } from "../storage/binding";
import type {
  FunctionReference,
  FunctionReturnType,
  OptionalRestArgs,
  UserIdentity,
} from "convex/server";
import { ConvexClient, type AuthTokenFetcher } from "convex/browser";
import type { FunctionReference as RuntimeReference } from "./functions";
import { functionName } from "./service";
import { LOCAL_FUNCTION_PREFIX } from "./registry";
import { LocalRunner, type Runner, type RunnerRoute } from "./runner";
import {
  LOCAL_UNCONFIGURED_ERROR,
  type LocalModuleMap,
  type ModuleMap,
  type RuntimeFunctionManifest,
} from "./registry";
import type { RunMutationOptions } from "./mutation";
import type { StopOnUpdate } from "./watch";
import type {
  LocalFunctionArgs,
  LocalFunctionReturns,
  LocalAction,
  PublicLocalMutation,
  PublicLocalQuery,
} from "../local/types";
import {
  EMBEDDED_LOCAL_GRAPH_HASH,
  EMBEDDED_LOCAL_REFERENCE,
  Local,
  validateLocalSetup,
} from "../local/internal";
import { storeReopen, remoteDeploymentMismatch } from "../lib/error";
import { Setup } from "../storage/setup";
import type { StoreSchema } from "../storage/types";
import { getTimerTime } from "../lib/time";
import {
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedInvalidArgumentError,
  EmbeddedUnsupportedError,
  EmbeddedNotOpenError,
  EmbeddedOpenMismatchError,
  EmbeddedHostedDependencyError,
  EmbeddedHostedWriteIndeterminateError,
  EmbeddedOfflineError,
  reportListenerError,
} from "../lib/error";
import { randomId } from "../lib/random";
import { handle } from "./handle";
import { OtelMirror, type OpenTelemetry } from "./otel";
import { Signal } from "../lib/signal";
import { Replication } from "./replicate";
import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import {
  connectionError,
  type ConnectionFrame,
  type EmbeddedConnectionError,
  type EmbeddedConnectionState,
  type EmbeddedReplicationConnectionState,
} from "./connection";
import { Trace, type Attributes, type Live, type Span, type SpanEvent } from "./trace";
import type { FieldValue } from "../merge/binding";
import type {
  CountHandle,
  CountOptions,
  DocHandle,
  DocOptions,
  Field,
  FieldOptions,
  MergeCountScope,
  MergeDocScope,
  MergeFieldAddress,
  MergeSetScope,
  MergeTextScope,
  SetHandle,
  SetOptions,
  TextHandle,
  TextOptions,
} from "./field";
import { decodeCapability, type MergeFieldCapabilityKind } from "../schema/document";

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
export type LocalSetupAction = LocalAction<"internal", any, any>;

type ValidLocalSetup<Setup extends LocalSetupAction> = keyof LocalFunctionArgs<Setup> extends never
  ? Awaited<LocalFunctionReturns<Setup>> extends null
    ? Setup
    : never
  : never;

/** @internal */
export type LocalArgs<Fn> =
  LocalFunctionArgs<Fn> extends Record<string, never>
    ? [args?: Record<string, never>]
    : [args: LocalFunctionArgs<Fn>];

/** A bundled setup action as its module graph stamped it. @internal */
export interface LocalSetup {
  graphHash: string;
  reference: string;
}

/** The hosted identity a client negotiated, shared with the runtime that owns the store. @internal */
export class EmbeddedAuthState {
  fetchToken?: AuthTokenFetcher;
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
 * A runner another owner built: the client opens it with the stamped setup, closes it with the
 * client, and, after a failed open, asks it to reset the local store before opening again.
 * @internal
 */
export interface EmbeddedRunner extends Runner {
  open?(setup: LocalSetup | undefined): Promise<void>;
  reset?(): Promise<void>;
}

/** A store the client builds its local runtime over; `open` is the platform's one act of I/O. @internal */
export interface EmbeddedStore {
  manifest?: RuntimeFunctionManifest;
  modules: ConvexModules;
  schema: StoreSchema;
  open(): Promise<StorageBackend>;
  /** Deletes the store `open` opens; called only while no store of it is open. */
  delete(): Promise<void>;
}

/** @internal */
export interface EmbeddedClientOptions {
  /** The application's `@opentelemetry/api` module; every span is mirrored into its tracer. */
  otel?: OpenTelemetry;
  authState?: EmbeddedAuthState;
  hosted?: ConvexEmbeddedRemoteOptions;
  /** The device-only modules the client bundles; a setup action must be registered in them. */
  localModules?: ConvexLocalModules;
  /** The module graph a setup action must be stamped with, when the platform pins one. */
  moduleGraphHash?: string;
  runner?: EmbeddedRunner;
  store?: EmbeddedStore;
}

const HOSTED_TIMEOUT_MS = 30_000;

interface ClientState {
  close: () => Promise<void>;
  /** Stops listening to a runner another owner built, leaving it to reset its own store. */
  release?: () => void;
  runner: Runner;
}

type FunctionKind = "query" | "mutation" | "action";
type LocalFunction = PublicLocalQuery | PublicLocalMutation | LocalSetupAction;
type LocalRoute = Extract<RunnerRoute, { execution: "local" }>;
const DEVICE_ROUTE: LocalRoute = Object.freeze({ execution: "local", placement: "local" });
type QueryReference = FunctionReference<"query"> | PublicLocalQuery;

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
  private closePromise: Promise<void> | undefined;
  private nextMutationId = 1;
  private readonly localRoutes = new Map<string, LocalRoute>();
  private readonly watches = new Set<QueryWatch>();
  private started!: Promise<ClientState>;
  private readonly options: EmbeddedClientOptions;
  private openIdentity: string | undefined;
  private openSetup: LocalSetupAction | undefined;
  private readonly authState: EmbeddedAuthState;
  private readonly hosted: ConvexEmbeddedRemoteOptions | undefined;
  private hostedClient: ConvexClient | undefined;
  private authGeneration = 0;
  private acceptedAuthGeneration = -1;
  private identityReady: Promise<void> = Promise.resolve();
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
      const generation = ++this.authGeneration;
      if (this.opened) this.refreshIdentity(generation).catch(() => undefined);
    },
    clear: () => {
      this.ensureNotClosed();
      this.authState.fetchToken = undefined;
      this.authState.identity = null;
      this.authState.onChange?.(false);
      this.authState.onChange = undefined;
      this.hostedClient?.setAuth(async () => null);
      const generation = ++this.authGeneration;
      if (this.opened) this.identityReady = this.clearIdentity(generation);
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
        this.ready((runner) => runner.rows.read(table, cursor)),
      write: (table: string, id: string, fields: Record<string, unknown>) =>
        this.ready((runner) => runner.rows.write(table, id, fields)),
      remove: (table: string, id: string) => this.ready((runner) => runner.rows.delete(table, id)),
      clear: () => this.ready((runner) => runner.rows.clear()),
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
   * Opens a collaborative document field through its authorized capability query.
   *
   * @typeParam Args The capability query's arguments.
   * @typeParam Projection Materialized document projection.
   * @param options The field's capability query and its arguments.
   * @returns The open map-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened, or an error when the
   * configured runtime has no native collaborative-field support.
   * @example
   * ```ts
   * const body = await client.doc({ query: api.documents.body, args: { id } });
   * ```
   */
  doc<Args extends Record<string, Value>, Projection extends Value>(
    options: DocOptions<Args, Projection>,
  ): Promise<DocHandle<Projection>> {
    return this.field<MergeDocScope<Projection>, "map">("doc", "map", options);
  }

  /**
   * Opens a collaborative text field through its authorized capability query.
   *
   * @typeParam Args The capability query's arguments.
   * @param options The field's capability query and its arguments.
   * @returns The open text-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened.
   */
  text<Args extends Record<string, Value>>(options: TextOptions<Args>): Promise<TextHandle> {
    return this.field<MergeTextScope, "text">("text", "text", options);
  }

  /**
   * Opens a collaborative counter field through its authorized capability query.
   *
   * @typeParam Args The capability query's arguments.
   * @param options The field's capability query and its arguments.
   * @returns The open count-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened.
   */
  count<Args extends Record<string, Value>>(options: CountOptions<Args>): Promise<CountHandle> {
    return this.field<MergeCountScope, "count">("count", "count", options);
  }

  /**
   * Opens a collaborative set field through its authorized capability query.
   *
   * @typeParam Args The capability query's arguments.
   * @typeParam Member Value category admitted by the set.
   * @param options The field's capability query and its arguments.
   * @returns The open set-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened.
   */
  set<Args extends Record<string, Value>, Member>(
    options: SetOptions<Args, Member>,
  ): Promise<SetHandle<Member>> {
    return this.field<MergeSetScope<Member>, "set", Member>("set", "set", options);
  }

  /**
   * Opens the local runtime and, when configured, starts hosted replication.
   *
   * @typeParam Setup A no-argument internal setup action included in the loaded device graph.
   * @param setup Optional one-time local setup action.
   * @returns Resolves after durable storage and the local runtime are ready.
   * @throws {@link EmbeddedOpenMismatchError} when a later call supplies a different setup action.
   */
  open(): Promise<void>;
  open<Setup extends LocalSetupAction>(setup: ValidLocalSetup<Setup>): Promise<void>;
  open(setup?: LocalSetupAction): Promise<void> {
    return this.start(setup);
  }

  private async start(setup: LocalSetupAction | undefined): Promise<void> {
    if (this.closed) throw new EmbeddedClosedError();
    const identity = setupIdentity(setup);
    if (this.opened) {
      if (this.openIdentity !== identity) throw new EmbeddedOpenMismatchError();
      await this.started;
      return;
    }
    this.opened = true;
    this.openSetup = setup;
    this.openIdentity = identity;
    this.apply({
      local: { status: "starting" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
    });
    this.started = Promise.resolve().then(() => this.launch(setup));
    void this.started.then(
      () => this.apply({ local: { persistence: "durable", status: "ready" } }),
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
  query<Query extends FunctionReference<"query">>(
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
    const checked = frozen(args[0]);
    return await this.record("query", name, checked, async (live) => {
      const route = await this.route(runner, name, checked, "query");
      live.set({ route: route.execution });
      if (route.execution === "hosted") {
        return this.runHosted((client) =>
          client.query(Reference.make<FunctionReference<"query">>(name), route.args),
        );
      }
      return runner.query(target, checked, { auth: await this.currentAuth() });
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
  mutation<Mutation extends FunctionReference<"mutation">>(
    mutation: Mutation,
    ...args: OptionalRestArgs<Mutation>
  ): Promise<FunctionReturnType<Mutation>>;
  mutation<Mutation extends PublicLocalMutation>(
    mutation: Mutation,
    ...args: LocalArgs<Mutation>
  ): LocalFunctionReturns<Mutation>;
  async mutation(
    mutation: FunctionReference<"mutation"> | PublicLocalMutation,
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
    mutation: FunctionReference<"mutation"> | PublicLocalMutation,
    arg: Record<string, Value> | undefined,
    handedOff: () => void,
  ): Promise<unknown> {
    const runner = await this.runner();
    const target = reference(mutation, runner.local.configured);
    const name = functionName(target);
    const checked = frozen(arg);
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
        options.mutationIsFresh = true;
        options.mutationId = `${this.runnerId}:${this.nextMutationId++}`;
        options.pushCall = { fn: name, rngSeed: randomId("rng") };
      }
      return runner.mutation(target, checked, options);
    });
  }

  /**
   * Executes a hosted Convex action.
   *
   * @typeParam Action Hosted action reference.
   * @param action Callable action reference.
   * @param args Action arguments when required by `action`.
   * @returns The action's result.
   * @throws {@link EmbeddedOfflineError} when no hosted deployment is available.
   */
  action<Action extends FunctionReference<"action">>(
    action: Action,
    ...args: OptionalRestArgs<Action>
  ): Promise<FunctionReturnType<Action>>;
  async action(
    action: FunctionReference<"action">,
    ...args: [Record<string, Value>?]
  ): Promise<unknown> {
    const runner = await this.runner();
    const name = functionName(action);
    const checked = frozen(args[0]);
    return await this.record("action", name, checked, async (live) => {
      const route = await this.route(runner, name, checked, "action");
      live.set({ route: route.execution });
      if (route.execution !== "hosted") {
        throw new EmbeddedUnsupportedError("Actions must resolve to hosted execution.");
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
      const result = await runner.upload(url, blob);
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
  watch<Query extends FunctionReference<"query">>(
    query: Query,
    ...args: OptionalRestArgs<Query>
  ): Watch<FunctionReturnType<Query>>;
  watch<Query extends PublicLocalQuery>(
    query: Query,
    ...args: LocalArgs<Query>
  ): Watch<Awaited<LocalFunctionReturns<Query>>>;
  watch(query: QueryReference, ...args: [Record<string, Value>?]): Watch<unknown> {
    this.ensureOpen();
    return new QueryWatch(this, query, frozen(args[0]));
  }

  /**
   * Closes the local runtime, replication transport, field handles, and active watchers.
   *
   * @returns Resolves after owned runtime resources have stopped, or rejects with the failure that
   * kept one from stopping cleanly, such as a store's failed shutdown sync. Repeated calls share
   * this result.
   */
  async close(): Promise<void> {
    if (this.closePromise) return this.closePromise;
    this.closed = true;
    this.uncertain = undefined;
    this.apply({ local: { status: "closed" }, replication: { status: "closed" } });
    for (const watch of this.watches) watch.stop();
    // A runner whose open failed was never adopted, so nothing but this close reaches it.
    const { runner } = this.options;
    this.closePromise = (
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
    return this.closePromise;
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
              { auth: await this.currentAuth() },
            );
      return () => {
        this.watches.delete(watch);
        stop();
      };
    });
  }

  private async field<S, K extends "map" | "text" | "count" | "set", Member = FieldValue<S>>(
    kind: MergeFieldAddress["kind"],
    root: K,
    options: FieldOptions<Record<string, Value>, unknown>,
  ): Promise<Field<S, K, Member>> {
    this.ensureOpen();
    const runner = await this.runner();
    if (runner.field === undefined) {
      throw new EmbeddedUnsupportedError(
        "This embedded runtime does not expose native collaborative fields.",
      );
    }
    const args = structuredClone(options.args);
    const query: FunctionReference<"query"> = options.query;
    const capabilityKind: MergeFieldCapabilityKind = kind === "doc" ? "docField" : `${kind}Field`;
    const capability = decodeCapability(await this.query(query, args), capabilityKind);
    if (capability === undefined) {
      throw new EmbeddedInvalidArgumentError(
        `Authorized ${capabilityKind} query did not return a collaborative field capability.`,
      );
    }
    const address: MergeFieldAddress = Object.freeze({
      table: capability.table,
      rowId: capability.rowId,
      field: capability.field,
      kind,
    });
    // The capability query is the subscription that discloses this field: a query that merely
    // lists the row replicates the field as a manifest only, so the field's history flows while
    // the handle holds this watch and stops with it — and the open below waits for it to land.
    const release = this.watch(query, args).onUpdate(() => undefined);
    try {
      return await runner.field.open<S, K, Member>(address, release);
    } catch (error) {
      release();
      throw error;
    }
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
    const { runner, store } = this.options;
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
      if (store !== undefined) {
        await state?.close().catch((error: unknown) => {
          if (!storeReopen(error)) throw error;
        });
      } else {
        state?.release?.();
      }
    }
    if (store !== undefined) await store.delete();
    else if (runner?.reset !== undefined) await runner.reset();
    else throw new EmbeddedUnsupportedError("This embedded runtime cannot reset its local store.");
    this.stranded = undefined;
    this.uncertain = undefined;
    this.localRoutes.clear();
    if (this.closed) throw new EmbeddedClosedError();
    if (!wasOpen) return this.start(undefined);
    this.apply({
      local: { status: "starting" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
    });
    this.started = this.launch(this.openSetup);
    try {
      await this.started;
    } catch (error) {
      this.failLocalStart(error);
      throw error;
    }
    this.apply({ local: { persistence: "durable", status: "ready" } });
    for (const watch of watches) watch.attach();
  }

  /**
   * Recovers from a page commit whose outcome the store could not report. The store is closed and
   * reopened through the same source, which keeps its path and identity partition; the fresh
   * store resolves the uncertain page against its durable receipt before replication resumes.
   * Nothing is deleted: a reopen that fails leaves the store as it was and blocks replication.
   */
  private reopen(): void {
    if (this.closed || this.reopening !== undefined || this.options.store === undefined) return;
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
        this.started = this.launch(this.openSetup);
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
      this.apply({ local: { persistence: "durable", status: "ready" } });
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

  private async launch(setup: LocalSetupAction | undefined): Promise<ClientState> {
    if (this.closed) throw new EmbeddedClosedError();
    const { runner, store } = this.options;
    const stamped =
      setup === undefined
        ? undefined
        : await this.stamped(setup, store === undefined ? "browser" : "local");
    if (store !== undefined) return this.init(store, stamped);
    if (runner === undefined)
      throw new EmbeddedInvalidArgumentError("The embedded client has no runner or store.");
    await runner.open?.(stamped);
    return this.adopt(runner);
  }

  private async stamped(
    setup: LocalSetupAction,
    environment: "browser" | "local",
  ): Promise<LocalSetup> {
    const stamped = stamp(setup);
    const { localModules, moduleGraphHash } = this.options;
    if (moduleGraphHash !== undefined && stamped.graphHash !== moduleGraphHash) {
      throw new EmbeddedInvalidArgumentError(
        `Candidate setup does not match the loaded ${environment} module graph. Import it from this application build.`,
      );
    }
    await validateLocalSetup(stamped, localModules, environment);
    return stamped;
  }

  private async adopt(runner: EmbeddedRunner): Promise<ClientState> {
    const forwarding: NonNullable<typeof this.forwarding> = { runner, stop: undefined };
    this.forwarding = forwarding;
    this.forward(this.tracer.observed);
    const stops = [runner.connection?.subscribe((frame) => this.apply(frame))];
    const stop = (): void => {
      forwarding.stop?.();
      forwarding.stop = undefined;
      if (this.forwarding === forwarding) this.forwarding = undefined;
      for (const stop of stops) stop?.();
    };
    try {
      if (this.closed) throw new EmbeddedClosedError();
      await this.readCachedIdentity(runner, this.authGeneration);
      if (this.hosted !== undefined) void this.refreshRunnerIdentity(runner, this.authGeneration);
      return {
        close: async () => {
          stop();
          await runner.close?.();
        },
        release: stop,
        runner,
      };
    } catch (error) {
      stop();
      throw error;
    }
  }

  private async init(source: EmbeddedStore, setup: LocalSetup | undefined): Promise<ClientState> {
    const schema =
      setup === undefined
        ? source.schema
        : { ...source.schema, setupHash: this.openIdentity ?? "" };
    const moduleGraphHash = this.options.moduleGraphHash ?? "direct-runtime";
    const store = await source.open();
    const hosted = this.hosted;
    const opening = this.tracer.open("runtime.open", { runner: "local", persistence: "durable" });
    let runner: Runner;
    try {
      opening.event("store-open");
      runner = await new Setup<LocalRunner>(store, {
        runner: async ({ schema: runnerSchema, mode, remote }) => {
          const candidateRunner = new LocalRunner(source.modules, store, runnerSchema, {
            trace: this.tracer,
            localModules: this.options.localModules,
            manifest: source.manifest,
            mode,
            moduleGraphHash,
            remote,
          });
          await candidateRunner.local.ready;
          return candidateRunner;
        },
        progress: () => opening.event("store-setup"),
        remote: hosted !== undefined,
        schema,
        action:
          setup &&
          (async (setupRunner) => {
            await setupRunner.action(setup.reference, {}, { allowInternal: true, auth: null });
          }),
      }).open();
    } catch (error) {
      this.tracer.close(opening, error);
      await store.close();
      throw error;
    }
    let loop: Replication | undefined;
    try {
      await this.readCachedIdentity(runner, this.authGeneration);
      if (hosted !== undefined) {
        const remote = store.remote;
        opening.event("remote-attach");
        let attached = false;
        // The loop attaches the surface on its first turn: an attach that fails backs off and
        // retries as a failed pull does, and a tick delivered while attaching is consumed.
        loop = new Replication(
          remote,
          runner,
          async () => {
            if (!attached) {
              try {
                await remote.start({
                  auth: async (request) =>
                    (await this.authState.fetchToken?.({
                      forceRefreshToken: request?.forceRefreshToken ?? false,
                    })) ?? null,
                  contractId: CURRENT_WIRE_CONTRACT_ID,
                  convexClientHeader: hosted.convexClientHeader,
                  moduleGraphHash,
                  notify: (tick) => loop?.tick(tick),
                  schemaHash: schema.hash ?? "local",
                  url: hosted.url,
                });
                await this.refreshRunnerIdentity(runner, this.authGeneration);
                await runner.remote?.scope.write();
              } catch (error) {
                await remote.close().catch(() => undefined);
                throw error;
              }
              attached = true;
            }
            if (!(await this.refreshIdentity(this.authGeneration))) {
              throw new EmbeddedError(
                "EMBEDDED_REPLICATION",
                "Remote replication is waiting for identity negotiation.",
              );
            }
          },
          (frame) => this.apply(frame),
          {
            terminal: (error) => remoteDeploymentMismatch(error) || storeReopen(error),
            ended: (error) => {
              if (storeReopen(error)) this.reopen();
            },
          },
        );
      }
    } catch (error) {
      this.tracer.close(opening, error);
      await Promise.all([loop?.stop(), store.remote.close().catch(() => undefined)]);
      await store.close();
      throw error;
    }
    opening.event("ready");
    this.tracer.close(opening);
    return {
      close: async () => {
        runner.close?.();
        await Promise.all([loop?.stop(), store.remote.close().catch(() => undefined)]);
        await store.close();
      },
      runner,
    };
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
      { function: name, ...(observed ? { args: JSON.stringify(debugValue(args)) } : {}) },
      async (live) => {
        const result = await run(live);
        if (observed) live.set({ result_size: debugSize(debugValue(result)) });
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
    return runner;
  }

  private ensureOpen(): void {
    this.ensureNotClosed();
    if (!this.opened) throw new EmbeddedNotOpenError();
  }

  private ensureNotClosed(): void {
    if (this.closed) throw new EmbeddedClosedError();
  }

  // A route that resolved local once stays local: placement is a property of the function, and
  // a blocked hosted route waits for the remote pull that can unblock it.
  private async route(
    runner: Runner,
    name: string,
    args: Record<string, unknown>,
    kind: FunctionKind,
  ): Promise<Exclude<RunnerRoute, { execution: "blocked" }>> {
    // The runtime routes every `local/` name to the device registry, which runs it or refuses it.
    if (kind !== "action" && name.startsWith(LOCAL_FUNCTION_PREFIX)) return DEVICE_ROUTE;
    const key = `${kind}:${name}`;
    const cached = this.localRoutes.get(key);
    if (cached) return cached;
    const deadline = getTimerTime() + HOSTED_TIMEOUT_MS;
    while (true) {
      let wake: (() => void) | undefined;
      const changed = new Promise<void>((resolve) => {
        wake = resolve;
      });
      const unsubscribe = runner.changes.subscribe((commit) => {
        if (commit.source === "remote") wake?.();
      });
      try {
        const route = await runner.route(name, args, kind);
        if (route.execution === "local") this.localRoutes.set(key, route);
        if (route.execution !== "blocked") return route;
        if (!this.hosted) throw new EmbeddedOfflineError();
        const remaining = deadline - getTimerTime();
        if (remaining <= 0) throw new EmbeddedHostedDependencyError();
        let timer: ReturnType<typeof setTimeout> | undefined;
        await Promise.race([
          changed,
          new Promise<void>((_, reject) => {
            timer = setTimeout(() => reject(new EmbeddedHostedDependencyError()), remaining);
          }),
        ]).finally(() => {
          if (timer !== undefined) clearTimeout(timer);
        });
      } finally {
        unsubscribe();
      }
    }
  }

  // A hosted write that never settled is indeterminate: the deployment may have committed it.
  private async runHosted(
    run: (client: ConvexClient) => Promise<unknown>,
    write?: "mutation" | "action",
  ): Promise<unknown> {
    const client = this.requireHostedClient();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const timeout = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        const message = "Hosted transport failed: Hosted operation timed out.";
        reject(
          write === undefined
            ? new EmbeddedOfflineError(message)
            : new EmbeddedHostedWriteIndeterminateError(
                `Hosted ${write} did not return a definitive result: ${message}`,
              ),
        );
      }, HOSTED_TIMEOUT_MS);
    });
    try {
      return await Promise.race([run(client), timeout]);
    } finally {
      clearTimeout(timer);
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

  private refreshIdentity(generation: number): Promise<boolean> {
    if (this.acceptedAuthGeneration === generation) return Promise.resolve(true);
    if (this.identityRefresh?.generation === generation) return this.identityRefresh.promise;
    const promise = this.current()
      .then(({ runner }) => this.refreshRunnerIdentity(runner, generation))
      .finally(() => {
        if (this.identityRefresh?.promise === promise) this.identityRefresh = undefined;
      });
    this.identityRefresh = { generation, promise };
    return promise;
  }

  private async refreshRunnerIdentity(runner: Runner, generation: number): Promise<boolean> {
    try {
      if (generation !== this.authGeneration) return false;
      const accepted = await runner.remote?.identity.read();
      if (!accepted) return false;
      if (generation !== this.authGeneration) return false;
      this.authState.identity = accepted.identity;
      this.acceptedAuthGeneration = generation;
      this.authState.onChange?.(accepted.identity !== null);
      return true;
    } catch {
      if (generation !== this.authGeneration) return false;
      this.authState.onChange?.(this.authState.identity !== null);
      return false;
    }
  }

  private async clearIdentity(generation: number): Promise<void> {
    const { runner } = await this.current();
    if (generation !== this.authGeneration) return;
    await runner.identity.write(EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY);
  }

  private async currentAuth(): Promise<UserIdentity | null> {
    await this.identityReady;
    return this.authState.identity;
  }

  private async readCachedIdentity(runner: Runner, generation: number): Promise<void> {
    const accepted = await runner.identity.read();
    if (!accepted || generation !== this.authGeneration) return;
    this.authState.identity = accepted.identity;
    this.authState.onChange?.(accepted.identity !== null);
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
    for (const callback of Array.from(this.callbacks)) {
      try {
        callback();
      } catch (error) {
        reportListenerError(error);
      }
    }
  }
}

function frozen(args: Record<string, Value> | undefined): Record<string, Value | undefined> {
  const checked = RuntimeValue.object(args ?? {});
  RuntimeValue.freeze(checked);
  return checked;
}

function reference(
  ref: FunctionReference<FunctionKind> | LocalFunction,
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

function setupIdentity(setup: LocalSetupAction | undefined): string {
  if (setup === undefined) return "none";
  const { reference, graphHash } = stamp(setup);
  return `${reference}\u0000${graphHash}`;
}

function stamp(setup: LocalSetupAction): LocalSetup {
  const local = Local.decode(setup);
  const reference = local?.[EMBEDDED_LOCAL_REFERENCE];
  const graphHash = local?.[EMBEDDED_LOCAL_GRAPH_HASH];
  if (reference === undefined || graphHash === undefined) {
    throw new EmbeddedInvalidArgumentError(
      "client.open() setup must be imported from a bundled local module; callbacks and unstamped references are not supported.",
    );
  }
  return { reference, graphHash };
}

function debugValue(value: unknown): unknown {
  try {
    return JSON.parse(JSON.stringify(RuntimeValue.convexJson(RuntimeValue.check(value))));
  } catch {
    return String(value);
  }
}

function debugSize(value: unknown): number {
  try {
    return JSON.stringify(value).length;
  } catch {
    return String(value).length;
  }
}
