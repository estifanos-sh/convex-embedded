import { storageError } from "../lib/error";
import { hasPendingCommitTs } from "../runtime/pending";
import type { StoreBinding } from "./binding";
import { EMPTY_ENCODED_COL_KEYS, encodeColKeys } from "./keys";
import {
  Batch,
  Bytes,
  Candidate,
  Changes,
  Checkpoint,
  Commit,
  Count,
  Deleted,
  DeviceFields,
  Doc,
  Effect,
  Execution,
  File,
  Head,
  Identity,
  Job,
  Keys,
  Manifest,
  Mapping,
  Mappings,
  Materialization,
  Members,
  Mutation,
  Observation,
  Op,
  Options,
  Page,
  Projection,
  Result,
  Spec,
  Step,
  Text,
  Tick,
  Upload,
  Value,
  Visibility,
  type CommitOptionsShape,
  type CountSpecShape,
  type FileMetadataShape,
  type IdMappingShape,
  type MergeEffectCursorShape,
  type MergeOpShape,
  type PendingUploadShape,
  type ReadSpecShape,
  type ScheduledJobShape,
  type WriteBatchShape,
} from "./shape";
import type {
  CommitOptions,
  CommitResult,
  FieldRef,
  MergeAuthorPlan,
  MergeField,
  MergeFieldKind,
  MergeToken,
  OneDocWriteCommit,
  RemoteStartOptions,
  RemoteTick,
  ScheduledJob,
  StoreSchema,
  UploadLeaseWrite,
  WriteBatch,
} from "./types";

/*
 * The flat surface a Node or WASM artifact exports. Its method names are the artifact's own; its
 * value shapes are the ones `shape.ts` decodes. Nothing outside this file calls it directly.
 */

export interface BindingMergeManifest extends FieldRef {
  kind: MergeFieldKind;
  epoch: number | bigint;
  version: number | bigint;
  frontier: Uint8Array;
  acceptedFrontier: Uint8Array;
  acceptedCursor: string | null;
  checkpoint: { hash: string; throughCursor: string | null } | null;
  held: boolean;
}

export interface BindingMergeCheckpoint extends FieldRef {
  kind: MergeFieldKind;
  epoch: number | bigint;
  hash: string;
  throughCursor: string | null;
  createdTime: number | bigint;
  bytes: Uint8Array;
}

export interface BindingMergeEffect extends FieldRef {
  effectId: string;
  actorId: string | null;
  kind: MergeFieldKind;
  epoch: number | bigint;
  hash: string;
  intent: unknown;
  intentJson?: string | null;
  status: "pending" | "accepted" | "applied" | "rejected";
  cursor: string | null;
  createdTime: number | bigint;
  bytes: Uint8Array;
}

export interface BindingMergeEffectPage {
  entries: BindingMergeEffect[];
  cursor: MergeEffectCursorShape | null;
  isDone: boolean;
}

export interface BindingMergeRevisionSnapshot {
  field: string;
  kind: MergeFieldKind;
  bytes: Uint8Array;
  hash: string;
}

export interface BindingRowChange {
  id: string;
  op: string;
  row?: string | Record<string, unknown> | null;
  table: string;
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

export interface BindingCommitResult {
  changedTables: string[];
  changes?: BindingRowChange[];
  commitSeq: bigint | number;
  commitTs?: string | null;
  mergeOps?: BindingMergeWireOp[];
}

export interface BindingPage {
  text: string;
  cursor?: string | null;
  versions?: Record<string, number>;
  localFieldsJson?: string;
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

export interface BindingDirtyHeadDebug {
  table: string;
  id: string;
  op: "write" | "delete";
  firstCommitSeq: bigint | number;
  updatedCommitSeq: bigint | number;
  createdTime: bigint | number;
  updatedTime: bigint | number;
  serverDocumentId?: string | null;
  baseProjectionHash?: string | null;
  baseRootId?: string | null;
  baseNodeId?: string | null;
  logicalClock: number;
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

export interface BindingFieldAuthorRequest extends FieldRef {
  kind: MergeFieldKind;
}

export interface BindingFieldExecution {
  groupId: MergeToken;
  result: unknown;
  update: Uint8Array;
}

export interface BindingVisibilityGroup {
  groupId: MergeToken;
  operationId: MergeToken;
  update: Uint8Array;
}

export interface BindingChangePage {
  page: unknown[];
  isDone: boolean;
  continueCursor: string;
}

export interface BindingRemoteDocPush {
  actorQueueDepth?: number;
  actorQueueMs?: number;
  state: "blocked" | "settled" | "stale";
  tick: RemoteTick;
}

export interface BindingRemoteStartOptions extends Omit<
  RemoteStartOptions,
  "auth" | "notify" | "storeChanged"
> {
  auth?: (args: { forceRefreshToken: boolean }) => Promise<string | null>;
  notify?: (tick: RemoteTick) => void;
}

export interface NativeBinding {
  setup(schema: StoreSchema): Promise<void>;
  migrationPrepare(schema: StoreSchema): Promise<string>;
  migrationCopyStep(generation: number): Promise<string>;
  migrationBindPrepare(schema: StoreSchema, generation: number): Promise<void>;
  migrationMaterializeStep(generation: number): Promise<string>;
  migrationUnbind(): Promise<void>;
  migrationSetupComplete(generation: number): Promise<void>;
  originPageRead(
    generation: number,
    cursorJson: string | undefined,
    pageSize: number,
  ): Promise<string>;
  migrationRecordDispositionWrite(
    generation: number,
    identityKey: string,
    kind: number,
    recordKey: Uint8Array,
    migrationId: string,
    reason: string,
    discard: boolean,
  ): Promise<void>;
  migrationQueuePolicyWrite(generation: number, policyJson: string): Promise<boolean>;
  migrationQueuePolicyStateRead(generation: number): Promise<string>;
  migrationFinalizePrepare(schema: StoreSchema, generation: number): Promise<void>;
  migrationCutover(schema: StoreSchema, generation: number): Promise<void>;
  migrationDeleteStep(generation: number): Promise<string>;
  identityRead(): Promise<string>;
  identityWrite(identityKey: string, identityJson?: string): Promise<void>;
  mutationCacheRead(call: BindingMutationCall): Promise<BindingMutationRecord>;
  mutationCacheWrite(call: BindingMutationCall): Promise<BindingMutationRecord>;
  mutationFail(mutationId: string, error: string): Promise<void>;
  clockRead(): number;
  leaderFenceWrite(): Promise<string>;
  commit(batch: WriteBatchShape, options?: CommitOptionsShape): Promise<BindingCommitResult>;
  commitOneDocWriteEncoded(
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
  mergeManifestRead(field: FieldRef): Promise<BindingMergeManifest | null | undefined>;
  mergeFieldHasPending(field: FieldRef): Promise<boolean>;
  mergeMaterializedRead(
    table: string,
    rowId: string,
    field: string,
    requestJson: string,
  ): Promise<string | null | undefined>;
  mergeCheckpointRead(
    field: FieldRef & { epoch: number },
  ): Promise<BindingMergeCheckpoint | null | undefined>;
  mergeEffectRead(
    field: FieldRef & { effectId: string },
  ): Promise<BindingMergeEffect | null | undefined>;
  mergeEffectPageRead(
    request: FieldRef & { epoch: number; cursor?: MergeEffectCursorShape; limit: number },
  ): Promise<BindingMergeEffectPage>;
  mergeChangeList(field: FieldRef & { limit: number; cursor?: string }): Promise<BindingChangePage>;
  mergeChangeCursor(field: FieldRef): Promise<string>;
  mergeFieldAuthorExecute(
    request: BindingFieldAuthorRequest,
    plan: MergeAuthorPlan,
  ): BindingFieldExecution | Promise<BindingFieldExecution>;
  mergeFieldVisibilityEncode(
    request: BindingFieldAuthorRequest,
    targetGroupId: MergeToken,
    visible: boolean,
  ): Promise<BindingVisibilityGroup>;
  mergeMaterializeRead(
    table: string,
    rowId: string,
    ops?: MergeOpShape[],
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
    ops?: MergeOpShape[],
  ): Promise<string | null | undefined>;
  docPageRead(spec: ReadSpecShape): Promise<BindingPage>;
  keyPageRead(spec: ReadSpecShape): Promise<BindingPage>;
  docCountRead(spec: CountSpecShape): Promise<number | bigint | null>;
  ledgerDelete(upToSeq: number): Promise<{
    commitsDeleted: bigint | number;
    mutationsDeleted: bigint | number;
  }>;
  walWrite(): Promise<void> | void;
  walCheckpointDue(): boolean;
  blobRead(key: string): Promise<Uint8Array | null>;
  blobWrite(key: string, bytes: Uint8Array): Promise<void>;
  blobDelete(key: string): Promise<void>;
  resultRead(key: string): Promise<BindingResultEntry | null | undefined>;
  resultWrite(entry: BindingResultEntry): Promise<boolean>;
  resultDelete(key: string): Promise<void>;
  docBaseRead(table: string, id: string): Promise<string | undefined | null>;
  idWrite(mapping: IdMappingShape): Promise<void>;
  idRead(table: string, localId: string): Promise<IdMappingShape | null | undefined>;
  idPageRead(table: string): Promise<IdMappingShape[]>;
  idDelete(table: string, localId: string): Promise<void>;
  dirtyHeadsDebugRead(): Promise<BindingDirtyHeadDebug[]>;
  remoteDocDebugRead(
    table: string,
    localId: string,
  ): Promise<BindingRemoteDocDebug | null | undefined>;
  remoteCursorDebugRead(subscription: string): Promise<string | null | undefined>;
  remoteMemberDebugRead(subscription: string): Promise<string>;
  fileWrite(input: { bytes: Uint8Array; metadata: FileMetadataShape }): Promise<void>;
  fileMetaWrite(metadata: FileMetadataShape): Promise<void>;
  fileRead(storageId: string): Promise<FileMetadataShape | null | undefined>;
  fileDelete(storageId: string): Promise<void>;
  uploadWrite(upload: PendingUploadShape): Promise<void>;
  uploadRead(): Promise<PendingUploadShape[]>;
  uploadLeaseWrite(args: UploadLeaseWrite): Promise<PendingUploadShape | null | undefined>;
  uploadComplete(
    localStorageId: string,
    owner: string,
    convexId: string,
    nowMs: number,
  ): Promise<boolean>;
  uploadDelete(localStorageId: string): Promise<void>;
  scheduleWrite(job: ScheduledJobShape): Promise<void>;
  scheduleRead(): Promise<ScheduledJobShape[]>;
  scheduleWakeRead(): Promise<number | null | undefined>;
  scheduleLeaseWrite(nowMs: number): Promise<ScheduledJobShape | null | undefined>;
  scheduleComplete(
    jobId: string,
    nowMs: number,
  ): Promise<ScheduledJobShape | boolean | null | undefined>;
  scheduleFail(
    jobId: string,
    nowMs: number,
  ): Promise<ScheduledJobShape | boolean | null | undefined>;
  scheduleCancel(
    jobId: string,
    nowMs: number,
  ): Promise<ScheduledJobShape | boolean | null | undefined>;
  remoteStart(options: BindingRemoteStartOptions): Promise<void>;
  remoteClose(): Promise<void>;
  remotePull(localProgress: boolean): Promise<RemoteTick>;
  remoteIdentity(): Promise<string>;
  remoteDocPush(): Promise<BindingRemoteDocPush>;
  remoteScopeWrite(scopeJson: string): Promise<void>;
  clear(): Promise<void>;
  close(): Promise<void> | void;
}

export interface NativeArtifactStore {
  open(name: string, selectorKey?: string, defaultIdentityKey?: string): Promise<NativeBinding>;
}

/** The port over a Node or WASM artifact: each operation is its flat native call, decoded once. */
export class NativeStore implements StoreBinding {
  constructor(protected readonly native: NativeBinding) {}

  static async open(
    Store: NativeArtifactStore,
    name: string,
    selectorKey?: string,
    defaultIdentityKey?: string,
  ): Promise<NativeStore> {
    try {
      return new NativeStore(await Store.open(name, selectorKey, defaultIdentityKey));
    } catch (error) {
      throw storageError(error);
    }
  }

  setup(schema: StoreSchema): Promise<void> {
    return this.native.setup(schema);
  }

  async commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult> {
    const { shape, pendingCommitTs } = Batch.encode(batch);
    return Commit.decode(await this.native.commit(shape, Options.encode(options, pendingCommitTs)));
  }

  clear(): Promise<void> {
    return this.native.clear();
  }

  close(): Promise<void> {
    return Promise.resolve(this.native.close());
  }

  readonly clock: StoreBinding["clock"] = { read: () => this.native.clockRead() };

  readonly identity: StoreBinding["identity"] = {
    read: async () => Identity.decode(await this.native.identityRead()),
    write: (identityKey) => this.native.identityWrite(identityKey),
  };

  readonly migration: StoreBinding["migration"] = {
    prepare: async (schema) => Candidate.decode(await this.native.migrationPrepare(schema)),
    copy: async (generation) => Step.decode(await this.native.migrationCopyStep(generation)),
    bind: (schema, generation) => this.native.migrationBindPrepare(schema, generation),
    materialize: async (generation) =>
      Step.decode(await this.native.migrationMaterializeStep(generation)),
    unbind: () => this.native.migrationUnbind(),
    complete: (generation) => this.native.migrationSetupComplete(generation),
    finalize: (schema, generation) => this.native.migrationFinalizePrepare(schema, generation),
    cutover: (schema, generation) => this.native.migrationCutover(schema, generation),
    delete: async (generation) => Step.decode(await this.native.migrationDeleteStep(generation)),
    policy: {
      read: (generation) => this.native.migrationQueuePolicyStateRead(generation),
      write: (generation, policyJson) =>
        this.native.migrationQueuePolicyWrite(generation, policyJson),
    },
    disposition: {
      write: (generation, identityKey, kind, recordKey, migrationId, reason, discard) =>
        this.native.migrationRecordDispositionWrite(
          generation,
          identityKey,
          kind,
          recordKey,
          migrationId,
          reason,
          discard,
        ),
    },
  };

  readonly origin: StoreBinding["origin"] = {
    page: {
      read: (generation, cursorJson, pageSize) =>
        this.native.originPageRead(generation, cursorJson, pageSize),
    },
  };

  readonly mutation: StoreBinding["mutation"] = {
    write: async (call, options) =>
      Mutation.decode(
        options?.fresh
          ? await this.native.mutationCacheWrite(call)
          : await this.native.mutationCacheRead(call),
      ),
    fail: (mutationId, error) => this.native.mutationFail(mutationId, error),
  };

  readonly doc: StoreBinding["doc"] = {
    read: async (table, id, merge) => Doc.decode(await this.native.docRead(table, id, merge)),
    version: {
      read: async (table, id) =>
        Count.maybe(await this.native.docVersionRead(table, id), "document version"),
    },
    page: { read: async (spec) => Page.decode(await this.native.docPageRead(Spec.encode(spec))) },
    count: {
      read: async (spec) =>
        Count.maybe(await this.native.docCountRead(Spec.count(spec)), "document count") ?? null,
    },
    base: { read: async (table, id) => Doc.decode(await this.native.docBaseRead(table, id)) },
    commit: (commit, options) => this.commitOne(commit, options),
  };

  readonly local: StoreBinding["local"] = {
    fields: {
      read: async (table, id) => DeviceFields.decode(await this.native.localFieldsRead(table, id)),
    },
  };

  readonly key: StoreBinding["key"] = {
    page: { read: async (spec) => Keys.decode(await this.native.keyPageRead(Spec.encode(spec))) },
  };

  readonly merge: StoreBinding["merge"] = {
    manifest: { read: async (at) => Manifest.decode(await this.native.mergeManifestRead(at)) },
    checkpoint: {
      read: async (at, epoch) =>
        Checkpoint.decode(await this.native.mergeCheckpointRead({ ...at, epoch })),
    },
    effect: {
      read: async (at, effectId) =>
        Effect.decode(await this.native.mergeEffectRead({ ...at, effectId })),
      page: {
        read: async (request) => Effect.page(await this.native.mergeEffectPageRead(request)),
      },
    },
    materialize: {
      read: async (table, rowId, ops) =>
        Materialization.decode(
          await this.native.mergeMaterializeRead(
            table,
            rowId,
            ops?.map((op) => Op.encode(op)),
          ),
        ),
    },
    observation: {
      read: async (at) =>
        Observation.decode(await this.native.mergeObservationRead(at.table, at.rowId, at.field)),
    },
    value: {
      read: async (at, ops) =>
        Value.decode(
          await this.native.mergeValueRead(
            at.table,
            at.rowId,
            at.field,
            ops?.map((op) => Op.encode(op)),
          ),
        ),
    },
    field: (at) => new NativeMergeField(this.native, at),
    change: {
      list: async (at, page) =>
        Changes.decode(await this.native.mergeChangeList({ ...at, ...page })),
      cursor: (at) => this.native.mergeChangeCursor(at),
    },
  };

  readonly ledger: StoreBinding["ledger"] = {
    delete: async (upToSeq) => Deleted.decode(await this.native.ledgerDelete(upToSeq)),
  };

  readonly wal: StoreBinding["wal"] = {
    write: () => Promise.resolve(this.native.walWrite()),
    checkpointDue: () => this.native.walCheckpointDue(),
  };

  readonly blob: StoreBinding["blob"] = {
    read: async (key) => Bytes.maybe(await this.native.blobRead(key), "blob"),
    write: (key, bytes) => this.native.blobWrite(key, bytes),
    delete: (key) => this.native.blobDelete(key),
  };

  readonly result: StoreBinding["result"] = {
    read: async (key) => Result.decode(await this.native.resultRead(key)),
    write: (entry) => this.native.resultWrite(entry),
    delete: (key) => this.native.resultDelete(key),
  };

  readonly id: StoreBinding["id"] = {
    write: (mapping) => this.native.idWrite(Mapping.encode(mapping)),
    read: async (table, localId) => Mapping.maybe(await this.native.idRead(table, localId)),
    page: { read: async (table) => Mappings.decode(await this.native.idPageRead(table)) },
    delete: (table, localId) => this.native.idDelete(table, localId),
  };

  readonly file: StoreBinding["file"] = {
    write: (input) => this.native.fileWrite(File.store(input)),
    meta: { write: (metadata) => this.native.fileMetaWrite(File.encode(metadata)) },
    read: async (storageId) => File.decode(await this.native.fileRead(storageId)),
    delete: (storageId) => this.native.fileDelete(storageId),
  };

  readonly upload: StoreBinding["upload"] = {
    write: (upload) => this.native.uploadWrite(Upload.encode(upload)),
    read: async () => Upload.list(await this.native.uploadRead()),
    lease: { write: async (args) => Upload.decode(await this.native.uploadLeaseWrite(args)) },
    complete: (localStorageId, owner, convexId, nowMs) =>
      this.native.uploadComplete(localStorageId, owner, convexId, nowMs),
    delete: (localStorageId) => this.native.uploadDelete(localStorageId),
  };

  readonly schedule: StoreBinding["schedule"] = {
    write: (job) => this.native.scheduleWrite(Job.encode(job)),
    read: async () => Job.list(await this.native.scheduleRead()),
    wake: { read: async () => Count.maybe(await this.native.scheduleWakeRead(), "schedule wake") },
    lease: { write: async (nowMs) => Job.decode(await this.native.scheduleLeaseWrite(nowMs)) },
    complete: async (jobId, nowMs) =>
      this.transition(jobId, await this.native.scheduleComplete(jobId, nowMs)),
    fail: async (jobId, nowMs) =>
      this.transition(jobId, await this.native.scheduleFail(jobId, nowMs)),
    cancel: async (jobId, nowMs) =>
      this.transition(jobId, await this.native.scheduleCancel(jobId, nowMs)),
  };

  readonly remote: StoreBinding["remote"] = {
    start: (options) => {
      const { auth, notify, storeChanged: _storeChanged, ...rest } = options;
      return this.native.remoteStart({
        ...rest,
        auth: auth ? (args) => Promise.resolve(auth(args) ?? null) : undefined,
        notify: notify ? (tick) => notify(Tick.decode(tick)) : undefined,
      });
    },
    close: () => this.native.remoteClose(),
    pull: async (localProgress) => Tick.decode(await this.native.remotePull(localProgress)),
    identity: async () => Identity.remote(await this.native.remoteIdentity()),
    doc: { push: async () => Tick.push(await this.native.remoteDocPush()) },
    scope: { write: (scope) => this.native.remoteScopeWrite(JSON.stringify(scope)) },
  };

  readonly leader: StoreBinding["leader"] = {
    fence: { write: () => this.native.leaderFenceWrite() },
  };

  readonly debug: StoreBinding["debug"] = {
    heads: { read: async () => Head.list(await this.native.dirtyHeadsDebugRead()) },
    doc: {
      read: async (table, localId) =>
        Projection.decode(await this.native.remoteDocDebugRead(table, localId)),
    },
    cursor: {
      read: async (subscription) =>
        Text.maybe(await this.native.remoteCursorDebugRead(subscription), "remote cursor"),
    },
    member: {
      read: async (subscription) =>
        Members.decode(await this.native.remoteMemberDebugRead(subscription)),
    },
  };

  /** A transition the artifact acknowledged with `true` reads the job back by id. */
  private async transition(
    jobId: string,
    row: ScheduledJobShape | boolean | null | undefined,
  ): Promise<ScheduledJob | undefined> {
    if (row !== true) return Job.decode(row);
    return Job.list(await this.native.scheduleRead()).find((job) => job.jobId === jobId);
  }

  /**
   * The one-document fast path: encoded column keys and no change list. A write that awaits its
   * commit timestamp, or a caller that wants one, takes the batch commit instead.
   */
  private async commitOne(
    commit: OneDocWriteCommit,
    options?: CommitOptions,
  ): Promise<CommitResult> {
    const { docWrite } = commit;
    const pendingCommitTs = docWrite.pendingCommitTs === true || hasPendingCommitTs(docWrite.data);
    if (pendingCommitTs || options?.commitTs === true) {
      const row = { table: docWrite.table, id: docWrite.id };
      return this.commit(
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
    if (options?.changes !== "omit") throw new Error("one-doc commit requires changes: omit");
    const mutation = Options.mutation(options);
    const encodedCols = commit.dataOnly ? EMPTY_ENCODED_COL_KEYS : encodeColKeys(docWrite.cols);
    const commitSeq = await this.native.commitOneDocWriteEncoded(
      docWrite.table,
      docWrite.id,
      Doc.data(docWrite.data),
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
    return { changedTables: [docWrite.table], changes: [], commitSeq: Commit.seq(commitSeq) };
  }
}

/** One field's engine on a native artifact; the field travels as the request's address. */
export class NativeMergeField implements MergeField {
  constructor(
    private readonly native: NativeBinding,
    private readonly at: FieldRef,
  ) {}

  has(): Promise<boolean> {
    return this.native.mergeFieldHasPending(this.at);
  }

  async read(request: string): Promise<string | undefined> {
    return Text.maybe(
      await this.native.mergeMaterializedRead(this.at.table, this.at.rowId, this.at.field, request),
      "materialized read",
    );
  }

  async author(kind: MergeFieldKind, plan: MergeAuthorPlan) {
    return Execution.decode(await this.native.mergeFieldAuthorExecute({ ...this.at, kind }, plan));
  }

  async visibility(kind: MergeFieldKind, targetGroupId: MergeToken, visible: boolean) {
    return Visibility.decode(
      await this.native.mergeFieldVisibilityEncode({ ...this.at, kind }, targetGroupId, visible),
    );
  }
}
