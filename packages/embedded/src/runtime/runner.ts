import type { UserIdentity } from "convex/server";
import type {
  RemoteIdentity,
  RemoteMutationSettlement,
  RuntimeStorageWriter,
  ScheduledFunctionKind,
  StoreSchema,
} from "../storage/types";
import { callSafely } from "./call";
import {
  openNativeFieldBackend,
  type FieldSettlementListener,
  type OpenCrdtFieldBackend,
} from "./field";
import type {
  DiagnosticEvent,
  DiagnosticEventListener,
  EmbeddedRemoteEvent,
  EmbeddedSpanEvent,
} from "./events";
import { getElapsedTime, getTimerTime } from "../lib/time";
import { withEntropy } from "../lib/entropy";
import { normalizeCopy } from "./codec";
import type { CrdtFieldsByTable } from "./cache";
import { invalidationKey, namespaceStore, ROOT_INSTANCE } from "./components";
import type { FunctionReference } from "./functions";
import { createLedgerReader } from "./ledger";
import type { RunnerMode } from "../storage/candidate";
import { emitCommit } from "./emit";
import { createSchedulerPump, createSchedulerService, type SchedulerPump } from "./scheduler";
import { createStorageService, type UploadUrl } from "./file";
import type { RuntimeCalls } from "./service";
import {
  LOCAL_FUNCTION_PREFIX as REGISTRY_LOCAL_FUNCTION_PREFIX,
  admitArgs,
  createFunctionRegistry,
  createRootScope,
  describeRef,
  ensureSamePlacement,
  ensureVisible,
  kindMismatch,
  manifestFunction,
  mapHostedArguments,
  resolveFunctionAddress,
  validateArgs,
  validateReturn,
  type LocalModuleMap,
  type ModuleMap,
  type RunnableFunction,
  type RuntimeFunctionManifest,
  type RuntimeScope,
} from "./registry";
import { createDevtoolsInspector, type RunnerDevtoolsRequest } from "./devtools";
import { createMutationExecutor, type MutationExecutor, type RunMutationOptions } from "./mutation";
import { authService, createQueryExecutor, type QueryExecutor, type RunOptions } from "./execute";
import {
  createWatchRegistry,
  type InvalidationKey,
  type OnUpdateCallback,
  type OnUpdateErrorCallback,
  type StopOnUpdate,
} from "./watch";

export type { LocalModuleMap, ModuleMap, RuntimeFunctionManifest } from "./registry";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { ModuleEntry } from "./registry";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { ModuleExports } from "./registry";
export { LOCAL_UNCONFIGURED_ERROR } from "./registry";
export const LOCAL_FUNCTION_PREFIX = REGISTRY_LOCAL_FUNCTION_PREFIX;

// fallow-ignore-next-line unused-type -- public runtime source surface
export type { InvalidationKey } from "./watch";
export type {
  OnUpdateCallback,
  OnUpdateErrorCallback,
  StopOnUpdate,
  WatchUpdateInfo,
} from "./watch";

export type { RunMutationOptions, RunMutationTiming } from "./mutation";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { RunMutationPushCall } from "./mutation";

export type { RunOptions } from "./execute";

export interface RunnerOptions {
  deferNotify?(this: void, run: () => void): void;
  emit?: DiagnosticEventListener;
  hasEventListeners?(): boolean;
  localModules?: LocalModuleMap;
  mode?: RunnerMode;
  moduleGraphHash?: string;
  manifest?: RuntimeFunctionManifest;
  remote?: boolean;
}

// fallow-ignore-next-line unused-type -- public runtime source surface
export type { RunnerDevtoolsCrdtEffectRead } from "./devtools";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { RunnerDevtoolsFunctionArg } from "./devtools";
// fallow-ignore-next-line unused-type -- public runtime source surface
export type { RunnerDevtoolsRuntime } from "./devtools";
export type {
  RunnerDevtoolsCrdtField,
  RunnerDevtoolsFunction,
  RunnerDevtoolsRequest,
  RunnerDevtoolsRows,
  RunnerDevtoolsScheduler,
  RunnerDevtoolsSchemaTable,
  RunnerDevtoolsSnapshot,
  RunnerDevtoolsStorage,
  RunnerDevtoolsTable,
} from "./devtools";

export type RunnerRoute =
  | { execution: "local"; placement: "replicated" | "local" }
  | { execution: "hosted"; args: Record<string, unknown> }
  | { execution: "blocked" };

export interface Runner {
  readonly identity: {
    read(): Promise<{ identity: UserIdentity | null; identityKey: string } | undefined>;
    write(identityKey: string): Promise<void>;
  };
  readonly localConfigured: boolean;
  readonly localReady?: Promise<void>;
  route(
    ref: FunctionReference,
    args: Record<string, unknown>,
    kind: "query" | "mutation" | "action",
  ): Promise<RunnerRoute>;
  runQuery(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunOptions,
  ): Promise<unknown>;
  runMutation(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunMutationOptions,
  ): Promise<unknown>;
  runAction(
    ref: FunctionReference,
    args?: Record<string, unknown>,
    options?: RunOptions,
  ): Promise<unknown>;
  handleUpload(url: string, blob: Blob): Promise<{ storageId: string }>;
  devtools(request: RunnerDevtoolsRequest): Promise<unknown>;
  close?(): void;
  readonly doc?: {
    read(table: string, id: string, field: string): Promise<ArrayBuffer | undefined>;
  };
  readonly field?: {
    open: OpenCrdtFieldBackend;
    settled(rejected: boolean): void;
  };
  invalidate(changedTables: string[], source: "local" | "remote"): void;
  rerunResults(keys: string[]): void;
  readonly remote?: {
    readonly identity: {
      read(): Promise<RemoteIdentity | undefined>;
    };
    readonly scope: {
      write(): Promise<void>;
    };
    readonly wake?: {
      subscribe(listener: () => void): StopOnUpdate;
    };
  };
  subscribeEvents?(listener: DiagnosticEventListener): StopOnUpdate;
  subscribeRemoteSettlements?(
    listener: (
      event: EmbeddedRemoteEvent,
      settlements: readonly RemoteMutationSettlement[],
    ) => void,
  ): StopOnUpdate;
  onUpdate(
    ref: FunctionReference,
    args: Record<string, unknown>,
    callback: OnUpdateCallback,
    onError?: OnUpdateErrorCallback,
    options?: RunOptions,
  ): StopOnUpdate;
}

export function createRunner(
  modules: ModuleMap,
  store: RuntimeStorageWriter,
  storeSchema: StoreSchema,
  options: RunnerOptions = {},
): Runner {
  const rootScope = createRootScope(modules, storeSchema);
  const runnerMode = options.mode ?? "active";
  const remoteEnabled = options.remote === true;
  const moduleGraphHash = options.moduleGraphHash ?? storeSchema.hash ?? "local";
  const deferNotify = options.deferNotify ?? ((run: () => void) => run());
  const allTables = new Set<InvalidationKey>(
    [...rootScope.schema.keys()].map((table) => invalidationKey(rootScope.instancePath, table)),
  );
  const crdtFieldsByTable: CrdtFieldsByTable = new Map(
    storeSchema.tables.map((table) => [
      table.name,
      new Set((table.crdtFields ?? []).map((field) => field.field)),
    ]),
  );
  const schemaTables = new Map(storeSchema.tables.map((table) => [table.name, table]));
  const replicatedTables = storeSchema.tables
    .filter((table) => table.placement === "replicated")
    .map((table) => table.name);
  const registry = createFunctionRegistry({
    localModules: options.localModules,
  });
  const { localConfigured, localReady } = registry;
  const uploadUrls = new Map<string, UploadUrl>();
  const objectUrls = new Map<string, string>();
  const eventListeners = new Set<DiagnosticEventListener>();
  const fieldSettlementListeners = new Set<FieldSettlementListener>();
  const remoteWakeListeners = new Set<() => void>();
  const nativeField = store.nativeField;
  const field: Runner["field"] = nativeField
    ? {
        open: (address, apply) =>
          openNativeFieldBackend(
            {
              ...nativeField,
              crdtFieldAuthorExecute: (request, plan) =>
                runSpan(
                  "storage.author",
                  async () => await nativeField.crdtFieldAuthorExecute(request, plan),
                ),
            },
            address,
            apply,
            (listener) => {
              eventListeners.add(listener);
              return () => eventListeners.delete(listener);
            },
            (listener) => {
              fieldSettlementListeners.add(listener);
              return () => fieldSettlementListeners.delete(listener);
            },
          ),
        settled: (rejected) => {
          for (const listener of Array.from(fieldSettlementListeners)) {
            callSafely(() => listener(rejected));
          }
        },
      }
    : undefined;
  let nextSpanId = 1;
  let mutationQueue: Promise<void> | null = null;
  let entropySpan: Promise<void> | null = null;
  let wakeScheduler: SchedulerPump["wake"] = () => undefined;
  const cacheCounters = {
    cacheEntries: new Set<string>(),
    cacheServes: 0,
    cacheMisses: 0,
    foreignEvaluations: 0,
  };

  const hasEventListeners = (): boolean =>
    eventListeners.size > 0 ||
    options.hasEventListeners?.() === true ||
    (options.hasEventListeners === undefined && options.emit !== undefined);

  const emit = (event: DiagnosticEvent): void => {
    if (!hasEventListeners()) return;
    callSafely(() => options.emit?.(event));
    for (const listener of Array.from(eventListeners)) {
      callSafely(() => listener(event));
    }
  };
  const runSpan = async <T>(name: string, run: () => Promise<T>): Promise<T> => {
    if (!hasEventListeners()) return run();
    const id = `runner:${nextSpanId}`;
    nextSpanId += 1;
    const startedAt = getTimerTime();
    emit({ at: startedAt, id, name, phase: "start", type: "span" });
    try {
      const result = await run();
      const endedAt = getTimerTime();
      emit({
        at: endedAt,
        durationMs: getElapsedTime(startedAt),
        id,
        name,
        phase: "finish",
        type: "span",
      } satisfies EmbeddedSpanEvent);
      return result;
    } catch (error) {
      const endedAt = getTimerTime();
      emit({
        at: endedAt,
        durationMs: getElapsedTime(startedAt),
        error: error instanceof Error ? error.message : String(error),
        id,
        name,
        phase: "finish",
        type: "span",
      } satisfies EmbeddedSpanEvent);
      throw error;
    }
  };

  const devtoolsInspector = createDevtoolsInspector({
    allTables,
    cacheCounters,
    emit,
    emitCommitEvent(commit, batch) {
      if (hasEventListeners()) emitCommit(emit, commit, batch, "local");
    },
    notify(tables) {
      watchRegistry.invalidate({ dataOnlyDocIds: new Map(), tables: new Set(tables) });
    },
    registry,
    rootScope,
    runSpan,
    store,
    storeSchema,
  });

  const resolveFunction = (scope: RuntimeScope, name: string): Promise<RunnableFunction> =>
    registry.resolve(scope, name);

  const queryExecutor = createQueryExecutor({
    emit,
    objectUrls,
    registry,
    rootScope,
    store,
    uploadUrls,
    async waitForEntropy() {
      while (entropySpan) await entropySpan;
    },
  });
  const { run: runQuery }: QueryExecutor = queryExecutor;

  const watchRegistry = createWatchRegistry({
    allTables,
    cacheCounters,
    crdtFieldsByTable,
    deferNotify,
    emit,
    moduleGraphHash,
    registry,
    remoteEnabled,
    replicatedTables,
    rootScope,
    runQuery: (ref, args, tracker, watchOptions) =>
      runQuery(ref, args, rootScope, tracker, undefined, undefined, watchOptions),
    runSpan,
    store,
    storeSchema,
  });

  const withEntropySpan = async <T>(
    time: number,
    seed: string,
    run: () => T | Promise<T>,
  ): Promise<T> => {
    let release!: () => void;
    const span = new Promise<void>((resolve) => (release = resolve));
    entropySpan = span;
    try {
      return await withEntropy(time, seed, run);
    } finally {
      release();
      if (entropySpan === span) entropySpan = null;
    }
  };

  const mutationExecutor = createMutationExecutor({
    emit,
    enqueue: (task) => enqueueMutation(task),
    functionKind: (ref) => functionKind(ref),
    hasEventListeners,
    moduleGraphHash,
    objectUrls,
    query: runQuery,
    registry,
    remoteEnabled,
    rootScope,
    runSpan,
    schemaTables,
    store,
    storeSchema,
    uploadUrls,
    wakeRemote() {
      for (const listener of Array.from(remoteWakeListeners)) callSafely(listener);
    },
    wakeScheduler: (delayMs) => wakeScheduler(delayMs),
    watch: watchRegistry,
    withEntropySpan,
  });
  const { run: runMutationDirect }: MutationExecutor = mutationExecutor;

  const runAction = async (
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope = rootScope,
    options: RunOptions = {},
  ): Promise<unknown> => {
    const resolved = resolveFunctionAddress(ref, scope);
    const fn = await resolveFunction(resolved.scope, resolved.name);
    if (fn.kind !== "action") throw new Error(`${describeRef(ref)} is not an action`);
    ensureVisible(fn, ref, options);
    ensureSamePlacement(fn, ref, options.callerPlacement);
    const checked = validateArgs(fn, args);
    let ledgerOpen = true;
    const ledger = createLedgerReader(
      store,
      () => ledgerOpen && runnerMode === "setup",
      (table, id) => devtoolsInspector.deleteDocument(table, id),
      (table) => rootScope.schema.get(table)?.placement === "device",
    );
    try {
      const result = await fn.handler(
        {
          auth: authService(options.auth ?? null),
          ledger,
          meta: {},
          runAction: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            fn.placement === "local"
              ? Promise.reject(new Error("Local actions cannot call nested actions."))
              : runAction(childRef, childArgs, resolved.scope, {
                  ...options,
                  allowInternal: true,
                  callerPlacement: fn.placement,
                }),
          runMutation: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            enqueueMutation(() =>
              runMutationDirect(childRef, childArgs, resolved.scope, {
                ...options,
                allowInternal: true,
                callerPlacement: fn.placement,
              }),
            ),
          runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
            runQuery(childRef, childArgs, resolved.scope, undefined, undefined, undefined, {
              ...options,
              allowInternal: true,
              callerPlacement: fn.placement,
            }),
          get scheduler() {
            if (fn.placement === "local") {
              throw new Error("Local actions cannot schedule functions.");
            }
            return createSchedulerService(
              store,
              emit,
              {
                kind: functionKind,
                runAction: (childRef, childArgs = {}) =>
                  runAction(childRef, childArgs, resolved.scope, {
                    ...options,
                    allowInternal: true,
                  }),
                runMutation: (childRef, childArgs = {}) =>
                  enqueueMutation(() =>
                    runMutationDirect(childRef, childArgs, resolved.scope, {
                      ...options,
                      allowInternal: true,
                    }),
                  ),
                runQuery: (childRef, childArgs = {}) =>
                  runQuery(childRef, childArgs, resolved.scope, undefined, undefined, undefined, {
                    ...options,
                    allowInternal: true,
                  }),
              },
              remoteEnabled,
              wakeScheduler,
            );
          },
          get storage() {
            if (fn.placement === "local") {
              throw new Error("Local actions cannot access file storage.");
            }
            return createStorageService(
              namespaceStore(store, resolved.scope.instancePath),
              uploadUrls,
              objectUrls,
              "action",
              emit,
            );
          },
        },
        checked,
      );
      return validateReturn(fn, result);
    } finally {
      ledgerOpen = false;
    }
  };

  const functionKind = async (ref: FunctionReference): Promise<ScheduledFunctionKind> => {
    const resolved = resolveFunctionAddress(ref, rootScope);
    const fn = await resolveFunction(resolved.scope, resolved.name);
    if (fn.placement === "local") {
      throw new Error(`${describeRef(ref)} is a local function and cannot be scheduled.`);
    }
    if (fn.kind !== "mutation" && fn.kind !== "action") {
      throw new Error(`${describeRef(ref)} cannot be scheduled locally.`);
    }
    return fn.kind;
  };

  const enqueueMutation = <T>(task: () => Promise<T>): Promise<T> => {
    const previous = mutationQueue;
    const run = previous ? previous.then(task, task) : runQueuedTask(task);
    const queued = run.then(
      () => undefined,
      () => undefined,
    );
    mutationQueue = queued;
    void queued.then(() => {
      if (mutationQueue === queued) mutationQueue = null;
    });
    return run;
  };

  const systemCalls: RuntimeCalls = {
    kind: functionKind,
    runAction: (ref, args = {}) =>
      runAction(ref, args, rootScope, { allowInternal: true, auth: null }),
    runMutation: (ref, args = {}) =>
      enqueueMutation(() =>
        runMutationDirect(
          ref,
          normalizeCopy(args) as Record<string, unknown>,
          rootScope,
          {
            allowInternal: true,
            auth: null,
          },
          undefined,
          true,
        ),
      ),
    runQuery: (ref, args = {}) =>
      runQuery(ref, args, rootScope, undefined, undefined, undefined, {
        allowInternal: true,
        auth: null,
      }),
  };
  const schedulerPump =
    options.remote || runnerMode === "setup"
      ? { stop: () => undefined, wake: () => undefined }
      : createSchedulerPump(store, systemCalls, emit);
  wakeScheduler = (delayMs) => schedulerPump.wake(delayMs);
  wakeScheduler(0);

  const invalidateTables = (changedTables: string[], source: "local" | "remote") => {
    const tables = new Set(changedTables);
    if (!tables.size) return;
    emit({
      at: getTimerTime(),
      changedTables,
      deletes: [],
      source,
      type: "data",
      docWrites: [],
    });
    watchRegistry.invalidate({ dataOnlyDocIds: new Map(), tables });
  };

  return {
    identity: {
      read: async () => {
        if (!store.identity) {
          throw new Error("This runtime storage does not support identity partitions.");
        }
        return await store.identity.read();
      },
      write: async (identityKey) => {
        const identity = store.identity;
        if (!identity) {
          throw new Error("This runtime storage does not support identity partitions.");
        }
        await enqueueMutation(async () => {
          await identity.write(identityKey);
          invalidateTables(
            storeSchema.tables.map((table) => table.name),
            "local",
          );
        });
      },
    },
    localConfigured,
    localReady,
    close: () => schedulerPump.stop(),
    async route(ref, args, kind) {
      const detached = normalizeCopy(args) as Record<string, unknown>;
      if (kind !== "action") {
        const resolved = resolveFunctionAddress(ref, rootScope);
        const local = resolved.name.startsWith(LOCAL_FUNCTION_PREFIX);
        const declared =
          !local && resolved.scope.instancePath === ROOT_INSTANCE
            ? manifestFunction(options.manifest, resolved.name)
            : undefined;
        if (
          !local &&
          options.manifest &&
          resolved.scope.instancePath === ROOT_INSTANCE &&
          !declared
        ) {
          throw new Error(`unknown embedded function: ${resolved.name}`);
        }
        if (declared) {
          if (declared.kind !== kind) throw new Error(`${describeRef(ref)} is not a ${kind}`);
          if (declared.visibility !== "public") {
            throw new Error(
              `${describeRef(ref)} is internal and cannot be called from the public client.`,
            );
          }
          if (declared.placement === "remote") {
            const hosted = await mapHostedArguments(store, detached);
            return hosted === undefined
              ? { execution: "blocked" }
              : { execution: "hosted", args: hosted };
          }
        }
        const fn = await resolveFunction(resolved.scope, resolved.name);
        if (fn.kind !== kind) throw kindMismatch(fn, ref, kind);
        ensureVisible(fn, ref, {});
        await admitArgs(store, fn, detached);
        if (fn.placement === "replicated" || fn.placement === "local") {
          return { execution: "local", placement: fn.placement };
        }
      }
      const hosted = await mapHostedArguments(store, detached);
      return hosted === undefined
        ? { execution: "blocked" }
        : { execution: "hosted", args: hosted };
    },
    async runQuery(ref, args = {}, options = {}) {
      return runQuery(
        ref,
        normalizeCopy(args) as Record<string, unknown>,
        rootScope,
        undefined,
        undefined,
        undefined,
        options,
      );
    },
    async runMutation(ref, args = {}, options = {}) {
      const detached = normalizeCopy(args) as Record<string, unknown>;
      return enqueueMutation(() =>
        runMutationDirect(ref, detached, rootScope, options, undefined, true),
      );
    },
    async runAction(ref, args = {}, options = {}) {
      return runAction(ref, normalizeCopy(args) as Record<string, unknown>, rootScope, options);
    },
    async handleUpload(url, blob) {
      return runSpan("runtime.upload", async () => {
        const storage = createStorageService(store, uploadUrls, objectUrls, "writer", emit);
        return storage._handleUpload(url, blob);
      });
    },
    async devtools(request) {
      const inspect = () => runSpan("runtime.devtools", () => devtoolsInspector.handle(request));
      return request.kind === "patchDocument" ||
        request.kind === "deleteDocument" ||
        request.kind === "clearData"
        ? enqueueMutation(inspect)
        : inspect();
    },
    doc: {
      read: async (table, id, field) => {
        const snapshot = (await store.crdt.materialize.read(table, id)).find(
          (candidate) => candidate.field === field && candidate.kind === "doc",
        );
        return snapshot?.bytes;
      },
    },
    ...(field === undefined ? {} : { field }),
    invalidate(changedTables, source) {
      invalidateTables(changedTables, source);
    },
    rerunResults(keys) {
      watchRegistry.rerunResults(keys);
    },
    remote: {
      identity: {
        read: async () => enqueueMutation(async () => await store.remote?.identity()),
      },
      scope: {
        write: () => watchRegistry.publishRemoteScope(),
      },
      wake: {
        subscribe(listener) {
          remoteWakeListeners.add(listener);
          return () => {
            remoteWakeListeners.delete(listener);
          };
        },
      },
    },
    subscribeEvents(listener) {
      eventListeners.add(listener);
      return () => {
        eventListeners.delete(listener);
      };
    },
    onUpdate(ref, args, callback, onError, options = {}) {
      return watchRegistry.onUpdate(ref, args, callback, onError, options);
    },
  };
}

function runQueuedTask<T>(task: () => Promise<T>): Promise<T> {
  try {
    return task();
  } catch (error) {
    return Promise.reject(error);
  }
}
