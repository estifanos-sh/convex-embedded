import { convexToJson, type Value } from "convex/values";
import { makeFunctionReference } from "convex/server";
import type {
  FunctionReference,
  FunctionReturnType,
  OptionalRestArgs,
  UserIdentity,
} from "convex/server";
import { ConvexClient, type AuthTokenFetcher } from "convex/browser";
import { equals, freezeNormalizedTree, normalizeObject } from "./codec";
import type { FunctionReference as RuntimeReference } from "./functions";
import { functionName } from "./service";
import {
  createRunner,
  LOCAL_UNCONFIGURED_ERROR,
  type LocalModuleMap,
  type ModuleMap,
  type Runner,
  type RunnerRoute,
  type RuntimeFunctionManifest,
  type RunMutationOptions,
  type RunMutationTiming,
  type StopOnUpdate,
} from "./runner";
import type {
  LocalFunctionArgs,
  LocalFunctionReturns,
  LocalAction,
  LocalMutation,
  LocalQuery,
} from "../local/types";
import { isLocalFunction, localGraphHash, localReferenceName } from "../local/internal";
import { isRemoteDeploymentMismatch } from "../lib/error";
import { consumeRemoteTick, remotePendingIsEmpty, REMOTE_PULL_DIAGNOSTIC_ERROR } from "./rev";
import { toEmbeddedMutationSettlement, type EmbeddedMutationSettlement } from "./settlement";
export type {
  EmbeddedMutationCause,
  EmbeddedMutationSettlement,
  EmbeddedRetainedRevision,
} from "./settlement";
import { toRuntimeStoreSchema, type ConvexEmbeddedSchema } from "../schema/define";
import { openCandidate } from "../storage/candidate";
import type {
  RemoteStartOptions,
  RemoteMutationSettlement,
  RemoteSurface,
  RemoteTick,
  StorageBackend,
  StoreSchema,
} from "../storage/types";
import { getElapsedTime, getTimerTime } from "../lib/time";
import {
  EMBEDDED_CONNECTION_ERROR_CODES,
  EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedNotOpenError,
  EmbeddedOpenMismatchError,
  EmbeddedHostedDependencyError,
  EmbeddedHostedWriteIndeterminateError,
  EmbeddedOfflineError,
  errorMessage,
  reportListenerError,
} from "../lib/error";
import { mutationReplicaId, randomId } from "../lib/random";
import {
  REMOTE_REPLICATE_ERROR_DELAY_MS,
  REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
  startRemoteLoop,
  toRemoteEventTick,
} from "./replicate";
import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import type {
  DiagnosticEvent,
  EmbeddedOperationEvent,
  EmbeddedOperationKind,
  EmbeddedRemoteEvent,
  EmbeddedSpanEvent,
} from "./events";
import {
  createDevtoolsBridge,
  type DevtoolsBridge,
  type DevtoolsClientSnapshot,
  type DevtoolsOperation,
  type DevtoolsRunFunctionInput,
  type DevtoolsUpload,
} from "./bridge";
import {
  openCount,
  openDocument,
  openSet,
  openText,
  type CountHandle,
  type CountOptions,
  type DocHandle,
  type DocOptions,
  type SetHandle,
  type SetOptions,
  type TextHandle,
  type TextOptions,
} from "./field";
import type { OpenMergeFieldBackend } from "./field";

export type { ConvexEmbeddedSchema } from "../schema/define";
export type {
  CountHandle,
  CountOptions,
  DocHandle,
  DocOptions,
  DocStatus,
  SetHandle,
  SetOptions,
  TextHandle,
  TextOptions,
} from "./field";
export type { AuthTokenFetcher } from "convex/browser";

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

/** @internal */
export interface EmbeddedAuthState {
  fetchToken?: AuthTokenFetcher;
  onChange?: (isAuthenticated: boolean) => void;
  identity: UserIdentity | null;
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
  | { schema: ConvexEmbeddedSchema; manifest?: never; moduleGraphHash?: never; storeSchema?: never }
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
}

interface ClientState {
  close: () => Promise<void> | void;
  remote?: RemoteSurface;
  runner: Runner;
}

/**
 * Current state of the device-local runtime and durable store.
 *
 * @remarks `ready` reports whether the opened store is durable or a temporary fallback. `failed`
 * retains the error that prevented local execution from continuing.
 */
export type EmbeddedLocalConnectionState =
  | { readonly status: "idle" }
  | { readonly status: "starting" }
  | { readonly status: "ready"; readonly persistence: "durable" | "temporary" }
  | { readonly status: "failed"; readonly error: EmbeddedConnectionError }
  | { readonly status: "closed" };

/**
 * Current state of replication with the optional hosted deployment.
 *
 * @remarks `online` distinguishes pending local replication from an idle frontier. `blocked`
 * means the runtime cannot safely continue replication until the reported cause is resolved.
 */
export type EmbeddedReplicationConnectionState =
  | { readonly status: "disabled" }
  | { readonly status: "starting" }
  | { readonly status: "offline" }
  | { readonly status: "online"; readonly sync: "pending" | "idle" }
  | { readonly status: "blocked"; readonly error: EmbeddedConnectionError }
  | { readonly status: "error"; readonly error: EmbeddedConnectionError }
  | { readonly status: "closed" };

/**
 * A snapshot of local-runtime and hosted-replication connectivity.
 *
 * @remarks The local and replication state machines are independent: local work can remain
 * available while hosted replication is offline or has a recoverable error.
 */
export interface EmbeddedConnectionState {
  readonly local: EmbeddedLocalConnectionState;
  readonly replication: EmbeddedReplicationConnectionState;
}

/** Error codes that can place a connection state in `failed`, `blocked`, or `error`. */
export type EmbeddedConnectionErrorCode = (typeof EMBEDDED_CONNECTION_ERROR_CODES)[number];

/**
 * Failure details attached to a connection state.
 *
 * @remarks `code` is suitable for recovery decisions. `message` is diagnostic context and should
 * not be used as a stable programmatic contract.
 */
export interface EmbeddedConnectionError {
  readonly code: EmbeddedConnectionErrorCode;
  readonly message: string;
}

/** A value whose subscribers hear each distinct write once, after the current task. */
class Cell<T> {
  private queued = false;
  private readonly callbacks = new Set<(value: T) => void>();
  private readonly pending = new Set<(value: T) => void>();

  constructor(public value: T) {}

  subscribe(callback: (value: T) => void): () => void {
    this.callbacks.add(callback);
    return () => {
      this.callbacks.delete(callback);
      this.pending.delete(callback);
    };
  }

  write(next: T): void {
    if (equals(this.value, next)) return;
    this.value = next;
    for (const callback of this.callbacks) this.pending.add(callback);
    if (this.queued) return;
    this.queued = true;
    queueMicrotask(() => {
      this.queued = false;
      const flushed = [...this.pending];
      this.pending.clear();
      for (const callback of flushed) {
        try {
          callback(this.value);
        } catch (error) {
          reportListenerError(error);
        }
      }
    });
  }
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
type LocalFunction =
  | LocalQuery<"public", any, any>
  | LocalMutation<"public", any, any>
  | LocalSetupAction;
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
  private state!: Promise<ClientState>;
  private readonly options: EmbeddedClientOptions;
  private openIdentity: string | undefined;
  private openSetup: LocalSetupAction | undefined;
  private readonly auth: EmbeddedAuthState;
  private readonly hosted: ConvexEmbeddedRemoteOptions | undefined;
  private hostedClient: ConvexClient | undefined;
  private authGeneration = 0;
  private acceptedAuthGeneration = -1;
  private identityReady: Promise<void> = Promise.resolve();
  private identityRefresh: { generation: number; promise: Promise<boolean> } | undefined;
  private readonly connection = new Cell<EmbeddedConnectionState>(
    Object.freeze({
      local: Object.freeze({ status: "idle" } as const),
      replication: Object.freeze({ status: "disabled" } as const),
    }),
  );
  private persistence: "durable" | "temporary" = "durable";
  private replicationPullError: EmbeddedConnectionError | undefined;
  private remoteStart: Promise<void> | undefined;
  private remoteLeaderFence: string | undefined;
  private remoteLeaderFramed = false;
  private remoteIncarnation: string | undefined;
  private remoteGeneration = -1;
  private remoteSequence = -1;
  private nextDebugOperationId = 1;
  private nextSpanId = 1;
  private readonly debugOperations: DevtoolsOperation[] = [];
  private readonly debugUploads: DevtoolsUpload[] = [];
  private readonly settlementListeners = new Set<
    (settlement: EmbeddedMutationSettlement) => void
  >();
  private readonly acceptedRemoteSettlementEvents = new WeakSet<EmbeddedRemoteEvent>();
  private readonly devtools: DevtoolsBridge;
  private resetStorePromise: Promise<void> | undefined;

  constructor(options: EmbeddedClientOptions) {
    this.options = options;
    this.auth = options.authState ?? createEmbeddedAuthState();
    this.hosted = options.hosted;
    this.devtools = createDevtoolsBridge(this, {
      canResetLocalStore: () => this.resettable,
      clearActivity: () => {
        this.debugOperations.length = 0;
      },
      resetLocalStore: () => this.resetLocalStore(),
      runFunction: (input) => this.runDevtoolsFunction(input),
      runtime: async (request) => (await this.runner()).devtools(request),
      snapshot: () => this.devtoolsSnapshot(),
    });
  }

  /**
   * Opens a collaborative document field through its authorized capability query.
   *
   * @typeParam Args Shared capability-query and update-mutation arguments.
   * @typeParam Projection Materialized document projection.
   * @typeParam MutationResult App mutation return type.
   * @param options Capability, forwarding mutation, and address arguments for one field.
   * @returns The open map-rooted field handle.
   * @throws {@link EmbeddedNotOpenError} when the client has not opened, or an error when the
   * configured runtime has no native collaborative-field support.
   */
  doc<Args extends Record<string, Value>, Projection extends Value, MutationResult>(
    options: DocOptions<Args, Projection, MutationResult>,
  ): Promise<DocHandle<Projection>> {
    return this.field((open) => openDocument(this, options, open));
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
    return this.field((open) => openText(this, options, open));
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
    return this.field((open) => openCount(this, options, open));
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
    return this.field((open) => openSet(this, options, open));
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
      return this.state.then(() => undefined);
    }
    let identity: string;
    try {
      identity = setupIdentity(setup);
      this.configureOpen(setup, identity);
    } catch (error) {
      return Promise.reject(error);
    }
    this.opened = true;
    this.openSetup = setup;
    this.openIdentity = identity;
    this.setLocal({ status: "starting" });
    this.setReplication(
      this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
    );
    this.state = Promise.resolve()
      .then(async () => {
        if (this.closed) throw new EmbeddedClosedError();
        return await this.options.start(setup);
      })
      .then((start) => ("runner" in start ? this.adopt(start) : this.init(start, setup)));
    void this.state.then(
      () => this.setLocal({ persistence: this.persistence, status: "ready" }),
      (error) => this.failLocalStart(error),
    );
    return this.state.then(() => undefined);
  }

  protected configureOpen(_setup: LocalSetupAction | undefined, _identity: string): void {}

  /**
   * Installs hosted authentication and refreshes the identity used by local execution.
   *
   * @param fetchToken Convex token provider.
   * @param onChange Called after the locally accepted authentication state changes.
   * @throws {@link EmbeddedClosedError} when shutdown has begun.
   */
  setAuth(fetchToken: AuthTokenFetcher, onChange?: (isAuthenticated: boolean) => void): void {
    this.ensureNotClosed();
    this.auth.fetchToken = fetchToken;
    this.auth.onChange = onChange;
    this.hostedClient?.setAuth(fetchToken);
    const generation = ++this.authGeneration;
    if (this.opened) void this.refreshIdentity(generation);
  }

  /**
   * Removes hosted authentication and clears the replicated local identity.
   *
   * @throws {@link EmbeddedClosedError} when shutdown has begun.
   */
  clearAuth(): void {
    this.ensureNotClosed();
    this.auth.fetchToken = undefined;
    this.auth.identity = null;
    this.auth.onChange?.(false);
    this.auth.onChange = undefined;
    this.hostedClient?.setAuth(async () => null);
    const generation = ++this.authGeneration;
    if (this.opened) this.identityReady = this.clearIdentity(generation);
  }

  /** Returns the current local-runtime and hosted-replication state without subscribing. */
  connectionState(): EmbeddedConnectionState {
    return this.connection.value;
  }

  /**
   * Observes committed connection-state transitions.
   *
   * @param callback Receives each changed state snapshot.
   * @returns An idempotent unsubscriber.
   */
  subscribeToConnectionState(
    callback: (connectionState: EmbeddedConnectionState) => void,
  ): () => void {
    if (this.closed) return () => undefined;
    return this.connection.subscribe(callback);
  }

  /**
   * Observes authoritative outcomes for locally replicated mutations.
   *
   * @param callback Receives each settled mutation exactly once while subscribed.
   * @returns An idempotent unsubscriber.
   */
  subscribeToMutationSettlements(
    callback: (settlement: EmbeddedMutationSettlement) => void,
  ): () => void {
    if (this.closed) return () => undefined;
    this.settlementListeners.add(callback);
    return () => {
      this.settlementListeners.delete(callback);
    };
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
  query<Query extends LocalQuery<"public", any, any>>(
    query: Query,
    ...args: LocalArgs<Query>
  ): LocalFunctionReturns<Query>;
  async query(
    query: FunctionReference<"query"> | LocalQuery<"public", any, any>,
    ...args: [Record<string, Value>?]
  ): Promise<unknown> {
    const runner = await this.runner();
    const reference = toReference(query, runner.local.configured);
    const name = functionName(reference);
    const normalized = toArgs(args[0]);
    return await this.record("query", name, normalized, async () => {
      const route = await this.route(runner, name, normalized, "query");
      if (route.execution === "hosted") {
        return this.runHosted((client) =>
          client.query(makeFunctionReference<"query">(name), route.args),
        );
      }
      return runner.query(reference, normalized, { auth: await this.currentAuth() });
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
  mutation<Mutation extends LocalMutation<"public", any, any>>(
    mutation: Mutation,
    ...args: LocalArgs<Mutation>
  ): LocalFunctionReturns<Mutation>;
  async mutation(
    mutation: FunctionReference<"mutation"> | LocalMutation<"public", any, any>,
    ...args: [Record<string, Value>?]
  ): Promise<unknown> {
    const runner = await this.runner();
    const reference = toReference(mutation, runner.local.configured);
    const name = functionName(reference);
    const normalized = toArgs(args[0]);
    let timing: RunMutationTiming | undefined;
    return await this.record(
      "mutation",
      name,
      normalized,
      async (observed) => {
        const route = await this.route(runner, name, normalized, "mutation");
        if (route.execution === "hosted") {
          return this.runHosted(
            (client) => client.mutation(makeFunctionReference<"mutation">(name), route.args),
            "mutation",
          );
        }
        const options: RunMutationOptions = { auth: await this.currentAuth() };
        if (observed) {
          options.onTiming = (value) => {
            timing = value;
          };
        }
        if (route.placement === "replicated") {
          options.mutationIsFresh = true;
          options.mutationId = `${this.runnerId}:${this.nextMutationId++}`;
          options.pushCall = { fn: name, rngSeed: randomId("rng") };
        }
        return runner.mutation(reference, normalized, options);
      },
      (operation) => {
        if (timing) operation.timing = timing;
      },
    );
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
    const normalized = toArgs(args[0]);
    return await this.record("action", name, normalized, async () => {
      const route = await this.route(runner, name, normalized, "action");
      if (route.execution !== "hosted") {
        throw new Error("Actions must resolve to hosted execution.");
      }
      return this.runHosted(
        (client) => client.action(makeFunctionReference<"action">(name), route.args),
        "action",
      );
    });
  }

  protected async upload(url: string, blob: Blob): Promise<{ storageId: string }> {
    const runner = await this.runner();
    if (!this.devtools.hasListeners()) return await runner.upload(url, blob);
    const startedAt = getTimerTime();
    const upload: DevtoolsUpload = {
      contentType: blob.type || undefined,
      size: blob.size,
      startedAt,
      status: "pending",
      url,
    };
    this.debugUploads.unshift(upload);
    this.trimDebug();
    try {
      const result = await this.record("upload", "storage.upload", { url }, () =>
        runner.upload(url, blob),
      );
      upload.status = "success";
      upload.storageId = result.storageId;
      return result;
    } catch (error) {
      upload.error = errorMessage(error);
      upload.status = "error";
      throw error;
    } finally {
      upload.durationMs = getElapsedTime(startedAt);
    }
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
  watchQuery<Query extends FunctionReference<"query">>(
    query: Query,
    ...args: OptionalRestArgs<Query>
  ): Watch<FunctionReturnType<Query>>;
  watchQuery<Query extends LocalQuery<"public", any, any>>(
    query: Query,
    ...args: LocalArgs<Query>
  ): Watch<Awaited<LocalFunctionReturns<Query>>>;
  watchQuery(
    query: FunctionReference<"query"> | LocalQuery<"public", any, any>,
    ...args: [Record<string, Value>?]
  ): Watch<unknown> {
    this.ensureOpen();
    const normalized = toArgs(args[0]);
    const name = referenceKey(query);
    const key = JSON.stringify({ name, args: convexToJson(normalized as Value) });
    return {
      onUpdate: (callback) => this.listen(query, key, name, normalized, callback),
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
    this.replicationPullError = undefined;
    this.setLocal({ status: "closed" });
    this.setReplication({ status: "closed" });
    this.settlementListeners.clear();
    for (const state of this.queries.values()) {
      state.stop?.();
      state.stop = undefined;
      state.callbacks.clear();
    }
    this.queries.clear();
    this.closePromise = (
      this.opened
        ? this.state.then(async ({ close }) => {
            await Promise.all([close(), this.hostedClient?.close()]);
          })
        : Promise.resolve(this.hostedClient?.close()).then(() => undefined)
    ).catch(() => undefined);
    return this.closePromise;
  }

  private field<T>(open: (backend: OpenMergeFieldBackend) => Promise<T>): Promise<T> {
    this.ensureOpen();
    return this.runner().then((runner) => {
      if (runner.field === undefined) {
        throw new Error("This embedded runtime does not expose native collaborative fields.");
      }
      return open(runner.field.open);
    });
  }

  private get resettable(): boolean {
    return (
      this.options.resetLocalStore !== undefined &&
      this.opened &&
      this.connection.value.local.status === "failed"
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
      await this.state.catch(() => undefined);
      await this.options.resetLocalStore();
      const setup = this.openSetup;
      this.opened = false;
      this.openSetup = undefined;
      this.openIdentity = undefined;
      this.setLocal({ status: "idle" });
      this.setReplication(
        this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
      );
      await this.start(setup);
    })().finally(() => {
      this.resetStorePromise = undefined;
    });
    return this.resetStorePromise;
  }

  private devtoolsSnapshot(): DevtoolsClientSnapshot {
    return {
      runnerId: this.runnerId,
      closed: this.closed,
      operations: this.debugOperations.map((operation) => ({ ...operation })),
      queries: [...this.queries.values()].map((query) => ({
        args: toDebugValue(query.args),
        error: query.error === undefined ? undefined : errorMessage(query.error),
        hasValue: query.value !== undefined,
        key: query.key,
        name: query.name,
        subscribers: query.callbacks.size,
        value: query.value === undefined ? undefined : toDebugValue(query.value),
      })),
      uploads: this.debugUploads.map((upload) => ({ ...upload })),
    };
  }

  private async runDevtoolsFunction(input: DevtoolsRunFunctionInput): Promise<unknown> {
    if (input.kind === "query") {
      return this.query(makeFunctionReference<"query">(input.path), input.args);
    }
    if (input.kind === "mutation") {
      return this.mutation(makeFunctionReference<"mutation">(input.path), input.args);
    }
    return this.action(makeFunctionReference<"action">(input.path), input.args);
  }

  protected async __pullRemoteOnce(): Promise<RemoteTick | undefined> {
    const runner = await this.runner();
    const { remote } = await this.state;
    if (!remote) return undefined;
    const tick = await remote.pull(true);
    this.processRemoteTick(tick, runner);
    return tick;
  }

  private async adopt(start: EmbeddedRuntimeStart): Promise<ClientState> {
    const { runner } = start;
    const stops = [
      runner.events?.subscribe((event) => this.emitDiagnostic(event)),
      runner.settlements?.subscribe((event, settlements) => {
        if (this.acceptedRemoteSettlementEvents.delete(event)) {
          this.publishMutationSettlements(settlements);
        }
      }),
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
    const baseSchema = options.storeSchema ?? toRuntimeStoreSchema(options.schema);
    const schema =
      setup === undefined ? baseSchema : { ...baseSchema, setupHash: this.openIdentity ?? "" };
    const moduleGraphHash = options.moduleGraphHash ?? "direct-runtime";
    validateLoadedSetupIdentity(setup, options.localSetupIdentities, options.moduleGraphHash);
    const store = await options.store;
    const hosted = this.hosted;
    let runner: Runner;
    try {
      const opened = await openCandidate<Runner>(store, {
        createRunner: ({ schema: runnerSchema, mode, remote }) =>
          createRunner(options.modules, store, runnerSchema, {
            emit: (event) => this.emitDiagnostic(event),
            hasEventListeners: () => this.devtools.hasListeners(),
            localModules: options.localModules,
            manifest: options.manifest,
            mode,
            moduleGraphHash,
            remote,
          }),
        localReady: async (candidateRunner) => {
          await candidateRunner.local.ready;
        },
        progress: () =>
          this.emitDiagnostic({ at: getTimerTime(), phase: "store-setup", type: "runtime" }),
        remote: hosted !== undefined,
        runnerSchema: schema,
        setup:
          setup === undefined
            ? undefined
            : {
                run: async (setupRunner) => {
                  await setupRunner.action(
                    toReference(setup, setupRunner.local.configured),
                    {},
                    { allowInternal: true, auth: null },
                  );
                },
              },
        targetSchema: schema,
      });
      runner = opened.runner;
    } catch (error) {
      await store.close();
      throw error;
    }
    let stopRemoteLoop: (() => void) | undefined;
    let remoteRetryTimer: (ReturnType<typeof setTimeout> & { unref?(): void }) | undefined;
    let remoteStartAttempt = 0;
    try {
      await this.readCachedIdentity(runner, this.authGeneration);
      if (hosted !== undefined) {
        const remote = store.remote;
        const startRemote = async () => {
          await remote.start({
            ...toRemoteStartOptions(hosted, this.auth, {
              schemaHash: schema.hash ?? "local",
              moduleGraphHash,
              contractId: CURRENT_WIRE_CONTRACT_ID,
            }),
            notify: (tick) => {
              this.processRemoteTick(tick, runner);
            },
          });
          await this.refreshRunnerIdentity(runner, this.authGeneration);
          await runner.remote?.scope.write();
        };
        const launchRemoteLoop = () => {
          stopRemoteLoop = startRemoteLoop(
            remote,
            runner,
            async () => {
              if (!(await this.refreshIdentity(this.authGeneration))) {
                throw new Error("Remote replication is waiting for identity negotiation.");
              }
            },
            (event) => this.emitDiagnostic(event),
            (settlements) => this.publishMutationSettlements(settlements),
            { terminal: isRemoteDeploymentMismatch },
          ).stop;
        };
        const attemptRemoteStart = async (): Promise<void> => {
          if (this.closed) return;
          try {
            await startRemote();
          } catch (error) {
            if (this.closed) return;
            this.setReplication({
              error: toConnectionError(
                error,
                "EMBEDDED_REPLICATION",
                "Embedded remote replication failed to start",
              ),
              status: "error",
            });
            await remote.close().catch(() => undefined);
            if (this.closed || remoteRetryTimer !== undefined) return;
            if (isRemoteDeploymentMismatch(error)) return;
            const delay = Math.min(
              REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
              REMOTE_REPLICATE_ERROR_DELAY_MS * 2 ** remoteStartAttempt++,
            );
            remoteRetryTimer = setTimeout(() => {
              remoteRetryTimer = undefined;
              if (this.closed) return;
              this.setReplication({ status: "starting" });
              this.remoteStart = attemptRemoteStart();
              void this.remoteStart.catch(() => undefined);
            }, delay);
            remoteRetryTimer.unref?.();
            return;
          }
          if (this.closed) return;
          remoteStartAttempt = 0;
          launchRemoteLoop();
        };
        this.remoteStart = attemptRemoteStart();
        void this.remoteStart.catch(() => undefined);
      }
    } catch (error) {
      await store.remote.close().catch(() => undefined);
      await store.close();
      throw error;
    }
    return {
      close: async () => {
        if (remoteRetryTimer !== undefined) {
          clearTimeout(remoteRetryTimer);
          remoteRetryTimer = undefined;
        }
        stopRemoteLoop?.();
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
    query: FunctionReference<"query"> | LocalQuery<"public", any, any>,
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
    query: FunctionReference<"query"> | LocalQuery<"public", any, any>,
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
      const { runner } = await this.state;
      if (!live()) return;
      const reference = toReference(query, runner.local.configured);
      state.name = functionName(reference);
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
        reference,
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

  private async record<T>(
    kind: EmbeddedOperationKind,
    name: string,
    args: unknown,
    run: (observed: boolean) => Promise<T>,
    finish?: (operation: DevtoolsOperation) => void,
  ): Promise<T> {
    if (!this.devtools.hasListeners()) return run(false);
    const startedAt = getTimerTime();
    const spanId = `client:${this.nextSpanId++}`;
    const operation: DevtoolsOperation = {
      args: toDebugValue(args),
      id: this.nextDebugOperationId++,
      kind,
      name,
      startedAt,
      status: "pending",
    };
    this.debugOperations.unshift(operation);
    this.trimDebug();
    this.emitDiagnostic(operationEvent(operation, "start", startedAt));
    this.emitDiagnostic(spanEvent(spanId, `client.${kind}`, "start", startedAt));
    try {
      const result = await run(true);
      finish?.(operation);
      operation.result = toDebugValue(result);
      operation.resultSize = debugSize(operation.result);
      operation.status = "success";
      return result;
    } catch (error) {
      operation.error = errorMessage(error);
      operation.status = "error";
      throw error;
    } finally {
      const endedAt = getTimerTime();
      operation.durationMs = getElapsedTime(startedAt);
      this.emitDiagnostic(operationEvent(operation, "finish", endedAt));
      this.emitDiagnostic(
        spanEvent(
          spanId,
          `client.${kind}`,
          "finish",
          endedAt,
          operation.durationMs,
          operation.error,
        ),
      );
    }
  }

  private trimDebug(): void {
    this.debugOperations.length = Math.min(this.debugOperations.length, 100);
    this.debugUploads.length = Math.min(this.debugUploads.length, 50);
  }

  private setLocal(local: EmbeddedLocalConnectionState): void {
    if (this.closed && local.status !== "closed") return;
    this.connection.write(
      Object.freeze({
        local: Object.freeze(local),
        replication: this.connection.value.replication,
      }),
    );
  }

  private setReplication(replication: EmbeddedReplicationConnectionState): void {
    if (this.closed && replication.status !== "closed") return;
    this.connection.write(
      Object.freeze({
        local: this.connection.value.local,
        replication: Object.freeze(replication),
      }),
    );
  }

  private failLocalStart(cause: unknown): void {
    const error = toConnectionError(cause, "EMBEDDED_RUNTIME");
    this.setLocal({ error, status: "failed" });
    this.blockReplication(
      toConnectionError(cause, "EMBEDDED_RUNTIME", "Embedded runtime failed to start"),
    );
  }

  private blockReplication(error: EmbeddedConnectionError): void {
    if (this.connection.value.replication.status !== "starting") return;
    this.setReplication({ error, status: "blocked" });
  }

  private processRemoteTick(tick: RemoteTick, runner: Runner): void {
    consumeRemoteTick(tick, runner, (event) => this.emitDiagnostic(event));
    this.emitDiagnostic(remoteTickEvent(tick));
    this.publishMutationSettlements(tick.settlements);
  }

  private publishMutationSettlements(settlements: readonly RemoteMutationSettlement[]): void {
    if (this.closed) return;
    for (const settlement of settlements) {
      const next = toEmbeddedMutationSettlement(settlement);
      for (const listener of Array.from(this.settlementListeners)) {
        try {
          listener(next);
        } catch (error) {
          reportListenerError(error);
        }
      }
    }
  }

  private emitDiagnostic(event: DiagnosticEvent): boolean {
    if (event.type === "runtime") this.updateLocalConnection(event);
    if (event.type === "remote") {
      if (!this.admitRemoteLeader(event)) return false;
      if (event.incarnation !== undefined && event.incarnation !== this.remoteIncarnation) {
        this.remoteIncarnation = event.incarnation;
        this.remoteGeneration = -1;
        this.remoteSequence = -1;
      }
      if (event.generation !== undefined) {
        if (event.generation < this.remoteGeneration) return false;
        if (event.generation > this.remoteGeneration) {
          this.remoteGeneration = event.generation;
          this.remoteSequence = -1;
        }
        if (event.sequence !== undefined) {
          if (event.sequence <= this.remoteSequence) return false;
          this.remoteSequence = event.sequence;
        }
      }
      if ((event.tick?.pullSnapshots ?? 0) > 0) this.replicationPullError = undefined;
      if ((event.tick?.pullDiagnostics ?? 0) > 0) {
        this.replicationPullError = toConnectionError(
          event.error ?? event.tick?.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR,
          "EMBEDDED_REPLICATION",
        );
      }
      const replication = this.connection.value.replication;
      if (event.status === "error") {
        this.setReplication({
          error:
            event.error?.includes("remote command channel closed") && this.replicationPullError
              ? this.replicationPullError
              : toConnectionError(
                  event.error ?? "Remote replication failed.",
                  "EMBEDDED_REPLICATION",
                ),
          status: "error",
        });
      } else if (this.replicationPullError !== undefined && event.status !== "closed") {
        this.setReplication({ error: this.replicationPullError, status: "error" });
      } else if (event.status === "offline") {
        this.setReplication({ status: "offline" });
      } else if (event.status === "closed") {
        this.setReplication({ status: "closed" });
      } else if (event.status === "starting") {
        this.setReplication({ status: "starting" });
      } else if (event.status === "started") {
        if (replication.status !== "offline" && replication.status !== "online") {
          this.setReplication({ status: "starting" });
        }
      } else if (event.status === "connected") {
        this.setReplication(this.onlineConnection(event.tick));
      } else if (event.status === "tick") {
        if (replication.status !== "offline")
          this.setReplication(this.onlineConnection(event.tick));
      } else if (event.status === "idle") {
        this.setReplication(this.onlineConnection(event.tick));
      }
      this.acceptedRemoteSettlementEvents.add(event);
    }
    this.devtools.emit(event);
    return true;
  }

  // A frame from a stale leader must not move the connection state or deliver settlements.
  private admitRemoteLeader(event: EmbeddedRemoteEvent): boolean {
    if (event.leaderFence === undefined) return !this.remoteLeaderFramed;
    if (!LEADER_FENCE.test(event.leaderFence) || leaderEpoch(event.incarnation) === undefined) {
      return false;
    }
    if (this.remoteLeaderFence !== undefined) {
      const comparison = compareLeaderFence(event.leaderFence, this.remoteLeaderFence);
      if (comparison < 0) return false;
      if (comparison === 0 && event.incarnation !== this.remoteIncarnation) return false;
      if (comparison > 0) {
        this.remoteIncarnation = undefined;
        this.remoteGeneration = -1;
        this.remoteSequence = -1;
      }
    }
    this.remoteLeaderFence = event.leaderFence;
    this.remoteLeaderFramed = true;
    return true;
  }

  private updateLocalConnection(event: Extract<DiagnosticEvent, { type: "runtime" }>): void {
    if (event.degradation === "temporary-storage") {
      this.persistence = "temporary";
      if (this.connection.value.local.status === "ready") {
        this.setLocal({ persistence: "temporary", status: "ready" });
      }
      return;
    }
    if (event.degradation === "failed") {
      const error = toConnectionError(
        event.error ?? "The embedded runtime failed.",
        "EMBEDDED_RUNTIME",
      );
      this.setLocal({ error, status: "failed" });
      this.blockReplication(error);
      return;
    }
    if (event.phase === "ready") {
      this.setLocal({ persistence: this.persistence, status: "ready" });
    }
  }

  private onlineConnection(
    tick: EmbeddedRemoteEvent["tick"],
  ): Extract<EmbeddedReplicationConnectionState, { status: "online" }> {
    if (remotePendingIsEmpty(tick?.pending)) return { status: "online", sync: "idle" };
    if (tick?.pending !== undefined) return { status: "online", sync: "pending" };
    const replication = this.connection.value.replication;
    return replication.status === "online" ? replication : { status: "online", sync: "pending" };
  }

  private async runner(): Promise<Runner> {
    this.ensureOpen();
    const { runner } = await this.state;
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
      const unsubscribe = runner.events?.subscribe((event) => {
        if (event.type === "data" && event.source === "remote") wake?.();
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
        unsubscribe?.();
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
    if (this.auth.fetchToken) client.setAuth(this.auth.fetchToken);
    this.hostedClient = client;
    return client;
  }

  private refreshIdentity(generation: number): Promise<boolean> {
    if (this.acceptedAuthGeneration === generation) return Promise.resolve(true);
    if (this.identityRefresh?.generation === generation) return this.identityRefresh.promise;
    const promise = this.state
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
      this.auth.identity = accepted.identity;
      this.acceptedAuthGeneration = generation;
      this.auth.onChange?.(accepted.identity !== null);
      return true;
    } catch {
      if (generation !== this.authGeneration) return false;
      this.auth.onChange?.(this.auth.identity !== null);
      return false;
    }
  }

  private async clearIdentity(generation: number): Promise<void> {
    const { runner } = await this.state;
    if (generation !== this.authGeneration) return;
    await runner.identity.write(EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY);
  }

  private async currentAuth(): Promise<UserIdentity | null> {
    await this.identityReady;
    return this.auth.identity;
  }

  private async readCachedIdentity(runner: Runner, generation: number): Promise<void> {
    const accepted = await runner.identity.read();
    if (!accepted || generation !== this.authGeneration) return;
    this.auth.identity = accepted.identity;
    this.auth.onChange?.(accepted.identity !== null);
  }
}

const LEADER_FENCE = /^(0|[1-9][0-9]*)$/;

function compareLeaderFence(left: string, right: string): -1 | 0 | 1 {
  if (left.length !== right.length) return left.length < right.length ? -1 : 1;
  if (left === right) return 0;
  return left < right ? -1 : 1;
}

function leaderEpoch(value: unknown): string | undefined {
  return typeof value === "string" && value.length > 0 && !/\s/.test(value) ? value : undefined;
}

/** @internal */
export function createEmbeddedAuthState(): EmbeddedAuthState {
  return { identity: null };
}

function toRemoteStartOptions(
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

function remoteTickEvent(tick: RemoteTick): EmbeddedRemoteEvent {
  const status =
    tick.pullDiagnostics > 0
      ? "error"
      : tick.connected === false
        ? "offline"
        : remotePendingIsEmpty(tick.pending)
          ? "idle"
          : tick.connected === true
            ? "connected"
            : "tick";
  return {
    at: getTimerTime(),
    attempt: 0,
    ...(status === "error" ? { error: tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR } : {}),
    status,
    tick: toRemoteEventTick(tick),
    type: "remote",
  };
}

function toArgs(args: Record<string, Value> | undefined): Record<string, unknown> {
  const normalized = normalizeObject(args ?? {});
  freezeNormalizedTree(normalized);
  return normalized;
}

function referenceKey(ref: FunctionReference<FunctionKind> | LocalFunction): string {
  if (!isLocalFunction(ref)) return functionName(ref);
  const name = localReferenceName(ref);
  if (name !== undefined) return name;
  let key = localWatchKeys.get(ref as object);
  if (key === undefined) {
    nextLocalWatchKey += 1;
    key = `local#${nextLocalWatchKey}`;
    localWatchKeys.set(ref as object, key);
  }
  return key;
}

const localWatchKeys = new WeakMap<object, string>();
let nextLocalWatchKey = 0;

function toReference(
  ref: FunctionReference<FunctionKind> | LocalFunction,
  localConfigured: boolean,
): RuntimeReference {
  if (!isLocalFunction(ref)) return ref;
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
  if (!isLocalFunction(setup) || setup.kind !== "action" || setup.visibility !== "internal") {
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
  const reference = localReferenceName(setup);
  const graphHash = localGraphHash(setup);
  if (reference === undefined || graphHash === undefined) {
    throw new TypeError(
      "client.open() setup must be imported from a bundled local module; callbacks and unstamped references are not supported.",
    );
  }
  return `${reference} ${graphHash}`;
}

/** @internal */
export function validateLoadedSetupIdentity(
  setup: LocalSetupAction | undefined,
  loaded: Readonly<Record<string, string>> | undefined,
  moduleGraphHash?: string,
): void {
  if (setup === undefined) return;
  const reference = localReferenceName(setup)!;
  const graphHash = localGraphHash(setup)!;
  if (loaded?.[reference] !== graphHash) {
    throw new Error(
      `Candidate setup ${reference} does not match the loaded local module graph. Import the setup action from this application build.`,
    );
  }
  if (moduleGraphHash !== undefined && graphHash !== moduleGraphHash) {
    throw new Error("Candidate setup graph identity does not match the native runtime.");
  }
}

function toDebugValue(value: unknown): unknown {
  try {
    return JSON.parse(JSON.stringify(convexToJson(value as Value)));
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

function toConnectionError(
  error: unknown,
  fallback: EmbeddedConnectionErrorCode,
  prefix?: string,
): EmbeddedConnectionError {
  const message = prefix === undefined ? errorMessage(error) : `${prefix}: ${errorMessage(error)}`;
  return Object.freeze({ code: connectionErrorCode(error) ?? fallback, message });
}

const NARROWER_CODES: ReadonlySet<string> = new Set(EMBEDDED_NARROWER_CONNECTION_ERROR_CODES);

function narrowerCode(value: string | undefined): EmbeddedConnectionErrorCode | undefined {
  return value !== undefined && NARROWER_CODES.has(value)
    ? (value as EmbeddedConnectionErrorCode)
    : undefined;
}

function connectionErrorCode(error: unknown): EmbeddedConnectionErrorCode | undefined {
  if (error instanceof EmbeddedError) {
    const code = narrowerCode(error.code);
    if (code !== undefined) return code;
  }
  const message = errorMessage(error);
  return narrowerCode(
    /\[convex-embedded:(EMBEDDED_[A-Z_]+)\]/.exec(message)?.[1] ??
      /^(EMBEDDED_[A-Z_]+): /.exec(message)?.[1],
  );
}

function operationEvent(
  operation: DevtoolsOperation,
  phase: EmbeddedOperationEvent["phase"],
  at: number,
): EmbeddedOperationEvent {
  return {
    args: operation.args,
    at,
    durationMs: operation.durationMs,
    error: operation.error,
    id: operation.id,
    kind: operation.kind,
    name: operation.name,
    phase,
    result: operation.result,
    resultSize: operation.resultSize,
    status: operation.status,
    timing: operation.timing,
    type: "operation",
  };
}

function spanEvent(
  id: string,
  name: string,
  phase: EmbeddedSpanEvent["phase"],
  at: number,
  durationMs?: number,
  error?: string,
): EmbeddedSpanEvent {
  return { at, durationMs, error, id, name, phase, type: "span" };
}
