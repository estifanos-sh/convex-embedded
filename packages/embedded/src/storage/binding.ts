import { record } from "../lib/record";
import { decode, encode, reviveDoc } from "../runtime/codec";
import { ReadCache, type ReadCacheStats } from "./cache";
import { EMPTY_ENCODED_COL_KEYS, encodeColKeys } from "./keys";
import { storageError } from "../lib/error";
import {
  assertNoPendingCommitTs,
  hasPendingCommitTs,
  knownPendingCommitTsRead,
} from "../runtime/pending";
import {
  applyQueuedMutationPolicyStep,
  finalizeStoreSetup,
  prepareStoreSetup,
  validateStoreSetup,
} from "./migrations";
import { remoteTickTables } from "../runtime/rev";
import { pendingColumn } from "./types";

export type { ReadCacheStats } from "./cache";
import type {
  NativeFieldSurface,
  BlobSurface,
  Bound,
  ClockSurface,
  ColValues,
  ColValue,
  CountSpec,
  CommitMergeWireOp,
  CommitOptions,
  CommitResult,
  MergeCheckpoint,
  MergeEffect,
  MergeEffectPage,
  MergeEffectPageRead,
  MergeManifest,
  MergeObservation,
  MergeSurface,
  DirtyHeadDebugBase,
  DirtyHeadDebug,
  DocPage,
  FileMetadata,
  FileStore,
  FileSurface,
  IdMapping,
  IdSurface,
  KeySurface,
  LedgerSurface,
  LocalSurface,
  MutationCall,
  MutationRecord,
  MutationSurface,
  OneDocWriteCommit,
  PendingUpload,
  RemoteDocDebug,
  RemoteStartOptions,
  RemoteSurface,
  RemoteTick,
  ReadSpec,
  ResultEntry,
  ResultSurface,
  ScheduleSurface,
  ScheduledJob,
  ScheduledFunctionKind,
  ScheduledState,
  StorageBackend,
  StorageRowChange,
  StoreSchema,
  StoredDoc,
  UploadSurface,
  WriteBatch,
} from "./types";

export interface BindingTaggedValue {
  text?: string;
  real?: number;
  int?: string;
  bool?: boolean;
  undef?: boolean;
  commitTs?: boolean;
}

export interface BindingColValue extends BindingTaggedValue {
  name: string;
}

export interface BindingBound {
  kind: "eq" | "range";
  value?: BindingTaggedValue;
  lower?: BindingTaggedValue;
  lowerInclusive?: boolean;
  upper?: BindingTaggedValue;
  upperInclusive?: boolean;
}

export interface BindingReadSpec {
  table: string;
  index?: string;
  bounds?: BindingBound[];
  order: "asc" | "desc";
  pageSize?: number;
  cursor?: string;
  resumeAfterKey?: BindingTaggedValue[];
  merge?: readonly string[];
}

export interface BindingCountSpec {
  table: string;
  index?: string;
  bounds?: BindingBound[];
}

export interface BindingDocWrite {
  table: string;
  id: string;
  data: string;
  cols: BindingColValue[];
  creationTime: number;
  pendingCommitTs?: true;
}

export interface BindingWriteBatch {
  docWrites: BindingDocWrite[];
  deletes: { table: string; id: string }[];
  localFieldWrites?: {
    table: string;
    id: string;
    field: string;
    valueJson: string;
    pendingCommitTs?: true;
  }[];
  localFieldDeletes?: { table: string; id: string; field: string }[];
  mergeOps?: BindingMergeOp[];
  mergeRestores?: BindingMergeRestore[];
  freshIds: { table: string; id: string }[];
  dataOnlyIds?: { table: string; id: string }[];
  idMappings: BindingIdMapping[];
  schedules?: BindingScheduledJob[];
}

export type BindingMergeRestore =
  | ({ table: string; id: string } & BindingMergeRevisionSnapshot)
  | {
      table: string;
      id: string;
      field: string;
      kind: "text" | "count" | "doc" | "set";
      clear: true;
    };

export interface BindingMergeRevisionSnapshot {
  field: string;
  kind: "text" | "count" | "doc" | "set";
  bytes: Uint8Array;
  hash: string;
}

export interface BindingMergeFieldRef {
  table: string;
  rowId: string;
  field: string;
}

export type BindingMergeFieldPageRequest = BindingMergeFieldRef & {
  limit: number;
  cursor?: string;
};

export interface BindingMergeManifest extends BindingMergeFieldRef {
  kind: "text" | "count" | "doc" | "set";
  epoch: number | bigint;
  version: number | bigint;
  frontier: Uint8Array;
  acceptedFrontier: Uint8Array;
  acceptedCursor: string | null;
  checkpoint: { hash: string; throughCursor: string | null } | null;
  checkpointHash?: string;
  checkpointThroughCursor?: string | null;
}

export interface BindingMergeCheckpoint extends BindingMergeFieldRef {
  kind: "text" | "count" | "doc" | "set";
  epoch: number | bigint;
  hash: string;
  throughCursor: string | null;
  createdTime: number | bigint;
  bytes: Uint8Array;
}

export interface BindingMergeEffect extends BindingMergeFieldRef {
  effectId: string;
  actorId: string | null;
  kind: "text" | "count" | "doc" | "set";
  epoch: number | bigint;
  hash: string;
  intent: unknown;
  intentJson?: string | null;
  status: "pending" | "accepted" | "applied" | "rejected";
  cursor: string | null;
  createdTime: number | bigint;
  bytes: Uint8Array;
}

export interface BindingMergeEffectCursor {
  createdTime: number | bigint;
  effectId: string;
  cursor: string;
}

export interface BindingMergeEffectPageRead extends BindingMergeFieldRef {
  epoch: number | bigint;
  cursor?: BindingMergeEffectCursor;
  limit: number;
}

export interface BindingMergeEffectPage {
  entries: BindingMergeEffect[];
  cursor: BindingMergeEffectCursor | null;
  isDone: boolean;
}

export interface BindingMergeToken {
  bytes: Uint8Array;
  key: string;
}

export interface BindingMergeRefusal {
  id: BindingMergeToken;
  code:
    | "identityConflict"
    | "staleEpoch"
    | "limitExceeded"
    | "dependencyRejected"
    | "dependencyExcluded"
    | "invalidGroup"
    | "bundleRejected";
  cause: { code?: string; message: string };
}

export interface BindingMergeRefusalPage {
  page: BindingMergeRefusal[];
  isDone: boolean;
  continueCursor: string;
}

export type BindingMergeOp =
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "count.add";
      delta: number;
    }
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "field.merge";
      update: Uint8Array;
    }
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "set.add";
      valueJson: string;
    }
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "set.delete";
      valueJson: string;
    }
  | {
      table: string;
      id: string;
      field: string;
      seedJson: string;
      kind: "text.splice";
      index: number;
      delete: number;
      insert: string;
    };

export interface BindingCommitOptions {
  commitTs?: boolean;
  includeChanges?: boolean;
  mutationArgs?: string;
  mutationIsFresh?: boolean;
  mutationId?: string;
  mutationName?: string;
  mutationResult?: string;
  mutationResultCommitTs?: true;
  pushEnvelopeJson?: string;
  pushEnvelopeNowMs?: number;
  pushAfterImagesCommitTs?: true;
  source?: "local" | "remote" | "device";
}

function bindingCommitMutation(options?: CommitOptions): {
  mutationArgs?: string;
  mutationIsFresh?: boolean;
  mutationId?: string;
  mutationName?: string;
  mutationResult?: string;
} {
  if (!options || options.source !== "local" || options.mutation === "none") return {};
  if (options.mutation === "push") return { mutationId: options.mutationId };
  if (options.mutation === "existing") {
    return { mutationId: options.mutationId, mutationResult: options.mutationResult };
  }
  return {
    mutationArgs: options.mutationArgs,
    mutationIsFresh: options.mutationIsFresh,
    mutationId: options.mutationId,
    mutationName: options.mutationName,
    mutationResult: options.mutationResult,
  };
}

export interface BindingCommitResult {
  changedTables: string[];
  changes?: BindingRowChange[];
  commitSeq: bigint | number;
  commitTs?: string | null;
  mergeOps?: BindingMergeWireOp[];
}

export interface BindingMergeWireOp {
  effectId: string;
  actorId: string;
  table: string;
  rowId: string;
  field: string;
  kind: string;
  payload: string;
  hash: string;
  intentJson: string;
}

export interface BindingRowChange {
  id: string;
  op: string;
  row?: string | Record<string, unknown> | null;
  table: string;
}

export interface BindingPage {
  text: string;
  cursor?: string | null;
  versions?: Record<string, number>;
  localFieldsJson?: string;
}

export interface BindingDeleteResult {
  commitsDeleted: bigint | number;
  mutationsDeleted: bigint | number;
}

export interface BindingMutationCall {
  args: string;
  mutationId: string;
  name: string;
}

export interface BindingMutationRecord {
  commitSeq?: bigint | number | null;
  error?: string | null;
  mutationId: string;
  result?: string | null;
  status: "accepted" | "committed" | "failed";
}

export interface BindingIdMapping {
  table: string;
  localId?: string;
  convexId?: string | null;
  state: "local" | "mapped" | "deleted";
  createdTime?: bigint | number;
  updatedTime?: bigint | number;
}

export type BindingDirtyHeadDebug = DirtyHeadDebugBase<bigint | number>;

export interface BindingResultEntry {
  key: string;
  function: string;
  args: string;
  schemaHash: string;
  moduleHash: string;
  skeleton: Uint8Array;
  paths: Uint8Array;
  skeletonHash: string;
  clock: number;
}

export interface BindingRemoteDocDebug {
  table: string;
  localDocumentId: string;
  currentRevId: string;
  serverDocumentId: string;
  projectionHash: string;
  currentRootId?: string | null;
  currentNodeId?: string | null;
  serverBase?: string | null;
  logicalClock: number;
  updatedTime: bigint | number;
}

export interface BindingFileMetadata {
  storageId?: string;
  sha256: string;
  size: bigint | number;
  contentType?: string | null;
  source?: string | null;
  createdTime?: bigint | number;
  updatedTime?: bigint | number;
}

export interface BindingFileStore {
  bytes: Uint8Array;
  metadata: BindingFileMetadata;
}

export interface BindingPendingUpload {
  localStorageId?: string;
  sha256: string;
  size: bigint | number;
  contentType?: string | null;
  state: "pending" | "claimed";
  owner?: string | null;
  leaseUntil?: bigint | number | null;
  createdTime?: bigint | number;
  updatedTime?: bigint | number;
}

export type BindingUploadLeaseWrite =
  | {
      lease: "claimed";
      localStorageId?: string;
      owner: string;
      nowMs: number;
      leaseUntil: number;
    }
  | {
      lease: "pending";
      localStorageId: string;
      owner: string;
      nowMs: number;
    };

export interface BindingScheduledJob {
  jobId?: string;
  kind: ScheduledFunctionKind;
  name: string;
  args: string;
  dueTime?: bigint | number;
  state: ScheduledState;
  leaseUntil?: bigint | number | null;
  createdTime?: bigint | number;
  updatedTime?: bigint | number;
}

export interface StoreBinding {
  setup(schema: StoreSchema): Promise<void>;
  migrationPrepare(schema: StoreSchema): Promise<string>;
  migrationCopyStep(generation: bigint | number): Promise<string>;
  migrationBindPrepare(schema: StoreSchema, generation: bigint | number): Promise<void>;
  migrationMaterializeStep(generation: bigint | number): Promise<string>;
  migrationUnbind(): Promise<void>;
  migrationSetupComplete(generation: bigint | number): Promise<void>;
  originPageRead(
    generation: bigint | number,
    cursorJson: string | undefined,
    pageSize: number,
  ): Promise<string>;
  migrationRecordDispositionWrite(
    generation: bigint | number,
    identityKey: string,
    kind: bigint | number,
    recordKey: Uint8Array,
    migrationId: string,
    reason: string,
    discard: boolean,
  ): Promise<void>;
  migrationQueuePolicyWrite(generation: bigint | number, policyJson: string): Promise<boolean>;
  migrationQueuePolicyStateRead(generation: bigint | number): Promise<string>;
  migrationFinalizePrepare(schema: StoreSchema, generation: bigint | number): Promise<void>;
  migrationCutover(schema: StoreSchema, generation: bigint | number): Promise<void>;
  migrationDeleteStep(generation: bigint | number): Promise<string>;
  identityRead(): Promise<string>;
  identityWrite(identityKey: string, identityJson?: string): Promise<void>;
  mutationCacheRead(call: BindingMutationCall): Promise<BindingMutationRecord>;
  mutationCacheWrite(call: BindingMutationCall): Promise<BindingMutationRecord>;
  mutationFail(mutationId: string, error: string): Promise<void>;
  clockRead(): number;
  leaderFenceWrite?(): Promise<string>;
  commit(batch: BindingWriteBatch, options?: BindingCommitOptions): Promise<BindingCommitResult>;
  commitOneDocWriteEncoded?(
    table: string,
    id: string,
    data: string,
    encodedCols: Uint8Array,
    creationTime: number,
    source?: "local" | "remote" | "device",
    mutationId?: string,
    mutationName?: string,
    mutationArgs?: string,
    mutationResult?: string,
    fresh?: boolean,
    dataOnly?: boolean,
    mutationIsFresh?: boolean,
  ): Promise<bigint | number>;
  docRead(table: string, id: string, merge?: readonly string[]): Promise<string | undefined | null>;
  localFieldsRead(table: string, id: string): Promise<string>;
  docVersionRead(table: string, id: string): Promise<number | bigint | undefined | null>;
  mergeManifestRead(field: BindingMergeFieldRef): Promise<BindingMergeManifest | null | undefined>;
  mergeFieldHasPending?(field: BindingMergeFieldRef): Promise<boolean>;
  mergeMaterializedRead?(
    table: string,
    rowId: string,
    field: string,
    requestJson: string,
  ): Promise<string | null | undefined>;
  mergeCheckpointRead(
    field: BindingMergeFieldRef & { epoch: number | bigint },
  ): Promise<BindingMergeCheckpoint | null | undefined>;
  mergeEffectRead(
    field: BindingMergeFieldRef & { effectId: string },
  ): Promise<BindingMergeEffect | null | undefined>;
  mergeEffectPageRead(request: BindingMergeEffectPageRead): Promise<BindingMergeEffectPage>;
  mergeRefusalCount?(field: BindingMergeFieldRef): Promise<number | bigint>;
  mergeRefusalGet?(
    field: BindingMergeFieldRef & { id: BindingMergeToken },
  ): Promise<BindingMergeRefusal | null | undefined>;
  mergeRefusalList?(field: BindingMergeFieldPageRequest): Promise<BindingMergeRefusalPage>;
  mergeRefusalRemove?(field: BindingMergeFieldRef & { id: BindingMergeToken }): Promise<boolean>;
  mergeChangeList?(
    field: BindingMergeFieldPageRequest,
  ): Promise<import("./types").NativeFieldChangePage>;
  mergeMaterializeRead(
    table: string,
    rowId: string,
    ops?: BindingMergeOp[],
  ): Promise<BindingMergeRevisionSnapshot[]>;
  mergeObservationRead(
    table: string,
    rowId: string,
    field: string,
  ): Promise<string | null | undefined>;
  mergeValueRead(
    table: string,
    rowId: string,
    field: string,
    ops?: BindingMergeOp[],
  ): Promise<string | null | undefined>;
  docPageRead(spec: BindingReadSpec): Promise<BindingPage>;
  keyPageRead(spec: BindingReadSpec): Promise<BindingPage>;
  docCountRead(spec: BindingCountSpec): Promise<number | bigint | null>;
  ledgerDelete(upToSeq: number): Promise<BindingDeleteResult>;
  walWrite(): Promise<void> | void;
  walCheckpointDue?(): boolean;
  blobRead(key: string): Promise<Uint8Array | null>;
  blobWrite(key: string, bytes: Uint8Array): Promise<void>;
  blobDelete(key: string): Promise<void>;
  resultRead(key: string): Promise<BindingResultEntry | null | undefined>;
  resultWrite(entry: BindingResultEntry): Promise<boolean>;
  resultDelete(key: string): Promise<void>;
  docBaseRead(table: string, id: string): Promise<string | undefined | null>;
  idWrite(mapping: BindingIdMapping): Promise<void>;
  idRead(table: string, localId: string): Promise<BindingIdMapping | null | undefined>;
  idPageRead(table: string): Promise<BindingIdMapping[]>;
  dirtyHeadsDebugRead(): Promise<BindingDirtyHeadDebug[]>;
  remoteDocDebugRead(
    table: string,
    localId: string,
  ): Promise<BindingRemoteDocDebug | null | undefined>;
  remoteCursorDebugRead(subscription: string): Promise<string | null | undefined>;
  remoteMemberDebugRead(subscription: string): Promise<string>;
  idDelete(table: string, localId: string): Promise<void>;
  fileWrite(input: BindingFileStore): Promise<void>;
  fileMetaWrite(metadata: BindingFileMetadata): Promise<void>;
  fileRead(storageId: string): Promise<BindingFileMetadata | null | undefined>;
  fileDelete(storageId: string): Promise<void>;
  uploadWrite(upload: BindingPendingUpload): Promise<void>;
  uploadRead(): Promise<BindingPendingUpload[]>;
  uploadLeaseWrite(args: BindingUploadLeaseWrite): Promise<BindingPendingUpload | null | undefined>;
  uploadComplete(
    localStorageId: string,
    owner: string,
    convexId: string,
    nowMs: number,
  ): Promise<boolean>;
  uploadDelete(localStorageId: string): Promise<void>;
  scheduleWrite(job: BindingScheduledJob): Promise<void>;
  scheduleRead(): Promise<BindingScheduledJob[]>;
  scheduleWakeRead(): Promise<number | null | undefined>;
  scheduleLeaseWrite(nowMs: number): Promise<BindingScheduledJob | null | undefined>;
  scheduleComplete(
    jobId: string,
    nowMs: number,
  ): Promise<BindingScheduledJob | boolean | null | undefined>;
  scheduleFail(
    jobId: string,
    nowMs: number,
  ): Promise<BindingScheduledJob | boolean | null | undefined>;
  scheduleCancel(
    jobId: string,
    nowMs: number,
  ): Promise<BindingScheduledJob | boolean | null | undefined>;
  remoteStart(options: BindingRemoteStartOptions): Promise<void>;
  remoteClose(): Promise<void>;
  remotePull(localProgress: boolean): Promise<BindingRemoteTick>;
  remoteIdentity(): Promise<string>;
  remoteDocPush(): Promise<BindingRemoteDocPush>;
  remoteScopeWrite(scopeJson: string): Promise<void>;
  clear(): Promise<void>;
  close(): Promise<void> | void;
}

interface BindingRemoteTick extends RemoteTick {
  storeWrites?: number;
}

interface BindingRemoteStartOptions extends Omit<RemoteStartOptions, "notify" | "storeChanged"> {
  notify?: (tick: BindingRemoteTick) => void;
}

interface BindingRemoteDocPush {
  actorQueueDepth?: number;
  actorQueueMs?: number;
  state: "blocked" | "settled" | "stale";
  tick: BindingRemoteTick;
}

function publicRemoteTick(tick: BindingRemoteTick): RemoteTick {
  const { storeWrites: _storeWrites, ...publicTick } = tick;
  return publicTick;
}

function hasMethod(value: object, key: PropertyKey): boolean {
  return typeof Reflect.get(value, key) === "function";
}

export class StoreAdapter implements StorageBackend {
  private remoteStoreChanged: (() => void) | undefined;

  readonly candidate = {
    prepare: (schema: StoreSchema) => prepareStoreSetup(this.inner, schema),
    copy: async (generation: bigint | number) => {
      try {
        return JSON.parse(await this.inner.migrationCopyStep(generation)) as {
          done: boolean;
          records: number;
        };
      } catch (error) {
        throw storageError(error);
      }
    },
    bind: async (schema: StoreSchema, generation: bigint | number) => {
      try {
        await this.inner.migrationBindPrepare(schema, generation);
      } catch (error) {
        throw storageError(error);
      }
      this.adoptSchema(schema);
    },
    materialize: async (generation: bigint | number) => {
      try {
        return JSON.parse(await this.inner.migrationMaterializeStep(generation)) as {
          done: boolean;
          records: number;
        };
      } catch (error) {
        throw storageError(error);
      }
    },
    unbind: async () => {
      try {
        await this.inner.migrationUnbind();
      } catch (error) {
        throw storageError(error);
      }
    },
    complete: async (generation: bigint | number) => {
      try {
        await this.inner.migrationSetupComplete(generation);
      } catch (error) {
        throw storageError(error);
      }
    },
    policy: async (schema: StoreSchema, generation: bigint | number) => {
      try {
        return await applyQueuedMutationPolicyStep(this.inner, schema, generation);
      } catch (error) {
        throw storageError(error);
      }
    },
    validate: async (schema: StoreSchema, generation: bigint | number) => {
      try {
        await validateStoreSetup(this, schema, this.inner, generation);
      } catch (error) {
        throw storageError(error);
      }
    },
    delete: async (generation: bigint | number) => {
      try {
        return JSON.parse(await this.inner.migrationDeleteStep(generation)) as {
          done: boolean;
          records: number;
        };
      } catch (error) {
        throw storageError(error);
      }
    },
    finalizePrepare: async (schema: StoreSchema, generation: bigint | number) => {
      try {
        await this.inner.migrationFinalizePrepare(schema, generation);
      } catch (error) {
        throw storageError(error);
      }
    },
    finalize: async (schema: StoreSchema, generation: number) => {
      await finalizeStoreSetup(this.inner, schema, generation);
      this.adoptSchema(schema);
    },
  };

  private readonly inner: StoreBinding;
  private readonly readCache = new ReadCache();
  readonly capabilities = { hasExactBounds: true };
  readonly leader = {
    fence: {
      write: async (): Promise<string> => {
        if (!this.inner.leaderFenceWrite) {
          throw new Error("This storage binding does not support durable leader fencing.");
        }
        return await this.inner.leaderFenceWrite();
      },
    },
  };
  get nativeField(): NativeFieldSurface | undefined {
    const inner = this.inner as StoreBinding & Partial<NativeFieldSurface>;
    if (
      !inner.mergeMaterializedRead ||
      !inner.mergeFieldHasPending ||
      !inner.mergeFieldAuthorExecute ||
      !inner.mergeFieldVisibilityEncode ||
      !inner.mergeRefusalCount ||
      !inner.mergeRefusalGet ||
      !inner.mergeRefusalList ||
      !inner.mergeRefusalRemove ||
      !inner.mergeChangeList
    )
      return undefined;
    return {
      mergeFieldHasPending: (field) => inner.mergeFieldHasPending!(field),
      mergeManifestRead: (field) => inner.mergeManifestRead(field),
      mergeMaterializedRead: (table, rowId, field, requestJson) =>
        inner.mergeMaterializedRead!(table, rowId, field, requestJson),
      mergeRefusalCount: (field) => inner.mergeRefusalCount!(field),
      mergeRefusalGet: (field) => inner.mergeRefusalGet!(field),
      mergeRefusalList: (field) => inner.mergeRefusalList!(field),
      mergeRefusalRemove: (field) => inner.mergeRefusalRemove!(field),
      mergeChangeList: (field) => inner.mergeChangeList!(field),
      mergeFieldAuthorExecute: (request, plan) =>
        inner.mergeFieldAuthorExecute!(request, structuredClone(plan)),
      mergeFieldVisibilityEncode: (request, targetGroupId, visible) =>
        inner.mergeFieldVisibilityEncode!(request, targetGroupId, visible),
    };
  }
  readonly remote: RemoteSurface;
  readonly identity: StorageBackend["identity"];

  constructor(inner: StoreBinding) {
    this.inner = inner;
    this.identity = {
      read: async () =>
        JSON.parse(await inner.identityRead()) as {
          identity: import("convex/server").UserIdentity | null;
          identityKey: string;
        },
      write: async (identityKey) => {
        await inner.identityWrite(identityKey);
        this.readCache.clear();
      },
    };
    this.remote = {
      start: (options) => this.startRemote(options),
      close: async () => {
        try {
          await inner.remoteClose();
        } finally {
          this.remoteStoreChanged = undefined;
        }
      },
      pull: async (localProgress) => {
        const internalTick = await inner.remotePull(localProgress);
        if ((internalTick.storeWrites ?? 0) > 0) this.remoteStoreChanged?.();
        const tick = publicRemoteTick(internalTick);
        this.readCache.invalidateTables(remoteTickTables(tick));
        return tick;
      },
      identity: async () => {
        const accepted = JSON.parse(
          await inner.remoteIdentity(),
        ) as import("./types").RemoteIdentity;
        this.readCache.clear();
        return accepted;
      },
      doc: {
        push: async () => {
          const pushed = await inner.remoteDocPush();
          if ((pushed.tick.storeWrites ?? 0) > 0) this.remoteStoreChanged?.();
          const tick = publicRemoteTick(pushed.tick);
          this.readCache.invalidateTables(remoteTickTables(tick));
          return { ...pushed, tick };
        },
      },
      scope: { write: async (scope) => await inner.remoteScopeWrite(JSON.stringify(scope)) },
    };
  }

  private async startRemote(options: RemoteStartOptions): Promise<void> {
    const { notify, storeChanged, ...startOptions } = options;
    this.remoteStoreChanged = storeChanged;
    await this.inner.remoteStart({
      ...startOptions,
      auth: options.auth ? (args) => Promise.resolve(options.auth?.(args) ?? null) : undefined,
      notify: (internalTick) => {
        if ((internalTick.storeWrites ?? 0) > 0) storeChanged?.();
        const tick = publicRemoteTick(internalTick);
        this.readCache.invalidateTables(remoteTickTables(tick));
        notify?.(tick);
      },
    });
  }

  readonly doc: StorageBackend["doc"] = {
    read: async (table, id, merge) => {
      // A disclosed point read can return fewer merge fields than the cached row holds, so it reads
      // through instead of sharing the disclosure-agnostic document cache slot.
      if (merge !== undefined) {
        const disclosed = await this.inner.docRead(table, id, merge);
        return disclosed ? parseDoc(disclosed) : undefined;
      }
      const slot = this.readCache.docSlot(table, id);
      const cached = this.readCache.readDoc(slot);
      if (cached.found) return cached.value;
      const text = await this.inner.docRead(table, id);
      const doc = text ? parseDoc(text) : undefined;
      return this.readCache.writeDoc(slot, doc);
    },
    version: {
      read: async (table, id) => {
        const seq = await this.inner.docVersionRead(table, id);
        return seq === null || seq === undefined ? undefined : Number(seq);
      },
    },
    page: {
      read: async (spec) => {
        const slot = this.readCache.pageSlot(spec);
        const cached = this.readCache.readPage(slot);
        if (cached) return cached;
        const bindingSpec = this.toBindingReadSpec(spec);
        const page = await this.inner.docPageRead(bindingSpec);
        const docs = parseDocs(page.text);
        const read: DocPage = {
          docs,
          cursor: page.cursor ?? null,
          ...(page.versions === undefined ? {} : { versions: page.versions }),
          ...(page.localFieldsJson === undefined
            ? {}
            : {
                deviceFields: parseDeviceFields(page.localFieldsJson),
              }),
        };
        return this.readCache.writePage(slot, read, spec);
      },
    },
    count: {
      read: async (spec) => {
        const slot = this.readCache.countSlot(spec);
        const cached = this.readCache.readCount(slot);
        if (cached.found) return cached.value;
        const bindingSpec = this.toBindingCountSpec(spec);
        const n = await this.inner.docCountRead(bindingSpec);
        const count = n === null ? null : Number(n);
        return this.readCache.writeCount(slot, count);
      },
    },
    base: {
      read: async (table, id) => {
        const text = await this.inner.docBaseRead(table, id);
        return text ? parseDoc(text) : undefined;
      },
    },
  };

  readonly merge: MergeSurface = {
    manifest: {
      read: async (table, rowId, field): Promise<MergeManifest | undefined> => {
        const manifest = await this.inner.mergeManifestRead({ table, rowId, field });
        if (manifest === null || manifest === undefined) return undefined;
        const checkpoint =
          manifest.checkpoint ??
          (manifest.checkpointHash === undefined
            ? null
            : {
                hash: manifest.checkpointHash,
                throughCursor: manifest.checkpointThroughCursor ?? null,
              });
        return {
          table: manifest.table,
          rowId: manifest.rowId,
          field: manifest.field,
          kind: manifest.kind,
          epoch: safeInteger(manifest.epoch, "merge manifest epoch"),
          version: safeInteger(manifest.version, "merge manifest version"),
          frontier: manifest.frontier,
          acceptedFrontier: manifest.acceptedFrontier,
          ...(manifest.acceptedCursor === null ? {} : { acceptedCursor: manifest.acceptedCursor }),
          ...(checkpoint === null
            ? {}
            : {
                checkpoint: {
                  hash: checkpoint.hash,
                  ...(checkpoint.throughCursor === null
                    ? {}
                    : { throughCursor: checkpoint.throughCursor }),
                },
              }),
        };
      },
    },
    checkpoint: {
      read: async (table, rowId, field, epoch): Promise<MergeCheckpoint | undefined> => {
        const checkpoint = await this.inner.mergeCheckpointRead({ table, rowId, field, epoch });
        if (checkpoint === null || checkpoint === undefined) return undefined;
        return {
          table: checkpoint.table,
          rowId: checkpoint.rowId,
          field: checkpoint.field,
          kind: checkpoint.kind,
          epoch: safeInteger(checkpoint.epoch, "merge checkpoint epoch"),
          hash: checkpoint.hash,
          ...(checkpoint.throughCursor === null ? {} : { throughCursor: checkpoint.throughCursor }),
          createdTime: safeInteger(checkpoint.createdTime, "merge checkpoint created time"),
          bytes: checkpoint.bytes,
        };
      },
    },
    effect: {
      read: async (table, rowId, field, effectId): Promise<MergeEffect | undefined> => {
        const effect = await this.inner.mergeEffectRead({ table, rowId, field, effectId });
        return effect === null || effect === undefined ? undefined : unpack.mergeEffect(effect);
      },
      page: {
        read: async (request: MergeEffectPageRead): Promise<MergeEffectPage> => {
          const page = await this.inner.mergeEffectPageRead({
            ...request,
            cursor: request.cursor,
          });
          return {
            entries: page.entries.map((entry) => unpack.mergeEffect(entry)),
            ...(page.cursor === null || page.cursor === undefined
              ? {}
              : {
                  cursor: {
                    createdTime: safeInteger(page.cursor.createdTime, "merge effect cursor time"),
                    effectId: page.cursor.effectId,
                    cursor: page.cursor.cursor,
                  },
                }),
            isDone: page.isDone,
          };
        },
      },
    },
    materialize: {
      read: async (table, rowId, ops) =>
        (
          await this.inner.mergeMaterializeRead(
            table,
            rowId,
            ops?.map((entry) => pack.mergeOp(entry)),
          )
        ).map((value) => ({
          field: value.field,
          kind: value.kind,
          bytes: new Uint8Array(value.bytes).buffer,
          hash: value.hash,
        })),
    },
    observation: {
      read: async (table, rowId, field) => {
        const json = await this.inner.mergeObservationRead(table, rowId, field);
        return json === null || json === undefined ? undefined : mergeObservation(json);
      },
    },
    value: {
      read: async (table, rowId, field, ops) => {
        const json = await this.inner.mergeValueRead(
          table,
          rowId,
          field,
          ops?.map((entry) => pack.mergeOp(entry)),
        );
        return json === null || json === undefined ? undefined : decode(json);
      },
    },
  };

  readonly local: LocalSurface = {
    fields: {
      read: async (table, id) => {
        const fields = JSON.parse(await this.inner.localFieldsRead(table, id)) as Record<
          string,
          unknown
        >;
        reviveDoc(fields);
        assertNoPendingCommitTs(fields, "persisted device fields");
        return fields;
      },
    },
  };

  readonly result: ResultSurface = {
    read: async (key) => {
      const entry = await this.inner.resultRead(key);
      return entry ? unpack.resultEntry(entry) : undefined;
    },
    write: (entry) => this.inner.resultWrite(pack.resultEntry(entry)),
    delete: (key) => this.inner.resultDelete(key),
  };

  readonly key: KeySurface = {
    page: {
      read: async (spec) => {
        const slot = this.readCache.keySlot(spec);
        const cached = this.readCache.readKey(slot);
        if (cached) return cached;
        const bindingSpec = this.toBindingReadSpec(spec);
        const page = await this.inner.keyPageRead(bindingSpec);
        const keys = JSON.parse(page.text) as { ids: string[]; cts: number[] };
        return this.readCache.writeKey(slot, {
          ids: keys.ids,
          creationTimes: keys.cts,
          cursor: page.cursor ?? null,
        });
      },
    },
  };

  readonly clock: ClockSurface = {
    read: () => this.inner.clockRead(),
  };

  readonly mutation: MutationSurface = {
    write: async (call: MutationCall, options?: { fresh?: boolean }) => {
      const bindingCall = {
        args: call.args,
        mutationId: call.mutationId,
        name: call.name,
      };
      if (options?.fresh) {
        return unpack.mutationRecord(await this.inner.mutationCacheWrite(bindingCall));
      }
      return unpack.mutationRecord(await this.inner.mutationCacheRead(bindingCall));
    },
    fail: async (mutationId, error) => {
      await this.inner.mutationFail(mutationId, error);
    },
  };

  readonly ledger: LedgerSurface = {
    delete: async (upToSeq) => {
      const result = await this.inner.ledgerDelete(upToSeq);
      return {
        commitsDeleted: Number(result.commitsDeleted),
        mutationsDeleted: Number(result.mutationsDeleted),
      };
    },
  };

  readonly blob: BlobSurface = {
    read: async (key) => {
      const bytes = await this.inner.blobRead(key);
      if (bytes === null) return null;
      return new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    },
    write: (key, bytes) => this.inner.blobWrite(key, bytes),
    delete: (key) => this.inner.blobDelete(key),
  };

  readonly id: IdSurface = {
    write: (mapping) => this.inner.idWrite(pack.idMapping(mapping)),
    read: async (table, localId) => {
      const row = await this.inner.idRead(table, localId);
      return row ? unpack.idMapping(row) : undefined;
    },
    page: {
      read: async (table) =>
        (await this.inner.idPageRead(table)).map((entry) => unpack.idMapping(entry)),
    },
    delete: (table, localId) => this.inner.idDelete(table, localId),
  };

  readonly file: FileSurface = {
    write: (input) => this.inner.fileWrite(pack.fileStore(input)),
    meta: {
      write: (metadata) => this.inner.fileMetaWrite(pack.fileMetadata(metadata)),
    },
    read: async (storageId) => {
      const row = await this.inner.fileRead(storageId);
      return row ? unpack.fileMetadata(row) : undefined;
    },
    delete: (storageId) => this.inner.fileDelete(storageId),
  };

  readonly upload: UploadSurface = {
    write: (upload) => this.inner.uploadWrite(pack.pendingUpload(upload)),
    read: async () => (await this.inner.uploadRead()).map((entry) => unpack.pendingUpload(entry)),
    lease: {
      write: async (args) => {
        const row = await this.inner.uploadLeaseWrite(args);
        return row ? unpack.pendingUpload(row) : undefined;
      },
    },
    complete: (localStorageId, owner, convexId, nowMs) =>
      this.inner.uploadComplete(localStorageId, owner, convexId, nowMs),
    delete: (localStorageId) => this.inner.uploadDelete(localStorageId),
  };

  readonly schedule: ScheduleSurface = {
    write: (job) => this.inner.scheduleWrite(pack.scheduledJob(job)),
    read: async () => (await this.inner.scheduleRead()).map((entry) => unpack.scheduledJob(entry)),
    wake: { read: async () => (await this.inner.scheduleWakeRead()) ?? undefined },
    lease: {
      write: async (nowMs) => {
        const row = await this.inner.scheduleLeaseWrite(nowMs);
        return row ? unpack.scheduledJob(row) : undefined;
      },
    },
    complete: async (jobId, nowMs) => {
      const row = await this.inner.scheduleComplete(jobId, nowMs);
      return this.fromScheduleTransition(jobId, row);
    },
    fail: async (jobId, nowMs) => {
      const row = await this.inner.scheduleFail(jobId, nowMs);
      return this.fromScheduleTransition(jobId, row);
    },
    cancel: async (jobId, nowMs) => {
      const row = await this.inner.scheduleCancel(jobId, nowMs);
      return this.fromScheduleTransition(jobId, row);
    },
  };

  async setup(schema: StoreSchema): Promise<void> {
    await this.inner.setup(schema);
    this.adoptSchema(schema);
  }

  private adoptSchema(schema: StoreSchema): void {
    this.readCache.adoptSchema(schema);
  }

  async commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult> {
    let batchHasCommitTs = batch.pendingCommitTs === true;
    const bindingBatch = {
      docWrites: batch.docWrites.map((docWrite) => {
        let pendingCommitTs =
          docWrite.pendingCommitTs === true || hasPendingCommitTs(docWrite.data);
        const cols = pack.columns(docWrite.cols, () => {
          pendingCommitTs = true;
        });
        if (pendingCommitTs) batchHasCommitTs = true;
        return {
          table: docWrite.table,
          id: docWrite.id,
          data: encodeDocData(docWrite.data),
          cols,
          creationTime: docWrite.creationTime,
          ...(pendingCommitTs ? { pendingCommitTs: true as const } : {}),
        };
      }),
      mergeOps: (batch.mergeOps ?? []).map((entry) => pack.mergeOp(entry)),
      mergeRestores: (batch.mergeRestores ?? []).map((restore) =>
        "clear" in restore
          ? restore
          : {
              ...restore,
              bytes: new Uint8Array(restore.bytes),
            },
      ),
      deletes: batch.deletes,
      localFieldWrites: (batch.localFieldWrites ?? []).map((write) => {
        const pendingCommitTs = write.pendingCommitTs === true || hasPendingCommitTs(write.value);
        if (pendingCommitTs) batchHasCommitTs = true;
        return {
          table: write.table,
          id: write.id,
          field: write.field,
          valueJson: encode(write.value),
          ...(pendingCommitTs ? { pendingCommitTs: true as const } : {}),
        };
      }),
      localFieldDeletes: batch.localFieldDeletes ?? [],
      freshIds: batch.freshIds ?? [],
      dataOnlyIds: batch.dataOnlyIds ?? [],
      idMappings: (batch.idMappings ?? []).map((entry) => pack.idMapping(entry)),
      schedules: (batch.schedules ?? []).map((entry) => pack.scheduledJob(entry)),
    };
    const bindingOptions = pack.commitOptions(options, batchHasCommitTs);
    const result = await this.inner.commit(bindingBatch, bindingOptions);
    const commit = unpack.commitResult(result);
    if (commit.commitTs !== undefined) resolveBatchCommitTs(batch, commit.commitTs);
    this.readCache.applyCommit(commit.changedTables, batch);
    return commit;
  }

  async commitOneDocWrite(
    commit: OneDocWriteCommit,
    options?: CommitOptions,
  ): Promise<CommitResult> {
    const docWrite = commit.docWrite;
    const pendingCommitTs = docWrite.pendingCommitTs === true || hasPendingCommitTs(docWrite.data);
    if (
      pendingCommitTs ||
      options?.commitTs === true ||
      !hasMethod(this.inner, "commitOneDocWriteEncoded")
    ) {
      const row = { table: docWrite.table, id: docWrite.id };
      return await this.commit(
        {
          docWrites: [docWrite],
          deletes: [],
          freshIds: commit.fresh ? [row] : [],
          dataOnlyIds: commit.dataOnly ? [row] : [],
          ...(pendingCommitTs ? { pendingCommitTs: true } : {}),
        },
        options,
      );
    }
    const data = encodeDocData(docWrite.data);
    const mutation = bindingCommitMutation(options);
    if (options?.changes === "omit") {
      const encodedCols = commit.dataOnly ? EMPTY_ENCODED_COL_KEYS : encodeColKeys(docWrite.cols);
      const commitSeq = await this.inner.commitOneDocWriteEncoded?.(
        docWrite.table,
        docWrite.id,
        data,
        encodedCols,
        docWrite.creationTime,
        options.source,
        mutation.mutationId,
        mutation.mutationName,
        mutation.mutationArgs,
        mutation.mutationResult,
        commit.fresh,
        commit.dataOnly,
        mutation.mutationIsFresh,
      );
      if (commitSeq === undefined) throw new Error("storage fast path returned no commit sequence");
      const resultCommit = {
        changedTables: [docWrite.table],
        changes: [],
        commitSeq: safeCommitSeq(commitSeq),
      };
      this.readCache.applyOneDocWrite(resultCommit.changedTables, commit);
      return resultCommit;
    }
    throw new Error("one-doc commit requires changes: omit");
  }

  async clear(): Promise<void> {
    await this.inner.clear();
    this.readCache.clear();
  }

  close(): Promise<void> {
    this.readCache.clear();
    return Promise.resolve(this.inner.close());
  }

  readonly wal = {
    write: (): Promise<void> => Promise.resolve(this.inner.walWrite()),
    checkpointDue: (): boolean => this.inner.walCheckpointDue?.() ?? false,
  };

  readCacheStats(): ReadCacheStats {
    return this.readCache.stats();
  }

  async dirtyHeadsDebugRead(): Promise<DirtyHeadDebug[]> {
    const heads = await this.inner.dirtyHeadsDebugRead();
    return heads.map((entry) => unpack.dirtyHead(entry));
  }

  async remoteDocDebugRead(table: string, localId: string): Promise<RemoteDocDebug | undefined> {
    const state = await this.inner.remoteDocDebugRead(table, localId);
    return state ? unpack.projection(state) : undefined;
  }

  async remoteCursorDebugRead(subscription: string): Promise<string | undefined> {
    return (await this.inner.remoteCursorDebugRead(subscription)) ?? undefined;
  }

  async remoteMemberDebugRead(
    subscription: string,
  ): Promise<Array<{ serverDocumentId: string; table: string }>> {
    return JSON.parse(await this.inner.remoteMemberDebugRead(subscription)) as Array<{
      serverDocumentId: string;
      table: string;
    }>;
  }

  clearReadCacheForBench(): void {
    this.readCache.clear();
  }

  private toBindingReadSpec(spec: ReadSpec): BindingReadSpec {
    return {
      table: spec.table,
      index: spec.index,
      bounds: this.toBindingBounds(spec.table, spec.index, spec.bounds),
      order: spec.order,
      pageSize: spec.pageSize,
      cursor: spec.cursor,
      resumeAfterKey: spec.resumeAfterKey && spec.resumeAfterKey.map((value) => pack.tagged(value)),
      merge: spec.merge ? [...spec.merge] : undefined,
    };
  }

  private toBindingCountSpec(spec: CountSpec): BindingCountSpec {
    return {
      table: spec.table,
      index: spec.index,
      bounds: this.toBindingBounds(spec.table, spec.index, spec.bounds),
    };
  }

  private async fromScheduleTransition(
    jobId: string,
    row: BindingScheduledJob | boolean | null | undefined,
  ): Promise<ScheduledJob | undefined> {
    if (!row) return undefined;
    if (row === true) {
      const rows = await this.inner.scheduleRead();
      const found = rows.find((job) => job.jobId === jobId);
      return found ? unpack.scheduledJob(found) : undefined;
    }
    return unpack.scheduledJob(row);
  }

  private toBindingBounds(
    tableName: string,
    indexName: string | undefined,
    bounds: Bound[] | undefined,
  ): BindingBound[] | undefined {
    if (!bounds) return undefined;
    if (!indexName) {
      throw new Error(`missing index for bounds on ${tableName}`);
    }
    return bounds.map((bound) =>
      bound.kind === "eq"
        ? { kind: "eq", value: pack.tagged(bound.value) }
        : {
            kind: "range",
            lower: bound.lower === undefined ? undefined : pack.tagged(bound.lower),
            lowerInclusive: bound.lowerInclusive,
            upper: bound.upper === undefined ? undefined : pack.tagged(bound.upper),
            upperInclusive: bound.upperInclusive,
          },
    );
  }
}

function requiredString(value: string | undefined, name: string): string {
  if (value === undefined) throw new Error(`storage ${name} is missing`);
  return value;
}

function requiredActorId(value: string, name: string): string {
  if (!/^[0-9a-f]{32}$/.test(value) || value === "00000000000000000000000000000000") {
    throw new Error(`storage ${name} must be a nonzero lowercase 32-hex string`);
  }
  return value;
}

function optionalSafeInteger(
  value: bigint | number | null | undefined,
  name: string,
): number | undefined {
  return value === null || value === undefined ? undefined : safeInteger(value, name);
}

function safeInteger(value: bigint | number | undefined, name: string): number {
  if (value === undefined) throw new Error(`storage ${name} is missing`);
  if (typeof value === "bigint") {
    if (value > BigInt(Number.MAX_SAFE_INTEGER) || value < BigInt(Number.MIN_SAFE_INTEGER)) {
      throw new Error(`storage ${name} exceeds safe integer range: ${value}`);
    }
    return Number(value);
  }
  if (!Number.isSafeInteger(value)) {
    throw new Error(`storage ${name} is not a safe integer: ${String(value)}`);
  }
  return value;
}

function mergeObservation(json: string): MergeObservation {
  const envelope = record(JSON.parse(json));
  if (envelope === undefined) {
    throw new Error("storage merge observation is not an object");
  }
  if (
    envelope.kind !== "text" &&
    envelope.kind !== "count" &&
    envelope.kind !== "doc" &&
    envelope.kind !== "set"
  ) {
    throw new Error(`storage merge observation kind is invalid: ${String(envelope.kind)}`);
  }
  const observation = record(envelope.observation);
  if (observation === undefined) {
    throw new Error("storage merge observation table is not an object");
  }
  for (const [id, container] of Object.entries(observation)) {
    const kind = record(container)?.kind;
    if (kind === undefined) {
      throw new Error(`storage merge observation container ${id} is not an object`);
    }
    if (
      kind !== "register" &&
      kind !== "count" &&
      kind !== "set" &&
      kind !== "map" &&
      kind !== "sequence" &&
      kind !== "text" &&
      kind !== "tree"
    ) {
      throw new Error(`storage merge observation container ${id} has invalid kind`);
    }
  }
  return {
    kind: envelope.kind,
    epoch: safeInteger(envelope.epoch as number | bigint | undefined, "merge observation epoch"),
    version: safeInteger(
      envelope.version as number | bigint | undefined,
      "merge observation version",
    ),
    observation: structuredClone(observation),
  };
}

function safeCommitSeq(commitSeq: bigint | number): number {
  if (typeof commitSeq === "bigint") {
    if (commitSeq > BigInt(Number.MAX_SAFE_INTEGER)) {
      throw new Error(`storage commitSeq exceeds Number.MAX_SAFE_INTEGER: ${commitSeq}`);
    }
    return Number(commitSeq);
  }
  if (!Number.isSafeInteger(commitSeq)) {
    throw new Error(`storage commitSeq is not a safe integer: ${String(commitSeq)}`);
  }
  return commitSeq;
}

const MAX_DOCUMENT_BYTES = 1024 * 1024;

function encodeDocData(data: Parameters<typeof encode>[0]): string {
  const encoded = encode(data);
  if (encoded.charCodeAt(0) !== 0x7b) {
    throw new Error(`stored document data must be a JSON object, got: ${encoded.slice(0, 32)}`);
  }
  if (encoded.length > MAX_DOCUMENT_BYTES) {
    throw new Error(
      `document exceeds the maximum size of ${MAX_DOCUMENT_BYTES} bytes (got ${encoded.length}).`,
    );
  }
  return encoded;
}

function parseDocs(text: string): StoredDoc[] {
  const docs = JSON.parse(text) as StoredDoc[];
  for (const doc of docs) {
    reviveDoc(doc);
    assertNoPendingCommitTs(doc, "persisted storage document");
  }
  return docs;
}

function parseDeviceFields(text: string): Record<string, Record<string, unknown>> {
  const rows = JSON.parse(text) as Record<string, Record<string, unknown>>;
  for (const fields of Object.values(rows)) {
    reviveDoc(fields);
    assertNoPendingCommitTs(fields, "persisted device fields");
  }
  return rows;
}

function parseDoc(text: string): StoredDoc {
  const doc = JSON.parse(text) as StoredDoc;
  reviveDoc(doc);
  assertNoPendingCommitTs(doc, "persisted storage document");
  return doc;
}

function resolveBatchCommitTs(batch: WriteBatch, timestamp: bigint): void {
  for (const write of batch.docWrites) {
    if (write.pendingCommitTs !== true && !hasPendingCommitTs(write.data)) continue;
    write.data = knownPendingCommitTsRead(write.data, timestamp);
    if (Array.isArray(write.cols)) {
      for (const entry of write.cols) {
        if (pendingColumn(entry[1])) entry[1] = timestamp;
      }
    } else {
      for (const [name, value] of Object.entries(write.cols)) {
        if (pendingColumn(value)) write.cols[name] = timestamp;
      }
    }
    delete write.pendingCommitTs;
  }
  for (const write of batch.localFieldWrites ?? []) {
    if (write.pendingCommitTs !== true && !hasPendingCommitTs(write.value)) continue;
    write.value = knownPendingCommitTsRead(write.value, timestamp);
    delete write.pendingCommitTs;
  }
  delete batch.pendingCommitTs;
}

function checkedI64(value: bigint): bigint {
  const min = -(1n << 63n);
  const max = (1n << 63n) - 1n;
  if (value < min || value > max) throw new Error(`bigint out of i64 range: ${value}`);
  return value;
}

function parseCommitTs(value: string): bigint {
  try {
    const parsed = BigInt(value);
    const min = -(1n << 63n);
    const max = (1n << 63n) - 1n;
    if (parsed < min || parsed > max) throw new Error("out of range");
    return parsed;
  } catch {
    throw new Error(`storage returned an invalid commit timestamp: ${value}`);
  }
}

// The binding codec: TS shapes toward the native binding and back.
const pack = {
  commitOptions(
    options?: CommitOptions,
    batchHasCommitTs = false,
  ): BindingCommitOptions | undefined {
    if (!options && !batchHasCommitTs) return undefined;
    if (!options) return { commitTs: true };
    const mutation = bindingCommitMutation(options);
    const push =
      options.source === "local" && (options.mutation === "terminal" || options.mutation === "push")
        ? options.push
        : undefined;
    return {
      ...(options.commitTs === true || batchHasCommitTs ? { commitTs: true } : {}),
      includeChanges: options.changes === "include",
      ...mutation,
      ...(options.mutationResultCommitTs === true ? { mutationResultCommitTs: true as const } : {}),
      pushEnvelopeJson: push?.json,
      pushEnvelopeNowMs: push?.nowMs,
      ...(push?.afterImagesCommitTs === true ? { pushAfterImagesCommitTs: true as const } : {}),
      source: options.source,
    };
  },
  idMapping(mapping: IdMapping): BindingIdMapping {
    return {
      table: mapping.table,
      localId: mapping.localId,
      convexId: "convexId" in mapping ? mapping.convexId : undefined,
      state: mapping.mapping,
      createdTime: mapping.createdTime,
      updatedTime: mapping.updatedTime,
    };
  },
  mergeOp(op: NonNullable<WriteBatch["mergeOps"]>[number]): BindingMergeOp {
    switch (op.kind) {
      case "count.add":
        return { ...op, seedJson: encode(op.seed) };
      case "field.merge":
        return { ...op, seedJson: encode(op.seed), update: new Uint8Array(op.update) };
      case "set.add":
      case "set.delete":
        return {
          field: op.field,
          id: op.id,
          kind: op.kind,
          seedJson: encode(op.seed),
          table: op.table,
          valueJson: encode(op.value),
        };
      case "text.splice":
        return { ...op, seedJson: encode(op.seed) };
    }
  },
  resultEntry(entry: ResultEntry): BindingResultEntry {
    return {
      key: entry.key,
      function: entry.function,
      args: entry.args,
      schemaHash: entry.schemaHash,
      moduleHash: entry.moduleHash,
      skeleton: entry.skeleton,
      paths: entry.paths,
      skeletonHash: entry.skeletonHash,
      clock: entry.clock,
    };
  },
  fileMetadata(metadata: FileMetadata): BindingFileMetadata {
    return {
      storageId: metadata.storageId,
      sha256: metadata.sha256,
      size: metadata.size,
      contentType: metadata.contentType,
      source: metadata.source,
      createdTime: metadata.createdTime,
      updatedTime: metadata.updatedTime,
    };
  },
  fileStore(input: FileStore): BindingFileStore {
    return {
      bytes: input.bytes,
      metadata: pack.fileMetadata(input.metadata),
    };
  },
  pendingUpload(upload: PendingUpload): BindingPendingUpload {
    const claimed = upload.lease === "claimed" ? upload : undefined;
    return {
      localStorageId: upload.localStorageId,
      sha256: upload.sha256,
      size: upload.size,
      contentType: upload.contentType,
      state: upload.lease,
      owner: claimed?.owner,
      leaseUntil: claimed?.leaseUntil,
      createdTime: upload.createdTime,
      updatedTime: upload.updatedTime,
    };
  },
  scheduledJob(job: ScheduledJob): BindingScheduledJob {
    const leaseUntil = job.state === "running" ? job.leaseUntil : undefined;
    return {
      jobId: job.jobId,
      kind: job.kind,
      name: job.name,
      args: job.args,
      dueTime: job.dueTime,
      state: job.state,
      leaseUntil,
      createdTime: job.createdTime,
      updatedTime: job.updatedTime,
    };
  },
  column(name: string, value: ColValue): BindingColValue {
    return { name, ...pack.tagged(value, true) };
  },
  columns(cols: ColValues, pending?: () => void): BindingColValue[] {
    const entries = Array.isArray(cols) ? cols : Object.entries(cols);
    return entries.map(([name, value]) => {
      if (pendingColumn(value)) pending?.();
      return pack.column(name, value);
    });
  },
  tagged(value: ColValue, allowPending = false): BindingTaggedValue {
    if (pendingColumn(value)) {
      if (!allowPending) return { int: ((1n << 63n) - 1n).toString() };
      return { commitTs: true };
    }
    if (value === undefined) return { undef: true };
    if (value === null) return {};
    if (typeof value === "string") return { text: value };
    if (typeof value === "boolean") return { bool: value };
    if (typeof value === "bigint") return { int: checkedI64(value).toString() };
    if (typeof value === "number") return { real: value };
    throw new Error(`unsupported index value: ${String(value)}`);
  },
};

const unpack = {
  mutationRecord(record: BindingMutationRecord): MutationRecord {
    if (!record.mutationId) throw new Error("storage mutation record is missing mutationId");
    const commitSeq = record.commitSeq ?? undefined;
    return {
      commitSeq: commitSeq === undefined ? undefined : safeCommitSeq(commitSeq),
      error: record.error ?? undefined,
      mutationId: record.mutationId,
      result: record.result ?? undefined,
      status: record.status,
    };
  },
  commitResult(result: BindingCommitResult): CommitResult {
    const mergeOps = (result.mergeOps ?? []).map((entry) => unpack.mergeWireOp(entry));
    return {
      changedTables: result.changedTables,
      changes: (result.changes ?? []).map((entry) => unpack.rowChange(entry)),
      commitSeq: safeCommitSeq(result.commitSeq),
      ...(result.commitTs === undefined || result.commitTs === null
        ? {}
        : { commitTs: parseCommitTs(result.commitTs) }),
      ...(mergeOps.length > 0 ? { mergeOps } : {}),
    };
  },
  mergeWireOp(op: BindingMergeWireOp): CommitMergeWireOp {
    if (op.kind !== "text" && op.kind !== "count" && op.kind !== "doc" && op.kind !== "set") {
      throw new Error(`unknown merge wire op kind: ${op.kind}`);
    }
    let intent: CommitMergeWireOp["intent"];
    try {
      intent = JSON.parse(op.intentJson) as CommitMergeWireOp["intent"];
    } catch {
      throw new Error("merge wire intent is not JSON");
    }
    if (!intent || typeof intent !== "object" || !("op" in intent)) {
      throw new Error("merge wire intent is not a canonical operation object");
    }
    return {
      effectId: op.effectId,
      actorId: requiredActorId(op.actorId, "merge wire operation actorId"),
      table: op.table,
      rowId: op.rowId,
      field: op.field,
      kind: op.kind,
      payload: op.payload,
      hash: op.hash,
      intent,
    };
  },
  rowChange(change: BindingRowChange): StorageRowChange {
    if (change.op === "delete") return { id: change.id, op: "delete", table: change.table };
    if (change.op !== "write") throw new Error(`unknown storage row change op: ${change.op}`);
    const row =
      typeof change.row === "string"
        ? (JSON.parse(change.row) as Record<string, unknown>)
        : change.row;
    if (!row || typeof row !== "object") {
      throw new Error(`storage row change for ${change.table}:${change.id} is missing row`);
    }
    reviveDoc(row);
    assertNoPendingCommitTs(row, "persisted storage row");
    return { id: change.id, op: "write", row, table: change.table };
  },
  idMapping(mapping: BindingIdMapping): IdMapping {
    const base = {
      table: mapping.table,
      localId: requiredString(mapping.localId, "id mapping localId"),
      createdTime: safeInteger(mapping.createdTime, "id mapping createdTime"),
      updatedTime: safeInteger(mapping.updatedTime, "id mapping updatedTime"),
    };
    if (mapping.state === "local") {
      if (mapping.convexId != null) throw new Error("local ID mapping cannot contain convexId");
      return { ...base, mapping: "local" };
    }
    if (mapping.state === "mapped") {
      if (mapping.convexId == null) throw new Error("mapped ID mapping requires convexId");
      return { ...base, mapping: "mapped", convexId: mapping.convexId };
    }
    return {
      ...base,
      mapping: "deleted",
      ...(mapping.convexId == null ? {} : { convexId: mapping.convexId }),
    };
  },
  resultEntry(entry: BindingResultEntry): ResultEntry {
    return {
      key: entry.key,
      function: entry.function,
      args: entry.args,
      schemaHash: entry.schemaHash,
      moduleHash: entry.moduleHash,
      skeleton: new Uint8Array(
        entry.skeleton.buffer,
        entry.skeleton.byteOffset,
        entry.skeleton.byteLength,
      ),
      paths: new Uint8Array(entry.paths.buffer, entry.paths.byteOffset, entry.paths.byteLength),
      skeletonHash: entry.skeletonHash,
      clock: entry.clock,
    };
  },
  dirtyHead(head: BindingDirtyHeadDebug): DirtyHeadDebug {
    return {
      table: head.table,
      id: head.id,
      op: head.op,
      firstCommitSeq: safeInteger(head.firstCommitSeq, "dirty head firstCommitSeq"),
      updatedCommitSeq: safeInteger(head.updatedCommitSeq, "dirty head updatedCommitSeq"),
      createdTime: safeInteger(head.createdTime, "dirty head createdTime"),
      updatedTime: safeInteger(head.updatedTime, "dirty head updatedTime"),
      serverDocumentId: head.serverDocumentId ?? undefined,
      baseProjectionHash: head.baseProjectionHash ?? undefined,
      baseRootId: head.baseRootId ?? undefined,
      baseNodeId: head.baseNodeId ?? undefined,
      logicalClock: head.logicalClock,
    };
  },
  projection(state: BindingRemoteDocDebug): RemoteDocDebug {
    return {
      table: state.table,
      localDocumentId: state.localDocumentId,
      currentRevId: state.currentRevId,
      serverDocumentId: state.serverDocumentId,
      projectionHash: state.projectionHash,
      currentRootId: state.currentRootId ?? undefined,
      currentNodeId: state.currentNodeId ?? undefined,
      serverBase: state.serverBase ?? undefined,
      logicalClock: state.logicalClock,
      updatedTime: safeInteger(state.updatedTime, "projection updatedTime"),
    };
  },
  mergeEffect(effect: BindingMergeEffect): MergeEffect {
    return {
      effectId: effect.effectId,
      ...(effect.actorId === null || effect.actorId === undefined
        ? {}
        : { actorId: requiredActorId(effect.actorId, "merge effect actorId") }),
      table: effect.table,
      rowId: effect.rowId,
      field: effect.field,
      kind: effect.kind,
      epoch: safeInteger(effect.epoch, "merge effect epoch"),
      hash: effect.hash,
      ...(effect.intent === null || effect.intent === undefined
        ? {}
        : {
            intent:
              effect.intentJson === undefined || effect.intentJson === null
                ? (effect.intent as MergeEffect["intent"])
                : (JSON.parse(effect.intentJson) as MergeEffect["intent"]),
          }),
      status: effect.status,
      ...(effect.cursor === null || effect.cursor === undefined ? {} : { cursor: effect.cursor }),
      createdTime: safeInteger(effect.createdTime, "merge effect created time"),
      bytes: effect.bytes,
    };
  },
  fileMetadata(metadata: BindingFileMetadata): FileMetadata {
    return {
      storageId: requiredString(metadata.storageId, "file storageId"),
      sha256: metadata.sha256,
      size: safeInteger(metadata.size, "file size"),
      contentType: metadata.contentType ?? undefined,
      source: metadata.source ?? undefined,
      createdTime: safeInteger(metadata.createdTime, "file createdTime"),
      updatedTime: safeInteger(metadata.updatedTime, "file updatedTime"),
    };
  },
  pendingUpload(upload: BindingPendingUpload): PendingUpload {
    const base = {
      localStorageId: requiredString(upload.localStorageId, "upload localStorageId"),
      sha256: upload.sha256,
      size: safeInteger(upload.size, "upload size"),
      contentType: upload.contentType ?? undefined,
      createdTime: safeInteger(upload.createdTime, "upload createdTime"),
      updatedTime: safeInteger(upload.updatedTime, "upload updatedTime"),
    };
    const owner = upload.owner ?? undefined;
    const leaseUntil = optionalSafeInteger(upload.leaseUntil, "upload leaseUntil");
    if (upload.state === "pending" && owner === undefined && leaseUntil === undefined) {
      return { ...base, lease: "pending" };
    }
    if (upload.state === "claimed" && owner !== undefined && leaseUntil !== undefined) {
      return { ...base, lease: "claimed", owner, leaseUntil };
    }
    throw new Error(`Invalid upload lease for state ${upload.state}.`);
  },
  scheduledJob(job: BindingScheduledJob): ScheduledJob {
    const base = {
      jobId: requiredString(job.jobId, "scheduled jobId"),
      kind: job.kind,
      name: job.name,
      args: job.args,
      dueTime: safeInteger(job.dueTime, "scheduled dueTime"),
      createdTime: safeInteger(job.createdTime, "scheduled createdTime"),
      updatedTime: safeInteger(job.updatedTime, "scheduled updatedTime"),
    };
    const leaseUntil = optionalSafeInteger(job.leaseUntil, "scheduled leaseUntil");
    if (job.state === "running" && leaseUntil !== undefined) {
      return { ...base, state: "running", leaseUntil };
    }
    if (job.state !== "running" && leaseUntil === undefined) {
      return { ...base, state: job.state };
    }
    throw new Error(`Invalid scheduled lease for state ${job.state}.`);
  },
};
