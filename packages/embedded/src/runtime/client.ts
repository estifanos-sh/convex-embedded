import { convexToJson, type Value } from "convex/values";
import { getFunctionName } from "convex/server";
import type {
  FunctionArgs,
  FunctionReference,
  FunctionReturnType,
  OptionalRestArgs,
  UserIdentity,
} from "convex/server";
import { ConvexClient, type AuthTokenFetcher, type QueryJournal } from "convex/browser";
import { freezeNormalizedTree, normalizeObject } from "./codec";
import {
  createRunner,
  LOCAL_UNCONFIGURED_ERROR,
  type LocalModuleMap,
  type ModuleMap,
  type Runner,
  type RunnerDevtoolsRequest,
  type RunnerRoute,
  type RuntimeFunctionManifest,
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

  /** Returns diagnostic logs from the latest local execution, when the runtime produced them. */
  localQueryLogs(): string[] | undefined;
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

interface EmbeddedClientBaseOptions {
  modules: ConvexModules;
  localModules?: ConvexLocalModules;
  localSetupIdentities?: Readonly<Record<string, string>>;
  store: StorageBackend | Promise<StorageBackend>;
  authState?: EmbeddedAuthState;
  remote?: ConvexEmbeddedRemoteOptions;
}

/** @internal */
export type EmbeddedClientOptions = EmbeddedClientBaseOptions &
  (
    | {
        schema: ConvexEmbeddedSchema;
        manifest?: never;
        moduleGraphHash?: never;
        storeSchema?: never;
      }
    | {
        manifest: RuntimeFunctionManifest;
        moduleGraphHash: string;
        schema?: never;
        storeSchema: StoreSchema;
      }
  );

/** @internal */
export interface EmbeddedRuntimeClientOptions {
  close?: () => Promise<void> | void;
  eagerRunner?: Runner;
  runner: Runner | Promise<Runner>;
  authState?: EmbeddedAuthState;
  hosted?: ConvexEmbeddedRemoteOptions;
  remoteConfigured?: boolean;
}

/** @internal */
export interface DeferredEmbeddedClientOptions {
  authState?: EmbeddedAuthState;
  hosted?: ConvexEmbeddedRemoteOptions;
  start(setup?: LocalSetupAction): Promise<EmbeddedClientOptions | EmbeddedRuntimeClientOptions>;
  resetLocalStore?(): Promise<void>;
}

interface ClientState {
  close: () => Promise<void> | void;
  remote?: RemoteSurface;
  remoteConfigured: boolean;
  runner: Runner;
  store?: StorageBackend;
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

interface StateCell<T> {
  read(): T;
  subscribe(callback: (value: T) => void): () => void;
  write(value: T): void;
}

function stateCell<T>(initial: T, equals: (left: T, right: T) => boolean): StateCell<T> {
  let value = initial;
  let queued = false;
  const callbacks = new Set<(value: T) => void>();
  const pendingCallbacks = new Set<(value: T) => void>();
  const flush = () => {
    queued = false;
    const pending = [...pendingCallbacks];
    pendingCallbacks.clear();
    for (const callback of pending) {
      try {
        callback(value);
      } catch (error) {
        reportListenerError(error);
      }
    }
  };
  return {
    read: () => value,
    subscribe: (callback) => {
      callbacks.add(callback);
      let active = true;
      return () => {
        if (!active) return;
        active = false;
        callbacks.delete(callback);
        pendingCallbacks.delete(callback);
      };
    },
    write: (next) => {
      if (equals(value, next)) return;
      value = next;
      for (const callback of callbacks) pendingCallbacks.add(callback);
      if (queued) return;
      queued = true;
      queueMicrotask(flush);
    },
  };
}

function connectionState(
  local: EmbeddedLocalConnectionState,
  replication: EmbeddedReplicationConnectionState,
): EmbeddedConnectionState {
  return Object.freeze({ local: Object.freeze(local), replication: Object.freeze(replication) });
}

function sameConnectionState(
  left: EmbeddedConnectionState,
  right: EmbeddedConnectionState,
): boolean {
  return (
    sameLocalState(left.local, right.local) &&
    sameReplicationState(left.replication, right.replication)
  );
}

function sameLocalState(
  left: EmbeddedLocalConnectionState,
  right: EmbeddedLocalConnectionState,
): boolean {
  if (left.status !== right.status) return false;
  switch (left.status) {
    case "ready":
      return right.status === "ready" && left.persistence === right.persistence;
    case "failed":
      return right.status === "failed" && sameError(left.error, right.error);
    case "idle":
    case "starting":
    case "closed":
      return true;
    default:
      return assertNever(left);
  }
}

function sameReplicationState(
  left: EmbeddedReplicationConnectionState,
  right: EmbeddedReplicationConnectionState,
): boolean {
  if (left.status !== right.status) return false;
  switch (left.status) {
    case "online":
      return right.status === "online" && left.sync === right.sync;
    case "blocked":
      return right.status === "blocked" && sameError(left.error, right.error);
    case "error":
      return right.status === "error" && sameError(left.error, right.error);
    case "disabled":
    case "starting":
    case "offline":
    case "closed":
      return true;
    default:
      return assertNever(left);
  }
}

function sameError(left: EmbeddedConnectionError, right: EmbeddedConnectionError): boolean {
  return left.code === right.code && left.message === right.message;
}

function assertNever(value: never): never {
  throw new Error(`Unexpected embedded connection state: ${JSON.stringify(value)}`);
}

interface QueryState<T = unknown> {
  args: Record<string, unknown>;
  baseError: unknown;
  baseValue: T | undefined;
  callbacks: Set<() => void>;
  error: unknown;
  key: string;
  journal: QueryJournal | undefined;
  logs: string[] | undefined;
  name: string;
  ref: FunctionReference<"query"> | LocalQuery<"public", any, any>;
  stop: StopOnUpdate | undefined;
  value: T | undefined;
}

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
  private readonly localRoutes = new Map<string, "replicated" | "local">();
  private readonly queries = new Map<string, QueryState>();
  private state!: Promise<ClientState>;
  private readonly start: (
    setup?: LocalSetupAction,
  ) => Promise<EmbeddedClientOptions | EmbeddedRuntimeClientOptions>;
  private openIdentity: string | undefined;
  private openSetup: LocalSetupAction | undefined;
  private readonly auth: EmbeddedAuthState;
  private readonly hosted: ConvexEmbeddedRemoteOptions | undefined;
  private hostedClient: ConvexClient | undefined;
  private authGeneration = 0;
  private acceptedAuthGeneration = -1;
  private identityReady: Promise<void> = Promise.resolve();
  private identityRefresh: { generation: number; promise: Promise<boolean> } | undefined;
  private localConnection: EmbeddedLocalConnectionState = { status: "idle" };
  private replicationConnection: EmbeddedReplicationConnectionState = { status: "disabled" };
  private readonly connection = stateCell(
    connectionState(this.localConnection, this.replicationConnection),
    sameConnectionState,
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
  private readonly resetStore: (() => Promise<void>) | undefined;
  private resetStorePromise: Promise<void> | undefined;
  constructor(
    options: EmbeddedClientOptions | EmbeddedRuntimeClientOptions | DeferredEmbeddedClientOptions,
  ) {
    this.auth = options.authState ?? createEmbeddedAuthState();
    this.resetStore = "start" in options ? options.resetLocalStore : undefined;
    const hostedOptions =
      "start" in options ? options.hosted : "runner" in options ? options.hosted : options.remote;
    this.hosted = hostedOptions;
    this.start = "start" in options ? (setup) => options.start(setup) : async () => options;
    this.devtools = createDevtoolsBridge(this, {
      canResetLocalStore: () => this.canResetLocalStore(),
      clearActivity: () => {
        this.debugOperations.length = 0;
      },
      resetLocalStore: () => this.resetLocalStore(),
      runFunction: (input) => this.runDevtoolsFunction(input),
      runtime: (request) => this.runDevtoolsRequest(request),
      snapshot: () => this.devtoolsSnapshot(),
    });
    if ("runner" in options) {
      this.opened = true;
      this.setLocalConnection({ status: "starting" });
      this.openSetup = undefined;
      this.openIdentity = "none";
      this.setReplicationConnection(
        options.remoteConfigured === true ? { status: "starting" } : { status: "disabled" },
      );
      this.state = this.init(options);
      this.observeInitialization();
    }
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
    this.ensureOpen();
    return this.openRunner().then((runner) => {
      if (runner.field === undefined) {
        throw new Error("This embedded runtime does not expose native collaborative fields.");
      }
      return openDocument(this, options, runner.field.open);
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
    this.ensureOpen();
    return this.openRunner().then((runner) => {
      if (runner.field === undefined) {
        throw new Error("This embedded runtime does not expose native collaborative fields.");
      }
      return openText(this, options, runner.field.open);
    });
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
    this.ensureOpen();
    return this.openRunner().then((runner) => {
      if (runner.field === undefined) {
        throw new Error("This embedded runtime does not expose native collaborative fields.");
      }
      return openCount(this, options, runner.field.open);
    });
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
    this.ensureOpen();
    return this.openRunner().then((runner) => {
      if (runner.field === undefined) {
        throw new Error("This embedded runtime does not expose native collaborative fields.");
      }
      return openSet(this, options, runner.field.open);
    });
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
    if (this.closed) return Promise.reject(new EmbeddedClosedError());
    if (this.opened) {
      const same =
        this.openIdentity === undefined
          ? this.openSetup === setup
          : this.openIdentity === setupIdentity(setup);
      if (!same) return Promise.reject(new EmbeddedOpenMismatchError());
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
    this.setLocalConnection({ status: "starting" });
    this.openSetup = setup;
    this.openIdentity = identity;
    this.setReplicationConnection(
      this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
    );
    this.state = Promise.resolve()
      .then(async () => {
        if (this.closed) throw new EmbeddedClosedError();
        return await this.start(setup);
      })
      .then((options) => this.init(options, setup));
    this.observeInitialization();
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
    return this.connection.read();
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
    let active = true;
    return () => {
      if (!active) return;
      active = false;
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
    const runner = await this.openRunner();
    const reference = toReference(query, runner.localConfigured);
    const normalized = toArgs(args[0]);
    return await this.recordOperation("query", getFunctionName(reference), normalized, async () => {
      const cachedPlacement = this.cachedLocalRoute(reference, "query");
      const route = cachedPlacement
        ? ({ execution: "local", placement: cachedPlacement } as const)
        : await this.resolveRoute(runner, reference, normalized, "query");
      if (route.execution === "hosted") {
        return this.runHosted("query", reference, route.args);
      }
      return runner.runQuery(reference, normalized, { auth: await this.currentAuth() });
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
    return await this.runMutation(mutation, args[0]);
  }

  private async runMutation(
    mutation: FunctionReference<"mutation"> | LocalMutation<"public", any, any>,
    args: Record<string, Value> | undefined,
  ): Promise<unknown> {
    const runner = await this.openRunner();
    const reference = toReference(mutation, runner.localConfigured);
    const normalized = toArgs(args);
    let runnerTiming: RunMutationTiming | undefined;
    const result = await this.recordOperation(
      "mutation",
      getFunctionName(reference),
      normalized,
      async (observed) => {
        const onTiming = observed
          ? (value: RunMutationTiming) => {
              runnerTiming = value;
            }
          : undefined;
        const cachedPlacement = this.cachedLocalRoute(reference, "mutation");
        const route = cachedPlacement
          ? ({ execution: "local", placement: cachedPlacement } as const)
          : await this.resolveRoute(runner, reference, normalized, "mutation");
        if (route.execution === "hosted") {
          return this.runHosted("mutation", reference, route.args);
        }
        const auth = await this.currentAuth();
        if (route.placement === "local") {
          const value = await runner.runMutation(
            reference,
            normalized,
            onTiming === undefined ? { auth } : { auth, onTiming },
          );
          return value;
        }
        const mutationId = this.allocateMutationId();
        const value = await runner.runMutation(
          reference,
          normalized,
          onTiming === undefined
            ? {
                auth,
                mutationIsFresh: true,
                mutationId,
                pushCall: {
                  fn: getFunctionName(reference),
                  rngSeed: randomId("rng"),
                },
              }
            : {
                auth,
                mutationIsFresh: true,
                mutationId,
                onTiming,
                pushCall: {
                  fn: getFunctionName(reference),
                  rngSeed: randomId("rng"),
                },
              },
        );
        return value;
      },
      (operation) => {
        if (runnerTiming) operation.timing = runnerTiming;
      },
    );
    return result;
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
  async action<Action extends FunctionReference<"action">>(
    action: Action,
    ...args: OptionalRestArgs<Action>
  ): Promise<FunctionReturnType<Action>> {
    const runner = await this.openRunner();
    const normalized = toArgs(args[0]);
    return (await this.recordOperation("action", getFunctionName(action), normalized, async () => {
      const route = await this.resolveRoute(runner, action, normalized, "action");
      if (route.execution !== "hosted") {
        throw new Error("Actions must resolve to hosted execution.");
      }
      return this.runHosted("action", action, route.args);
    })) as FunctionReturnType<Action>;
  }

  protected async handleUploadUrl(url: string, blob: Blob): Promise<{ storageId: string }> {
    const runner = await this.openRunner();
    const observed = this.devtools.hasListeners();
    if (!observed) return await runner.handleUpload(url, blob);
    const startedAt = getTimerTime();
    const startedTimerAt = getTimerTime();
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
      const result = await this.recordOperation(
        "upload",
        "storage.upload",
        { url },
        () => runner.handleUpload(url, blob),
        undefined,
        observed,
      );
      upload.durationMs = getElapsedTime(startedTimerAt);
      upload.status = "success";
      upload.storageId = result.storageId;
      return result;
    } catch (error) {
      upload.durationMs = getElapsedTime(startedTimerAt);
      upload.error = errorMessage(error);
      upload.status = "error";
      throw error;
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
    const key = queryKey(referenceKey(query), normalized);
    return {
      onUpdate: (callback) => this.listen(query, key, normalized, callback),
      localQueryResult: () => {
        const state = this.queries.get(key);
        if (state?.error) throw state.error;
        return state?.value;
      },
      localQueryLogs: () => this.queries.get(key)?.logs,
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
    this.setLocalConnection({ status: "closed" });
    this.setReplicationConnection({ status: "closed" });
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

  private async resetLocalStore(): Promise<void> {
    if (this.resetStorePromise) return this.resetStorePromise;
    const reset = this.resetLocalStoreOnce();
    this.resetStorePromise = reset;
    try {
      await reset;
    } finally {
      if (this.resetStorePromise === reset) this.resetStorePromise = undefined;
    }
  }

  private canResetLocalStore(): boolean {
    return (
      Boolean(this.resetStore) && this.opened && this.connectionState().local.status === "failed"
    );
  }

  private async resetLocalStoreOnce(): Promise<void> {
    if (!this.resetStore) throw new Error("This embedded runtime cannot reset its local store.");
    if (!this.canResetLocalStore()) {
      throw new Error(
        "Local-store reset is available only after the embedded runtime fails to open.",
      );
    }
    await this.state.catch(() => undefined);
    await this.resetStore();
    const setup = this.openSetup;
    this.opened = false;
    this.openSetup = undefined;
    this.openIdentity = undefined;
    this.setLocalConnection({ status: "idle" });
    this.setReplicationConnection(
      this.hosted === undefined ? { status: "disabled" } : { status: "starting" },
    );
    if (setup === undefined) await this.open();
    else await this.open(setup as never);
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

  private async runDevtoolsRequest(request: RunnerDevtoolsRequest): Promise<unknown> {
    const runner = await this.openRunner();
    return runner.devtools(request);
  }

  private async runDevtoolsFunction(input: DevtoolsRunFunctionInput): Promise<unknown> {
    if (input.kind === "query") return this.query(input.path as never, input.args as never);
    if (input.kind === "mutation") return this.mutation(input.path as never, input.args as never);
    return this.action(input.path as never, input.args as never);
  }

  protected async __pullRemoteOnce(): Promise<RemoteTick | undefined> {
    const runner = await this.openRunner();
    const { remote } = await this.state;
    if (!remote) return undefined;
    const tick = await remote.pull(true);
    this.processRemoteTick(tick, runner);
    return tick;
  }

  private async init(
    options: EmbeddedClientOptions | EmbeddedRuntimeClientOptions,
    setup?: LocalSetupAction,
  ): Promise<ClientState> {
    if ("runner" in options) {
      let unsubscribeEvents: (() => void) | undefined;
      let unsubscribeSettlements: (() => void) | undefined;
      let cleaned = false;
      const cleanup = async (): Promise<void> => {
        if (cleaned) return;
        cleaned = true;
        unsubscribeEvents?.();
        unsubscribeSettlements?.();
        await options.close?.();
      };
      try {
        unsubscribeEvents = options.eagerRunner?.subscribeEvents?.((event) =>
          this.emitDiagnostic(event),
        );
        unsubscribeSettlements = options.eagerRunner?.subscribeRemoteSettlements?.(
          (event, settlements) => this.publishBrowserMutationSettlements(event, settlements),
        );
        const runner = await options.runner;
        unsubscribeEvents ??= runner.subscribeEvents?.((event) => this.emitDiagnostic(event));
        unsubscribeSettlements ??= runner.subscribeRemoteSettlements?.((event, settlements) =>
          this.publishBrowserMutationSettlements(event, settlements),
        );
        if (this.closed) throw new EmbeddedClosedError();
        await this.readCachedIdentity(runner, this.authGeneration);
        if (options.remoteConfigured === true) {
          void this.refreshRunnerIdentity(runner, this.authGeneration);
        }
        return {
          close: cleanup,
          remote: undefined,
          remoteConfigured: options.remoteConfigured === true,
          runner,
        };
      } catch (error) {
        try {
          await cleanup();
        } catch {}
        throw error;
      }
    }

    const baseSchema = options.storeSchema ?? toRuntimeStoreSchema(options.schema);
    const schema =
      setup === undefined ? baseSchema : { ...baseSchema, setupHash: this.openIdentity ?? "" };
    const moduleGraphHash = options.moduleGraphHash ?? "direct-runtime";
    validateLoadedSetupIdentity(setup, options.localSetupIdentities, options.moduleGraphHash);
    const store = await options.store;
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
          await candidateRunner.localReady;
        },
        progress: () =>
          this.emitDiagnostic({ at: getTimerTime(), phase: "store-setup", type: "runtime" }),
        remote: options.remote !== undefined,
        runnerSchema: schema,
        setup:
          setup === undefined
            ? undefined
            : {
                run: async (setupRunner) => {
                  await setupRunner.runAction(
                    toReference(setup, setupRunner.localConfigured),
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
      const generation = this.authGeneration;
      await this.readCachedIdentity(runner, generation);
      if (options.remote) {
        const remote = store.remote;
        const startRemote = async () => {
          await remote.start({
            ...toRemoteStartOptions(options.remote!, this.auth, {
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
            this.setReplicationConnection({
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
              this.setReplicationConnection({ status: "starting" });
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
      remoteConfigured: options.remote !== undefined,
      runner,
      store,
    };
  }

  private listen(
    query: FunctionReference<"query"> | LocalQuery<"public", any, any>,
    key: string,
    args: Record<string, unknown>,
    callback: () => void,
  ): () => void {
    this.ensureOpen();
    const state = this.queryState(key, referenceKey(query), args, query);
    state.callbacks.add(callback);
    void this.startQuery(query, args, state);
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      state.callbacks.delete(callback);
      if (this.queries.get(state.key) !== state) return;
      if (!state.callbacks.size) {
        state.stop?.();
        state.stop = undefined;
        this.queries.delete(state.key);
      }
    };
  }

  private async startQuery(
    query: FunctionReference<"query"> | LocalQuery<"public", any, any>,
    args: Record<string, unknown>,
    state: QueryState,
  ): Promise<void> {
    try {
      if (state.stop) return;
      const { runner } = await this.state;
      if (this.closed || state.stop || !state.callbacks.size) return;
      const reference = toReference(query, runner.localConfigured);
      state.name = getFunctionName(reference);
      const cachedPlacement = this.cachedLocalRoute(reference, "query");
      const route = cachedPlacement
        ? ({ execution: "local", placement: cachedPlacement } as const)
        : await this.resolveRoute(runner, reference, args, "query");
      if (
        this.closed ||
        state.stop ||
        !state.callbacks.size ||
        this.queries.get(state.key) !== state
      ) {
        return;
      }
      if (route.execution === "hosted") {
        state.stop = this.requireHostedClient().onUpdate(
          reference,
          route.args as FunctionArgs<FunctionReference<"query">>,
          (value) => {
            if (this.closed || this.queries.get(state.key) !== state) return;
            state.baseError = undefined;
            state.baseValue = value;
            state.logs = undefined;
            this.publish(state);
          },
          (error) => {
            if (this.closed || this.queries.get(state.key) !== state) return;
            state.baseError = error;
            state.logs = undefined;
            this.publish(state);
          },
        );
        return;
      }
      state.stop = runner.onUpdate(
        reference,
        args,
        (value) => {
          state.baseError = undefined;
          state.baseValue = value;
          this.publish(state);
        },
        (error) => {
          state.baseError = error;
          this.publish(state);
        },
        { auth: await this.currentAuth() },
      );
    } catch (error) {
      state.baseError = error;
      this.publish(state);
    }
  }

  private queryState(
    key: string,
    name: string,
    args: Record<string, unknown>,
    ref: FunctionReference<"query"> | LocalQuery<"public", any, any>,
  ): QueryState {
    let state = this.queries.get(key);
    if (!state) {
      state = {
        args,
        baseError: undefined,
        baseValue: undefined,
        callbacks: new Set(),
        error: undefined,
        key,
        journal: undefined,
        logs: undefined,
        name,
        ref,
        stop: undefined,
        value: undefined,
      };
      this.queries.set(key, state);
    }
    return state;
  }

  private emit(state: QueryState): void {
    for (const callback of Array.from(state.callbacks)) {
      try {
        callback();
      } catch (error) {
        reportListenerError(error);
      }
    }
  }

  private publish(state: QueryState): void {
    state.value = state.baseValue;
    state.error = state.baseError;
    this.emit(state);
  }

  private async recordOperation<T>(
    kind: EmbeddedOperationKind,
    name: string,
    args: unknown,
    run: (observed: boolean) => Promise<T>,
    finish?: (operation: DevtoolsOperation) => void,
    observed = this.devtools.hasListeners(),
  ): Promise<T> {
    if (!observed) return run(false);
    const startedAt = getTimerTime();
    const id = this.nextDebugOperationId;
    const spanId = `client:${this.nextSpanId}`;
    this.nextSpanId += 1;
    const operation: DevtoolsOperation = {
      args: toDebugValue(args),
      id,
      kind,
      name,
      startedAt,
      status: "pending",
    };
    this.nextDebugOperationId += 1;
    this.debugOperations.unshift(operation);
    this.trimDebug();
    this.emitDiagnostic(operationEvent(operation, "start", startedAt));
    this.emitDiagnostic(spanEvent(spanId, `client.${kind}`, "start", startedAt));
    const startedTimerAt = getTimerTime();
    try {
      const result = await run(true);
      finish?.(operation);
      const endedAt = getTimerTime();
      operation.durationMs = getElapsedTime(startedTimerAt);
      operation.result = toDebugValue(result);
      operation.resultSize = debugSize(operation.result);
      operation.status = "success";
      this.emitDiagnostic(operationEvent(operation, "finish", endedAt));
      this.emitDiagnostic(
        spanEvent(spanId, `client.${kind}`, "finish", endedAt, operation.durationMs),
      );
      return result;
    } catch (error) {
      const endedAt = getTimerTime();
      operation.durationMs = getElapsedTime(startedTimerAt);
      operation.error = errorMessage(error);
      operation.status = "error";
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
      throw error;
    }
  }

  private trimDebug(): void {
    this.debugOperations.length = Math.min(this.debugOperations.length, 100);
    this.debugUploads.length = Math.min(this.debugUploads.length, 50);
  }

  private setLocalConnection(next: EmbeddedLocalConnectionState): void {
    if (this.closed && next.status !== "closed") return;
    this.localConnection = next;
    this.connection.write(connectionState(this.localConnection, this.replicationConnection));
  }

  private setReplicationConnection(next: EmbeddedReplicationConnectionState): void {
    if (this.closed && next.status !== "closed") return;
    this.replicationConnection = next;
    this.connection.write(connectionState(this.localConnection, this.replicationConnection));
  }

  private observeInitialization(): void {
    void this.state.then(
      () => {
        this.setLocalConnection({ persistence: this.persistence, status: "ready" });
      },
      (error) => {
        this.failLocalStart(error);
      },
    );
    void this.state.catch(() => undefined);
  }

  private failLocalStart(cause: unknown): void {
    const error = toConnectionError(cause, "EMBEDDED_RUNTIME");
    this.setLocalConnection({ error, status: "failed" });
    this.blockReplication(
      toConnectionError(cause, "EMBEDDED_RUNTIME", "Embedded runtime failed to start"),
    );
  }

  private blockReplication(error: EmbeddedConnectionError): void {
    if (this.replicationConnection.status !== "starting") return;
    this.setReplicationConnection({ error, status: "blocked" });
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

  private publishBrowserMutationSettlements(
    event: EmbeddedRemoteEvent,
    settlements: readonly RemoteMutationSettlement[],
  ): void {
    if (!this.acceptedRemoteSettlementEvents.delete(event)) return;
    this.publishMutationSettlements(settlements);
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
      if (event.status === "error") {
        this.setReplicationConnection({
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
        this.setReplicationConnection({ error: this.replicationPullError, status: "error" });
      } else if (event.status === "offline") {
        this.setReplicationConnection({ status: "offline" });
      } else if (event.status === "closed") {
        this.setReplicationConnection({ status: "closed" });
      } else if (event.status === "starting") {
        this.setReplicationConnection({ status: "starting" });
      } else if (event.status === "started") {
        if (
          this.replicationConnection.status !== "offline" &&
          this.replicationConnection.status !== "online"
        ) {
          this.setReplicationConnection({ status: "starting" });
        }
      } else if (event.status === "connected") {
        this.setReplicationConnection(this.onlineConnection(event.tick));
      } else if (event.status === "tick") {
        if (this.replicationConnection.status !== "offline") {
          this.setReplicationConnection(this.onlineConnection(event.tick));
        }
      } else if (event.status === "idle") {
        this.setReplicationConnection(this.onlineConnection(event.tick));
      }
      this.acceptedRemoteSettlementEvents.add(event);
    }
    this.devtools.emit(event);
    return true;
  }

  private admitRemoteLeader(event: EmbeddedRemoteEvent): boolean {
    if (event.leaderFence === undefined) return !this.remoteLeaderFramed;
    if (!isCanonicalLeaderFence(event.leaderFence) || !isCanonicalLeaderEpoch(event.incarnation)) {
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
      if (this.localConnection.status === "ready") {
        this.setLocalConnection({ persistence: "temporary", status: "ready" });
      }
      return;
    }
    if (event.degradation === "failed") {
      const error = toConnectionError(
        event.error ?? "The embedded runtime failed.",
        "EMBEDDED_RUNTIME",
      );
      this.setLocalConnection({ error, status: "failed" });
      this.blockReplication(error);
      return;
    }
    if (event.phase === "ready") {
      this.setLocalConnection({ persistence: this.persistence, status: "ready" });
    }
  }

  private onlineConnection(
    tick: EmbeddedRemoteEvent["tick"],
  ): Extract<EmbeddedReplicationConnectionState, { status: "online" }> {
    if (remotePendingIsEmpty(tick?.pending)) return { status: "online", sync: "idle" };
    if (tick?.pending !== undefined) return { status: "online", sync: "pending" };
    return this.replicationConnection.status === "online"
      ? this.replicationConnection
      : { status: "online", sync: "pending" };
  }

  private async openRunner(): Promise<Runner> {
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

  private async resolveRoute(
    runner: Runner,
    ref: FunctionReference<"query" | "mutation" | "action">,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ): Promise<Exclude<RunnerRoute, { execution: "blocked" }>> {
    const deadline = getTimerTime() + (this.hosted?.operationTimeoutMs ?? 30_000);
    while (true) {
      let wake: (() => void) | undefined;
      const changed = new Promise<void>((resolve) => {
        wake = resolve;
      });
      const unsubscribe = runner.subscribeEvents?.((event) => {
        if (event.type === "data" && event.source === "remote") wake?.();
      });
      const route = await runner.route(ref, args, kind).catch((error) => {
        unsubscribe?.();
        throw error;
      });
      if (route.execution !== "blocked") {
        unsubscribe?.();
        if (route.execution === "local") {
          this.localRoutes.set(this.routeKey(ref, kind), route.placement);
        }
        return route;
      }
      if (!this.hosted) {
        unsubscribe?.();
        throw new EmbeddedOfflineError();
      }
      const remaining = deadline - getTimerTime();
      if (remaining <= 0) {
        unsubscribe?.();
        throw new EmbeddedHostedDependencyError();
      }
      let timer: ReturnType<typeof setTimeout> | undefined;
      await Promise.race([
        changed,
        new Promise<void>((_, reject) => {
          timer = setTimeout(() => reject(new EmbeddedHostedDependencyError()), remaining);
        }),
      ]).finally(() => {
        if (timer !== undefined) clearTimeout(timer);
        unsubscribe?.();
      });
    }
  }

  private cachedLocalRoute(
    ref: FunctionReference<"query" | "mutation" | "action">,
    kind: "query" | "mutation" | "action",
  ): "replicated" | "local" | undefined {
    return this.localRoutes.get(this.routeKey(ref, kind));
  }

  private routeKey(
    ref: FunctionReference<"query" | "mutation" | "action">,
    kind: "query" | "mutation" | "action",
  ): string {
    return `${kind}:${getFunctionName(ref)}`;
  }

  private async runHosted(
    kind: "query" | "mutation" | "action",
    ref: FunctionReference<"query" | "mutation" | "action">,
    args: Record<string, unknown>,
  ): Promise<unknown> {
    const client = this.requireHostedClient();
    try {
      const operation =
        kind === "query"
          ? client.query(ref as never, args as never)
          : kind === "mutation"
            ? client.mutation(ref as never, args as never)
            : client.action(ref as never, args as never);
      return await hostedOperation(operation, this.hosted?.operationTimeoutMs);
    } catch (error) {
      if (kind === "query" || !(error instanceof HostedTransportError)) throw error;
      throw new EmbeddedHostedWriteIndeterminateError(
        `Hosted ${kind} did not return a definitive result: ${errorMessage(error)}`,
        { cause: error },
      );
    }
  }

  private requireHostedClient(): ConvexClient {
    if (this.hostedClient) return this.hostedClient;
    const hosted = this.hosted;
    if (!hosted) throw new EmbeddedOfflineError();
    const client = new ConvexClient(hosted.url, { logger: false, unsavedChangesWarning: false });
    if (this.auth.fetchToken) client.setAuth(this.auth.fetchToken);
    this.hostedClient = client;
    return client;
  }

  private allocateMutationId(): string {
    const id = `${this.runnerId}:${this.nextMutationId}`;
    this.nextMutationId += 1;
    return id;
  }

  private refreshIdentity(generation: number): Promise<boolean> {
    if (this.acceptedAuthGeneration === generation) return Promise.resolve(true);
    if (this.identityRefresh?.generation === generation) return this.identityRefresh.promise;
    const promise = this.refreshIdentityOnce(generation).finally(() => {
      if (this.identityRefresh?.promise === promise) this.identityRefresh = undefined;
    });
    this.identityRefresh = { generation, promise };
    return promise;
  }

  private async refreshIdentityOnce(generation: number): Promise<boolean> {
    const { runner } = await this.state;
    return await this.refreshRunnerIdentity(runner, generation);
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

function compareLeaderFence(left: string, right: string): -1 | 0 | 1 {
  if (left.length !== right.length) return left.length < right.length ? -1 : 1;
  if (left === right) return 0;
  return left < right ? -1 : 1;
}

function isCanonicalLeaderFence(value: string): boolean {
  return /^(0|[1-9][0-9]*)$/.test(value);
}

function isCanonicalLeaderEpoch(value: unknown): value is string {
  return (
    typeof value === "string" && value.length > 0 && value.trim() === value && !/\s/.test(value)
  );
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
  if (tick.pullDiagnostics > 0) {
    return {
      at: getTimerTime(),
      attempt: 0,
      error: tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR,
      status: "error",
      tick: toRemoteEventTick(tick),
      type: "remote",
    };
  }
  if (tick.connected === false) {
    return {
      at: getTimerTime(),
      attempt: 0,
      status: "offline",
      tick: toRemoteEventTick(tick),
      type: "remote",
    };
  }
  if (tick.connected === true) {
    return {
      at: getTimerTime(),
      attempt: 0,
      status: remotePendingIsEmpty(tick.pending) ? "idle" : "connected",
      tick: toRemoteEventTick(tick),
      type: "remote",
    };
  }
  return {
    at: getTimerTime(),
    attempt: 0,
    status: remotePendingIsEmpty(tick.pending) ? "idle" : "tick",
    tick: toRemoteEventTick(tick),
    type: "remote",
  };
}

function queryKey(name: string, args: Record<string, unknown>): string {
  return JSON.stringify({ name, args: convexToJson(args as Value) });
}

function toArgs(args: unknown): Record<string, unknown> {
  const normalized = normalizeObject((args ?? {}) as Record<string, unknown>);
  freezeNormalizedTree(normalized);
  return normalized;
}

function referenceKey(ref: unknown): string {
  if (!isLocalFunction(ref)) return getFunctionName(ref as FunctionReference<any>);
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

function toReference(ref: unknown, localConfigured: boolean): FunctionReference<any> {
  if (!isLocalFunction(ref)) return ref as FunctionReference<any>;
  const name = localReferenceName(ref);
  if (name === undefined) {
    throw new Error(
      localConfigured
        ? "This device-only function is not registered under the configured local directories, or the embedded client has not finished starting."
        : LOCAL_UNCONFIGURED_ERROR,
    );
  }
  return name as unknown as FunctionReference<any>;
}

function setupIdentity(setup: LocalSetupAction | undefined): string {
  if (setup === undefined) return "none";
  if (!isLocalFunction(setup) || setup.kind !== "action" || setup.visibility !== "internal") {
    throw new TypeError("client.open() accepts only a stamped internal local action.");
  }
  const definition = setup as unknown as { args?: unknown; returns?: { kind?: unknown } };
  if (!isEmptySetupArgs(definition.args) || definition.returns?.kind !== "null") {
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
  return `${reference}\u0000${graphHash}`;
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

function isEmptySetupArgs(args: unknown): boolean {
  return (
    typeof args === "object" &&
    args !== null &&
    !Array.isArray(args) &&
    Object.keys(args).length === 0
  );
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
  const code = connectionErrorCode(error) ?? fallback;
  return Object.freeze({ code, message });
}

function connectionErrorCode(error: unknown): EmbeddedConnectionErrorCode | undefined {
  if (error instanceof EmbeddedError && isNarrowerConnectionErrorCode(error.code))
    return error.code;
  const message = errorMessage(error);
  const code =
    /\[convex-embedded:(EMBEDDED_[A-Z_]+)\]/.exec(message)?.[1] ??
    /^(EMBEDDED_[A-Z_]+): /.exec(message)?.[1];
  return code !== undefined && isNarrowerConnectionErrorCode(code) ? code : undefined;
}

const narrowerConnectionErrorCodes: ReadonlySet<string> = new Set(
  EMBEDDED_NARROWER_CONNECTION_ERROR_CODES,
);

function isNarrowerConnectionErrorCode(value: string): value is EmbeddedConnectionErrorCode {
  return narrowerConnectionErrorCodes.has(value);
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
  return {
    at,
    durationMs,
    error,
    id,
    name,
    phase,
    type: "span",
  };
}
