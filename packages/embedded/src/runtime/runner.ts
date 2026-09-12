import { readPointer } from "../lib/pointer";
import type { GenericDataModel, UserIdentity } from "convex/server";
import { convexToJson } from "convex/values";
import type { GenericValidator, PropertyValidators, Value, ValidatorJSON } from "convex/values";
import type {
  CommitOptions,
  CrdtEffectPage,
  CrdtRevisionSnapshot,
  DirtyHeadDebug,
  OneDocWriteCommit,
  RemoteIdentity,
  RemoteMutationSettlement,
  RemoteScope,
  RemoteSubscription,
  RuntimeStorageWriter,
  ScheduledFunctionKind,
  ScheduledJob,
  StoreSchema,
  TableDef,
  WriteBatch,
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
import { canonicalJson, hashValue, resultCacheKey } from "../lib/hash";
import {
  validatorIdReferences,
  validatorIdValues,
  type ValidatorIdReference,
  type ValidatorIdValue,
} from "../schema/id";
import { EmbeddedUnsupportedError, errorMessage } from "../lib/error";
import { isLocalFunction, stampLocal } from "../local/internal";
import { normalizeMutationResult } from "../contract/result";
import { embeddedComponentModules } from "../component/local";
import { embeddedComponentStoreSchema } from "../schema/define";
import { isLocalIdShape, tableFromId } from "./doc";
import {
  assertValueWalk,
  cloneTree,
  decode,
  decodeError,
  encode,
  encodeError,
  equals,
  normalizeCopy,
} from "./codec";
import { assertNoPendingCommitTs, hasPendingCommitTs, pendingCommitTsRead } from "./pending";
import { compareSubscription, hostedPullArgs, jsonPointerSlot } from "./subscription";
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
import {
  createReader,
  createWriter,
  hostedToLocal,
  toSchema,
  type DatabaseReader,
  type Schema,
} from "./database";
import {
  batchInvalidationKeys,
  invalidationKey,
  namespaceBatch,
  namespaceStore,
  ROOT_INSTANCE,
  type ComponentInstancePath,
} from "./components";
import type { FunctionPlacement, FunctionReference, RegisteredFunction } from "./functions";
import { createLedgerReader } from "./ledger";
import type { RunnerMode } from "../storage/candidate";
import type { BaseVersion, ReadBound, ReadTracker } from "./query";
import { validateFields, validateJson, validateValue } from "./validate";
import { emitCommit, emitDeletes } from "./emit";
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
import { fullStore, functionName, type RuntimeCalls, type ServiceStore } from "./service";
import { CURRENT_WIRE_CONTRACT_ID, EMBEDDED_UNAUTHENTICATED_IDENTITY_KEY } from "../contract/wire";

export type ModuleMap = Record<string, ModuleEntry>;

export type ModuleExports = Record<string, unknown>;

export type ModuleEntry = ModuleExports | (() => Promise<ModuleExports>);

export type LocalModuleMap = Record<string, () => Promise<unknown>>;

export const LOCAL_FUNCTION_PREFIX = "local/";

export const LOCAL_UNCONFIGURED_ERROR =
  "No local directory is configured; pass the local option to the bundler adapter.";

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

export type RuntimeFunctionManifest = Record<
  string,
  Record<
    string,
    {
      kind: "query" | "mutation" | "action";
      placement: "replicated" | "remote";
      visibility: "public" | "internal";
    }
  >
>;

export interface RunnerDevtoolsTable {
  name: string;
  rowCount: number;
  system: boolean;
}

export interface RunnerDevtoolsRows {
  cursor: string | null;
  isDone: boolean;
  rows: Record<string, unknown>[];
  table: string;
}

export interface RunnerDevtoolsSchemaTable {
  indexes: Array<{ fields: string[]; name: string }>;
  name: string;
}

/** Whether the CRDT effect page behind the tail and local counts was read in full. */
export type RunnerDevtoolsCrdtEffectRead =
  | { status: "complete" }
  | { status: "truncated" }
  | { status: "unavailable"; error: string };

export interface RunnerDevtoolsCrdtField {
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "doc" | "set";
  epoch: number;
  version: number;
  acceptedCursor?: string;
  checkpoint?: { bytes?: number; createdTime?: number; hash: string; throughCursor?: string };
  /**
   * When `unavailable` the counts below are zero because the page was never observed, not because
   * it is empty.
   */
  effectRead: RunnerDevtoolsCrdtEffectRead;
  tail: number;
  tailBytes: number;
  pending: number;
  rejected: number;
}

export interface RunnerDevtoolsStorage {
  dirtyHeads: DirtyHeadDebug[];
  files: Record<string, unknown>[];
  idMappings: Record<string, unknown>[];
  projections: Record<string, unknown>[];
  uploads: Record<string, unknown>[];
}

export interface RunnerDevtoolsScheduler {
  jobs: ScheduledJob[];
}

export interface RunnerDevtoolsFunctionArg {
  name: string;
  optional: boolean;
  placeholder: unknown;
  type: string;
}

export interface RunnerDevtoolsFunction {
  args: RunnerDevtoolsFunctionArg[];
  kind: "query" | "mutation" | "action";
  module: string;
  name: string;
  path: string;
  visibility: "public" | "internal";
}

export interface RunnerDevtoolsRuntime {
  role: string;
  tableCount: number;
  cacheEntries?: number;
  cacheServes?: number;
  cacheMisses?: number;
  foreignEvaluations?: number;
}

export interface RunnerDevtoolsSnapshot {
  crdt: RunnerDevtoolsCrdtField[];
  data: RunnerDevtoolsTable[];
  functions: RunnerDevtoolsFunction[];
  runtime: RunnerDevtoolsRuntime;
  scheduler: RunnerDevtoolsScheduler;
  schema: RunnerDevtoolsSchemaTable[];
  storage: RunnerDevtoolsStorage;
}

export type RunnerDevtoolsRequest =
  | { kind: "snapshot" }
  | { cursor?: string | null; kind: "listRows"; limit?: number; table: string }
  | { fields: Record<string, unknown>; id: string; kind: "patchDocument"; table: string }
  | { id: string; kind: "deleteDocument"; table: string }
  | { kind: "clearData" };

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

interface RuntimeScope {
  instancePath: ComponentInstancePath;
  modules: ModuleMap;
  schema: Schema;
}

interface ScopedMutationTransaction {
  oneDocWrite(): OneDocWriteCommit | undefined;
  revisionRestore(expectation: RevisionRestoreExpectation): void;
  restore(snapshot: ScopedMutationSnapshot): void;
  snapshot(): ScopedMutationSnapshot;
  toBatch(watching?: boolean): ScopedMutationBatch;
  validateRevisionRestores(): Promise<void>;
  writer(scope: RuntimeScope): ReturnType<typeof createWriter>;
}

interface RevisionRestoreExpectation {
  deleted: boolean;
  rowId: string;
  table: string;
  value?: Record<string, unknown>;
}

interface ScopedMutationBatch {
  batch: WriteBatch;
  dataOnlyDocIds?: Map<InvalidationKey, Set<string>>;
  rootBatch: WriteBatch;
  touchedKeys: string[];
}

interface ScopedMutationSnapshot {
  revisionRestores: number;
  writers: Map<ComponentInstancePath, ReturnType<ReturnType<typeof createWriter>["snapshot"]>>;
}

interface PendingNotification {
  dataOnlyDocIds: Map<InvalidationKey, Set<string>>;
  tables: Set<InvalidationKey>;
}

type ReadWitness =
  | {
      kind: "point";
      table: string;
      rowId: string;
      plainHash: string;
      crdt: Extract<BaseVersion, { id: string }>["crdt"];
    }
  | {
      kind: "range";
      table: string;
      index: string;
      equality: Extract<BaseVersion, { index: string }>["equality"];
      limit?: number;
      lower?: ReadBound;
      upper?: ReadBound;
      order: "asc" | "desc";
      membersHash: string;
      members: string[];
      memberHashes: string[];
    };

function readWitness(base: BaseVersion): ReadWitness {
  if ("id" in base) {
    return {
      kind: "point",
      table: base.table,
      rowId: base.id,
      plainHash: base.contentHash,
      crdt: base.crdt,
    };
  }
  return {
    kind: "range",
    table: base.table,
    index: base.index,
    equality: base.equality,
    limit: base.limit,
    lower: base.lower,
    upper: base.upper,
    order: base.order,
    membersHash: base.membersHash,
    members: base.members,
    memberHashes: base.memberHashes,
  };
}

async function resultHash(
  store: RuntimeStorageWriter,
  fn: RunnableFunction,
  args: unknown,
  value: unknown,
  mutationId: string,
  freshIds: Array<{ table: string; id: string }>,
  schedules: string[],
  uploads: string[],
  crdtFields: ReadonlyMap<string, ReadonlySet<string>>,
): Promise<string> {
  const inserts = freshIds.map((fresh, ordinal) => ({ ...fresh, ordinal }));
  const inserted = new Set(freshIds.map((fresh) => fresh.id));
  const references = validatorIdReferences(fn.returns ?? fn.returnsJson, value);
  const hostedIds: Record<string, string> = {};
  for (const reference of references) {
    const id = pointerRead(value, reference);
    if (id === undefined || inserted.has(id)) continue;
    const mapping = await store.id.read(reference.table, id);
    if (mapping?.mapping === "mapped") hostedIds[reference.path] = mapping.convexId;
  }
  return await hashValue(
    normalizeMutationResult(
      value,
      mutationId,
      inserts,
      schedules,
      uploads,
      references,
      hostedIds,
      crdtFields,
      validatorIdValues(fn.args ?? fn.argsJson, args),
    ),
  );
}

function pointerRead(value: unknown, reference: ValidatorIdReference): string | undefined {
  const current = readPointer(value, reference.path);
  return typeof current === "string" ? current : undefined;
}

function wireAfterImage(table: TableDef | undefined, data: Record<string, unknown>): unknown {
  const omitted = [
    ...(table?.crdtFields ?? []).map(({ field }) => field),
    ...(table?.localFields ?? []).map(({ field }) => field),
  ];
  if (omitted.length === 0) return convexToJson(data as Value);
  const projected = { ...data };
  for (const field of omitted) deleteFieldPath(projected, field.split("."));
  return convexToJson(projected as Value);
}

function deleteFieldPath(value: Record<string, unknown>, [head, ...tail]: readonly string[]): void {
  if (head === undefined) return;
  if (tail.length === 0) {
    delete value[head];
    return;
  }
  const child = value[head];
  if (typeof child === "object" && child !== null && !Array.isArray(child)) {
    const branch = { ...(child as Record<string, unknown>) };
    deleteFieldPath(branch, tail);
    value[head] = branch;
  }
}

function afterImages(
  batch: WriteBatch,
  tables: ReadonlyMap<string, TableDef>,
): Array<
  | {
      content: "value";
      table: string;
      rowId: string;
      value: unknown;
      creationTime: number;
    }
  | { content: "deleted"; table: string; rowId: string }
> {
  const candidates = new Map<
    string,
    | {
        content: "value";
        table: string;
        rowId: string;
        value: unknown;
        creationTime: number;
      }
    | { content: "deleted"; table: string; rowId: string }
  >();
  const crdtOnly = new Set((batch.crdtOnlyIds ?? []).map((row) => `${row.table}\u0000${row.id}`));
  for (const docWrite of batch.docWrites) {
    if (crdtOnly.has(`${docWrite.table}\u0000${docWrite.id}`)) continue;
    candidates.set(`${docWrite.table}\u0000${docWrite.id}`, {
      content: "value",
      table: docWrite.table,
      rowId: docWrite.id,
      value: wireAfterImage(tables.get(docWrite.table), docWrite.data),
      creationTime: docWrite.creationTime,
    });
  }
  for (const deleted of batch.deletes) {
    candidates.set(`${deleted.table}\u0000${deleted.id}`, {
      content: "deleted",
      table: deleted.table,
      rowId: deleted.id,
    });
  }
  return Array.from(candidates.values());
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
  const moduleCache = new Map<string, Promise<ModuleExports>>();
  const functionCache = new Map<string, Promise<RunnableFunction>>();
  const localFunctions = new Map<string, RunnableFunction>();
  const localConfigured = Object.keys(options.localModules ?? {}).length > 0;
  const localReady = options.localModules
    ? ingestLocalModules(options.localModules, localFunctions, runnerMode)
    : undefined;
  if (localReady) void localReady.catch(() => undefined);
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

  const resolveFunction = async (scope: RuntimeScope, name: string): Promise<RunnableFunction> => {
    if (!name.startsWith(LOCAL_FUNCTION_PREFIX) || scope.instancePath !== ROOT_INSTANCE) {
      return await loadFunction(
        scope.modules,
        moduleCache,
        functionCache,
        scope.instancePath,
        name,
      );
    }
    if (localReady) await localReady;
    const local = localFunctions.get(name);
    if (!local) {
      throw new Error(
        localConfigured
          ? `${name} is not registered under the configured local directories.`
          : LOCAL_UNCONFIGURED_ERROR,
      );
    }
    return local;
  };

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

  const createMutationTransaction = (
    placement: "replicated" | "local",
    readSetTracker?: ReadTracker,
  ): ScopedMutationTransaction => {
    const writers = new Map<ComponentInstancePath, ReturnType<typeof createWriter>>();
    const revisionRestores: RevisionRestoreExpectation[] = [];
    const writer = (scope: RuntimeScope): ReturnType<typeof createWriter> => {
      let existing = writers.get(scope.instancePath);
      if (!existing) {
        existing = createWriter<GenericDataModel>(
          namespaceStore(store, scope.instancePath),
          scope.schema,
          scope.instancePath === ROOT_INSTANCE ? readSetTracker : undefined,
          placement === "local" ? "device" : "replicated",
        );
        writers.set(scope.instancePath, existing);
      }
      return existing;
    };
    return {
      oneDocWrite() {
        if (writers.size !== 1) return undefined;
        return writers.get(ROOT_INSTANCE)?.oneDocWrite();
      },
      revisionRestore(expectation) {
        revisionRestores.push(expectation);
      },
      restore(snapshot) {
        for (const instancePath of writers.keys()) {
          if (!snapshot.writers.has(instancePath)) writers.delete(instancePath);
        }
        for (const [instancePath, writerSnapshot] of snapshot.writers) {
          writers.get(instancePath)?.restore(writerSnapshot);
        }
        revisionRestores.length = snapshot.revisionRestores;
      },
      snapshot() {
        return {
          revisionRestores: revisionRestores.length,
          writers: new Map([...writers].map(([instancePath, w]) => [instancePath, w.snapshot()])),
        };
      },
      toBatch(watching = false) {
        if (writers.size === 1) {
          const rootWriter = writers.get(ROOT_INSTANCE);
          if (rootWriter) {
            const batch = rootWriter.toBatch();
            return {
              batch,
              dataOnlyDocIds: watching ? rootBatchDataOnlyDocIds(batch) : undefined,
              rootBatch: batch,
              touchedKeys: watching ? rootBatchInvalidationKeys(batch) : [],
            };
          }
        }
        const touchedKeys = new Set<string>();
        const crdtOps: NonNullable<WriteBatch["crdtOps"]> = [];
        const crdtOnlyIds: NonNullable<WriteBatch["crdtOnlyIds"]> = [];
        const crdtRestores: NonNullable<WriteBatch["crdtRestores"]> = [];
        const docWrites: WriteBatch["docWrites"] = [];
        const deletes: WriteBatch["deletes"] = [];
        const freshIds: NonNullable<WriteBatch["freshIds"]> = [];
        const dataOnlyIds: NonNullable<WriteBatch["dataOnlyIds"]> = [];
        const idMappings: NonNullable<WriteBatch["idMappings"]> = [];
        const localFieldWrites: NonNullable<WriteBatch["localFieldWrites"]> = [];
        const localFieldDeletes: NonNullable<WriteBatch["localFieldDeletes"]> = [];
        let pendingCommitTs = false;
        let rootBatch: WriteBatch = { deletes: [], docWrites: [] };
        for (const [instancePath, w] of writers) {
          const batch = w.toBatch();
          pendingCommitTs ||= batch.pendingCommitTs === true;
          if (instancePath === ROOT_INSTANCE) rootBatch = batch;
          if (watching) {
            for (const key of batchInvalidationKeys(instancePath, batch)) touchedKeys.add(key);
          }
          const namespaced = namespaceBatch(instancePath, batch);
          docWrites.push(...namespaced.docWrites);
          deletes.push(...namespaced.deletes);
          crdtOps.push(...(namespaced.crdtOps ?? []));
          crdtOnlyIds.push(...(namespaced.crdtOnlyIds ?? []));
          crdtRestores.push(...(namespaced.crdtRestores ?? []));
          freshIds.push(...(namespaced.freshIds ?? []));
          dataOnlyIds.push(...(namespaced.dataOnlyIds ?? []));
          idMappings.push(...(namespaced.idMappings ?? []));
          localFieldWrites.push(...(namespaced.localFieldWrites ?? []));
          localFieldDeletes.push(...(namespaced.localFieldDeletes ?? []));
        }
        return {
          batch: {
            crdtOnlyIds,
            crdtOps,
            crdtRestores,
            dataOnlyIds,
            deletes,
            freshIds,
            idMappings,
            localFieldWrites,
            localFieldDeletes,
            docWrites,
            pendingCommitTs,
          },
          rootBatch,
          touchedKeys: watching ? [...touchedKeys] : [],
        };
      },
      async validateRevisionRestores() {
        if (revisionRestores.length === 0) return;
        const db = writer(rootScope).db;
        for (const expectation of revisionRestores) {
          const current = (await db.get(
            expectation.table as never,
            expectation.rowId as never,
          )) as Record<string, unknown> | null;
          if (expectation.deleted) {
            if (current !== null) {
              throw new Error("rev.restore must be followed by the matching document delete.");
            }
            continue;
          }
          if (current === null || !equals(documentValue(current), expectation.value)) {
            throw new Error("rev.restore must be followed by the matching document replace.");
          }
        }
      },
      writer,
    };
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
      deleteDoc,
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
      return enqueueMutation(() => runSpan("runtime.devtools", () => handleDevtools(request)));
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

  async function handleDevtools(request: RunnerDevtoolsRequest): Promise<unknown> {
    switch (request.kind) {
      case "snapshot":
        return devtoolsSnapshot();
      case "listRows":
        return devtoolsRows(request.table, request.cursor ?? null, request.limit);
      case "patchDocument":
        return devtoolsPatch(request.table, request.id, request.fields);
      case "deleteDocument":
        return devtoolsDelete(request.table, request.id);
      case "clearData":
        return devtoolsClear();
    }
  }

  async function devtoolsSnapshot(): Promise<RunnerDevtoolsSnapshot> {
    const service = fullStore(store);
    const [tables, storage, jobs, functions, crdt] = await Promise.all([
      Promise.all(
        storeSchema.tables.map(async (table) => ({
          name: table.name,
          rowCount: await tableRowCount(table.name),
          system: false,
        })),
      ),
      devtoolsStorage(),
      service.schedule?.read() ?? Promise.resolve([]),
      devtoolsFunctions(),
      devtoolsCrdt(),
    ]);
    return {
      crdt,
      data: [
        ...tables,
        { name: "_storage", rowCount: storage.files.length, system: true },
        { name: "_id_mappings", rowCount: storage.idMappings.length, system: true },
        { name: "_pending_uploads", rowCount: storage.uploads.length, system: true },
        { name: "_scheduled_jobs", rowCount: jobs.length, system: true },
      ],
      functions,
      runtime: {
        role: "runtime",
        tableCount: storeSchema.tables.length,
        cacheEntries: cacheCounters.cacheEntries.size,
        cacheServes: cacheCounters.cacheServes,
        cacheMisses: cacheCounters.cacheMisses,
        foreignEvaluations: cacheCounters.foreignEvaluations,
      },
      scheduler: { jobs },
      schema: storeSchema.tables.map((table) => ({
        indexes: table.indexes.map((index) => ({ fields: [...index.fields], name: index.name })),
        name: table.name,
      })),
      storage,
    };
  }

  async function devtoolsFunctions(): Promise<RunnerDevtoolsFunction[]> {
    const entries = await Promise.all(
      Object.keys(modules).flatMap((moduleId) => {
        if (isSystemModuleId(moduleId)) return [];
        return [
          (async () => {
            const module = await loadModule(modules, moduleCache, ROOT_INSTANCE, moduleId);
            return Object.entries(module).flatMap(([name, value]) => {
              const fn = toRunnable(value);
              if (!fn) return [];
              return [
                {
                  args: devtoolsFunctionArgs(fn),
                  kind: fn.kind,
                  module: moduleId,
                  name,
                  path: name === "default" ? moduleId : `${moduleId}:${name}`,
                  visibility: fn.visibility,
                },
              ];
            });
          })(),
        ];
      }),
    );
    return entries.flat().sort((left, right) => left.path.localeCompare(right.path));
  }

  function devtoolsFunctionArgs(fn: RunnableFunction): RunnerDevtoolsFunctionArg[] {
    if (fn.args) {
      return Object.entries(fn.args).map(([name, validator]) => {
        const meta = validator as unknown as {
          isOptional?: string;
          json?: ValidatorJSON;
          kind?: string;
        };
        const json = meta.json ?? ({ type: meta.kind ?? "unknown" } as ValidatorJSON);
        return {
          name,
          optional: meta.isOptional === "optional",
          placeholder: placeholderForValidator(json),
          type: formatValidator(json),
        };
      });
    }
    return argsFromJson(fn.argsJson);
  }

  function argsFromJson(args: ValidatorJSON | undefined): RunnerDevtoolsFunctionArg[] {
    const record = asRecord(args);
    if (record?.type !== "object") return [];
    const fields = asRecord(record.value);
    if (!fields) return [];
    return Object.entries(fields).flatMap(([name, field]) => {
      const fieldRecord = asRecord(field);
      const fieldType = fieldRecord?.fieldType as ValidatorJSON | undefined;
      if (!fieldRecord || !fieldType) return [];
      return [
        {
          name,
          optional: fieldRecord.optional === true,
          placeholder: placeholderForValidator(fieldType),
          type: formatValidator(fieldType),
        },
      ];
    });
  }

  async function devtoolsRows(
    table: string,
    cursor: string | null,
    limit: number | undefined,
  ): Promise<RunnerDevtoolsRows> {
    const pageSize = clampPageSize(limit);
    if (rootScope.schema.has(table)) {
      const page = await store.doc.page.read({
        cursor: cursor ?? undefined,
        order: "asc",
        pageSize,
        table,
      });
      return {
        cursor: page.cursor,
        isDone: page.cursor === null,
        rows: page.docs.map((doc) => normalizeCopy(doc) as Record<string, unknown>),
        table,
      };
    }
    const snapshot = await devtoolsSnapshot();
    const rows =
      table === "_storage"
        ? snapshot.storage.files
        : table === "_id_mappings"
          ? snapshot.storage.idMappings
          : table === "_pending_uploads"
            ? snapshot.storage.uploads
            : table === "_scheduled_jobs"
              ? snapshot.scheduler.jobs.map((job) => normalizeCopy(job) as Record<string, unknown>)
              : undefined;
    if (!rows) throw new Error(`unknown table: ${table}`);
    return pageRows(table, rows, cursor, pageSize);
  }

  async function devtoolsPatch(
    table: string,
    id: string,
    fields: Record<string, unknown>,
  ): Promise<void> {
    if (!rootScope.schema.has(table))
      throw new Error(`devtools patch only supports app table rows: ${table}`);
    if ("_id" in fields || "_creationTime" in fields) {
      throw new Error("devtools patch cannot change system fields.");
    }
    const root = createWriter<GenericDataModel>(
      store,
      rootScope.schema,
      undefined,
      rootScope.schema.get(table)?.placement === "device" ? "device" : "replicated",
    );
    await root.db.patch(table as never, id as never, normalizeCopy(fields) as never);
    await commitDirectWrite(table, root.toBatch());
  }

  async function devtoolsDelete(table: string, id: string): Promise<void> {
    if (!rootScope.schema.has(table)) {
      throw new Error(`devtools delete only supports app table rows: ${table}`);
    }
    await deleteDoc(table, id);
  }

  async function deleteDoc(table: string, id: string): Promise<void> {
    if (!rootScope.schema.has(table)) {
      throw new Error(`document delete only supports app table rows: ${table}`);
    }
    const root = createWriter<GenericDataModel>(
      store,
      rootScope.schema,
      undefined,
      rootScope.schema.get(table)?.placement === "device" ? "device" : "replicated",
    );
    if ((await root.db.get(table as never, id as never)) === null) return;
    await root.db.delete(table as never, id as never);
    await commitDirectWrite(table, root.toBatch());
  }

  async function commitDirectWrite(table: string, batch: WriteBatch): Promise<void> {
    const commit = await runSpan("storage.commit", () =>
      store.commit(
        batch,
        rootScope.schema.get(table)?.placement === "device"
          ? { changes: "omit", source: "device" }
          : { changes: "omit", mutation: "none", source: "local" },
      ),
    );
    if (hasEventListeners()) emitCommit(emit, commit, batch, "local");
    scheduleNotify({ dataOnlyDocIds: new Map(), tables: new Set(commit.changedTables) });
  }

  async function devtoolsClear(): Promise<void> {
    const service = fullStore(store);
    if (!service.clear) {
      throw new Error("Convex embedded runtime storage backend does not support clearing data.");
    }
    const deletes = await clearDeletes(store, storeSchema);
    await service.clear();
    emitDeletes(emit, deletes, "local");
    scheduleNotify({ dataOnlyDocIds: new Map(), tables: allTables });
  }

  async function tableRowCount(table: string): Promise<number> {
    const exact = await store.doc.count.read({ table });
    if (exact !== null) return exact;
    let cursor: string | undefined;
    let count = 0;
    do {
      const page = await store.key.page.read({ cursor, order: "asc", pageSize: 1024, table });
      count += page.ids.length;
      cursor = page.cursor ?? undefined;
    } while (cursor);
    return count;
  }

  async function devtoolsStorage(): Promise<RunnerDevtoolsStorage> {
    const service = fullStore(store);
    const idMappings: Record<string, unknown>[] = [];
    const mapped = storeSchema.tables
      .filter((def) => def.placement === "replicated")
      .map((def) => def.name);
    for (const table of [...mapped, "_storage"]) {
      for (const mapping of await service.id.page.read(table)) {
        idMappings.push(normalizeCopy(mapping) as Record<string, unknown>);
      }
    }
    const uploads = service.upload
      ? (await service.upload.read()).map(
          (upload) => normalizeCopy(upload) as Record<string, unknown>,
        )
      : [];
    const dirtyHeads = service.dirtyHeadsDebugRead ? await service.dirtyHeadsDebugRead() : [];
    const projections: Record<string, unknown>[] = [];
    if (service.remoteDocDebugRead) {
      for (const mapping of idMappings) {
        if (typeof mapping.table !== "string" || typeof mapping.localId !== "string") continue;
        const projection = await service.remoteDocDebugRead(mapping.table, mapping.localId);
        if (projection) projections.push(normalizeCopy(projection) as Record<string, unknown>);
      }
    }
    const storageIds = new Set<string>();
    for (const mapping of idMappings) {
      if (mapping.table === "_storage" && typeof mapping.localId === "string") {
        storageIds.add(mapping.localId);
      }
    }
    for (const upload of uploads) {
      if (typeof upload.localStorageId === "string") storageIds.add(upload.localStorageId);
    }
    const files: Record<string, unknown>[] = [];
    if (service.file) {
      for (const storageId of storageIds) {
        const metadata = await service.file.read(storageId);
        if (metadata) files.push(normalizeCopy(metadata) as Record<string, unknown>);
      }
    }
    return { dirtyHeads, files, idMappings, projections, uploads };
  }

  async function devtoolsCrdt(): Promise<RunnerDevtoolsCrdtField[]> {
    const service = fullStore(store);
    const fields: RunnerDevtoolsCrdtField[] = [];
    for (const table of storeSchema.tables) {
      const declared = table.crdtFields ?? [];
      if (!declared.length || table.placement !== "replicated") continue;
      for (const mapping of await service.id.page.read(table.name)) {
        const rowId = mapping.localId;
        for (const declaration of declared) {
          const manifest = await service.crdt.manifest.read(table.name, rowId, declaration.field);
          if (!manifest) continue;
          const checkpoint = await service.crdt.checkpoint
            .read(table.name, rowId, declaration.field, manifest.epoch)
            .catch(() => undefined);
          const counts = await crdtEffectCounts(
            service,
            table.name,
            rowId,
            declaration.field,
            manifest.epoch,
            manifest.checkpoint?.throughCursor ?? checkpoint?.throughCursor,
          );
          fields.push({
            table: table.name,
            rowId,
            field: declaration.field,
            kind: manifest.kind === "doc" ? ("doc" as const) : manifest.kind,
            epoch: manifest.epoch,
            version: manifest.version,
            ...(manifest.acceptedCursor === undefined
              ? {}
              : { acceptedCursor: manifest.acceptedCursor }),
            ...(manifest.checkpoint === undefined
              ? {}
              : {
                  checkpoint: {
                    hash: manifest.checkpoint.hash,
                    ...(manifest.checkpoint.throughCursor === undefined
                      ? {}
                      : { throughCursor: manifest.checkpoint.throughCursor }),
                    ...(checkpoint === undefined
                      ? {}
                      : {
                          bytes: checkpoint.bytes.byteLength,
                          createdTime: checkpoint.createdTime,
                        }),
                  },
                }),
            ...counts,
          });
        }
      }
    }
    return fields;
  }
}

const DEVTOOLS_CRDT_EFFECT_PAGE = 256;

/** @internal */
export async function crdtEffectCounts(
  service: ServiceStore,
  table: string,
  rowId: string,
  field: string,
  epoch: number,
  throughCursor: string | undefined,
): Promise<
  Pick<RunnerDevtoolsCrdtField, "effectRead" | "pending" | "rejected" | "tail" | "tailBytes">
> {
  let page: CrdtEffectPage;
  try {
    page = await service.crdt.effect.page.read({
      epoch,
      field,
      limit: DEVTOOLS_CRDT_EFFECT_PAGE,
      rowId,
      table,
    });
  } catch (error) {
    return {
      effectRead: { error: errorMessage(error), status: "unavailable" },
      pending: 0,
      rejected: 0,
      tail: 0,
      tailBytes: 0,
    };
  }
  let pending = 0;
  let rejected = 0;
  let tail = 0;
  let tailBytes = 0;
  for (const effect of page.entries) {
    if (effect.status === "pending") {
      pending += 1;
      continue;
    }
    if (effect.status === "rejected") {
      rejected += 1;
      continue;
    }
    if (effect.cursor === undefined) continue;
    if (throughCursor !== undefined && effect.cursor <= throughCursor) continue;
    tail += 1;
    tailBytes += effect.bytes.byteLength;
  }
  return {
    effectRead: { status: page.isDone ? "complete" : "truncated" },
    pending,
    rejected,
    tail,
    tailBytes,
  };
}

function manifestFunction(
  manifest: RuntimeFunctionManifest | undefined,
  fullName: string,
): RuntimeFunctionManifest[string][string] | undefined {
  if (!manifest) return undefined;
  const separator = fullName.indexOf(":");
  const moduleId = separator < 0 ? fullName : fullName.slice(0, separator);
  const exportName = separator < 0 ? "default" : fullName.slice(separator + 1);
  return manifest[moduleId]?.[exportName];
}

function clampPageSize(limit: number | undefined): number {
  if (limit === undefined || !Number.isFinite(limit)) return 100;
  return Math.max(1, Math.min(250, Math.floor(limit)));
}

function pageRows(
  table: string,
  rows: Record<string, unknown>[],
  cursor: string | null,
  limit: number,
): RunnerDevtoolsRows {
  const offset = cursor === null ? 0 : Number.parseInt(cursor, 10);
  const start = Number.isFinite(offset) && offset >= 0 ? offset : 0;
  const next = start + limit;
  const page = rows.slice(start, next);
  const nextCursor = next < rows.length ? String(next) : null;
  return { cursor: nextCursor, isDone: nextCursor === null, rows: page, table };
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

async function clearDeletes(
  store: RuntimeStorageWriter,
  schema: StoreSchema,
): Promise<{ id: string; table: string }[]> {
  const deletes: { id: string; table: string }[] = [];
  for (const table of schema.tables) {
    let cursor: string | undefined;
    do {
      const page = await store.key.page.read({
        cursor,
        order: "asc",
        pageSize: 1024,
        table: table.name,
      });
      deletes.push(...page.ids.map((id) => ({ id, table: table.name })));
      cursor = page.cursor ?? undefined;
    } while (cursor);
  }

  const service = fullStore(store);
  const storageIds = new Set<string>();
  for (const mapping of await service.id.page.read("_storage")) {
    storageIds.add(mapping.localId);
    deletes.push({ id: `_storage|${mapping.localId}`, table: "_id_mappings" });
  }
  if (service.upload) {
    for (const upload of await service.upload.read()) {
      storageIds.add(upload.localStorageId);
      deletes.push({ id: upload.localStorageId, table: "_pending_uploads" });
    }
  }
  if (service.file) {
    for (const storageId of storageIds) {
      const metadata = await service.file.read(storageId);
      if (metadata) deletes.push({ id: storageId, table: "_storage" });
    }
  }
  if (service.schedule) {
    for (const job of await service.schedule.read()) {
      deletes.push({ id: job.jobId, table: "_scheduled_jobs" });
    }
  }
  return deletes;
}

function rootBatchInvalidationKeys(batch: WriteBatch): string[] {
  const keys: string[] = [];
  const seen = new Set<string>();
  const add = (table: string): void => {
    if (seen.has(table)) return;
    seen.add(table);
    keys.push(table);
  };
  for (const docWrite of batch.docWrites) add(docWrite.table);
  for (const deleted of batch.deletes) add(deleted.table);
  for (const write of batch.localFieldWrites ?? []) add(write.table);
  for (const deleted of batch.localFieldDeletes ?? []) add(deleted.table);
  return keys;
}

function rootBatchDataOnlyDocIds(batch: WriteBatch): Map<InvalidationKey, Set<string>> | undefined {
  if (batch.docWrites.length === 0 || batch.deletes.length > 0) return undefined;
  if ((batch.crdtOps?.length ?? 0) > 0) return undefined;
  if ((batch.freshIds?.length ?? 0) > 0) return undefined;
  if ((batch.localFieldWrites?.length ?? 0) > 0) return undefined;
  if ((batch.localFieldDeletes?.length ?? 0) > 0) return undefined;
  const dataOnlyIds = batch.dataOnlyIds ?? [];
  if (dataOnlyIds.length !== batch.docWrites.length) return undefined;
  const marked = new Set(dataOnlyIds.map((row) => `${row.table}\0${row.id}`));
  const byTable = new Map<InvalidationKey, Set<string>>();
  for (const docWrite of batch.docWrites) {
    if (!marked.has(`${docWrite.table}\0${docWrite.id}`)) return undefined;
    let ids = byTable.get(docWrite.table);
    if (!ids) {
      ids = new Set<string>();
      byTable.set(docWrite.table, ids);
    }
    ids.add(docWrite.id);
  }
  return byTable;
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

function createRootScope(modules: ModuleMap, storeSchema: StoreSchema): RuntimeScope {
  return {
    instancePath: ROOT_INSTANCE,
    modules,
    schema: toSchema({
      ...storeSchema,
      tables: storeSchema.tables.filter((table) => !table.name.startsWith("__e_")),
    }),
  };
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

function createReadSetCollector(): { tracker: ReadTracker; readSet(): BaseVersion[] } {
  const points = new Map<string, Extract<BaseVersion, { id: string }>>();
  const ranges: Extract<BaseVersion, { members: string[] }>[] = [];
  return {
    tracker: {
      table: () => {},
      point: (base) => {
        const key = `${base.table}\u0000${base.id}`;
        const prior = points.get(key);
        if (prior === undefined || base.version > prior.version) points.set(key, base);
      },
      range: (range, members, memberHashes, membersHash, version) => {
        ranges.push({ ...range, members, memberHashes, membersHash, version });
      },
    },
    readSet: () => [...points.values(), ...ranges],
  };
}

function idPathsForArgs(fn: RunnableFunction, args: Record<string, unknown>): string[] {
  const references = validatorIdReferences(fn.args ?? fn.argsJson, args);
  return [...new Set(references.map((reference) => reference.path))].sort();
}

function callSafely(call: () => void): void {
  try {
    call();
  } catch {}
}

interface RunnableFunction {
  kind: "query" | "mutation" | "action";
  placement: FunctionPlacement;
  args?: PropertyValidators;
  returns?: GenericValidator;
  argsJson?: ValidatorJSON;
  returnsJson?: ValidatorJSON | null;
  visibility: "public" | "internal";
  handler: (ctx: unknown, args: Record<string, unknown>) => unknown;
}

function ensureSamePlacement(
  fn: RunnableFunction,
  ref: FunctionReference,
  callerPlacement: FunctionPlacement | undefined,
): void {
  if (callerPlacement === undefined || callerPlacement === fn.placement) return;
  throw new Error(
    `Embedded ${callerPlacement} functions cannot call ${fn.placement} function ${describeRef(ref)}.`,
  );
}

function ensureVisible(fn: RunnableFunction, ref: FunctionReference, options: RunOptions): void {
  if (fn.visibility !== "internal" || options.allowInternal) return;
  if (fn.placement === "local") {
    throw new Error("Internal local functions are only callable from other local functions.");
  }
  throw new Error(`${describeRef(ref)} is internal and cannot be called from the public client.`);
}

function kindMismatch(
  fn: RunnableFunction,
  ref: FunctionReference,
  kind: "query" | "mutation",
): Error {
  return fn.placement === "local"
    ? new Error(`${functionName(ref)} is a local ${fn.kind} and cannot be called as a ${kind}.`)
    : new Error(`${describeRef(ref)} is not a ${kind}`);
}

async function ingestLocalModules(
  localModules: LocalModuleMap,
  table: Map<string, RunnableFunction>,
  _mode: RunnerMode,
): Promise<void> {
  await Promise.all(
    Object.entries(localModules).map(async ([moduleId, load]) => {
      const exports = (await load()) as Record<string, unknown>;
      stampLocal(moduleId, exports);
      for (const [exportName, value] of Object.entries(exports)) {
        if (!isLocalFunction(value)) continue;
        const name = `${moduleId}:${exportName}`;
        const registration = toRunnable(value);
        if (!registration) continue;
        table.set(name, registration);
      }
    }),
  );
}

function runQueuedTask<T>(task: () => Promise<T>): Promise<T> {
  try {
    return task();
  } catch (error) {
    return Promise.reject(error);
  }
}

async function loadFunction(
  modules: ModuleMap,
  moduleCache: Map<string, Promise<ModuleExports>>,
  functionCache: Map<string, Promise<RunnableFunction>>,
  instancePath: ComponentInstancePath,
  fullName: string,
): Promise<RunnableFunction> {
  const functionCacheKey = `${instancePath}\0${fullName}`;
  const cached = functionCache.get(functionCacheKey);
  if (cached) return cached;
  const loading = loadFunctionUncached(modules, moduleCache, instancePath, fullName).catch(
    (error) => {
      functionCache.delete(functionCacheKey);
      throw error;
    },
  );
  functionCache.set(functionCacheKey, loading);
  return loading;
}

async function loadFunctionUncached(
  modules: ModuleMap,
  moduleCache: Map<string, Promise<ModuleExports>>,
  instancePath: ComponentInstancePath,
  fullName: string,
): Promise<RunnableFunction> {
  const sep = fullName.indexOf(":");
  const file = sep < 0 ? fullName : fullName.slice(0, sep);
  const name = sep < 0 ? "default" : fullName.slice(sep + 1);
  const module = await loadModule(modules, moduleCache, instancePath, file);
  const fn = module[name];
  const registered = toRunnable(fn, instancePath === "embedded" ? "replicated" : undefined);
  if (!registered) throw new Error(`not a registered function: ${fullName}`);
  return registered;
}

function resolveFunctionAddress(
  ref: FunctionReference,
  currentScope: RuntimeScope,
): { name: string; scope: RuntimeScope } {
  const referencePath = extractReferencePath(ref);
  if (!referencePath) return { name: functionName(ref), scope: currentScope };
  const prefix = "_reference/childComponent/";
  if (!referencePath.startsWith(prefix)) {
    throw new Error(`Unsupported component function reference: ${referencePath}`);
  }
  if (currentScope.instancePath !== ROOT_INSTANCE) {
    throw new Error("Nested component calls are not supported by the local runtime.");
  }
  const [instance, ...functionPath] = referencePath.slice(prefix.length).split("/");
  if (instance !== "embedded" || functionPath.length < 2) {
    throw new Error(`Unsupported component function reference: ${referencePath}`);
  }
  const name = functionPath.pop()!;
  return {
    name: `${functionPath.join("/")}:${name}`,
    scope: {
      instancePath: instance,
      modules: embeddedComponentModules,
      schema: toSchema(embeddedComponentStoreSchema()),
    },
  };
}

function loadModule(
  modules: ModuleMap,
  moduleCache: Map<string, Promise<ModuleExports>>,
  instancePath: ComponentInstancePath,
  file: string,
): Promise<ModuleExports> {
  const cacheKey = `${instancePath}\0${file}`;
  const cached = moduleCache.get(cacheKey);
  if (cached) return cached;

  const entry = modules[file];
  if (!entry) throw new Error(`unknown module: ${file}`);

  const loading = typeof entry === "function" ? entry() : Promise.resolve(entry);
  const cachedLoading = loading.catch((error) => {
    moduleCache.delete(file);
    moduleCache.delete(cacheKey);
    throw error;
  });
  moduleCache.set(cacheKey, cachedLoading);
  return cachedLoading;
}

function describeRef(ref: FunctionReference): string {
  try {
    return functionName(ref);
  } catch {
    return JSON.stringify(ref);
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

function embeddedComponentReference(path: string): FunctionReference {
  return {
    [TO_REFERENCE_PATH]: `_reference/childComponent/embedded/${path}`,
  } as unknown as FunctionReference;
}

const TO_REFERENCE_PATH = Symbol.for("toReferencePath");

function extractReferencePath(ref: FunctionReference): string | null {
  if (typeof ref !== "object" || ref === null) return null;
  const value = (ref as Record<PropertyKey, unknown>)[TO_REFERENCE_PATH];
  return typeof value === "string" ? value : null;
}

function isSystemModuleId(moduleId: string): boolean {
  return (
    moduleId === "convex.config" ||
    moduleId === "auth.config" ||
    moduleId === "crons" ||
    moduleId === "http"
  );
}

function toRunnable(
  value: unknown,
  builtInPlacement?: FunctionPlacement,
): RunnableFunction | undefined {
  if (typeof value === "object" && value !== null && "kind" in value) {
    const candidate = value as RegisteredFunction;
    if (
      candidate.kind === "query" ||
      candidate.kind === "mutation" ||
      candidate.kind === "action"
    ) {
      return {
        kind: candidate.kind,
        placement: candidate.placement,
        args: candidate.args,
        returns: candidate.returns,
        visibility: candidate.visibility ?? "public",
        handler: candidate.handler as RunnableFunction["handler"],
      };
    }
  }
  if (typeof value !== "function") return undefined;
  const record = value as unknown as Record<string, unknown>;
  const handler = record.__embeddedHandler ?? record._handler;
  if (typeof handler !== "function") return undefined;
  const kind =
    record.isQuery === true
      ? "query"
      : record.isMutation === true
        ? "mutation"
        : record.isAction === true
          ? "action"
          : undefined;
  if (!kind) return undefined;
  return {
    kind,
    placement: embeddedPlacement(record, builtInPlacement),
    handler: handler as RunnableFunction["handler"],
    visibility: record.isInternal === true ? "internal" : "public",
    argsJson: exportedValidator(record.exportArgs),
    returnsJson: exportedReturns(record.exportReturns),
  };
}

function embeddedPlacement(
  record: Record<string, unknown>,
  builtInPlacement?: FunctionPlacement,
): FunctionPlacement {
  const placement = record.__embeddedPlacement;
  if (placement === "replicated" || placement === "remote" || placement === "local") {
    return placement;
  }
  if (builtInPlacement !== undefined) return builtInPlacement;
  throw new Error("Embedded function registration is missing explicit placement metadata.");
}

async function mapHostedArguments(
  store: RuntimeStorageWriter,
  value: Record<string, unknown>,
): Promise<Record<string, unknown> | undefined> {
  const mapped = await mapHostedValue(store, value);
  return mapped === blockedHostedValue ? undefined : (mapped as Record<string, unknown>);
}

const blockedHostedValue = Symbol("blockedHostedValue");

async function mapHostedValue(store: RuntimeStorageWriter, value: unknown): Promise<unknown> {
  if (typeof value === "string") {
    const table = tableFromId(value);
    if (!table) return value;
    const mapping = await store.id.read(table, value);
    if (!mapping) return value;
    if (mapping.mapping === "mapped") return mapping.convexId;
    if (mapping.mapping === "deleted" && mapping.convexId !== undefined) return mapping.convexId;
    return blockedHostedValue;
  }
  if (Array.isArray(value)) {
    const mapped = await Promise.all(value.map((item) => mapHostedValue(store, item)));
    return mapped.includes(blockedHostedValue) ? blockedHostedValue : mapped;
  }
  if (value === null || typeof value !== "object" || value instanceof ArrayBuffer) return value;
  const entries = await Promise.all(
    Object.entries(value).map(
      async ([key, child]) => [key, await mapHostedValue(store, child)] as const,
    ),
  );
  if (entries.some(([, child]) => child === blockedHostedValue)) return blockedHostedValue;
  return Object.fromEntries(entries);
}

function exportedValidator(value: unknown): ValidatorJSON | undefined {
  if (typeof value !== "function") return undefined;
  return JSON.parse(value() as string) as ValidatorJSON;
}

function exportedReturns(value: unknown): ValidatorJSON | null | undefined {
  if (typeof value !== "function") return undefined;
  return JSON.parse(value() as string) as ValidatorJSON | null;
}

function asRecord(value: unknown): Record<string, unknown> | undefined {
  return typeof value === "object" && value !== null
    ? (value as Record<string, unknown>)
    : undefined;
}

function formatValidator(validator: ValidatorJSON | undefined): string {
  const record = asRecord(validator);
  if (!record) return "unknown";
  const type = typeof record.type === "string" ? record.type : "unknown";
  if (type === "array") return `${formatValidator(record.value as ValidatorJSON)}[]`;
  if (type === "id" && typeof record.tableName === "string") return `Id<${record.tableName}>`;
  if (type === "literal") return JSON.stringify(record.value);
  if (type === "union") {
    const value = Array.isArray(record.value) ? record.value : [];
    return value.map((entry) => formatValidator(entry as ValidatorJSON)).join(" | ");
  }
  return type;
}

function placeholderForValidator(validator: ValidatorJSON | undefined): unknown {
  const record = asRecord(validator);
  if (!record) return null;
  switch (record.type) {
    case "string":
      return "";
    case "number":
    case "float64":
      return 0;
    case "int64":
      return "0";
    case "boolean":
      return false;
    case "null":
      return null;
    case "bytes":
      return "";
    case "id":
      return typeof record.tableName === "string" ? `${record.tableName}|...` : "";
    case "array":
      return [];
    case "object": {
      const fields = asRecord(record.value);
      if (!fields) return {};
      return Object.fromEntries(
        Object.entries(fields).flatMap(([name, field]) => {
          const fieldRecord = asRecord(field);
          if (fieldRecord?.optional === true) return [];
          return [[name, placeholderForValidator(fieldRecord?.fieldType as ValidatorJSON)]];
        }),
      );
    }
    case "literal":
      return record.value;
    default:
      return null;
  }
}

function validateArgs(
  fn: RunnableFunction,
  args: Record<string, unknown>,
  argsAreNormalized = false,
  allowPending = false,
): Record<string, unknown> {
  const checked = argsAreNormalized ? args : (normalizeCopy(args) as Record<string, unknown>);
  if (!allowPending) assertNoPendingCommitTs(checked, "function arguments");
  if (fn.args) {
    validateFields(checked, fn.args, "args");
  } else if (fn.argsJson) {
    validateJson(checked, fn.argsJson, "args");
  } else {
    assertValueWalk(checked, "args");
  }
  return checked;
}

function hostedIdArgs(fn: RunnableFunction, args: Record<string, unknown>): ValidatorIdValue[] {
  return validatorIdValues(fn.args ?? fn.argsJson, args).filter((ref) => !isLocalIdShape(ref.id));
}

function placeholderLocalId(table: string): string {
  return `${table}|${"0".repeat(32)}`;
}

async function admitArgs(
  store: RuntimeStorageWriter,
  fn: RunnableFunction,
  args: Record<string, unknown>,
): Promise<Record<string, unknown>> {
  if (store.remote === undefined) return validateArgs(fn, args);
  const hosted = hostedIdArgs(fn, args);
  if (hosted.length === 0) return validateArgs(fn, args);
  const handlerArgs = cloneTree(args) as Record<string, unknown>;
  const validationArgs = cloneTree(args) as Record<string, unknown>;
  for (const ref of hosted) {
    const localId = await hostedToLocal(store, ref.table, ref.id);
    if (localId !== undefined) {
      jsonPointerSlot(handlerArgs, ref.path)?.write(localId);
      jsonPointerSlot(validationArgs, ref.path)?.write(localId);
    } else {
      jsonPointerSlot(validationArgs, ref.path)?.write(placeholderLocalId(ref.table));
    }
  }
  validateArgs(fn, validationArgs);
  return handlerArgs;
}

async function resolveMutationArgs(
  store: RuntimeStorageWriter,
  fn: RunnableFunction,
  args: Record<string, unknown>,
  argsAreNormalized: boolean,
  allowPending = false,
): Promise<Record<string, unknown>> {
  if (store.remote === undefined) return validateArgs(fn, args, argsAreNormalized, allowPending);
  const hosted = hostedIdArgs(fn, args);
  if (hosted.length === 0) return validateArgs(fn, args, argsAreNormalized, allowPending);
  const resolved = cloneTree(args) as Record<string, unknown>;
  for (const ref of hosted) {
    const localId = await hostedToLocal(store, ref.table, ref.id);
    if (localId === undefined) {
      throw new EmbeddedUnsupportedError(
        `mutation argument at ${ref.path} references a hosted ${ref.table} id that is not disclosed locally`,
      );
    }
    jsonPointerSlot(resolved, ref.path)?.write(localId);
  }
  return validateArgs(fn, resolved, false, allowPending);
}

function validateReturn(fn: RunnableFunction, value: unknown, allowPending = false): unknown {
  const normalized = normalizeCopy(value);
  if (!allowPending) assertNoPendingCommitTs(normalized, "function return value");
  if (fn.returns) validateValue(normalized, fn.returns, "return value");
  else if (fn.returnsJson) validateJson(normalized, fn.returnsJson, "return value");
  return normalized;
}

function resolveBatchCommitTs(batch: WriteBatch, timestamp: bigint): void {
  for (const write of batch.docWrites) {
    write.data = pendingCommitTsRead(write.data, timestamp);
  }
  for (const write of batch.localFieldWrites ?? []) {
    write.value = pendingCommitTsRead(write.value, timestamp);
  }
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
