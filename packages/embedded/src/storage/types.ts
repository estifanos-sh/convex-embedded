import type { UserIdentity } from "convex/server";
import type { JSONValue, ValidatorJSON } from "convex/values";

import type { EmbeddedMergeMeta } from "../schema/meta";
import type { CandidateSurface } from "./candidate";

export interface PendingCommitTs {
  readonly kind: "commitTs";
}

export const PENDING_COMMIT_TS: PendingCommitTs = Object.freeze({ kind: "commitTs" });

/** The column's pending commit timestamp marker, or `undefined` for a settled value. */
export function pendingColumn(value: unknown): PendingCommitTs | undefined {
  return typeof value === "object" && value !== null && "kind" in value && value.kind === "commitTs"
    ? PENDING_COMMIT_TS
    : undefined;
}

export type ColValue = string | number | bigint | boolean | null | undefined | PendingCommitTs;

export type ColEntries = [name: string, value: ColValue][];

export type ColValues = Record<string, ColValue> | ColEntries;

export type StoredDocData = Record<string, unknown>;

export interface ColumnDef {
  name: string;
  field?: string;
}

export interface IndexDef {
  name: string;
  fields: string[];
  columns?: string[];
}

export type MergeFieldDef = EmbeddedMergeMeta & { field: string; optional?: true };

export interface TableDef {
  name: string;
  placement: "replicated" | "device";
  columns: ColumnDef[];
  mergeFields?: MergeFieldDef[];
  localFields?: LocalFieldDef[];
  document?: ValidatorJSON;
  indexes: IndexDef[];
}

export interface LocalFieldDef {
  field: string;
  validator?: ValidatorJSON;
}

export interface StoreSchema {
  hash: string;
  setupHash?: string;
  tables: TableDef[];
}

export type StoredDoc = Record<string, unknown> & {
  _id: string;
  _creationTime: number;
};

export interface DocWrite {
  table: string;
  id: string;
  data: StoredDocData;
  cols: ColValues;
  creationTime: number;
  pendingCommitTs?: true;
}

export interface DeleteIn {
  table: string;
  id: string;
}

export type MergeOp =
  | { table: string; id: string; field: string; seed: unknown; kind: "count.add"; delta: number }
  | {
      table: string;
      id: string;
      field: string;
      seed: unknown;
      kind: "field.merge";
      update: ArrayBuffer;
    }
  | { table: string; id: string; field: string; seed: unknown; kind: "set.add"; value: unknown }
  | { table: string; id: string; field: string; seed: unknown; kind: "set.delete"; value: unknown }
  | {
      table: string;
      id: string;
      field: string;
      seed: unknown;
      kind: "text.splice";
      index: number;
      delete: number;
      insert: string;
    };

export interface WriteBatch {
  docWrites: DocWrite[];
  deletes: DeleteIn[];
  localFieldWrites?: LocalFieldWrite[];
  localFieldDeletes?: LocalFieldDelete[];
  mergeOps?: MergeOp[];
  mergeOnlyIds?: DeleteIn[];
  mergeRestores?: MergeRestore[];
  freshIds?: DeleteIn[];
  dataOnlyIds?: DeleteIn[];
  idMappings?: IdMapping[];
  schedules?: ScheduledJob[];
  pendingCommitTs?: boolean;
}

export interface LocalFieldWrite {
  table: string;
  id: string;
  field: string;
  value: unknown;
  pendingCommitTs?: true;
}

export interface LocalFieldDelete {
  table: string;
  id: string;
  field: string;
}

export type MergeRestore =
  | ({ table: string; id: string } & MergeRevisionSnapshot)
  | {
      table: string;
      id: string;
      field: string;
      kind: "text" | "count" | "doc" | "set";
      clear: true;
    };

type CommitChanges = { changes: "include" | "omit" };
type CommitTimestampOption = {
  commitTs?: boolean;
  mutationResultCommitTs?: true;
};

type CommitPush = {
  json: string;
  nowMs: number;
  afterImagesCommitTs?: true;
};

export type CommitOptions = CommitChanges &
  CommitTimestampOption &
  (
    | { source: "remote" }
    | { source: "device" }
    | { source: "local"; mutation: "none" }
    | {
        source: "local";
        mutation: "push";
        mutationId: string;
        push: CommitPush;
      }
    | {
        source: "local";
        mutation: "existing";
        mutationId: string;
        mutationResult?: string;
      }
    | {
        source: "local";
        mutation: "terminal";
        mutationId: string;
        mutationName: string;
        mutationArgs: string;
        mutationResult: string;
        mutationIsFresh: boolean;
        push?: CommitPush;
      }
  );

export interface OneDocWriteCommit {
  dataOnly?: boolean;
  fresh?: boolean;
  docWrite: DocWrite;
}

export interface MutationCall {
  args: string;
  mutationId: string;
  name: string;
}

export interface MutationRecord {
  commitSeq?: number;
  error?: string;
  mutationId: string;
  result?: string;
  status: "accepted" | "committed" | "failed";
}

export type StorageRowChange =
  | { id: string; op: "delete"; table: string }
  | { id: string; op: "write"; row: StoredDoc | Record<string, unknown>; table: string };

export interface CommitResult {
  changedTables: string[];
  changes: StorageRowChange[];
  commitSeq: number;
  commitTs?: bigint;
  mergeOps?: CommitMergeWireOp[];
}

export interface CommitMergeWireOp {
  effectId: string;
  actorId: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "doc" | "set";
  payload: string;
  hash: string;
  intent: MergeWireIntent;
}

export type MergeWireIntent =
  | { op: "splice"; index: number; delete: number; insert: string; seed?: unknown }
  | { op: "add"; delta: number; seed?: unknown }
  | { op: "add" | "delete"; value: unknown; seed?: unknown }
  | { op: "merge"; updateHash: string }
  | { op: "initialize"; value: unknown };

export type Bound =
  | { kind: "eq"; value: ColValue }
  | {
      kind: "range";
      lower?: ColValue;
      lowerInclusive?: boolean;
      upper?: ColValue;
      upperInclusive?: boolean;
    };

/** @internal */
export const READ_CAP = 32_768;

export const DEFAULT_READ_PAGE = 1_024;

export interface ReadSpec {
  table: string;
  index?: string;
  bounds?: Bound[];
  order: "asc" | "desc";
  pageSize?: number;
  cursor?: string;
  resumeAfterKey?: ColValue[];
  /**
   * The merge field paths the caller discloses. Storage materialises only these; omitting the list
   * materialises every declared field. Hidden fields stay guarded out of results either way.
   */
  merge?: readonly string[];
}

export interface DocPage {
  docs: StoredDoc[];
  cursor: string | null;
  versions?: Record<string, number>;
  deviceFields?: Record<string, Record<string, unknown>>;
}

export interface KeyPage {
  ids: string[];
  creationTimes: number[];
  cursor: string | null;
}

export interface DeleteResult {
  commitsDeleted: number;
  mutationsDeleted: number;
}

type IdMappingBase = {
  table: string;
  localId: string;
  createdTime: number;
  updatedTime: number;
};

export type IdMapping = IdMappingBase &
  (
    | { mapping: "local" }
    | { mapping: "mapped"; convexId: string }
    | { mapping: "deleted"; convexId?: string }
  );

export interface DirtyHeadDebugBase<Sequence extends number | bigint> {
  table: string;
  id: string;
  op: "write" | "delete";
  firstCommitSeq: Sequence;
  updatedCommitSeq: Sequence;
  createdTime: Sequence;
  updatedTime: Sequence;
  serverDocumentId?: string | null;
  baseProjectionHash?: string | null;
  baseRootId?: string | null;
  baseNodeId?: string | null;
  logicalClock: number;
}

export type DirtyHeadDebug = DirtyHeadDebugBase<number>;

export interface RemoteDocDebug {
  table: string;
  localDocumentId: string;
  currentRevId: string;
  serverDocumentId: string;
  projectionHash: string;
  currentRootId?: string;
  currentNodeId?: string;
  serverBase?: string;
  logicalClock: number;
  updatedTime: number;
}

export interface FileMetadata {
  storageId: string;
  sha256: string;
  size: number;
  contentType?: string;
  source?: string;
  createdTime: number;
  updatedTime: number;
}

export interface FileStore {
  bytes: Uint8Array;
  metadata: FileMetadata;
}

export type PendingUpload = {
  localStorageId: string;
  sha256: string;
  size: number;
  contentType?: string;
  createdTime: number;
  updatedTime: number;
} & ({ lease: "pending" } | { lease: "claimed"; owner: string; leaseUntil: number });

export type ScheduledState = "pending" | "running" | "complete" | "canceled" | "failed";

export type ScheduledFunctionKind = "mutation" | "action";

export type ScheduledJob = {
  jobId: string;
  kind: ScheduledFunctionKind;
  name: string;
  args: string;
  dueTime: number;
  createdTime: number;
  updatedTime: number;
} & (
  | { state: "pending" }
  | { state: "running"; leaseUntil: number }
  | { state: "complete" }
  | { state: "canceled" }
  | { state: "failed" }
);

export interface CountSpec {
  table: string;
  index?: string;
  bounds?: Bound[];
}

export interface DocSurface {
  read(table: string, id: string, merge?: readonly string[]): Promise<StoredDoc | undefined>;
  version: { read(table: string, id: string): Promise<number | undefined> };
  page: { read(spec: ReadSpec): Promise<DocPage> };
  count: { read(spec: CountSpec): Promise<number | null> };
  base?: { read(table: string, id: string): Promise<StoredDoc | undefined> };
}

export interface MergeRevisionSnapshot {
  field: string;
  kind: "text" | "count" | "doc" | "set";
  bytes: ArrayBuffer;
  hash: string;
}

export interface MergeManifest {
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "doc" | "set";
  epoch: number;
  version: number;
  frontier: Uint8Array;
  acceptedFrontier: Uint8Array;
  acceptedCursor?: string;
  checkpoint?: { hash: string; throughCursor?: string };
}

export interface MergeObservation {
  kind: "text" | "count" | "doc" | "set";
  epoch: number;
  version: number;
  observation: Readonly<Record<string, unknown>>;
}

export interface MergeCheckpoint {
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "doc" | "set";
  epoch: number;
  hash: string;
  throughCursor?: string;
  createdTime: number;
  bytes: Uint8Array;
}

export interface MergeEffect {
  effectId: string;
  actorId?: string;
  table: string;
  rowId: string;
  field: string;
  kind: "text" | "count" | "doc" | "set";
  epoch: number;
  hash: string;
  intent?: MergeWireIntent;
  status: "pending" | "accepted" | "applied" | "rejected";
  cursor?: string;
  createdTime: number;
  bytes: Uint8Array;
}

export interface MergeEffectCursor {
  createdTime: number;
  effectId: string;
  cursor: string;
}

export interface MergeEffectPageRead {
  table: string;
  rowId: string;
  field: string;
  epoch: number;
  cursor?: MergeEffectCursor;
  limit: number;
}

export interface MergeEffectPage {
  entries: MergeEffect[];
  cursor?: MergeEffectCursor;
  isDone: boolean;
}

export interface MergeSurface {
  manifest: {
    read(table: string, rowId: string, field: string): Promise<MergeManifest | undefined>;
  };
  checkpoint: {
    read(
      table: string,
      rowId: string,
      field: string,
      epoch: number,
    ): Promise<MergeCheckpoint | undefined>;
  };
  effect: {
    read(
      table: string,
      rowId: string,
      field: string,
      effectId: string,
    ): Promise<MergeEffect | undefined>;
    page: {
      read(request: MergeEffectPageRead): Promise<MergeEffectPage>;
    };
  };
  materialize: {
    read(table: string, rowId: string, ops?: MergeOp[]): Promise<MergeRevisionSnapshot[]>;
  };
  observation: {
    read(table: string, rowId: string, field: string): Promise<MergeObservation | undefined>;
  };
  value: {
    read(table: string, rowId: string, field: string, ops?: MergeOp[]): Promise<unknown>;
  };
}

export interface LocalSurface {
  fields: { read(table: string, id: string): Promise<Record<string, unknown>> };
}

export interface ResultEntry {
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

export interface ResultSurface {
  read(key: string): Promise<ResultEntry | undefined>;
  write(entry: ResultEntry): Promise<boolean>;
  delete(key: string): Promise<void>;
}

export interface KeySurface {
  page: { read(spec: ReadSpec): Promise<KeyPage> };
}

export interface MutationSurface {
  write(call: MutationCall, options?: { fresh?: boolean }): Promise<MutationRecord>;
  fail(mutationId: string, error: string): Promise<void>;
}

export interface WalSurface {
  write(): Promise<void>;
  /** The store's own demand for a checkpoint, set by the last commit and cleared by `write`. */
  checkpointDue(): boolean;
}

export interface LedgerSurface {
  delete(upToSeq: number): Promise<DeleteResult>;
}

export interface BlobSurface {
  read(key: string): Promise<Uint8Array | null>;
  write(key: string, bytes: Uint8Array): Promise<void>;
  delete(key: string): Promise<void>;
}

export interface IdSurface {
  write(mapping: IdMapping): Promise<void>;
  read(table: string, localId: string): Promise<IdMapping | undefined>;
  page: { read(table: string): Promise<IdMapping[]> };
  delete(table: string, localId: string): Promise<void>;
}

export interface FileSurface {
  write(input: FileStore): Promise<void>;
  meta: { write(metadata: FileMetadata): Promise<void> };
  read(storageId: string): Promise<FileMetadata | undefined>;
  delete(storageId: string): Promise<void>;
}

export type UploadLeaseWrite =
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

export interface UploadLeaseSurface {
  write(args: UploadLeaseWrite): Promise<PendingUpload | undefined>;
}

export interface UploadSurface {
  write(upload: PendingUpload): Promise<void>;
  read(): Promise<PendingUpload[]>;
  lease: UploadLeaseSurface;
  complete(
    localStorageId: string,
    owner: string,
    convexId: string,
    nowMs: number,
  ): Promise<boolean>;
  delete(localStorageId: string): Promise<void>;
}

export interface ScheduleSurface {
  write(job: ScheduledJob): Promise<void>;
  read(): Promise<ScheduledJob[]>;
  wake: { read(): Promise<number | undefined> };
  lease: { write(nowMs: number): Promise<ScheduledJob | undefined> };
  complete(jobId: string, nowMs: number): Promise<ScheduledJob | undefined>;
  fail(jobId: string, nowMs: number): Promise<ScheduledJob | undefined>;
  cancel(jobId: string, nowMs: number): Promise<ScheduledJob | undefined>;
}

export interface RemoteSubscription {
  fn: string;
  args: JSONValue;
  resultCacheKey: string;
  cursor?: {
    path: string;
    boundary: {
      rowId: string;
      values: Array<{ field: string; value?: JSONValue; missing?: true }>;
    };
  };
}

export interface RemoteScope {
  subscriptions: RemoteSubscription[];
}

export interface RemoteSurface {
  start(options: RemoteStartOptions): Promise<void>;
  close(): Promise<void>;
  pull(localProgress: boolean): Promise<RemoteTick>;
  identity(): Promise<RemoteIdentity>;
  doc: {
    push(): Promise<RemoteDocPushWire>;
  };
  scope: { write(scope: RemoteScope): Promise<void> };
}

export interface RemoteTransportIngress {
  closed(reason: string): void;
  frame(message: string): boolean;
  wake(): void;
}

export interface RemoteIdentity {
  identity: UserIdentity | null;
  identityKey?: string;
  contractId: string;
}

export interface RemoteDocPushWire {
  actorQueueDepth?: number;
  actorQueueMs?: number;
  state: "blocked" | "settled" | "stale";
  tick: RemoteTick;
}

export interface RemoteTick {
  connected?: boolean;
  changedTables: string[];
  rowsApplied: number;
  pullAttempted: number;
  pullChangesApplied: number;
  pullSnapshots: number;
  pushAccepted: number;
  pushAttempted: number;
  pushConflicts: number;
  pushRebases: number;
  received: number;
  reconnected: boolean;
  pushed: number;
  pushFailed: number;
  retainedRevisions: RemoteReroot[];
  settlements: RemoteMutationSettlement[];
  sent: number;
  storeJobs: number;
  /** Milliseconds the remote actor spent blocked on store jobs this tick. */
  storeWaitMs: number;
  /** Wall milliseconds of the actor turn that produced this tick. */
  turnMs: number;
  /** Longest hosted push round trip settled this tick. */
  pushHostedMsMax: number;
  /** Actor milliseconds this tick spent receiving frames, writing settlements, dispatching pushes, and planning pulls. */
  receiveMs: number;
  settleMs: number;
  dispatchMs: number;
  planMs: number;
  pageWriteMs: number;
  /** Milliseconds the turn parked on the deployment: a new subscription's first result or an upload round trip. */
  hostedWaitMs: number;
  pullDiagnostics: number;
  pullError?: string;
  pushError?: string;
  changedResults: string[];
  pending?: RemotePending;
}

export interface RemotePending {
  inflight: number;
  mutations: number;
  scope: number;
  settlements: number;
  uploads: number;
}

export interface RemoteReroot {
  table: string;
  id: string;
  revId: string;
}

export interface RemoteMutationCause {
  code?: string;
  message: string;
}

export type RemoteMutationSettlement =
  | {
      mutationId: string;
      functionName: string;
      outcome: "applied";
      retainedRevisions: RemoteReroot[];
      /** Milliseconds between dispatching the push and observing its verdict. */
      hostedMs?: number;
    }
  | {
      mutationId: string;
      functionName: string;
      outcome: "conflict";
      code: "EMBEDDED_CONFLICT";
      cause?: RemoteMutationCause;
      retainedRevisions: RemoteReroot[];
      /** Milliseconds between dispatching the push and observing its verdict. */
      hostedMs?: number;
    }
  | {
      mutationId: string;
      functionName: string;
      outcome: "rejected";
      code: "EMBEDDED_REJECTED" | "EMBEDDED_DIVERGENCE";
      cause?: RemoteMutationCause;
      retainedRevisions: RemoteReroot[];
      /** Milliseconds between dispatching the push and observing its verdict. */
      hostedMs?: number;
    };

export interface RemoteStartOptions {
  auth?: (args: { forceRefreshToken: boolean }) => Promise<string | null> | string | null;
  convexClientHeader?: string;
  moduleGraphHash: string;
  notify?: (tick: RemoteTick) => void;
  storeChanged?: () => void;
  operationTimeoutMs?: number;
  contractId: string;
  receiveTimeoutMs?: number;
  schemaHash: string;
  transport?: RemoteTransportHost;
  url: string;
}

/** @internal */
export interface RemoteRuntimeIdentity {
  moduleGraphHash: string;
  contractId: string;
  schemaHash: string;
}

export interface RemoteTransportHost {
  armWake(args: { delayMs: number }): void;
  close(): Promise<void>;
  connect(args: { url: string }): Promise<void>;
  monotonicMs(): number;
  nowMs(): number;
  runStoreJob(): void;
  send(args: { message: string }): Promise<void>;
  sleep(args: { timeoutMs: number }): Promise<void>;
  upload(args: {
    bytes: Uint8Array;
    contentType?: string;
    localStorageId: string;
    sha256: string;
    size: number;
    uploadUrl: string;
  }): Promise<{ storageId: string }>;
}

export interface ClockSurface {
  read(): number;
}

export interface RuntimeStorageCapabilities {
  hasExactBounds?: boolean;
}

export type NativeFieldToken = { bytes: Uint8Array; key: string };
export type NativeFieldAuthorPlan = string;
export type NativeFieldAuthorExecution = {
  groupId: NativeFieldToken;
  result: unknown;
  update: Uint8Array;
};
export type NativeFieldAuthorRequest = {
  table: string;
  rowId: string;
  field: string;
  kind: "count" | "doc" | "set" | "text";
};

export type NativeVisibilityGroup = {
  groupId: NativeFieldToken;
  operationId: NativeFieldToken;
  update: Uint8Array;
};

export type NativeFieldRefusalCode =
  | "identityConflict"
  | "staleEpoch"
  | "limitExceeded"
  | "dependencyRejected"
  | "dependencyExcluded"
  | "invalidGroup"
  | "bundleRejected";

export type NativeFieldRefusal = {
  id: NativeFieldToken;
  code: NativeFieldRefusalCode;
  cause: { code?: string; message: string };
};

export type NativeFieldRefusalPage = {
  page: NativeFieldRefusal[];
  isDone: boolean;
  continueCursor: string;
};

export type NativeFieldChangePage = {
  page: unknown[];
  isDone: boolean;
  continueCursor: string;
};

export type NativeFieldPageRequest = Omit<NativeFieldAuthorRequest, "kind"> & {
  limit: number;
  cursor?: string;
};

export interface NativeFieldSurface {
  mergeFieldHasPending?(field: Omit<NativeFieldAuthorRequest, "kind">): Promise<boolean>;
  mergeManifestRead(
    field: Omit<NativeFieldAuthorRequest, "kind">,
  ): Promise<{ epoch: number | bigint; version?: number | bigint } | null | undefined>;
  mergeMaterializedRead(
    table: string,
    rowId: string,
    field: string,
    requestJson: string,
  ): Promise<string | null | undefined>;
  mergeChangeList?(field: NativeFieldPageRequest): Promise<NativeFieldChangePage>;
  mergeRefusalCount?(field: Omit<NativeFieldAuthorRequest, "kind">): Promise<number | bigint>;
  mergeRefusalGet?(
    field: Omit<NativeFieldAuthorRequest, "kind"> & { id: NativeFieldToken },
  ): Promise<NativeFieldRefusal | null | undefined>;
  mergeRefusalList?(field: NativeFieldPageRequest): Promise<NativeFieldRefusalPage>;
  mergeRefusalRemove?(
    field: Omit<NativeFieldAuthorRequest, "kind"> & { id: NativeFieldToken },
  ): Promise<boolean>;
  mergeFieldAuthorExecute(
    request: NativeFieldAuthorRequest,
    plan: NativeFieldAuthorPlan,
  ): NativeFieldAuthorExecution | Promise<NativeFieldAuthorExecution>;
  mergeFieldVisibilityEncode(
    request: NativeFieldAuthorRequest,
    targetGroupId: NativeFieldToken,
    visible: boolean,
  ): Promise<NativeVisibilityGroup>;
}

export interface RuntimeStorage {
  readonly nativeField?: NativeFieldSurface;
  readonly capabilities?: RuntimeStorageCapabilities;
  readonly identity?: {
    read(): Promise<{ identity: UserIdentity | null; identityKey: string }>;
    write(identityKey: string): Promise<void>;
  };
  readonly doc: DocSurface;
  readonly merge: MergeSurface;
  readonly local?: LocalSurface;
  readonly key: KeySurface;
  readonly clock: ClockSurface;
  readonly id: IdSurface;
  readonly result?: ResultSurface;
  readonly mutation?: MutationSurface;
  readonly remote?: RemoteSurface;
  commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult>;
  commitOneDocWrite?(commit: OneDocWriteCommit, options?: CommitOptions): Promise<CommitResult>;
}

export type RuntimeStorageReader = Pick<
  RuntimeStorage,
  "capabilities" | "doc" | "merge" | "local" | "key" | "id" | "result" | "remote"
>;

export type RuntimeStorageWriter = RuntimeStorage;

export interface StorageBackend extends RuntimeStorage {
  readonly capabilities: RuntimeStorageCapabilities;
  readonly identity: {
    read(): Promise<{ identity: UserIdentity | null; identityKey: string }>;
    write(identityKey: string): Promise<void>;
  };
  readonly doc: DocSurface & Required<Pick<DocSurface, "base">>;
  readonly mutation: MutationSurface;
  readonly result: ResultSurface;
  readonly ledger: LedgerSurface;
  readonly blob: BlobSurface;
  readonly file: FileSurface;
  readonly id: IdSurface;
  readonly upload: UploadSurface;
  readonly schedule: ScheduleSurface;
  readonly wal: WalSurface;
  readonly remote: RemoteSurface;
  readonly candidate?: CandidateSurface;
  dirtyHeadsDebugRead?(): Promise<DirtyHeadDebug[]>;
  remoteDocDebugRead?(table: string, localId: string): Promise<RemoteDocDebug | undefined>;
  remoteCursorDebugRead?(subscription: string): Promise<string | undefined>;
  remoteMemberDebugRead?(
    subscription: string,
  ): Promise<Array<{ serverDocumentId: string; table: string }>>;
  setup(schema: StoreSchema): Promise<void>;
  clear(): Promise<void>;
  close(): Promise<void>;
}
