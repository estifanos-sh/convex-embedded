import type { GenericDataModel, UserIdentity } from "convex/server";
import { convexToJson } from "convex/values";
import type { Value } from "convex/values";
import type {
  CommitOptions,
  CrdtRevisionSnapshot,
  RemoteIdentity,
  RemoteMutationSettlement,
  RemoteScope,
  RemoteSubscription,
  RuntimeStorageWriter,
  ScheduledFunctionKind,
  ScheduledJob,
  StoreSchema,
} from "../storage/types";
import { openNativeFieldBackend, type OpenCrdtFieldBackend } from "./field";
import type {
  DiagnosticEvent,
  DiagnosticEventListener,
  EmbeddedRemoteEvent,
  EmbeddedMutationTiming,
  EmbeddedSpanEvent,
} from "./events";
import { getElapsedTime, getTimerTime } from "../lib/time";
import { withEntropy } from "../lib/entropy";
import { canonicalJson, resultCacheKey } from "../lib/hash";
import { errorMessage } from "../lib/error";
import { decode, decodeError, encode, encodeError, equals, normalizeCopy } from "./codec";
import { hasPendingCommitTs, pendingCommitTsRead } from "./pending";
import { compareSubscription, hostedPullArgs } from "./subscription";
import {
  createReadAuthority,
  gateDesyncReport,
  hasLocalOptimism,
  outputAgrees,
  readDisclosure,
  reconstruct,
  UnattributableIdError,
  type CrdtFieldsByTable,
  type ReadAuthority,
} from "./cache";
import { createReader, type DatabaseReader } from "./database";
import { invalidationKey, namespaceStore, ROOT_INSTANCE } from "./components";
import type { FunctionPlacement, FunctionReference } from "./functions";
import { createLedgerReader } from "./ledger";
import type { RunnerMode } from "../storage/candidate";
import type { ReadTracker } from "./query";
import { emitCommit } from "./emit";
import {
  createSchedulerPump,
  createSchedulerService,
  type SchedulerPump,
  type SchedulerService,
} from "./scheduler";
import {
  createStorageService,
  type StorageReaderService,
  type StorageWriterService,
  type UploadUrl,
} from "./file";
import { functionName, type RuntimeCalls } from "./service";
import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";
import {
  LOCAL_FUNCTION_PREFIX,
  admitArgs,
  createFunctionRegistry,
  createRootScope,
  describeRef,
  embeddedComponentReference,
  ensureSamePlacement,
  ensureVisible,
  extractReferencePath,
  idPathsForArgs,
  kindMismatch,
  manifestFunction,
  mapHostedArguments,
  resolveBatchCommitTs,
  resolveFunctionAddress,
  resolveMutationArgs,
  validateArgs,
  validateReturn,
  type LocalModuleMap,
  type ModuleMap,
  type RunnableFunction,
  type RuntimeFunctionManifest,
  type RuntimeScope,
} from "./registry";
import { afterImages, createReadSetCollector, readWitness, resultHash } from "./push-envelope";
import {
  createMutationTransaction,
  type RevisionRestoreExpectation,
  type ScopedMutationTransaction,
} from "./transaction";
import { createDevtoolsInspector, type RunnerDevtoolsRequest } from "./devtools";

export type { LocalModuleMap, ModuleEntry, ModuleMap, RuntimeFunctionManifest } from "./registry";
export { LOCAL_FUNCTION_PREFIX, LOCAL_UNCONFIGURED_ERROR } from "./registry";

export type OnUpdateCallback = (value: unknown, info?: WatchUpdateInfo) => void;

export interface WatchUpdateInfo {
  changedDocIds?: Set<string>;
}

export type OnUpdateErrorCallback = (error: unknown) => void;

export type StopOnUpdate = () => void;

export interface RunMutationOptions {
  allowInternal?: boolean;
  auth?: UserIdentity | null;
  callerPlacement?: FunctionPlacement;
  mutationIsFresh?: boolean;
  mutationId?: string;
  onAccepted?(this: void, mutationId: string): void;
  onTiming?(this: void, timing: RunMutationTiming): void;
  pushCall?: RunMutationPushCall;
  revisionReplay?: RevisionReplay;
}

interface RevisionReplay {
  createdAt: number;
  mutationId: string;
  nextCheckpointOrdinal: number;
  nextOrdinal: number;
  checkpoints: Array<{
    ordinal: number;
    operation: "create" | "retain";
    rowId: string;
    table: string;
    snapshots: CrdtRevisionSnapshot[];
  }>;
}

export interface RunMutationPushCall {
  fn: string;
  rngSeed: string;
}

export type RunMutationTiming = EmbeddedMutationTiming;

export interface RunOptions {
  allowInternal?: boolean;
  auth?: UserIdentity | null;
  callerPlacement?: FunctionPlacement;
  remoteScope?: boolean | (() => boolean);
}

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

export type {
  RunnerDevtoolsCrdtEffectRead,
  RunnerDevtoolsCrdtField,
  RunnerDevtoolsFunction,
  RunnerDevtoolsFunctionArg,
  RunnerDevtoolsRequest,
  RunnerDevtoolsRows,
  RunnerDevtoolsRuntime,
  RunnerDevtoolsScheduler,
  RunnerDevtoolsSchemaTable,
  RunnerDevtoolsSnapshot,
  RunnerDevtoolsStorage,
  RunnerDevtoolsTable,
} from "./devtools";
export { crdtEffectCounts } from "./devtools";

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

function watchKey(name: string, args: Record<string, unknown>): string {
  return JSON.stringify({ name, args: convexToJson(args as Value) });
}

export type InvalidationKey = string;

interface PendingNotification {
  dataOnlyDocIds: Map<InvalidationKey, Set<string>>;
  tables: Set<InvalidationKey>;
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
  const registry = createFunctionRegistry(storeSchema, {
    localModules: options.localModules,
    mode: runnerMode,
  });
  const { localConfigured, localReady } = registry;
  const watchers = new Map<string, Watcher>();
  const uploadUrls = new Map<string, UploadUrl>();
  const objectUrls = new Map<string, string>();
  const eventListeners = new Set<DiagnosticEventListener>();
  const remoteWakeListeners = new Set<() => void>();
  const nativeField = store.nativeField;
  const field: { open: OpenCrdtFieldBackend } | undefined = nativeField
    ? {
        open: (address, apply) =>
          openNativeFieldBackend(nativeField, address, apply, (listener) => {
            eventListeners.add(listener);
            return () => eventListeners.delete(listener);
          }),
      }
    : undefined;
  let nextSpanId = 1;
  let mutationQueue: Promise<void> | null = null;
  let entropySpan: Promise<void> | null = null;
  let notifyQueued = false;
  let pendingNotify = emptyPendingNotification();
  let remoteScopeKey: string | null = null;
  let remoteScopeVersion = 0;
  let remoteScopePublish: Promise<void> | null = null;
  let remoteScopeQueued = false;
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
      scheduleNotify({ dataOnlyDocIds: new Map(), tables: new Set(tables) });
    },
    registry,
    rootScope,
    runSpan,
    store,
    storeSchema,
  });

  const resolveFunction = (scope: RuntimeScope, name: string): Promise<RunnableFunction> =>
    registry.resolve(scope, name);

  const runQuery = async (
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope = rootScope,
    tracker?: ReadTracker,
    db?: DatabaseReader<GenericDataModel>,
    tx?: ScopedMutationTransaction,
    options: RunOptions = {},
  ): Promise<unknown> => {
    while (tx === undefined && entropySpan) await entropySpan;
    const resolved = resolveFunctionAddress(ref, scope);
    const scopeStore = namespaceStore(store, resolved.scope.instancePath);
    const fn = await resolveFunction(resolved.scope, resolved.name);
    if (fn.kind !== "query") throw kindMismatch(fn, ref, "query");
    ensureVisible(fn, ref, options);
    ensureSamePlacement(fn, ref, options.callerPlacement);
    const txDb = tx?.writer(resolved.scope).db;
    const activeDb =
      txDb ??
      (db && resolved.scope.instancePath === scope.instancePath
        ? db
        : createReader<GenericDataModel>(
            scopeStore,
            resolved.scope.schema,
            scopedTracker(resolved.scope, tracker),
            fn.placement === "local" ? "device" : "replicated",
          ));
    const checked = await admitArgs(scopeStore, fn, args);
    let storageService: StorageReaderService | undefined;
    const result = await fn.handler(
      {
        auth: authService(options.auth ?? null),
        db: activeDb,
        meta: {},
        runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
          runQuery(childRef, childArgs, resolved.scope, tracker, activeDb, tx, {
            ...options,
            allowInternal: true,
            callerPlacement: fn.placement,
          }),
        get storage(): StorageReaderService {
          if (fn.placement === "local") {
            throw new Error("Local functions cannot access file storage.");
          }
          return (storageService ??= createStorageService(
            namespaceStore(store, resolved.scope.instancePath),
            uploadUrls,
            objectUrls,
            "reader",
            emit,
          ));
        },
      },
      checked,
    );
    return validateReturn(fn, result, tx !== undefined);
  };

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

  const runMutationDirect = async (
    ref: FunctionReference,
    args: Record<string, unknown>,
    scope = rootScope,
    options: RunMutationOptions = {},
    tx?: ScopedMutationTransaction,
    argsAreNormalized = false,
  ): Promise<unknown> => {
    const timing =
      !tx && options.onTiming
        ? {
            argsEncodeMs: 0,
            batchMs: 0,
            beginMs: 0,
            commitMs: 0,
            handlerMs: 0,
            mutationId: options.mutationId !== undefined,
            notifyMs: 0,
            prepareMs: 0,
            resultEncodeMs: 0,
            totalMs: 0,
          }
        : undefined;
    const timingStartedAt = timing ? getTimerTime() : 0;
    let timingPhaseStartedAt = timingStartedAt;
    const resolved = resolveFunctionAddress(ref, scope);
    const fn = await resolveFunction(resolved.scope, resolved.name);
    if (fn.kind !== "mutation") throw kindMismatch(fn, ref, "mutation");
    ensureVisible(fn, ref, options);
    ensureSamePlacement(fn, ref, options.callerPlacement);
    if (fn.placement === "remote") {
      throw new Error(
        `${describeRef(ref)} is remote-only and cannot execute in the local runtime.`,
      );
    }
    const readSetCollector = !tx && options.pushCall ? createReadSetCollector() : undefined;
    const root =
      tx ??
      createMutationTransaction(
        store,
        rootScope,
        fn.placement === "local" ? "local" : "replicated",
        readSetCollector?.tracker,
      );
    const snapshot = tx?.snapshot();
    const revisionReplaySnapshot = options.revisionReplay
      ? {
          checkpointCount: options.revisionReplay.checkpoints.length,
          nextCheckpointOrdinal: options.revisionReplay.nextCheckpointOrdinal,
          nextOrdinal: options.revisionReplay.nextOrdinal,
        }
      : undefined;
    const resolvedWriter = root.writer(resolved.scope);
    const componentRevision =
      resolved.scope.instancePath === "embedded" && resolved.name.startsWith("rev:")
        ? resolved.name.slice(4)
        : undefined;
    const captureRevisionSnapshots = async (
      revision: Record<string, unknown>,
    ): Promise<CrdtRevisionSnapshot[]> => {
      const table = String(revision.table);
      const rowId = String(revision.rowId);
      const batch = root.toBatch().rootBatch;
      return await store.crdt.materialize.read(table, rowId, batch.crdtOps ?? []);
    };
    if (componentRevision === "create" && options.revisionReplay) {
      await validateRevisionCreate(root.writer(rootScope).db, args);
      const ordinal = options.revisionReplay.nextOrdinal;
      const checkpointOrdinal = options.revisionReplay.nextCheckpointOrdinal;
      const snapshots = await captureRevisionSnapshots(args);
      options.revisionReplay.checkpoints.push({
        ordinal: checkpointOrdinal,
        operation: "create",
        rowId: String(args.rowId),
        table: String(args.table),
        snapshots,
      });
      options.revisionReplay.nextCheckpointOrdinal += 1;
      const replay = {
        createdAt: options.revisionReplay.createdAt,
        mutationId: options.revisionReplay.mutationId,
        ordinal,
      };
      options.revisionReplay.nextOrdinal += 1;
      return await runMutationDirect(
        embeddedComponentReference("rev/createReplay"),
        { ...args, replay, snapshots },
        rootScope,
        { ...options, allowInternal: true },
        tx,
        argsAreNormalized,
      );
    }
    const checked = await resolveMutationArgs(
      namespaceStore(store, resolved.scope.instancePath),
      fn,
      args,
      argsAreNormalized,
      tx !== undefined,
    );
    if (componentRevision === "create") {
      await validateRevisionCreate(root.writer(rootScope).db, checked);
      const snapshots = await captureRevisionSnapshots(checked);
      return await runMutationDirect(
        embeddedComponentReference("rev/createLocal"),
        { ...checked, snapshots },
        rootScope,
        { ...options, allowInternal: true },
        tx,
      );
    } else if (componentRevision === "retain") {
      const snapshots = await captureRevisionSnapshots(checked);
      if (options.revisionReplay) {
        options.revisionReplay.checkpoints.push({
          ordinal: options.revisionReplay.nextCheckpointOrdinal,
          operation: "retain",
          rowId: String(checked.rowId),
          table: String(checked.table),
          snapshots,
        });
        options.revisionReplay.nextCheckpointOrdinal += 1;
      }
      return await runMutationDirect(
        embeddedComponentReference("rev/retainLocal"),
        { ...checked, snapshots },
        rootScope,
        { ...options, allowInternal: true },
        tx,
      );
    }
    const displaced =
      componentRevision === "restore"
        ? await revisionCurrent(root.writer(rootScope).db, checked)
        : undefined;
    if (componentRevision === "restore" && displaced !== undefined) {
      const target = (await runQuery(
        embeddedComponentReference("rev/get"),
        checked,
        rootScope,
        undefined,
        undefined,
        root,
        { ...options, allowInternal: true },
      )) as RevisionRestoreExpectation | null;
      if (
        target &&
        (target.deleted !== displaced.deleted || !equals(target.value, displaced.value))
      ) {
        await runMutationDirect(
          embeddedComponentReference("rev/retain"),
          { ...displaced, origin: "displaced" },
          rootScope,
          { ...options, allowInternal: true },
          root,
        );
      }
    }
    if (timing) timing.prepareMs = getTimerTime() - timingPhaseStartedAt;
    timingPhaseStartedAt = timing ? getTimerTime() : 0;
    const recordsMutation =
      options.mutationId !== undefined &&
      !(options.mutationIsFresh && options.pushCall !== undefined);
    const encodedMutationArgs = recordsMutation ? encode(checked) : undefined;
    if (timing) {
      timing.argsEncodeMs = getTimerTime() - timingPhaseStartedAt;
      timingPhaseStartedAt = getTimerTime();
    }
    if (!tx && options.mutationId && store.mutation && !options.mutationIsFresh) {
      const existing = await store.mutation.write({
        args: encodedMutationArgs!,
        mutationId: options.mutationId,
        name: resolved.name,
      });
      if (timing) {
        timing.beginMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      options.onAccepted?.(options.mutationId);
      if (existing.status === "committed") {
        if (timing) {
          timing.totalMs = getTimerTime() - timingStartedAt;
          options.onTiming?.(timing);
        }
        return existing.result === undefined ? null : decode(existing.result);
      }
      if (existing.status === "failed") {
        throw decodeError(existing.error ?? `mutation failed: ${options.mutationId}`);
      }
    } else if (!tx && options.mutationId) {
      options.onAccepted?.(options.mutationId);
    }
    if (timing && timing.beginMs === 0) timingPhaseStartedAt = getTimerTime();
    let validated: unknown;
    const pendingSchedules: Array<() => Promise<void>> = [];
    const pendingScheduleRows: ScheduledJob[] = [];
    const scheduledJobs: string[] = [];
    const generatedUploadUrls: string[] = [];
    let schedulerService: SchedulerService | undefined;
    let storageService: StorageWriterService | undefined;
    const pushEnvelopeTimeHlc = options.pushCall ? store.clock.read() : undefined;
    const revisionReplay =
      options.revisionReplay ??
      (pushEnvelopeTimeHlc !== undefined && options.mutationId
        ? {
            createdAt: pushEnvelopeTimeHlc,
            mutationId: options.mutationId,
            nextCheckpointOrdinal: 0,
            nextOrdinal: 0,
            checkpoints: [],
          }
        : undefined);
    try {
      const runHandler = () =>
        fn.handler(
          {
            auth: authService(options.auth ?? null),
            db: resolvedWriter.db,
            meta: {},
            runQuery: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
              runQuery(childRef, childArgs, resolved.scope, undefined, resolvedWriter.db, root, {
                ...options,
                allowInternal: true,
                callerPlacement: fn.placement,
              }),
            runSnapshotQuery: (
              childRef: FunctionReference,
              childArgs: Record<string, unknown> = {},
            ) =>
              runQuery(childRef, childArgs, resolved.scope, undefined, undefined, root, {
                ...options,
                allowInternal: true,
                callerPlacement: fn.placement,
              }),
            runMutation: (childRef: FunctionReference, childArgs: Record<string, unknown> = {}) =>
              fn.placement === "replicated" && extractReferencePath(childRef) === null
                ? Promise.reject(
                    new Error(
                      "Embedded replicated mutations cannot call nested app mutations until their writes can join the parent replay capture.",
                    ),
                  )
                : runMutationDirect(
                    childRef,
                    childArgs,
                    resolved.scope,
                    {
                      ...options,
                      allowInternal: true,
                      callerPlacement: fn.placement,
                      revisionReplay,
                    },
                    root,
                  ),
            get scheduler(): SchedulerService {
              if (fn.placement === "local") {
                throw new Error("Local functions cannot schedule functions.");
              }
              return (schedulerService ??= createSchedulerService(
                store,
                emit,
                {
                  kind: functionKind,
                  runMutation: (childRef, childArgs = {}) =>
                    enqueueMutation(() =>
                      runMutationDirect(childRef, childArgs, resolved.scope, {
                        ...options,
                        allowInternal: true,
                        callerPlacement: fn.placement,
                      }),
                    ),
                  runQuery: (childRef, childArgs = {}) =>
                    runQuery(
                      childRef,
                      childArgs,
                      resolved.scope,
                      undefined,
                      resolvedWriter.db,
                      root,
                      {
                        ...options,
                        allowInternal: true,
                        callerPlacement: fn.placement,
                      },
                    ),
                },
                remoteEnabled,
                wakeScheduler,
                tx ? undefined : pendingSchedules,
                scheduledJobs,
                remoteEnabled ? undefined : pendingScheduleRows,
              ));
            },
            get storage(): StorageWriterService {
              if (fn.placement === "local") {
                throw new Error("Local functions cannot access file storage.");
              }
              return (storageService ??= createStorageService(
                namespaceStore(store, resolved.scope.instancePath),
                uploadUrls,
                objectUrls,
                "writer",
                emit,
                generatedUploadUrls,
              ));
            },
          },
          checked,
        );
      const result = await (!tx && options.pushCall && pushEnvelopeTimeHlc !== undefined
        ? withEntropySpan(pushEnvelopeTimeHlc, options.pushCall.rngSeed, runHandler)
        : runHandler());
      validated = validateReturn(fn, result, true);
      if (componentRevision === "restore") {
        const revision = validated as RevisionRestoreExpectation;
        const snapshots = (await runQuery(
          embeddedComponentReference("rev/restoreRead"),
          checked,
          rootScope,
          undefined,
          undefined,
          root,
          { ...options, allowInternal: true },
        )) as CrdtRevisionSnapshot[];
        const restoredFields = new Set(snapshots.map((snapshot) => snapshot.field));
        for (const snapshot of snapshots) {
          root.writer(rootScope).crdtRestore({
            table: revision.table,
            id: revision.rowId,
            ...snapshot,
          });
        }
        const table = storeSchema.tables.find((candidate) => candidate.name === revision.table);
        for (const field of table?.crdtFields ?? []) {
          if (restoredFields.has(field.field)) continue;
          root.writer(rootScope).crdtRestore({
            table: revision.table,
            id: revision.rowId,
            field: field.field,
            kind: field.kind,
            clear: true,
          });
        }
        root.writer(rootScope).revisionRestore(revision);
        root.revisionRestore(revision);
      }
      if (timing) {
        timing.handlerMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
    } catch (error) {
      if (snapshot) root.restore(snapshot);
      if (!tx && options.mutationId && store.mutation && recordsMutation) {
        if (options.mutationIsFresh) {
          await store.mutation
            .write(
              {
                args: encodedMutationArgs!,
                mutationId: options.mutationId,
                name: resolved.name,
              },
              { fresh: true },
            )
            .catch(() => undefined);
        }
        await store.mutation.fail(options.mutationId, encodeError(error)).catch(() => undefined);
      }
      throw error;
    }
    if (tx) return validated;
    try {
      await root.validateRevisionRestores();
      const watching = watchers.size > 0;
      const localSchedules = !remoteEnabled && pendingScheduleRows.length > 0;
      const canCommitOneDocWrite =
        !watching &&
        !hasEventListeners() &&
        !!store.commitOneDocWrite &&
        !options.pushCall &&
        !localSchedules &&
        !hasPendingCommitTs(validated);
      const oneDocWrite = canCommitOneDocWrite ? root.oneDocWrite() : undefined;
      const batchInfo = oneDocWrite ? undefined : root.toBatch(watching);
      const resultHasCommitTs = hasPendingCommitTs(validated);
      const batchHasCommitTs = batchInfo?.batch.pendingCommitTs === true;
      const afterImagesHaveCommitTs =
        batchHasCommitTs === true &&
        batchInfo!.rootBatch.docWrites.some((write) => write.pendingCommitTs === true);
      const requiresCommitTs = resultHasCommitTs || batchHasCommitTs;
      if (timing) {
        timing.batchMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      const encodedMutationResult = recordsMutation ? encode(validated) : undefined;
      if (timing) {
        timing.resultEncodeMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      let pushEnvelopeJson: string | undefined;
      let pushEnvelopeNowMs: number | undefined;
      if (options.pushCall !== undefined && readSetCollector !== undefined) {
        const mutationId = options.mutationId;
        if (mutationId === undefined) {
          throw new Error("A remote push requires the local mutation ID.");
        }
        pushEnvelopeNowMs = pushEnvelopeTimeHlc ?? store.clock.read();
        pushEnvelopeJson = JSON.stringify({
          clientRuntime: {
            schemaHash: storeSchema.hash ?? "local",
            moduleGraphHash,
            contractId: CURRENT_WIRE_CONTRACT_ID,
          },
          mutationId,
          commitSeq: 0,
          localInserts: (batchInfo?.rootBatch.freshIds ?? []).map((fresh) => fresh.id),
          localSchedules: scheduledJobs,
          idPaths: idPathsForArgs(fn, checked),
          functionName: options.pushCall.fn,
          args: convexToJson(checked as Value),
          resultHash: await resultHash(
            store,
            fn,
            checked,
            validated ?? null,
            mutationId,
            batchInfo?.rootBatch.freshIds ?? [],
            scheduledJobs,
            generatedUploadUrls,
            new Map(
              storeSchema.tables.map((table) => [
                table.name,
                new Set((table.crdtFields ?? []).map((field) => field.field)),
              ]),
            ),
          ),
          inserts: (batchInfo?.rootBatch.freshIds ?? []).map((fresh, ordinal) => ({
            mutationId,
            ordinal,
            table: fresh.table,
          })),
          reads: readSetCollector.readSet().map(readWitness),
          mutationTime: pushEnvelopeNowMs,
          randomSeed: options.pushCall.rngSeed,
          schedules: scheduledJobs.map((_, ordinal) => ({ mutationId, ordinal })),
          uploads: generatedUploadUrls.map((_, ordinal) => ({ mutationId, ordinal })),
          afterImages: afterImages(batchInfo!.rootBatch, schemaTables),
          crdt: [],
          revisionCheckpoints: (revisionReplay?.checkpoints ?? []).map((checkpoint) => ({
            ...checkpoint,
            snapshots: checkpoint.snapshots.map((snapshot) => ({
              ...snapshot,
              bytes: convexToJson(snapshot.bytes),
            })),
          })),
        });
      }
      const commitOptions: CommitOptions =
        fn.placement === "local"
          ? { changes: "omit", source: "device", commitTs: requiresCommitTs }
          : options.mutationId === undefined
            ? { changes: "omit", mutation: "none", source: "local", commitTs: requiresCommitTs }
            : options.mutationIsFresh &&
                pushEnvelopeJson !== undefined &&
                pushEnvelopeNowMs !== undefined
              ? {
                  changes: "omit",
                  mutation: "push",
                  mutationId: options.mutationId,
                  push: {
                    json: pushEnvelopeJson,
                    nowMs: pushEnvelopeNowMs,
                    ...(afterImagesHaveCommitTs ? { afterImagesCommitTs: true as const } : {}),
                  },
                  source: "local",
                  commitTs: requiresCommitTs,
                }
              : {
                  changes: "omit",
                  mutation: "terminal",
                  mutationArgs: encodedMutationArgs!,
                  mutationIsFresh: options.mutationIsFresh === true,
                  mutationId: options.mutationId,
                  mutationName: resolved.name,
                  mutationResult: encodedMutationResult!,
                  ...(resultHasCommitTs ? { mutationResultCommitTs: true as const } : {}),
                  ...(pushEnvelopeJson === undefined || pushEnvelopeNowMs === undefined
                    ? {}
                    : {
                        push: {
                          json: pushEnvelopeJson,
                          nowMs: pushEnvelopeNowMs,
                          ...(afterImagesHaveCommitTs
                            ? { afterImagesCommitTs: true as const }
                            : {}),
                        },
                      }),
                  source: "local",
                  commitTs: requiresCommitTs,
                };
      if (localSchedules) batchInfo!.batch.schedules = pendingScheduleRows;
      const commit = oneDocWrite
        ? await store.commitOneDocWrite!(oneDocWrite, commitOptions)
        : await runSpan("storage.commit", () => store.commit(batchInfo!.batch, commitOptions));
      if (requiresCommitTs && commit.commitTs === undefined) {
        throw new Error(
          "storage committed db.vars.commitTs without returning its allocated timestamp",
        );
      }
      const resolvedResult =
        commit.commitTs === undefined ? validated : pendingCommitTsRead(validated, commit.commitTs);
      if (commit.commitTs !== undefined && batchInfo !== undefined) {
        resolveBatchCommitTs(batchInfo.batch, commit.commitTs);
      }
      if (timing) {
        timing.commitMs = getTimerTime() - timingPhaseStartedAt;
        timingPhaseStartedAt = getTimerTime();
      }
      if (hasEventListeners()) emitCommit(emit, commit, batchInfo!.batch, "local");
      if (pushEnvelopeJson !== undefined) {
        for (const listener of Array.from(remoteWakeListeners)) callSafely(listener);
      }
      if (watching) {
        scheduleNotify({
          dataOnlyDocIds: batchInfo!.dataOnlyDocIds ?? new Map(),
          tables: batchInfo!.dataOnlyDocIds ? new Set() : new Set(batchInfo!.touchedKeys),
        });
      }
      if (timing) {
        timing.notifyMs = getTimerTime() - timingPhaseStartedAt;
        timing.totalMs = getTimerTime() - timingStartedAt;
        callSafely(() => options.onTiming?.(timing));
      }
      for (const apply of pendingSchedules) await apply().catch(() => undefined);
      return resolvedResult;
    } catch (error) {
      if (snapshot) root.restore(snapshot);
      if (revisionReplaySnapshot && options.revisionReplay) {
        options.revisionReplay.nextCheckpointOrdinal = revisionReplaySnapshot.nextCheckpointOrdinal;
        options.revisionReplay.nextOrdinal = revisionReplaySnapshot.nextOrdinal;
        options.revisionReplay.checkpoints.length = revisionReplaySnapshot.checkpointCount;
      }
      throw error;
    }
  };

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

  const rerun = (watcher: Watcher, notification?: PendingNotification): void => {
    if (!watchers.has(watcher.key)) return;
    if (watcher.pendingTables) {
      watcher.dirty = true;
      return;
    }
    void runSpan("watch.rerun", async () => {
      let tables = new Set<InvalidationKey>();
      let readDocIds = new Set<string>();
      try {
        do {
          watcher.dirty = false;
          watcher.missed = false;
          tables = new Set<InvalidationKey>();
          readDocIds = new Set<string>();
          watcher.pendingTables = tables;
          const authority: ReadAuthority | undefined =
            store.remote !== undefined && watcher.remoteScope() ? createReadAuthority() : undefined;
          try {
            const value = await runQuery(
              watcher.ref,
              watcher.args,
              rootScope,
              {
                doc: (id) => readDocIds.add(id),
                table: (table) => tables.add(table),
                ...(authority === undefined ? {} : { authority }),
              },
              undefined,
              undefined,
              watcher.options,
            );
            if (!watchers.has(watcher.key)) return;
            const served = await serveWatch(watcher, value, authority);
            const changedDocIds = changedDocIdsForWatcher(watcher, notification);
            notification = undefined;
            watcher.tables = tables;
            watcher.readDocIds = readDocIds;
            void publishRemoteScope();
            if (watcher.last?.kind !== "value" || !equals(watcher.last.value, served.value)) {
              watcher.last = { kind: "value", value: served.value };
              if (served.cache) emitCacheServe(tables);
              for (const subscriber of watcher.subscribers)
                callSafely(() => subscriber.callback(served.value, { changedDocIds }));
            }
          } finally {
            watcher.pendingTables = null;
          }
        } while (watcher.dirty && watchers.has(watcher.key));
      } catch (error) {
        if (!watchers.has(watcher.key)) return;
        watcher.tables = tables.size ? tables : new Set(allTables);
        watcher.last = { kind: "error", error };
        for (const subscriber of watcher.subscribers) {
          if (subscriber.onError) callSafely(() => subscriber.onError?.(error));
        }
        if (watcher.dirty || watcher.missed) rerun(watcher);
      }
    });
  };

  const notify = (notification: PendingNotification): void => {
    for (const watcher of watchers.values()) {
      if (isWatcherInvalidated(watcher, notification)) {
        rerun(watcher, notification);
      } else if (watcher.pendingTables) {
        watcher.missed = true;
      }
    }
  };

  const flushNotify = (): void => {
    notifyQueued = false;
    const notification = pendingNotify;
    pendingNotify = emptyPendingNotification();
    if (!watchers.size || isPendingNotificationEmpty(notification)) return;
    void runSpan("watch.notify", async () => {
      notify(notification);
    });
  };

  const scheduleNotify = (notification: PendingNotification): void => {
    if (isPendingNotificationEmpty(notification)) return;
    mergePendingNotification(pendingNotify, notification);
    if (notifyQueued) return;
    notifyQueued = true;
    try {
      deferNotify(flushNotify);
    } catch {
      queueMicrotask(flushNotify);
    }
  };

  const currentIdentityKey = async (): Promise<string> =>
    (await store.identity?.read())?.identityKey ?? EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;

  const subscriptionDescriptor = async (
    watcher: Watcher,
    knownIdentity?: string,
  ): Promise<({ fn: string; resultCacheKey: string } & RemoteSubscription) | undefined> => {
    const resolved = resolveFunctionAddress(watcher.ref, rootScope);
    const watched = await resolveFunction(resolved.scope, resolved.name);
    if (watched.placement === "local") return undefined;
    const subscription = await hostedPullArgs(
      store,
      idPathsForArgs(watched, watcher.args),
      watcher.args,
    );
    if (subscription === undefined) return undefined;
    const fn = functionName(watcher.ref);
    const identity =
      knownIdentity ??
      (await store.identity?.read())?.identityKey ??
      EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY;
    return {
      fn,
      ...subscription,
      resultCacheKey: await resultCacheKey({
        functionPath: fn,
        argsKey: canonicalJson(subscription.args),
        identity,
        schemaHash: storeSchema.hash ?? "local",
        moduleGraphHash,
      }),
    };
  };

  const emitRemoteError = (error: unknown): void => {
    const at = getTimerTime();
    emit({ at, attempt: 0, error: errorMessage(error), status: "error", type: "remote" });
  };
  const describeWatcher = (watcher: Watcher, identity?: string) =>
    subscriptionDescriptor(watcher, identity).catch((error: unknown) => {
      emitRemoteError(error);
      return undefined;
    });

  const remoteScopeIsIdle = (): boolean =>
    !remoteEnabled &&
    remoteScopeKey === null &&
    ![...watchers.values()].some((watcher) => watcher.remoteScope());

  const publishRemoteScopeOnce = async (): Promise<void> => {
    const remote = store.remote;
    if (remote === undefined || remoteScopeIsIdle()) return;
    const scopeWrite = remote.scope.write.bind(remote.scope);
    const version = ++remoteScopeVersion;
    try {
      const scopeWatchers = [...watchers.values()].filter((watcher) => watcher.remoteScope());
      const identity = await currentIdentityKey();
      const resolved = await Promise.all(
        scopeWatchers.map((watcher) => describeWatcher(watcher, identity)),
      );
      if (version !== remoteScopeVersion) return;
      const unique = new Map<string, NonNullable<(typeof resolved)[number]>>();
      for (const subscription of resolved) {
        if (subscription === undefined) continue;
        unique.set(canonicalJson(subscription), subscription);
      }
      const scope: RemoteScope = { subscriptions: [...unique.values()].sort(compareSubscription) };
      const key = canonicalJson(scope);
      if (key === remoteScopeKey) return;
      const previousKey = remoteScopeKey;
      remoteScopeKey = key;
      await scopeWrite(scope).catch((error) => {
        if (remoteScopeKey === key) remoteScopeKey = previousKey;
        emitRemoteError(error);
      });
    } catch (error) {
      if (version !== remoteScopeVersion) return;
      emitRemoteError(error);
    }
  };

  const publishRemoteScope = (): Promise<void> => {
    if (remoteScopePublish) {
      remoteScopeQueued = true;
      return remoteScopePublish;
    }
    const drain = async (): Promise<void> => {
      do {
        remoteScopeQueued = false;
        await publishRemoteScopeOnce();
      } while (remoteScopeQueued);
    };
    const publish = drain().finally(() => {
      if (remoteScopePublish === publish) remoteScopePublish = null;
    });
    remoteScopePublish = publish;
    return publish;
  };

  const serveWatch = async (
    watcher: Watcher,
    value: unknown,
    authority: ReadAuthority | undefined,
  ): Promise<{ value: unknown; cache: boolean }> => {
    if (authority === undefined) return { value, cache: false };
    if (watcher.coveredMemo !== undefined && !authority.foreign && authority.misses.size === 0) {
      return { value, cache: false };
    }
    const key = (await describeWatcher(watcher))?.resultCacheKey;
    const entry = key === undefined ? undefined : await store.result?.read(key);
    if (!entry) {
      if (authority.foreign || authority.misses.size > 0) {
        cacheCounters.foreignEvaluations += 1;
        cacheCounters.cacheMisses += 1;
      }
      return { value, cache: false };
    }
    const disclosure = await readDisclosure(entry, store);
    const foreign =
      authority.foreign || [...authority.misses].some((id) => !disclosure.deletedMembers.has(id));
    if (foreign) cacheCounters.foreignEvaluations += 1;
    watcher.coveredMemo =
      disclosure.members.size > 0 && disclosure.covered ? entry.skeletonHash : undefined;
    const outputIds = collectVisibleDocIds(value);
    const stands = disclosure.covered ? outputAgrees : hasLocalOptimism;
    const defer = foreign || !(await stands(disclosure, outputIds, store, crdtFieldsByTable));
    if (!defer) return { value, cache: false };
    cacheCounters.cacheEntries.add(entry.key);
    cacheCounters.cacheServes += 1;
    try {
      const resolved = resolveFunctionAddress(watcher.ref, rootScope);
      const watched = await resolveFunction(resolved.scope, resolved.name);
      const reconstructed = await reconstruct(entry, store, {
        tables: replicatedTables,
        returns: watched.returns ?? watched.returnsJson,
      });
      watcher.unresolved = undefined;
      return { value: reconstructed, cache: true };
    } catch (error) {
      if (error instanceof UnattributableIdError) return { value, cache: false };
      if (!gateDesyncReport(watcher, entry)) return { value, cache: false };
      emit({
        at: getTimerTime(),
        attempt: 0,
        error: `EMBEDDED_DESYNC: ${errorMessage(error)}`,
        status: "error",
        type: "remote",
      });
      return { value, cache: false };
    }
  };

  const emitCacheServe = (tables: Set<InvalidationKey>): void => {
    emit({
      at: getTimerTime(),
      changedTables: [...tables],
      deletes: [],
      source: "cache",
      type: "data",
      docWrites: [],
    });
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
    scheduleNotify({ dataOnlyDocIds: new Map(), tables });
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
      return enqueueMutation(() =>
        runSpan("runtime.devtools", () => devtoolsInspector.handle(request)),
      );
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
      void rerunResultWatchers(keys);
    },
    remote: {
      identity: {
        read: async () => enqueueMutation(async () => await store.remote?.identity()),
      },
      scope: {
        write: publishRemoteScope,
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
      const detached = normalizeCopy(args) as Record<string, unknown>;
      const key = watchKey(functionName(ref), { ...detached, __auth: options.auth ?? null });
      const subscriber: Subscriber = { callback, onError };
      const remoteScope = remoteScopePredicate(options.remoteScope, remoteEnabled);
      let watcher = watchers.get(key);
      if (watcher) {
        watcher.subscribers.add(subscriber);
        if (watcher.last) {
          queueMicrotask(() => {
            if (!watcher?.subscribers.has(subscriber)) return;
            const last = watcher.last;
            if (!last) return;
            if (last.kind === "value") callSafely(() => subscriber.callback(last.value));
            else if (subscriber.onError) callSafely(() => subscriber.onError?.(last.error));
          });
        }
      } else {
        watcher = {
          key,
          ref,
          args: detached,
          options,
          remoteScope,
          subscribers: new Set([subscriber]),
          tables: new Set(),
          pendingTables: null,
          dirty: false,
          missed: false,
          last: undefined,
          coveredMemo: undefined,
          readDocIds: new Set(),
        };
        watchers.set(key, watcher);
        rerun(watcher);
      }
      return () => {
        watcher.subscribers.delete(subscriber);
        if (!watcher.subscribers.size) {
          watchers.delete(key);
          void deleteWatchResult(watcher);
          void publishRemoteScope();
        }
      };
    },
  };

  async function rerunResultWatchers(keys: string[]): Promise<void> {
    if (!keys.length) return;
    const wanted = new Set(keys);
    const remoteWatchers = [...watchers.values()].filter((watcher) => watcher.remoteScope());
    if (!remoteWatchers.length) return;
    const identity = await currentIdentityKey();
    await Promise.all(
      remoteWatchers.map(async (watcher) => {
        if (!watchers.has(watcher.key)) return;
        const key = (await describeWatcher(watcher, identity))?.resultCacheKey;
        if (key !== undefined && wanted.has(key)) rerun(watcher);
      }),
    );
  }

  async function deleteWatchResult(watcher: Watcher): Promise<void> {
    if (store.remote === undefined || !watcher.remoteScope() || store.result === undefined) {
      return;
    }
    try {
      const identity = await currentIdentityKey();
      const key = (await subscriptionDescriptor(watcher, identity))?.resultCacheKey;
      if (key === undefined || watchers.has(watcher.key)) return;
      const live = await Promise.all(
        [...watchers.values()].map(async (other) =>
          other.remoteScope()
            ? (await subscriptionDescriptor(other, identity))?.resultCacheKey
            : undefined,
        ),
      );
      if (live.includes(key)) return;
      await store.result.delete(key);
    } catch {}
  }
}

function authService(auth: UserIdentity | null): {
  getUserIdentity(): Promise<UserIdentity | null>;
} {
  return {
    async getUserIdentity() {
      return auth;
    },
  };
}

interface Subscriber {
  callback: OnUpdateCallback;
  onError: OnUpdateErrorCallback | undefined;
}

interface Watcher {
  key: string;
  ref: FunctionReference;
  args: Record<string, unknown>;
  options: RunOptions;
  remoteScope: () => boolean;
  subscribers: Set<Subscriber>;
  tables: Set<InvalidationKey>;
  pendingTables: Set<InvalidationKey> | null;
  dirty: boolean;
  missed: boolean;
  last: { kind: "value"; value: unknown } | { kind: "error"; error: unknown } | undefined;
  coveredMemo: string | undefined;
  unresolved?: { key: string; skeletonHash: string; reported: boolean };
  readDocIds: Set<string>;
}

function remoteScopePredicate(
  remoteScope: RunOptions["remoteScope"],
  hosted: boolean,
): () => boolean {
  if (typeof remoteScope === "function") return remoteScope;
  return () => remoteScope ?? hosted;
}

function emptyPendingNotification(): PendingNotification {
  return { dataOnlyDocIds: new Map(), tables: new Set() };
}

function isPendingNotificationEmpty(notification: PendingNotification): boolean {
  return notification.tables.size === 0 && notification.dataOnlyDocIds.size === 0;
}

function mergePendingNotification(target: PendingNotification, source: PendingNotification): void {
  for (const table of source.tables) {
    target.tables.add(table);
    target.dataOnlyDocIds.delete(table);
  }
  for (const [table, ids] of source.dataOnlyDocIds) {
    if (target.tables.has(table)) continue;
    let targetIds = target.dataOnlyDocIds.get(table);
    if (!targetIds) {
      targetIds = new Set<string>();
      target.dataOnlyDocIds.set(table, targetIds);
    }
    for (const id of ids) targetIds.add(id);
  }
}

function isWatcherInvalidated(watcher: Watcher, notification: PendingNotification): boolean {
  const readTables = watcher.pendingTables ?? watcher.tables;
  if (intersects(readTables, notification.tables)) return true;
  for (const [table, ids] of notification.dataOnlyDocIds) {
    if (!readTables.has(table)) continue;
    if (watcher.pendingTables) return true;
    for (const id of ids) {
      if (watcher.readDocIds.has(id)) return true;
    }
  }
  return false;
}

function changedDocIdsForWatcher(
  watcher: Watcher,
  notification: PendingNotification | undefined,
): Set<string> | undefined {
  if (notification === undefined || watcher.dirty) return undefined;
  const readTables = watcher.tables;
  if (intersects(readTables, notification.tables)) return undefined;
  let changed: Set<string> | undefined;
  for (const [table, ids] of notification.dataOnlyDocIds) {
    if (!readTables.has(table)) continue;
    for (const id of ids) {
      if (!watcher.readDocIds.has(id)) continue;
      changed ??= new Set();
      changed.add(id);
    }
  }
  return changed;
}

function intersects(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  for (const value of a) if (b.has(value)) return true;
  return false;
}

function scopedTracker(
  scope: RuntimeScope,
  tracker: ReadTracker | undefined,
): ReadTracker | undefined {
  if (!tracker) return undefined;
  return {
    doc: (id) => tracker.doc?.(id),
    table: (table) => tracker.table(invalidationKey(scope.instancePath, table)),
    range: (range, members, memberHashes, membersHash, version) =>
      tracker.range?.(range, members, memberHashes, membersHash, version),
    point: (base) => tracker.point?.(base),
    ...(tracker.authority === undefined ? {} : { authority: tracker.authority }),
  };
}

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}

function runQueuedTask<T>(task: () => Promise<T>): Promise<T> {
  try {
    return task();
  } catch (error) {
    return Promise.reject(error);
  }
}

async function validateRevisionCreate(
  db: DatabaseReader<GenericDataModel>,
  args: Record<string, unknown>,
): Promise<void> {
  const current = await revisionCurrent(db, args);
  const expected: RevisionRestoreExpectation = {
    table: String(args.table),
    rowId: String(args.rowId),
    deleted: args.deleted === true,
    ...(args.deleted === true ? {} : { value: args.value as Record<string, unknown> }),
  };
  if (
    current.deleted !== expected.deleted ||
    (!expected.deleted && !equals(current.value, expected.value))
  ) {
    throw new Error("rev.create must match the document visible in the current transaction.");
  }
}

async function revisionCurrent(
  db: DatabaseReader<GenericDataModel>,
  args: Record<string, unknown>,
): Promise<RevisionRestoreExpectation> {
  const table = String(args.table);
  const rowId = String(args.rowId);
  const current = (await db.get(table as never, rowId as never)) as Record<string, unknown> | null;
  return current === null
    ? { table, rowId, deleted: true }
    : { table, rowId, deleted: false, value: documentValue(current) };
}

function documentValue(document: Record<string, unknown>): Record<string, unknown> {
  const { _id, _creationTime, ...value } = document;
  return value;
}

function collectVisibleDocIds(value: unknown): Set<string> {
  const out = new Set<string>();
  const seen = new WeakSet<object>();
  const walk = (entry: unknown): void => {
    if (entry === null || typeof entry !== "object") return;
    if (seen.has(entry)) return;
    seen.add(entry);
    if (Array.isArray(entry)) {
      for (const item of entry) walk(item);
      return;
    }
    const record = entry as Record<string, unknown>;
    if (typeof record._id === "string") out.add(record._id);
    for (const item of Object.values(record)) walk(item);
  };
  walk(value);
  return out;
}
