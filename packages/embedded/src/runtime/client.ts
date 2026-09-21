import { convexToJson, type Value } from "convex/values";
import { getFunctionName, makeFunctionReference } from "convex/server";
import type { StorageBackend } from "../storage/binding";
import type {
  FunctionReference,
  FunctionReturnType,
  OptionalRestArgs,
  UserIdentity,
} from "convex/server";
import { ConvexClient, type AuthTokenFetcher } from "convex/browser";
import { check, checkObject, equals, freezeChecked } from "./codec";
import type { FunctionReference as RuntimeReference } from "./functions";
import { functionName } from "./service";
import {
  LocalRunner,
  LOCAL_UNCONFIGURED_ERROR,
  type LocalModuleMap,
  type ModuleMap,
  type Runner,
  type RunnerRoute,
  type RuntimeFunctionManifest,
  type RunMutationOptions,
  type StopOnUpdate,
} from "./runner";
import type {
  LocalFunctionArgs,
  LocalFunctionReturns,
  LocalAction,
  PublicLocalMutation,
  PublicLocalQuery,
} from "../local/types";
import { localFunction, localGraphHash, localReferenceName } from "../local/internal";
import { remoteDeploymentMismatch } from "../lib/error";
import type { EmbeddedSchema } from "../schema/define";
import type { DocFieldCapability } from "../schema/document";
import { Setup } from "../storage/setup";
import type { RemoteStartOptions, RemoteSurface, StoreSchema } from "../storage/types";
import { getTimerTime } from "../lib/time";
import {
  EmbeddedClosedError,
  EmbeddedNotOpenError,
  EmbeddedOpenMismatchError,
  EmbeddedHostedDependencyError,
  EmbeddedHostedWriteIndeterminateError,
  EmbeddedOfflineError,
  errorMessage,
  reportListenerError,
} from "../lib/error";
import { mutationReplicaId, randomId } from "../lib/random";
import { Signal } from "../lib/signal";
import {
  REMOTE_REPLICATE_ERROR_DELAY_MS,
  REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
  Replication,
} from "./replicate";
import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import {
  connectionError,
  type ConnectionFrame,
  type EmbeddedConnectionError,
  type EmbeddedConnectionState,
} from "./connection";
import { ClientDevtools } from "./bridge";
import { otelMirror, type OpenTelemetry } from "./otel";
import { Trace, type Attributes, type Live, type Span, type SpanEvent } from "./trace";
import { Field, type FieldBackend, type FieldValue } from "../merge/binding";
import type {
  CountHandle,
  CountOptions,
  DocHandle,
  DocOptions,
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
import { capability as fieldCapability, type MergeFieldCapabilityKind } from "../schema/document";

export type { EmbeddedSchema } from "../schema/define";
export type {
  CountHandle,
  CountOptions,
  DocChange,
  DocContainerHandle,
  DocHandle,
  DocOptions,
  DocStatus,
  SetHandle,
  SetOptions,
  TextHandle,
  TextOptions,
} from "./field";
export type {
  ConnectionFrame,
  EmbeddedConnectionError,
  EmbeddedConnectionErrorCode,
  EmbeddedConnectionState,
  EmbeddedLocalConnectionState,
  EmbeddedReplicationConnectionState,
} from "./connection";
export type { OpenTelemetry } from "./otel";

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
  receiveTimeoutMs?: number;
  operationTimeoutMs?: number;
}

/** A store the client opens and owns a runner for. @internal */
export type EmbeddedStoreStart = {
  modules: ConvexModules;
  localModules?: ConvexLocalModules;
  localSetupIdentities?: Readonly<Record<string, string>>;
  store: StorageBackend | Promise<StorageBackend>;
} & (
  | { schema: EmbeddedSchema; manifest?: never; moduleGraphHash?: never; storeSchema?: never }
  | {
      manifest: RuntimeFunctionManifest;
      moduleGraphHash: string;
      schema?: never;
      storeSchema: StoreSchema;
    }
);

/** A runner another owner built and closes. @internal */
export interface EmbeddedRuntimeStart {
  close?: () => Promise<void> | void;
  runner: Runner;
}

/** @internal */
export interface EmbeddedClientOptions {
  authState?: EmbeddedAuthState;
  hosted?: ConvexEmbeddedRemoteOptions;
  start(setup?: LocalSetupAction): Promise<EmbeddedStoreStart | EmbeddedRuntimeStart>;
  resetLocalStore?(): Promise<void>;
  /** The application's `@opentelemetry/api` module; every span is mirrored into its tracer. */
  otel?: OpenTelemetry;
}

interface ClientState {
  close: () => Promise<void> | void;
  remote?: RemoteSurface;
  runner: Runner;
}

interface QueryState<T = unknown> {
  args: Record<string, unknown>;
  baseError: unknown;
  baseValue: T | undefined;
  callbacks: Set<() => void>;
  error: unknown;
  key: string;
  name: string;
  stop: StopOnUpdate | undefined;
  value: T | undefined;
}

type FunctionKind = "query" | "mutation" | "action";
type LocalFunction = PublicLocalQuery | PublicLocalMutation | LocalSetupAction;
type LocalRoute = Extract<RunnerRoute, { execution: "local" }>;

/**
 * The platform-neutral Convex Embedded client lifecycle and query surface.
 *
 * Platform entrypoints provide the durable store and runtime implementation.
 */
export class EmbeddedClient {
  private closed = false;
  private opened = false;
  private runnerId = mutationReplicaId();
  private closePromise: Promise<void> | undefined;
  private nextMutationId = 1;
  private readonly localRoutes = new Map<string, LocalRoute>();
  private readonly queries = new Map<string, QueryState>();
  private started!: Promise<ClientState>;
  private readonly options: EmbeddedClientOptions;
  /** What the devtools panel drives on this client. @internal */
  readonly devtools: ClientDevtools;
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
  private remoteStart: Promise<void> | undefined;
  private resetStorePromise: Promise<void> | undefined;
  /** The client's own spans and every runtime span published through it. */
  protected readonly tracer: Trace = new Trace("client");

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
      if (this.opened) void this.refreshIdentity(generation);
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

  constructor(options: EmbeddedClientOptions) {
    this.options = options;
    this.authState = options.authState ?? new EmbeddedAuthState();
    this.hosted = options.hosted;
    if (options.otel) this.tracer.subscribe(otelMirror(options.otel));
    this.devtools = new ClientDevtools(this, () => this.runner(), {
      available: () => this.resettable,
      run: () => this.resetLocalStore(),
    });
  }

  /**
   * Opens a collaborative document field through its authorized capability query.
   *
   * A capability query the server built with `replicated.doc` is served by the mutation exported
   * beside it under the field's name with `Apply` appended — `documents:body` by
   * `documents:bodyApply` — so the query and its arguments are all a caller names. An app that
   * wrote the pair itself passes both in `options`.
   *
   * @typeParam Args Shared capability-query and update-mutation arguments.
   * @typeParam Projection Materialized document projection.
   * @typeParam MutationResult App mutation return type.
   * @param capability The authorized capability query, or the capability, forwarding mutation,
   * and address arguments for one field.
   * @param args The query's arguments, when the query alone is named.
   * @returns The open map-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened, or an error when the
   * configured runtime has no native collaborative-field support.
   * @example
   * ```ts
   * const body = await client.doc(api.documents.body, { id });
   * ```
   */
  doc<Args extends Record<string, Value>, Projection extends Value>(
    capability: FunctionReference<"query", "public", Args, DocFieldCapability<Projection>>,
    args: Args,
  ): Promise<DocHandle<Projection>>;
  doc<Args extends Record<string, Value>, Projection extends Value, MutationResult>(
    options: DocOptions<Args, Projection, MutationResult>,
  ): Promise<DocHandle<Projection>>;
  doc<Args extends Record<string, Value>, Projection extends Value, MutationResult>(
    capability:
      | FunctionReference<"query", "public", Args, DocFieldCapability<Projection>>
      | DocOptions<Args, Projection, MutationResult>,
    args?: Args,
  ): Promise<DocHandle<Projection>> {
    if ("capability" in capability) {
      return this.field<MergeDocScope<Projection>, "map">("doc", "map", capability);
    }
    if (args === undefined) throw new Error("A capability reference needs its arguments.");
    return this.field<MergeDocScope<Projection>, "map">("doc", "map", {
      capability,
      apply: makeFunctionReference<"mutation", Args & { update: ArrayBuffer }, null>(
        `${getFunctionName(capability)}Apply`,
      ),
      args,
    });
  }

  /**
   * Opens a collaborative text field through its authorized capability query.
   *
   * @typeParam Args Shared capability-query and update-mutation arguments.
   * @typeParam MutationResult App mutation return type.
   * @param options Capability, forwarding mutation, and address arguments for one field.
   * @returns The open text-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened.
   */
  text<Args extends Record<string, Value>, MutationResult>(
    options: TextOptions<Args, MutationResult>,
  ): Promise<TextHandle> {
    return this.field<MergeTextScope, "text">("text", "text", options);
  }

  /**
   * Opens a collaborative counter field through its authorized capability query.
   *
   * @typeParam Args Shared capability-query and update-mutation arguments.
   * @typeParam MutationResult App mutation return type.
   * @param options Capability, forwarding mutation, and address arguments for one field.
   * @returns The open count-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened.
   */
  count<Args extends Record<string, Value>, MutationResult>(
    options: CountOptions<Args, MutationResult>,
  ): Promise<CountHandle> {
    return this.field<MergeCountScope, "count">("count", "count", options);
  }

  /**
   * Opens a collaborative set field through its authorized capability query.
   *
   * @typeParam Args Shared capability-query and update-mutation arguments.
   * @typeParam Member Value category admitted by the set.
   * @typeParam MutationResult App mutation return type.
   * @param options Capability, forwarding mutation, and address arguments for one field.
   * @returns The open set-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened.
   */
  set<Args extends Record<string, Value>, Member, MutationResult>(
    options: SetOptions<Args, Member, MutationResult>,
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

  private start(setup: LocalSetupAction | undefined): Promise<void> {
    if (this.closed) return Promise.reject(new EmbeddedClosedError());
    if (this.opened) {
      if (this.openIdentity !== setupIdentity(setup)) {
        return Promise.reject(new EmbeddedOpenMismatchError());
      }
      return this.started.then(() => undefined);
    }
    let identity: string;
    try {
      identity = setupIdentity(setup);
    } catch (error) {
      return Promise.reject(error);
    }
    this.opened = true;
    this.openSetup = setup;
    this.openIdentity = identity;
    this.apply({
      local: { status: "starting" },
      replication: this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
    });
    this.started = Promise.resolve()
      .then(async () => {
        if (this.closed) throw new EmbeddedClosedError();
        return await this.options.start(setup);
      })
      .then((start) => ("runner" in start ? this.adopt(start) : this.init(start, setup)));
    void this.started.then(
      () => this.apply({ local: { persistence: "durable", status: "ready" } }),
      (error) => this.failLocalStart(error),
    );
    return this.started.then(() => undefined);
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
  async query(
    query: FunctionReference<"query"> | PublicLocalQuery,
    ...args: [Record<string, Value>?]
  ): Promise<unknown> {
    const runner = await this.runner();
    const target = reference(query, runner.local.configured);
    const name = functionName(target);
    const checked = frozen(args[0]);
    return await this.record("query", name, checked, async (live) => {
      const route = await this.route(runner, name, checked, "query");
      live.set({ route: route.execution });
      if (route.execution === "hosted") {
        return this.runHosted((client) =>
          client.query(makeFunctionReference<"query">(name), route.args),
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
    const runner = await this.runner();
    const target = reference(mutation, runner.local.configured);
    const name = functionName(target);
    const checked = frozen(args[0]);
    return await this.record("mutation", name, checked, async (live) => {
      const route = await this.route(runner, name, checked, "mutation");
      live.set({ route: route.execution });
      if (route.execution === "hosted") {
        return this.runHosted(
          (client) => client.mutation(makeFunctionReference<"mutation">(name), route.args),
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
        throw new Error("Actions must resolve to hosted execution.");
      }
      return this.runHosted(
        (client) => client.action(makeFunctionReference<"action">(name), route.args),
        "action",
      );
    });
  }

  /**
   * Stores a blob behind a local upload URL a mutation minted with `generateUploadUrl`.
   *
   * @param url The local upload URL.
   * @param blob The bytes to store.
   * @returns The stored file's storage id.
   */
  async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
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
  watch(
    query: FunctionReference<"query"> | PublicLocalQuery,
    ...args: [Record<string, Value>?]
  ): Watch<unknown> {
    this.ensureOpen();
    const checked = frozen(args[0]);
    const name = referenceKey(query);
    const key = JSON.stringify({ name, args: convexToJson(checked) });
    return {
      onUpdate: (callback) => this.listen(query, key, name, checked, callback),
      localQueryResult: () => {
        const state = this.queries.get(key);
        if (state?.error) throw state.error;
        return state?.value;
      },
    };
  }

  /**
   * Closes the local runtime, replication transport, field handles, and active watchers.
   *
   * @returns Resolves after owned runtime resources have stopped. Repeated calls share this result.
   */
  async close(): Promise<void> {
    if (this.closePromise) return this.closePromise;
    this.closed = true;
    this.apply({ local: { status: "closed" }, replication: { status: "closed" } });
    for (const state of this.queries.values()) {
      state.stop?.();
      state.stop = undefined;
      state.callbacks.clear();
    }
    this.queries.clear();
    this.closePromise = (
      this.opened
        ? this.started.then(async ({ close }) => {
            await Promise.all([close(), this.hostedClient?.close()]);
          })
        : Promise.resolve(this.hostedClient?.close()).then(() => undefined)
    ).catch(() => undefined);
    return this.closePromise;
  }

  async [Symbol.asyncDispose](): Promise<void> {
    await this.close();
  }

  private async field<S, K extends "map" | "text" | "count" | "set", Member = FieldValue<S>>(
    kind: MergeFieldAddress["kind"],
    root: K,
    options: FieldOptions<Record<string, Value>, unknown, unknown>,
  ): Promise<Field<S, K, Member>> {
    this.ensureOpen();
    const runner = await this.runner();
    if (runner.field === undefined) {
      throw new Error("This embedded runtime does not expose native collaborative fields.");
    }
    const args = structuredClone(options.args);
    const query: FunctionReference<"query"> = options.capability;
    const apply: FunctionReference<"mutation"> = options.apply;
    const capabilityKind: MergeFieldCapabilityKind = kind === "doc" ? "docField" : `${kind}Field`;
    const capability = fieldCapability(await this.query(query, args), capabilityKind);
    if (capability === undefined) {
      throw new Error(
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
    let backend: FieldBackend<S>;
    try {
      backend = await runner.field.open<S>(address, async (update) => {
        await this.mutation(apply, { ...args, update: update.slice(0) });
      });
    } catch (error) {
      release();
      throw error;
    }
    const close = backend.close;
    return new Field<S, K, Member>(
      {
        ...backend,
        close: async () => {
          release();
          await close();
        },
      },
      root,
    );
  }

  private get resettable(): boolean {
    return (
      this.options.resetLocalStore !== undefined &&
      this.opened &&
      this.state.get().local.status === "failed"
    );
  }

  private resetLocalStore(): Promise<void> {
    this.resetStorePromise ??= (async () => {
      if (!this.options.resetLocalStore) {
        throw new Error("This embedded runtime cannot reset its local store.");
      }
      if (!this.resettable) {
        throw new Error(
          "Local-store reset is available only after the embedded runtime fails to open.",
        );
      }
      await this.started.catch(() => undefined);
      await this.options.resetLocalStore();
      const setup = this.openSetup;
      this.opened = false;
      this.openSetup = undefined;
      this.openIdentity = undefined;
      this.apply({
        local: { status: "idle" },
        replication: this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
      });
      await this.start(setup);
    })().finally(() => {
      this.resetStorePromise = undefined;
    });
    return this.resetStorePromise;
  }

  private async adopt(start: EmbeddedRuntimeStart): Promise<ClientState> {
    const { runner } = start;
    const stops = [
      runner.trace === this.tracer
        ? undefined
        : runner.trace.subscribe((span) => this.tracer.publish(span)),
      runner.connection?.subscribe((frame) => this.apply(frame)),
    ];
    const close = async (): Promise<void> => {
      for (const stop of stops) stop?.();
      await start.close?.();
    };
    try {
      if (this.closed) throw new EmbeddedClosedError();
      await this.readCachedIdentity(runner, this.authGeneration);
      if (this.hosted !== undefined) void this.refreshRunnerIdentity(runner, this.authGeneration);
      return { close, runner };
    } catch (error) {
      await close().catch(() => undefined);
      throw error;
    }
  }

  private async init(
    options: EmbeddedStoreStart,
    setup: LocalSetupAction | undefined,
  ): Promise<ClientState> {
    const baseSchema = options.storeSchema ?? options.schema.runtime;
    const schema =
      setup === undefined ? baseSchema : { ...baseSchema, setupHash: this.openIdentity ?? "" };
    const moduleGraphHash = options.moduleGraphHash ?? "direct-runtime";
    validateLoadedSetupIdentity(setup, options.localSetupIdentities, options.moduleGraphHash);
    const store = await options.store;
    const hosted = this.hosted;
    const opening = this.tracer.open("runtime.open", { runner: "local", persistence: "durable" });
    let runner: Runner;
    try {
      opening.event("store-open");
      runner = await new Setup<Runner>(store, {
        runner: async ({ schema: runnerSchema, mode, remote }) => {
          const candidateRunner = new LocalRunner(options.modules, store, runnerSchema, {
            trace: this.tracer,
            localModules: options.localModules,
            manifest: options.manifest,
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
            await setupRunner.action(
              reference(setup, setupRunner.local.configured),
              {},
              { allowInternal: true, auth: null },
            );
          }),
      }).open();
    } catch (error) {
      this.tracer.close(opening, error);
      await store.close();
      throw error;
    }
    let loop: Replication | undefined;
    let attached = false;
    let remoteRetryTimer: (ReturnType<typeof setTimeout> & { unref?(): void }) | undefined;
    let remoteStartAttempt = 0;
    try {
      await this.readCachedIdentity(runner, this.authGeneration);
      if (hosted !== undefined) {
        const remote = store.remote;
        opening.event("remote-attach");
        // The loop exists before the surface starts so a tick the surface delivers while
        // attaching is consumed; it stays paused until the attach succeeds.
        loop = new Replication(
          remote,
          runner,
          async () => {
            if (!(await this.refreshIdentity(this.authGeneration))) {
              throw new Error("Remote replication is waiting for identity negotiation.");
            }
          },
          (frame) => this.apply(frame),
          { paused: () => !attached, terminal: remoteDeploymentMismatch },
        );
        const attach = async (): Promise<void> => {
          if (this.closed) return;
          const attempt = remoteStartAttempt + 1;
          const attaching = this.tracer.open("remote.attach", { attempt });
          try {
            await remote.start({
              ...remoteOptions(hosted, this.authState, {
                schemaHash: schema.hash ?? "local",
                moduleGraphHash,
                contractId: CURRENT_WIRE_CONTRACT_ID,
              }),
              notify: (tick) => loop?.tick(tick),
            });
            await this.refreshRunnerIdentity(runner, this.authGeneration);
            await runner.remote?.scope.write();
          } catch (error) {
            if (this.closed) return;
            this.apply({
              replication: {
                error: connectionError(
                  error,
                  "EMBEDDED_REPLICATION",
                  "Embedded remote replication failed to start",
                ),
                status: "error",
              },
            });
            await remote.close().catch(() => undefined);
            if (this.closed || remoteRetryTimer !== undefined || remoteDeploymentMismatch(error)) {
              this.tracer.close(attaching, error);
              return;
            }
            const delay = Math.min(
              REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
              REMOTE_REPLICATE_ERROR_DELAY_MS * 2 ** remoteStartAttempt++,
            );
            attaching.set({ next_run_at: getTimerTime() + delay });
            this.tracer.close(attaching, error);
            remoteRetryTimer = setTimeout(() => {
              remoteRetryTimer = undefined;
              if (this.closed) return;
              this.apply({ replication: { status: "starting" } });
              this.remoteStart = attach();
              void this.remoteStart.catch(() => undefined);
            }, delay);
            remoteRetryTimer.unref?.();
            return;
          }
          this.tracer.close(attaching);
          if (this.closed) return;
          remoteStartAttempt = 0;
          attached = true;
          loop?.wake();
        };
        this.remoteStart = attach();
        void this.remoteStart.catch(() => undefined);
      }
    } catch (error) {
      this.tracer.close(opening, error);
      loop?.stop();
      await store.remote.close().catch(() => undefined);
      await store.close();
      throw error;
    }
    opening.event("ready");
    this.tracer.close(opening);
    return {
      close: async () => {
        if (remoteRetryTimer !== undefined) {
          clearTimeout(remoteRetryTimer);
          remoteRetryTimer = undefined;
        }
        loop?.stop();
        runner.close?.();
        await store.remote.close().catch(() => undefined);
        await this.remoteStart?.catch(() => undefined);
        await store.close();
      },
      remote: store.remote,
      runner,
    };
  }

  private listen(
    query: FunctionReference<"query"> | PublicLocalQuery,
    key: string,
    name: string,
    args: Record<string, unknown>,
    callback: () => void,
  ): () => void {
    this.ensureOpen();
    let state = this.queries.get(key);
    if (!state) {
      state = {
        args,
        baseError: undefined,
        baseValue: undefined,
        callbacks: new Set(),
        error: undefined,
        key,
        name,
        stop: undefined,
        value: undefined,
      };
      this.queries.set(key, state);
    }
    state.callbacks.add(callback);
    void this.startQuery(query, args, state);
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      state.callbacks.delete(callback);
      if (this.queries.get(state.key) !== state || state.callbacks.size) return;
      state.stop?.();
      state.stop = undefined;
      this.queries.delete(state.key);
    };
  }

  private async startQuery(
    query: FunctionReference<"query"> | PublicLocalQuery,
    args: Record<string, unknown>,
    state: QueryState,
  ): Promise<void> {
    const live = () =>
      !this.closed &&
      !state.stop &&
      state.callbacks.size > 0 &&
      this.queries.get(state.key) === state;
    const publish = (value: unknown, error: unknown): void => {
      if (this.closed || this.queries.get(state.key) !== state) return;
      state.baseError = error;
      state.baseValue = value;
      this.publish(state);
    };
    try {
      if (state.stop) return;
      const { runner } = await this.started;
      if (!live()) return;
      const target = reference(query, runner.local.configured);
      state.name = functionName(target);
      const route = await this.route(runner, state.name, args, "query");
      if (!live()) return;
      if (route.execution === "hosted") {
        state.stop = this.requireHostedClient().onUpdate(
          makeFunctionReference<"query">(state.name),
          route.args,
          (value) => publish(value, undefined),
          (error) => publish(undefined, error),
        );
        return;
      }
      state.stop = runner.watch(
        target,
        args,
        (value) => publish(value, undefined),
        (error) => publish(undefined, error),
        { auth: await this.currentAuth() },
      );
    } catch (error) {
      state.baseError = error;
      this.publish(state);
    }
  }

  private publish(state: QueryState): void {
    state.value = state.baseValue;
    state.error = state.baseError;
    for (const callback of Array.from(state.callbacks)) {
      try {
        callback();
      } catch (error) {
        reportListenerError(error);
      }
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
      { function: name, ...(observed ? { args: JSON.stringify(debugValue(args)) } : {}) },
      async (live) => {
        const result = await run(live);
        if (observed) live.set({ result_size: debugSize(debugValue(result)) });
        return result;
      },
    );
  }

  /** Applies one ordered connection frame; a closed client accepts only its closing frame. */
  protected apply(frame: ConnectionFrame): void {
    const current = this.state.get();
    const local = frame.local ?? current.local;
    const replication = frame.replication ?? current.replication;
    if (this.closed && (local.status !== "closed" || replication.status !== "closed")) return;
    const next = Object.freeze({
      local: Object.freeze(local),
      replication: Object.freeze(replication),
    });
    if (!equals(current, next)) this.state.write(next);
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
    const { runner } = await this.started;
    this.ensureOpen();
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
    const key = `${kind}:${name}`;
    const cached = this.localRoutes.get(key);
    if (cached) return cached;
    const deadline = getTimerTime() + (this.hosted?.operationTimeoutMs ?? 30_000);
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
    try {
      return await hostedOperation(run(client), this.hosted?.operationTimeoutMs);
    } catch (error) {
      if (write === undefined || !(error instanceof HostedTransportError)) throw error;
      throw new EmbeddedHostedWriteIndeterminateError(
        `Hosted ${write} did not return a definitive result: ${errorMessage(error)}`,
        { cause: error },
      );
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
    const promise = this.started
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
    const { runner } = await this.started;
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

function remoteOptions(
  options: ConvexEmbeddedRemoteOptions,
  auth: EmbeddedAuthState,
  runtime: { schemaHash: string; moduleGraphHash: string; contractId: string },
): RemoteStartOptions {
  return {
    auth: async (request) =>
      (await auth.fetchToken?.({ forceRefreshToken: request?.forceRefreshToken ?? false })) ?? null,
    convexClientHeader: options.convexClientHeader,
    moduleGraphHash: runtime.moduleGraphHash,
    operationTimeoutMs: options.operationTimeoutMs,
    contractId: runtime.contractId,
    receiveTimeoutMs: options.receiveTimeoutMs,
    schemaHash: runtime.schemaHash,
    url: options.url,
  };
}

async function hostedOperation<T>(operation: Promise<T>, timeoutMs = 30_000): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await Promise.race([
      operation,
      new Promise<never>((_, reject) => {
        timer = setTimeout(
          () => reject(new HostedTransportError(new Error("Hosted operation timed out."))),
          timeoutMs,
        );
      }),
    ]);
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

class HostedTransportError extends Error {
  constructor(cause: unknown) {
    super(`Hosted transport failed: ${errorMessage(cause)}`, { cause });
    this.name = "ConvexEmbeddedHostedTransportError";
  }
}

function frozen(args: Record<string, Value> | undefined): Record<string, Value | undefined> {
  const checked = checkObject(args ?? {});
  freezeChecked(checked);
  return checked;
}

function referenceKey(ref: FunctionReference<FunctionKind> | LocalFunction): string {
  if (!localFunction(ref)) return functionName(ref);
  const name = localReferenceName(ref);
  if (name !== undefined) return name;
  let key = localWatchKeys.get(ref);
  if (key === undefined) {
    nextLocalWatchKey += 1;
    key = `local#${nextLocalWatchKey}`;
    localWatchKeys.set(ref, key);
  }
  return key;
}

const localWatchKeys = new WeakMap<object, string>();
let nextLocalWatchKey = 0;

function reference(
  ref: FunctionReference<FunctionKind> | LocalFunction,
  localConfigured: boolean,
): RuntimeReference {
  if (!localFunction(ref)) return ref;
  const name = localReferenceName(ref);
  if (name === undefined) {
    throw new Error(
      localConfigured
        ? "This device-only function is not registered under the configured local directories, or the embedded client has not finished starting."
        : LOCAL_UNCONFIGURED_ERROR,
    );
  }
  return name;
}

function setupIdentity(setup: LocalSetupAction | undefined): string {
  if (setup === undefined) return "none";
  if (!localFunction(setup) || setup.kind !== "action" || setup.visibility !== "internal") {
    throw new TypeError("client.open() accepts only a stamped internal local action.");
  }
  const definition: Record<string, unknown> = setup;
  const args = definition.args;
  const empty =
    typeof args === "object" &&
    args !== null &&
    !Array.isArray(args) &&
    Object.keys(args).length === 0;
  const returns = definition.returns;
  const returnsNull =
    typeof returns === "object" && returns !== null && "kind" in returns && returns.kind === "null";
  if (!empty || !returnsNull) {
    throw new TypeError(
      "client.open() setup must declare empty arguments and a null return validator.",
    );
  }
  const { reference, graphHash } = stamp(setup);
  return `${reference}\u0000${graphHash}`;
}

/** @internal */
export function stamp(setup: LocalSetupAction): { reference: string; graphHash: string } {
  const reference = localReferenceName(setup);
  const graphHash = localGraphHash(setup);
  if (reference === undefined || graphHash === undefined) {
    throw new TypeError(
      "client.open() setup must be imported from a bundled local module; callbacks and unstamped references are not supported.",
    );
  }
  return { reference, graphHash };
}

/** @internal */
export function validateLoadedSetupIdentity(
  setup: LocalSetupAction | undefined,
  loaded: Readonly<Record<string, string>> | undefined,
  moduleGraphHash?: string,
): void {
  if (setup === undefined) return;
  const { reference, graphHash } = stamp(setup);
  if (loaded?.[reference] !== graphHash) {
    throw new Error(
      `Candidate setup ${reference} does not match the loaded local module graph. Import the setup action from this application build.`,
    );
  }
  if (moduleGraphHash !== undefined && graphHash !== moduleGraphHash) {
    throw new Error("Candidate setup graph identity does not match the native runtime.");
  }
}

function debugValue(value: unknown): unknown {
  try {
    return JSON.parse(JSON.stringify(convexToJson(check(value))));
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
