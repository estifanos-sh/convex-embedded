import type { UserIdentity } from "convex/server";
import type { JSONValue, ValidatorJSON, Value as ConvexValue } from "convex/values";

import type { AdmissionCode } from "../merge/refusal";
import type { EmbeddedMergeMeta } from "../schema/meta";

export interface PendingCommitTs {
  readonly kind: "commitTs";
}

export const PENDING_COMMIT_TS: PendingCommitTs = Object.freeze({ kind: "commitTs" });

/**
 * The column's pending commit timestamp marker, or `undefined` for a settled value. The marker is
 * the one instance: a document spelled like it is a document.
 */
export function pendingColumn(value: unknown): PendingCommitTs | undefined {
  return value === PENDING_COMMIT_TS ? PENDING_COMMIT_TS : undefined;
}

export type ColValue = string | number | bigint | boolean | null | undefined | PendingCommitTs;

export type ColEntries = [name: string, value: ColValue][];

export type ColValues = Record<string, ColValue> | ColEntries;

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
  /** Full-text indexes: the first field is the one searched, the rest the filter fields. */
  searchIndexes?: IndexDef[];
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
  data: Record<string, unknown>;
  cols: ColValues;
  creationTime: number;
  pendingCommitTs?: true;
}

export interface DeleteIn {
  table: string;
  id: string;
}

/** A mutation's edits to one field, as the plan its commit authors under the group `group`. */
export interface MergeOp {
  table: string;
  id: string;
  field: string;
  seed: unknown;
  plan: string;
  group: Uint8Array;
}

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
      kind: MergeFieldKind;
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
        mutationResult?: ConvexValue;
      }
    | {
        source: "local";
        mutation: "terminal";
        mutationId: string;
        mutationName: string;
        mutationArgs: ConvexValue;
        mutationResult: ConvexValue;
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
  args: ConvexValue;
  mutationId: string;
  name: string;
}

export interface MutationRecord {
  commitSeq?: number;
  error?: string;
  mutationId: string;
  result?: ConvexValue;
  status: "accepted" | "committed" | "failed" | "rejected";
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
  kind: MergeFieldKind;
  paged: boolean;
  payload: string;
  hash: string;
  intentJson: string;
}

export type Bound =
  | { kind: "eq"; value: ColValue }
  | {
      kind: "range";
      lower?: ColValue;
      lowerInclusive?: boolean;
      upper?: ColValue;
      upperInclusive?: boolean;
    };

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
  /** What holding the page costs, when its decoder froze it; a page holding binary has none. */
  cost?: number;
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

export interface PendingUpload {
  localStorageId: string;
  sha256: string;
  size: number;
  contentType?: string;
  state: "pending" | "claimed";
  owner?: string;
  leaseUntil?: number;
  createdTime: number;
  updatedTime: number;
}

export type ScheduledState = "pending" | "running" | "complete" | "canceled" | "failed";

export type ScheduledFunctionKind = "mutation" | "action";

export interface ScheduledJob {
  jobId: string;
  kind: ScheduledFunctionKind;
  name: string;
  args: ConvexValue;
  dueTime: number;
  state: ScheduledState;
  leaseUntil?: number;
  createdTime: number;
  updatedTime: number;
}

export interface CountSpec {
  table: string;
  index?: string;
  bounds?: Bound[];
}

/** A result's place in relevance order: its score, then its creation time, then its id. */
export interface SearchKey {
  score: number;
  creationTime: number;
  id: string;
}

/**
 * A search read: `index`'s rows matching `query` and every equality filter, in relevance order,
 * strictly past `after`, at most `limit`, with a mutation's staged rows laid over the store's.
 */
export interface SearchSpec {
  table: string;
  index: string;
  query: string;
  filters: ReadonlyArray<{ field: string; value: ColValue }>;
  after?: SearchKey;
  limit: number;
  merge?: readonly string[];
  /** The mutation's staged rows of the table, and the ids it staged deletes of. */
  staged: readonly StoredDoc[];
  deleted: readonly string[];
}

/**
 * A search read's ranked ids with each one's score, the page of the stored rows among them in that
 * order (a staged row is the caller's own), whether ranked rows follow, and whether a read from
 * the start reached the cap.
 */
export interface SearchPage {
  page: DocPage;
  ids: string[];
  scores: number[];
  more: boolean;
  capped: boolean;
}

/** One read of a document batch. */
export type DocRead =
  | { kind: "doc"; table: string; id: string; merge?: readonly string[] }
  | { kind: "page"; spec: ReadSpec }
  | { kind: "version"; table: string; id: string };

/** What one read of a document batch answers; a failed read fails alone. */
export type DocAnswer =
  | { kind: "doc"; doc: StoredDoc | undefined }
  | { kind: "page"; page: DocPage }
  | { kind: "version"; version: number | undefined }
  | { kind: "error"; error: Error };

export interface DocSurface {
  read(table: string, id: string, merge?: readonly string[]): Promise<StoredDoc | undefined>;
  /** Every read answered in order, from one snapshot, in one call; a store without it reads each. */
  batch?: { read(requests: readonly DocRead[]): Promise<DocAnswer[]> };
  version: { read(table: string, id: string): Promise<number | undefined> };
  page: { read(spec: ReadSpec): Promise<DocPage> };
  count: { read(spec: CountSpec): Promise<number | null> };
  search?: { read(spec: SearchSpec): Promise<SearchPage> };
  base?: { read(table: string, id: string): Promise<StoredDoc | undefined> };
  /** The one-document fast path; a store without it commits the write as a batch. */
  commit?: (commit: OneDocWriteCommit, options?: CommitOptions) => Promise<CommitResult>;
}

export type MergeFieldKind = "text" | "count" | "doc" | "set";

/** One collaborative field of one row, as every merge read and write addresses it. */
export interface FieldRef {
  table: string;
  rowId: string;
  field: string;
}

export interface MergeRevisionSnapshot {
  field: string;
  kind: MergeFieldKind;
  bytes: ArrayBuffer;
  hash: string;
}

export interface MergeManifest {
  table: string;
  rowId: string;
  field: string;
  kind: MergeFieldKind;
  epoch: number;
  version: number;
  frontier: Uint8Array;
  acceptedFrontier: Uint8Array;
  acceptedCursor?: string;
  checkpoint?: { hash: string; throughCursor?: string };
  /** Whether this replica holds the field's history, rather than a manifest disclosed without it. */
  held: boolean;
}

export interface MergeReads {
  manifest: { read(at: FieldRef): Promise<MergeManifest | undefined> };
  materialize: {
    read(table: string, rowId: string, ops?: MergeOp[]): Promise<MergeRevisionSnapshot[]>;
  };
  value: { read(at: FieldRef, ops?: MergeOp[]): Promise<unknown> };
  /** The group the field's writer authors next, and the scope its identities name. */
  writer: { read(at: FieldRef, kind: MergeFieldKind): Promise<MergeWriter> };
}

export interface MergeWriter {
  group: Uint8Array;
  lineage: Uint8Array;
  epoch: number;
}

/** The merge slice a field handle authors and reads through. */
export interface MergeFieldPort {
  manifest: { read(at: FieldRef): Promise<MergeManifest | undefined> };
  field(at: FieldRef): MergeField;
  wal: { fence: { write(): Promise<void> } };
  change: {
    list(at: FieldRef, page: MergeChangePageRequest): Promise<MergeChangePage>;
    cursor(at: FieldRef): Promise<string>;
  };
}

export interface MergeSurface extends MergeReads, MergeFieldPort {}

/** One materialized read's answer: the engine's own JSON result text, or why it refused. */
export type MergeReadAnswer = { value: string } | { error: string };

/** One field's live engine: what a handle authors against and reads from. */
export interface MergeField {
  has(): Promise<boolean>;
  /**
   * The materialized reads of one turn, as the engine's own JSON request text, answered together
   * in the same order; each answers or fails on its own.
   */
  read(requests: readonly string[]): Promise<readonly MergeReadAnswer[]>;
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

export interface MutationSurface {
  write(call: MutationCall, options?: { fresh?: boolean }): Promise<MutationRecord>;
  fail(mutationId: string, error: string): Promise<void>;
}

/** What one bounded WAL write did: frames it backfilled, and frames still in the log. */
export interface WalWrite {
  frames: number;
  remaining: number;
}

export interface WalSurface {
  fence: { write(): Promise<void> };
  write(): Promise<void>;
  /** At most `frames` frames of `write`, as one store job; the log truncates once drained. */
  bounded: { write(frames: number): Promise<WalWrite> };
  /** The store's own demand for a checkpoint, set by the last commit and cleared by `write`. */
  checkpointDue(): boolean;
}

export interface LedgerSurface {
  delete(upToSeq: number): Promise<DeleteResult>;
}

export interface BlobSurface {
  read(key: string): Promise<Uint8Array | null>;
}

export interface IdSurface {
  write(mapping: IdMapping): Promise<void>;
  read(table: string, localId: string): Promise<IdMapping | undefined>;
  /** The mapping hosted id `convexId` names: its live mapping, else the deleted one created last. */
  hosted: { read(table: string, convexId: string): Promise<IdMapping | undefined> };
  page: { read(table: string): Promise<IdMapping[]> };
}

export interface FileSurface {
  write(input: FileStore): Promise<void>;
  read(storageId: string): Promise<FileMetadata | undefined>;
  delete(storageId: string): Promise<void>;
}

export interface UploadSurface {
  read(): Promise<PendingUpload[]>;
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
  /**
   * Where the device pinned the page's end: past the boundary row, or at the end of the range
   * (`null`). The deployment's page ends there too.
   */
  end?: {
    boundary: {
      rowId: string;
      values: Array<{ field: string; value?: JSONValue; missing?: true }>;
    } | null;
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
  /** Replicated queries whose refusal this tick began (with why) or ended, by result key. */
  refusals: RemoteQueryRefusal[];
  pending?: RemotePending;
  /** Rows the actor wrote this tick; the local store's caches are stale by that much. */
  storeWrites?: number;
}

export interface RemotePending {
  inflight: number;
  mutations: number;
  refused: number;
  scope: number;
  settlements: number;
  uploads: number;
}

export interface RemoteQueryRefusal {
  resultCacheKey: string;
  message?: string;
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
      code: "EMBEDDED_REJECTED" | "EMBEDDED_DIVERGENCE" | "EMBEDDED_REPLAY_RECLAIMED";
      cause?: RemoteMutationCause;
      retainedRevisions: RemoteReroot[];
      /** Milliseconds between dispatching the push and observing its verdict. */
      hostedMs?: number;
    }
  | {
      mutationId: string;
      functionName: string;
      outcome: "rejected";
      /** The field refused the append; `refusal` says why, and nothing else does. */
      code: "EMBEDDED_INADMISSIBLE";
      refusal: AdmissionCode;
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

export interface RemoteTransportHost {
  armWake(args: { delayMs: number }): void;
  close(): Promise<void>;
  connect(args: { url: string; convexClientHeader: string }): Promise<void>;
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

export type MergeChangePage = {
  page: unknown[];
  isDone: boolean;
  continueCursor: string;
};

export type MergeChangePageRequest = {
  limit: number;
  cursor?: string;
};

export interface RuntimeStorage {
  readonly capabilities?: RuntimeStorageCapabilities;
  readonly identity?: {
    read(): Promise<{ identity: UserIdentity | null; identityKey: string }>;
    write(identityKey: string): Promise<void>;
  };
  readonly doc: DocSurface;
  /** A store without the field slice opens no collaborative field handles. */
  readonly merge: MergeReads & Partial<Pick<MergeFieldPort, "field" | "change" | "wal">>;
  readonly local?: LocalSurface;
  readonly clock: ClockSurface;
  readonly id: IdSurface;
  readonly result?: ResultSurface;
  readonly mutation?: MutationSurface;
  readonly remote?: RemoteSurface;
  commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult>;
}

export type RuntimeStorageReader = Pick<
  RuntimeStorage,
  "capabilities" | "doc" | "merge" | "local" | "id" | "result" | "remote"
>;

export type RuntimeStorageWriter = RuntimeStorage;
