/**
 * Shared types and the platform-neutral embedded Convex client base.
 *
 * @remarks
 * Most applications import {@link ConvexEmbeddedClient} from
 * `@estifanos-sh/convex-embedded/browser` or from the separate
 * `@estifanos-sh/convex-embedded/node` entrypoint. This module holds the shared types and
 * base client implementation used by those public entrypoints and by internal
 * test runtimes.
 *
 * @packageDocumentation
 */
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
import type { LoroDoc } from "loro-crdt";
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
import { consumeRemoteTick, remotePendingIsEmpty, REMOTE_PULL_DIAGNOSTIC_ERROR } from "./rev";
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
  EmbeddedClientRetiredError,
  EmbeddedClosedError,
  EmbeddedError,
  EmbeddedNotOpenError,
  EmbeddedOpenMismatchError,
  EmbeddedHostedDependencyError,
  EmbeddedHostedWriteIndeterminateError,
  EmbeddedOfflineError,
  errorMessage,
} from "../lib/error";
import { randomId } from "../lib/random";
import { REMOTE_CLIENT_RETIRED_PREFIX, RotationBreaker } from "./retirement";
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
} from "../devtools/bridge";
import { openLoroDocument, type LoroDocumentHandle, type LoroDocumentOptions } from "../crdt/loro";

export type { ConvexEmbeddedSchema } from "../schema/define";
export type {
  LoroDocumentHandle,
  LoroDocumentOptions,
  LoroDocumentStatus,
  LoroFieldCapability,
} from "../crdt/loro";
export type { AuthTokenFetcher } from "convex/browser";

/**
 * A watched query handle.
 *
 * @remarks
 * Watches are lazy. Calling {@link Watch.onUpdate} starts the underlying local
 * or hosted subscription, and the returned cleanup function stops that
 * subscription when the last listener is removed.
 *
 * @typeParam T - Return type of the watched Convex query.
 *
 * @example
 * ```ts
 * const watch = client.watchQuery(api.todos.list);
 * const unsubscribe = watch.onUpdate(() => {
 *   console.log(watch.localQueryResult());
 * });
 * ```
 *
 * @public
 */
export interface Watch<T> {
  /**
   * Registers a callback that runs after the local query result changes.
   *
   * @param callback - Function invoked after the local query result changes.
   * @returns A function that unsubscribes this callback.
   */
  onUpdate(callback: () => void): () => void;

  /**
   * Returns the latest query result, or `undefined` while no result has been produced.
   *
   * @returns The most recent query result, or `undefined` before the first result.
   * @throws The latest query error when the watched query is currently in an error state.
   */
  localQueryResult(): T | undefined;

  /**
   * Returns the latest local query log lines when available.
   *
   * @returns Query log lines captured during the latest local execution.
   */
  localQueryLogs(): string[] | undefined;
}

/**
 * Convex function modules keyed by module path.
 *
 * @remarks
 * Internal non-browser runtimes receive this map directly. The browser client
 * usually gets it from the Vite/unplugin adapter through the generated virtual
 * module.
 *
 * @public
 */
export type ConvexModules = ModuleMap;

/**
 * Device-only function modules keyed by namespaced local module id.
 *
 * @remarks
 * Bundler-driven runtimes receive this map from the generated virtual module. Node passes it
 * directly.
 *
 * @public
 */
export type ConvexLocalModules = LocalModuleMap;

/**
 * The only application code accepted by {@link EmbeddedClient.open}. It is an imported, stamped,
 * private local action with no arguments and a `null` result; arbitrary callbacks and hosted
 * function references are intentionally not representable here.
 *
 * @public
 */
export type LocalSetupAction = LocalAction<"internal", any, any>;

type ValidLocalSetup<Setup extends LocalSetupAction> = keyof LocalFunctionArgs<Setup> extends never
  ? Awaited<LocalFunctionReturns<Setup>> extends null
    ? Setup
    : never
  : never;

/** Arguments accepted by a device-only function at the app surface. @public */
export type LocalArgs<Fn> =
  LocalFunctionArgs<Fn> extends Record<string, never>
    ? [args?: Record<string, never>]
    : [args: LocalFunctionArgs<Fn>];

/**
 * Mutable authentication state shared by the app client and its remote driver.
 *
 * @internal
 */
export interface EmbeddedAuthState {
  fetchToken?: AuthTokenFetcher;
  onChange?: (isAuthenticated: boolean) => void;
  identity: UserIdentity | null;
}

/**
 * Native Convex remote replication options.
 *
 * @remarks
 * Function paths are intentionally not configurable. Native remote replication
 * always uses the canonical `convex/embedded.ts` exports `pull` and `push`.
 *
 * @public
 */
export interface ConvexEmbeddedRemoteOptions {
  /** Convex deployment URL, such as `https://example.convex.cloud`. */
  url: string;
  /** Receive timeout for one remote protocol tick. */
  receiveTimeoutMs?: number;
  /** Operation timeout for remote query/mutation/action protocol work. */
  operationTimeoutMs?: number;
}

/**
 * Platform-neutral embedded client configuration.
 *
 * @remarks
 * Platform clients adapt this shape to browser WASM/OPFS storage or Node
 * native storage before constructing the shared client.
 *
 * @internal
 */
interface EmbeddedClientBaseOptions {
  /** Convex function modules executed by the local runtime. */
  modules: ConvexModules;
  /** Device-only function modules imported when the runtime starts. */
  localModules?: ConvexLocalModules;
  /** Build-stamped setup identities actually present in the loaded local registry. @internal */
  localSetupIdentities?: Readonly<Record<string, string>>;
  /** Storage backend, or a promise for one, owned by the client. */
  store: StorageBackend | Promise<StorageBackend>;
  /** Mutable auth state shared with the remote driver. */
  authState?: EmbeddedAuthState;
  /** Optional native remote replication configuration. */
  remote?: ConvexEmbeddedRemoteOptions;
}

/** Platform-neutral embedded client configuration. @internal */
export type EmbeddedClientOptions = EmbeddedClientBaseOptions &
  (
    | {
        /** Live Convex schema analyzed while constructing the client. */
        schema: ConvexEmbeddedSchema;
        manifest?: never;
        moduleGraphHash?: never;
        storeSchema?: never;
      }
    | {
        /** Trusted build-time function placement metadata. */
        manifest: RuntimeFunctionManifest;
        /** Build-time hash of the complete device module graph. */
        moduleGraphHash: string;
        schema?: never;
        /** Generated literal storage schema for native clients without a TS evaluator. */
        storeSchema: StoreSchema;
      }
  );

/**
 * Platform-neutral embedded client configuration for a prebuilt runtime.
 *
 * @remarks
 * Browser clients use this form when a worker-backed runner owns the runtime
 * and storage lifecycle.
 *
 * @internal
 */
export interface EmbeddedRuntimeClientOptions {
  /** Optional cleanup hook invoked by {@link EmbeddedClient.close}. */
  close?: () => Promise<void> | void;
  /**
   * Synchronously available runner whose events are observed before {@link runner} resolves, so
   * boot-lifecycle runtime events are observed before the client reports readiness.
   */
  eagerRunner?: Runner;
  /** Prebuilt runner used to execute Convex functions. */
  runner: Runner | Promise<Runner>;
  /** Mutable auth state shared with the remote driver. */
  authState?: EmbeddedAuthState;
  /** Hosted function transport owned by the shared client; replication remains worker-owned. */
  hosted?: ConvexEmbeddedRemoteOptions;
  /** Whether the prebuilt runtime owns a configured remote replication lifecycle. */
  remoteConfigured?: boolean;
}

/** A platform adapter whose expensive runtime acquisition is deferred to `client.open()`. @internal */
export interface DeferredEmbeddedClientOptions {
  authState?: EmbeddedAuthState;
  /** Hosted configuration recorded before opening; no network work starts until `open()`. */
  hosted?: ConvexEmbeddedRemoteOptions;
  start(setup?: LocalSetupAction): Promise<EmbeddedClientOptions | EmbeddedRuntimeClientOptions>;
}

interface ClientState {
  close: () => Promise<void> | void;
  remote?: RemoteSurface;
  /**
   * Whether a remote was configured and started for this client. The storage backend always
   * exposes a {@link RemoteSurface}, so presence of `remote` alone does not mean the client is
   * replicating. Only configured remote options start the push/pull loop.
   */
  remoteConfigured: boolean;
  runner: Runner;
  store?: StorageBackend;
}

/** The lifecycle of the device-local runtime. @public */
export type EmbeddedLocalConnectionState =
  | { readonly status: "idle" }
  | { readonly status: "starting" }
  | { readonly status: "ready"; readonly persistence: "durable" | "temporary" }
  | { readonly status: "failed"; readonly error: EmbeddedConnectionError }
  | { readonly status: "closed" };

/**
 * The lifecycle of durable replication, distinct from hosted Convex requests.
 *
 * @remarks
 * `blocked` and `error` are deliberately separate causes. `blocked` means replication never ran
 * because the device-local runtime failed to open — the fault is local (storage, migration, wasm),
 * and `local.status` is `failed` with the same cause. `error` means replication itself failed while
 * the local runtime is usable. Rendering both as one "sync error" hides a local fault behind a
 * network-shaped label.
 *
 * @public
 */
export type EmbeddedReplicationConnectionState =
  | { readonly status: "disabled" }
  | { readonly status: "starting" }
  | { readonly status: "offline" }
  | { readonly status: "online"; readonly sync: "pending" | "idle" }
  | { readonly status: "blocked"; readonly error: EmbeddedConnectionError }
  | { readonly status: "error"; readonly error: EmbeddedConnectionError }
  | { readonly status: "closed" };

/** Local and replication readiness reported by {@link EmbeddedClient.connectionState}. @public */
export interface EmbeddedConnectionState {
  readonly local: EmbeddedLocalConnectionState;
  readonly replication: EmbeddedReplicationConnectionState;
}

/** Stable categories produced while the local runtime or replication driver changes state. @public */
export type EmbeddedConnectionErrorCode =
  | "EMBEDDED_CLIENT_RETIRED"
  | "EMBEDDED_DESYNC"
  | "EMBEDDED_PRE_BASELINE_STORE"
  | "EMBEDDED_PROTOCOL_MISMATCH"
  | "EMBEDDED_REPLICATION"
  | "EMBEDDED_RUNTIME"
  | "EMBEDDED_STORAGE";

/** A serializable connection failure, present only in a failed/error state branch. @public */
export interface EmbeddedConnectionError {
  readonly code: EmbeddedConnectionErrorCode;
  readonly message: string;
}

/** A revision retained while applying an authoritative mutation settlement. @public */
export interface EmbeddedRetainedRevision {
  readonly id: string;
  readonly revId: string;
  readonly table: string;
}

/**
 * A terminal durable settlement for one replicated mutation.
 *
 * @remarks
 * This is a live-only channel: subscribing never replays prior settlements.
 * A rebase is an internal retry step and is intentionally absent from this union.
 *
 * @public
 */
export type EmbeddedMutationSettlement =
  | {
      readonly outcome: "applied";
      readonly mutationId: string;
      readonly functionName: string;
    }
  | {
      readonly outcome: "conflict";
      readonly code: "EMBEDDED_CONFLICT";
      readonly mutationId: string;
      readonly functionName: string;
      readonly retainedRevisions: readonly EmbeddedRetainedRevision[];
    }
  | {
      readonly outcome: "rejected";
      readonly code: "EMBEDDED_REJECTED" | "EMBEDDED_DIVERGENCE";
      readonly mutationId: string;
      readonly functionName: string;
      readonly retainedRevisions: readonly EmbeddedRetainedRevision[];
    };

interface StateCell<T> {
  read(): T;
  subscribe(callback: (value: T) => void): () => void;
  write(value: T): void;
}

/**
 * A state snapshot and subscription cell with Convex-style change notifications.
 *
 * Writes synchronously replace the current snapshot, structural duplicates are ignored, and a
 * microtask coalesces an arbitrary burst into one notification carrying the latest value.
 */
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

/**
 * State per watched query. `baseValue`/`baseError` come from the runtime and are published as the
 * current watched value/error.
 */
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

const REMOTE_REPLICATE_ERROR_DELAY_MS = 5_000;
const REMOTE_REPLICATE_ERROR_MAX_DELAY_MS = 60_000;

/**
 * Platform-neutral embedded Convex client.
 *
 * @remarks
 * Convex functions execute in JavaScript; storage is supplied by a platform
 * backend. Applications should use the platform-specific
 * `ConvexEmbeddedClient` exports instead of constructing this base class.
 *
 * @internal
 */
export class EmbeddedClient {
  private closed = false;
  private opened = false;
  private clientId = randomId("client");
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
  constructor(
    options: EmbeddedClientOptions | EmbeddedRuntimeClientOptions | DeferredEmbeddedClientOptions,
  ) {
    this.auth = options.authState ?? createEmbeddedAuthState();
    const hostedOptions =
      "start" in options ? options.hosted : "runner" in options ? options.hosted : options.remote;
    this.hosted = hostedOptions;
    this.start = "start" in options ? (setup) => options.start(setup) : async () => options;
    this.devtools = createDevtoolsBridge(this, {
      clearActivity: () => {
        this.debugOperations.length = 0;
      },
      runFunction: (input) => this.runDevtoolsFunction(input),
      runtime: (request) => this.runDevtoolsRequest(request),
      snapshot: () => this.devtoolsSnapshot(),
    });
    // A prebuilt runner is an internal handoff from a worker/lifecycle owner that has already
    // acquired its resources. Keep that test/adapter seam eager; all public platform clients use
    // the deferred `start` form and remain inert until `open()`.
    if ("runner" in options) {
      this.opened = true;
      this.setLocalConnection({ status: "starting" });
      this.openSetup = undefined;
      this.openIdentity = "none";
      this.setReplicationConnection(
        options.remoteConfigured === true ? { status: "starting" } : { status: "disabled" },
      );
      this.state = this.init(options);
      void this.state.then(
        () => {
          this.setLocalConnection({ persistence: this.persistence, status: "ready" });
        },
        (error) => {
          this.setLocalConnection({
            error: toConnectionError(error, "EMBEDDED_RUNTIME"),
            status: "failed",
          });
        },
      );
      void this.state.catch(() => undefined);
    }
  }

  /** Open an application-authorized structural Loro field as a durable real LoroDoc. */
  loro<
    Args extends Record<string, Value>,
    Projection extends Value,
    MutationResult,
    Doc extends LoroDoc = LoroDoc,
  >(
    options: LoroDocumentOptions<Args, Projection, MutationResult, Doc>,
  ): Promise<LoroDocumentHandle<Projection, Doc>> {
    this.ensureOpen();
    return openLoroDocument(this, options, async (table, rowId, field) => {
      this.ensureOpen();
      const { runner } = await this.state;
      this.ensureOpen();
      if (runner.loro === undefined) {
        throw new Error("This embedded runtime does not expose structural Loro snapshots.");
      }
      return await runner.loro.read(table, rowId, field);
    });
  }

  /**
   * Opens storage and starts the local runtime. Construction is inert: no worker, native store,
   * scheduler, or remote connection is created before this call.
   *
   * @remarks
   * An open failure is terminal for this client instance. Call {@link close}, construct a new
   * client, and call `open()` with the same setup identity to resume a durable candidate. This
   * avoids reusing a partially acquired platform runner after a failed initialization.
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
      // Validate the semantic setup identity before a platform adapter can acquire a worker,
      // storage lease, or native handle. A rejected setup must leave this client unopened.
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
    void this.state.then(
      () => {
        this.setLocalConnection({ persistence: this.persistence, status: "ready" });
      },
      (error) => {
        this.setLocalConnection({
          error: toConnectionError(error, "EMBEDDED_RUNTIME"),
          status: "failed",
        });
        this.blockReplication(
          toConnectionError(error, "EMBEDDED_RUNTIME", "Embedded runtime failed to start"),
        );
      },
    );
    void this.state.catch(() => undefined);
    return this.state.then(() => undefined);
  }

  /** Platform adapters may snapshot a validated setup before deferred resources are acquired. */
  protected configureOpen(_setup: LocalSetupAction | undefined, _identity: string): void {}

  /** Uses the normal Convex token fetcher for future hosted exchanges. */
  setAuth(fetchToken: AuthTokenFetcher, onChange?: (isAuthenticated: boolean) => void): void {
    this.ensureNotClosed();
    this.auth.fetchToken = fetchToken;
    this.auth.onChange = onChange;
    this.hostedClient?.setAuth(fetchToken);
    const generation = ++this.authGeneration;
    if (this.opened) void this.refreshIdentity(generation);
  }

  /** Immediately switches local execution to the unauthenticated partition. */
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

  /** Returns the current local and replication readiness snapshot. */
  connectionState(): EmbeddedConnectionState {
    return this.connection.read();
  }

  /**
   * Calls `callback` after a structural local or replication state change.
   *
   * @remarks
   * This is live-only, follows Convex's connection-state callback shape, and batches changes that
   * occur in one microtask into a single callback with the latest snapshot.
   */
  subscribeToConnectionState(
    callback: (connectionState: EmbeddedConnectionState) => void,
  ): () => void {
    if (this.closed) return () => undefined;
    return this.connection.subscribe(callback);
  }

  /**
   * Observes future terminal settlements after the native store durably writes them.
   *
   * @remarks
   * This channel is live and non-replayable. It never reports internal rebase attempts or raw
   * server rejection reasons.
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
   * Executes a Convex query against the embedded runtime.
   *
   * @typeParam Query - Convex query function reference type.
   * @param query - Convex query function reference.
   * @param args - Query arguments.
   * @returns The query return value.
   * @throws An error thrown by the query handler, argument validation, return
   * validation, storage setup, or a closed client.
   *
   * @example
   * ```ts
   * const todos = await client.query(api.todos.list, {});
   * ```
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
    this.ensureOpen();
    const { runner } = await this.state;
    this.ensureOpen();
    const reference = toReference(query, runner.localConfigured);
    const normalized = toArgs(args[0]);
    // A one-shot `query()` returns to its caller only — it never feeds the reactive cache. The
    // watcher loop is the sole producer of `baseValue`/`baseError`, so a concurrent watched read
    // cannot tear against this result. Mirrors Convex's `client.query()`.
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
   * Executes a Convex mutation against the embedded runtime.
   *
   * @typeParam Mutation - Convex mutation function reference type.
   * @param mutation - Convex mutation function reference.
   * @param args - Mutation arguments.
   * @returns The mutation return value.
   * @throws An error thrown by the mutation handler, validation, storage commit, or a closed client.
   *
   * @example
   * ```ts
   * await client.mutation(api.todos.create, { text: "Write docs" });
   * ```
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

  /**
   * Executes a mutation and reports the replication mutation id it was allocated.
   *
   * @remarks
   * {@link subscribeToMutationSettlements} is client-wide, so a caller that acts on a refusal —
   * a structural Loro handle, which rewinds its document and discards what it held — has to be able
   * to tell a settlement for a write it authored from one for a write another caller made through
   * the same function. The mutation id is the only thing a settlement carries that can answer that.
   * `onAuthored` runs before the mutation resolves and therefore before any settlement for it, and
   * it does not run for a mutation that resolves locally, because such a mutation never replicates
   * and never settles.
   *
   * @internal
   */
  async mutationAuthored(
    mutation: FunctionReference<"mutation">,
    args: Record<string, Value>,
    onAuthored: (this: void, mutationId: string) => void,
  ): Promise<unknown> {
    return await this.runMutation(mutation, args, onAuthored);
  }

  private async runMutation(
    mutation: FunctionReference<"mutation"> | LocalMutation<"public", any, any>,
    args: Record<string, Value> | undefined,
    onAuthored?: (this: void, mutationId: string) => void,
  ): Promise<unknown> {
    this.ensureOpen();
    const { runner } = await this.state;
    this.ensureOpen();
    const reference = toReference(mutation, runner.localConfigured);
    const normalized = toArgs(args);
    let runnerTiming: RunMutationTiming | undefined;
    const result = await this.recordOperation(
      "mutation",
      getFunctionName(reference),
      normalized,
      async (observed) => {
        // `recordOperation` took this one observation snapshot. Keep the runner hook tied to the
        // same decision so an observer cannot see a record without timings (or vice versa).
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
        onAuthored?.(mutationId);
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
   * Executes a Convex action against the embedded runtime.
   *
   * @typeParam Action - Convex action function reference type.
   * @param action - Convex action function reference.
   * @param args - Action arguments.
   * @returns The action return value.
   * @throws An error thrown by the action handler, argument validation, return validation, or a
   * closed client.
   */
  async action<Action extends FunctionReference<"action">>(
    action: Action,
    ...args: OptionalRestArgs<Action>
  ): Promise<FunctionReturnType<Action>> {
    this.ensureOpen();
    const { runner } = await this.state;
    this.ensureOpen();
    const normalized = toArgs(args[0]);
    return (await this.recordOperation("action", getFunctionName(action), normalized, async () => {
      const route = await this.resolveRoute(runner, action, normalized, "action");
      if (route.execution !== "hosted") {
        throw new Error("Actions must resolve to hosted execution.");
      }
      return this.runHosted("action", action, route.args);
    })) as FunctionReturnType<Action>;
  }

  /**
   * Handles a local embedded upload URL returned by `ctx.storage.generateUploadUrl()`.
   *
   * @param url - Local upload URL.
   * @param blob - Blob body to store locally.
   * @returns The local `_storage` id.
   * @internal
   */
  protected async handleUploadUrl(url: string, blob: Blob): Promise<{ storageId: string }> {
    this.ensureOpen();
    const { runner } = await this.state;
    this.ensureOpen();
    const observed = this.devtools.hasListeners();
    // Upload diagnostics are optional. In the normal application path, do not allocate an upload
    // history row or take timing samples merely to discard them.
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
   * Creates a watched query handle.
   *
   * @remarks
   * The watch starts when a callback is registered with {@link Watch.onUpdate}.
   * Call {@link Watch.localQueryResult} from the callback to read the latest
   * result. Locally executable functions are watched against the embedded store;
   * server-only functions are watched against the configured Convex deployment.
   *
   * @typeParam Query - Convex query function reference type.
   * @param query - Convex query function reference.
   * @param argsAndOptions - Query arguments followed by optional watch options.
   * @returns A watch handle for reading local query state and registering update callbacks.
   * @throws A synchronous error if the client has already been closed.
   *
   * @example
   * ```ts
   * const watch = client.watchQuery(api.todos.list);
   * const stop = watch.onUpdate(() => {
   *   render(watch.localQueryResult() ?? []);
   * });
   * ```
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
   * Closes the embedded store and stops active watched queries.
   *
   * @remarks
   * Closing is idempotent. After close begins, query and mutation calls reject
   * or throw because the client no longer accepts work.
   *
   * @returns A promise that settles after storage/runtime cleanup has run.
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

  private devtoolsSnapshot(): DevtoolsClientSnapshot {
    return {
      clientId: this.clientId,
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
    this.ensureOpen();
    const { runner } = await this.state;
    this.ensureOpen();
    return runner.devtools(request);
  }

  private async runDevtoolsFunction(input: DevtoolsRunFunctionInput): Promise<unknown> {
    if (input.kind === "query") return this.query(input.path as never, input.args as never);
    if (input.kind === "mutation") return this.mutation(input.path as never, input.args as never);
    return this.action(input.path as never, input.args as never);
  }

  /** @internal */
  protected async __pullRemoteOnce(): Promise<RemoteTick | undefined> {
    this.ensureOpen();
    const { remote, runner } = await this.state;
    this.ensureOpen();
    if (!remote?.pull) return undefined;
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
        // Worker-backed runtimes execute candidate setup as part of their Init protocol before this
        // runner resolves. Never execute it again against the now-published generation.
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
        } catch {
          // Preserve the initialization error while still making the best effort to release the
          // runner owner that may have been acquired before it rejected.
        }
        throw error;
      }
    }

    const baseSchema = options.storeSchema ?? toRuntimeStoreSchema(options.schema);
    // This is persisted as a store-contract setup identity, not derived from executable source.
    // It makes a changed imported setup graph create a new candidate without changing hosted schema
    // identity or hashing `Function#toString()`.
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
    let remoteRetryTimer: ReturnType<typeof setTimeout> | undefined;
    let remoteStartAttempt = 0;
    try {
      const generation = this.authGeneration;
      await this.readCachedIdentity(runner, generation);
      if (options.remote) {
        if (!store.remote) {
          throw new Error(
            "Native remote replication requires a storage backend with remote support.",
          );
        }
        const remote = store.remote;
        const startRemote = async () => {
          await remote.start({
            ...toRemoteStartOptions(options.remote!, this.auth, this.clientId, {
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
            async () => {
              await remote.close().catch(() => undefined);
              this.clientId = randomId("client");
              await startRemote();
            },
            (settlements) => this.publishMutationSettlements(settlements),
          );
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
            remoteStartAttempt += 1;
            const delay = Math.min(
              REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
              REMOTE_REPLICATE_ERROR_DELAY_MS * 2 ** (remoteStartAttempt - 1),
            );
            remoteRetryTimer = setTimeout(() => {
              remoteRetryTimer = undefined;
              if (this.closed) return;
              this.setReplicationConnection({ status: "starting" });
              this.remoteStart = attemptRemoteStart();
              void this.remoteStart.catch(() => undefined);
            }, delay);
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
      await store.remote?.close().catch(() => undefined);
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
        await store.remote?.close().catch(() => undefined);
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
      // Only tear down if this exact state still occupies the key. If it was already evicted and a
      // fresh state took its place (same key, new subscription), deleting here would orphan the
      // newcomer.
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
      // A device-only function only carries its name once the runtime has imported the module it
      // came from, so the watch resolves it here rather than in the synchronous `watchQuery` call.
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
        const hosted = this.hosted;
        if (!hosted) throw new EmbeddedOfflineError();
        const client = this.hostedClient ?? this.createHostedClient(hosted);
        state.stop = client.onUpdate(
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

  /**
   * Report that replication never ran because the local runtime failed. A configured remote that
   * already reached the network owns its own `error`; overwriting it would relabel a real
   * replication failure as a local one.
   */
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

  /** Delivers a browser-worker settlement only when its paired remote event passed the fence. */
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
    const hosted = this.hosted;
    if (!hosted) throw new EmbeddedOfflineError();
    const client = this.hostedClient ?? this.createHostedClient(hosted);
    try {
      const operation =
        kind === "query"
          ? client.query(ref as never, args as never)
          : kind === "mutation"
            ? client.mutation(ref as never, args as never)
            : client.action(ref as never, args as never);
      return await hostedOperation(operation, hosted.operationTimeoutMs);
    } catch (error) {
      if (kind === "query" || !(error instanceof HostedTransportError)) throw error;
      throw new EmbeddedHostedWriteIndeterminateError(
        `Hosted ${kind} did not return a definitive result: ${errorMessage(error)}`,
        { cause: error },
      );
    }
  }

  private createHostedClient(options: ConvexEmbeddedRemoteOptions): ConvexClient {
    const client = new ConvexClient(options.url, { logger: false });
    if (this.auth.fetchToken) client.setAuth(this.auth.fetchToken);
    this.hostedClient = client;
    return client;
  }

  private allocateMutationId(): string {
    const id = `${this.clientId}:${this.nextMutationId}`;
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
  clientId: string,
  runtime: { schemaHash: string; moduleGraphHash: string; contractId: string },
): RemoteStartOptions {
  return {
    auth: async (request) =>
      (await auth.fetchToken?.({ forceRefreshToken: request?.forceRefreshToken ?? false })) ?? null,
    clientId,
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

export function startRemoteLoop(
  remote: RemoteSurface,
  runner: Runner,
  ensureIdentity: () => Promise<void>,
  emit: (event: DiagnosticEvent) => void,
  rotateRetiredClient?: () => Promise<void>,
  publishSettlements?: (settlements: readonly RemoteMutationSettlement[]) => void,
): () => void {
  if (!remote.pull) return () => undefined;
  let stopped = false;
  let running = false;
  let wakePending = false;
  let nextAllowedRunAt = 0;
  const rotationBreaker = new RotationBreaker();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let microtaskPending = false;
  let attempt = 0;
  let consecutiveErrors = 0;
  let pullDiagnostic: string | undefined;
  const schedule = (delay: number) => {
    if (stopped) return;
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    if (delay <= 0) {
      if (microtaskPending) return;
      microtaskPending = true;
      queueMicrotask(() => {
        microtaskPending = false;
        run();
      });
      return;
    }
    timer = setTimeout(run, delay);
  };
  const wake = () => {
    if (stopped) return;
    if (running) {
      wakePending = true;
      return;
    }
    schedule(Math.max(0, nextAllowedRunAt - getTimerTime()));
  };
  const scope = remote.scope;
  const scopeWrite = scope?.write.bind(scope);
  let scheduledScopeWrite:
    | ((next: Parameters<NonNullable<typeof scopeWrite>>[0]) => Promise<void>)
    | undefined;
  if (scope && scopeWrite) {
    scheduledScopeWrite = async (next) => {
      await scopeWrite(next);
      wake();
    };
    scope.write = scheduledScopeWrite;
  }
  const unsubscribeEvents = runner.subscribeEvents?.((event) => {
    if (event.type === "data" && event.source === "local") wake();
  });
  const unsubscribeRemoteWake = runner.remote?.wake?.subscribe(wake);
  const run = () => {
    if (stopped || running || !remote.pull) return;
    if (timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    running = true;
    wakePending = false;
    attempt += 1;
    let nextDelay: number | undefined;
    void ensureIdentity()
      .then(() => remote.pull!(true))
      .then((tick) => {
        nextAllowedRunAt = 0;
        consecutiveErrors = 0;
        if (tick.pullSnapshots > 0) pullDiagnostic = undefined;
        if (tick.pullDiagnostics > 0) {
          pullDiagnostic = tick.pullError ?? REMOTE_PULL_DIAGNOSTIC_ERROR;
        }
        if (!stopped) {
          consumeRemoteTick(tick, runner, emit);
        }
        const publish = () => {
          if (!stopped) publishSettlements?.(tick.settlements);
        };
        // The native actor owns websocket ingress after this bounded wake turn. JavaScript enters
        // it again only for new local durable work or a changed authored-query scope.
        const delay = wakePending ? 0 : undefined;
        if (pullDiagnostic) {
          emit({
            at: getTimerTime(),
            attempt,
            error: pullDiagnostic,
            ...(delay === undefined ? {} : { nextRunAt: getTimerTime() + delay }),
            status: "error",
            tick: toRemoteEventTick(tick),
            type: "remote",
          });
          publish();
          nextDelay = delay;
          return;
        }
        if (tick.connected === false) {
          emit({
            at: getTimerTime(),
            attempt,
            status: "offline",
            tick: toRemoteEventTick(tick),
            type: "remote",
          });
          publish();
          nextDelay = delay;
          return;
        }
        if (tick.connected === true) {
          emit({
            at: getTimerTime(),
            attempt,
            status: remotePendingIsEmpty(tick.pending) ? "idle" : "connected",
            tick: toRemoteEventTick(tick),
            type: "remote",
          });
          publish();
          nextDelay = delay;
          return;
        }
        emit({
          at: getTimerTime(),
          attempt,
          ...(delay === undefined ? {} : { nextRunAt: getTimerTime() + delay }),
          status: remotePendingIsEmpty(tick.pending) ? "idle" : "tick",
          tick: toRemoteEventTick(tick),
          type: "remote",
        });
        publish();
        nextDelay = delay;
      })
      .catch(async (error: unknown) => {
        let failure = error;
        if (rotateRetiredClient && errorMessage(error).startsWith(REMOTE_CLIENT_RETIRED_PREFIX)) {
          const retired = errorMessage(new EmbeddedClientRetiredError());
          if (rotationBreaker.record(getTimerTime())) {
            stopped = true;
            emit({ at: getTimerTime(), attempt, error: retired, status: "error", type: "remote" });
            return;
          }
          emit({ at: getTimerTime(), attempt, error: retired, status: "error", type: "remote" });
          try {
            await rotateRetiredClient();
            nextAllowedRunAt = 0;
            consecutiveErrors = 0;
            nextDelay = 0;
            return;
          } catch (rotationError) {
            failure = rotationError;
          }
        }
        consecutiveErrors += 1;
        const delay = Math.min(
          REMOTE_REPLICATE_ERROR_DELAY_MS * 2 ** (consecutiveErrors - 1),
          REMOTE_REPLICATE_ERROR_MAX_DELAY_MS,
        );
        nextAllowedRunAt = getTimerTime() + delay;
        emit({
          at: getTimerTime(),
          attempt,
          error: errorMessage(failure),
          nextRunAt: getTimerTime() + delay,
          status: "error",
          type: "remote",
        });
        nextDelay = delay;
      })
      .finally(() => {
        running = false;
        if (wakePending) {
          schedule(Math.max(0, nextAllowedRunAt - getTimerTime()));
        } else if (nextDelay !== undefined) {
          schedule(nextDelay);
        }
      });
  };
  emit({ at: getTimerTime(), attempt, status: "started", type: "remote" });
  queueMicrotask(run);
  return () => {
    stopped = true;
    if (timer !== undefined) clearTimeout(timer);
    if (scope && scopeWrite && scope.write === scheduledScopeWrite) scope.write = scopeWrite;
    unsubscribeEvents?.();
    unsubscribeRemoteWake?.();
    emit({ at: getTimerTime(), attempt, status: "closed", type: "remote" });
  };
}

/** Project a native tick into the observability event shape. */
function toRemoteEventTick(tick: RemoteTick): NonNullable<EmbeddedRemoteEvent["tick"]> {
  const { settlements: _settlements, ...diagnostic } = tick;
  return { ...diagnostic, retainedRevisions: diagnostic.retainedRevisions.length };
}

/** Report progress completed autonomously by the native remote actor. */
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

/**
 * The identity a watched query is tracked under. A stamped device-only registration keys on its
 * namespaced name, so separate copies of one registration share a single subscription. A copy the
 * runtime has not named yet keys on the value itself and stays stable across that transition; the
 * name still decides dispatch once {@link toReference} can read it.
 */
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

/**
 * Dispatches a device-only function by the namespaced name it was stamped with. A page-bundle copy
 * carries that name from the bundler; a single-graph app holds the registration the runtime itself
 * stamped, so both reach the runtime identically. Convex references pass through untouched.
 */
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

/** Verify that setup is the stamped registration loaded by this platform runtime. @internal */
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

function toEmbeddedMutationSettlement(
  settlement: RemoteMutationSettlement,
): EmbeddedMutationSettlement {
  const retainedRevisions = Object.freeze(
    settlement.retainedRevisions.map((revision) =>
      Object.freeze({
        id: revision.id,
        revId: revision.revId,
        table: revision.table,
      }),
    ),
  );
  switch (settlement.outcome) {
    case "applied":
      return Object.freeze({
        functionName: settlement.functionName,
        mutationId: settlement.mutationId,
        outcome: "applied",
      });
    case "conflict":
      return Object.freeze({
        code: settlement.code,
        functionName: settlement.functionName,
        mutationId: settlement.mutationId,
        outcome: "conflict",
        retainedRevisions,
      });
    case "rejected":
      return Object.freeze({
        code: settlement.code,
        functionName: settlement.functionName,
        mutationId: settlement.mutationId,
        outcome: "rejected",
        retainedRevisions,
      });
    default:
      return assertNever(settlement);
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
  if (error instanceof EmbeddedError && isConnectionErrorCode(error.code)) return error.code;
  const message = errorMessage(error);
  // A per-tick lane summary is `code: message`; a native binding wraps its code in a marker.
  const code =
    /\[convex-embedded:(EMBEDDED_[A-Z_]+)\]/.exec(message)?.[1] ??
    /^(EMBEDDED_[A-Z_]+): /.exec(message)?.[1];
  return code !== undefined && isConnectionErrorCode(code) ? code : undefined;
}

function isConnectionErrorCode(value: string): value is EmbeddedConnectionErrorCode {
  switch (value) {
    case "EMBEDDED_CLIENT_RETIRED":
    case "EMBEDDED_DESYNC":
    case "EMBEDDED_PRE_BASELINE_STORE":
    case "EMBEDDED_PROTOCOL_MISMATCH":
    case "EMBEDDED_STORAGE":
      return true;
    default:
      return false;
  }
}

function reportListenerError(error: unknown): void {
  const report = (globalThis as { reportError?: (value: unknown) => void }).reportError;
  if (report) {
    report(error);
    return;
  }
  queueMicrotask(() => {
    throw error;
  });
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
