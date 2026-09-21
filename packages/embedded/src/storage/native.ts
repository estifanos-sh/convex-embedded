import { Value as RuntimeValue } from "../runtime/value";
import { storageError } from "../lib/error";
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

/** The receiver tree a Node or WASM artifact exports: one napi class per port noun. */
export interface NativeBinding {
  setup(schema: StoreSchema): Promise<void>;
  commit(batch: WriteBatchShape, options?: CommitOptionsShape): Promise<BindingCommitResult>;
  clear(): Promise<void>;
  close(): Promise<void> | void;
  clock(): NativeClock;
  identity(): NativeIdentity;
  migration(): NativeMigration;
  origin(): NativeOrigin;
  mutation(): NativeMutation;
  doc(): NativeDoc;
  merge(): NativeMerge;
  ledger(): NativeLedger;
  wal(): NativeWal;
  blob(): NativeBlob;
  result(): NativeResult;
  id(): NativeId;
  file(): NativeFile;
  upload(): NativeUpload;
  schedule(): NativeSchedule;
  remote(): NativeRemote;
  fence(): NativeFence;
  debug(): NativeDebug;
}

export interface NativeClock {
  read(): number;
}

export interface NativeIdentity {
  read(): Promise<string>;
  write(identityKey: string, identityJson?: string): Promise<void>;
}

export interface NativeMigration {
  prepare(schema: StoreSchema): Promise<string>;
  copy(generation: number): Promise<string>;
  bind(schema: StoreSchema, generation: number): Promise<void>;
  materialize(generation: number): Promise<string>;
  unbind(): Promise<void>;
  complete(generation: number): Promise<void>;
  finalize(schema: StoreSchema, generation: number): Promise<void>;
  cutover(schema: StoreSchema, generation: number): Promise<void>;
  delete(generation: number): Promise<string>;
  policyRead(generation: number): Promise<string>;
  policyWrite(generation: number, policyJson: string): Promise<boolean>;
  dispositionWrite(write: {
    generation: number;
    identityKey: string;
    kind: number;
    recordKey: Uint8Array;
    migrationId: string;
    reason: string;
    discard: boolean;
  }): Promise<void>;
}

export interface NativeOrigin {
  pageRead(generation: number, cursorJson: string | undefined, pageSize: number): Promise<string>;
}

export interface NativeMutation {
  cacheRead(call: BindingMutationCall): Promise<BindingMutationRecord>;
  cacheWrite(call: BindingMutationCall): Promise<BindingMutationRecord>;
  fail(mutationId: string, error: string): Promise<void>;
}

export interface BindingDocCommit {
  table: string;
  id: string;
  data: string;
  encodedCols: Uint8Array;
  creationTime: number;
  source?: "local" | "remote" | "device";
  mutationId?: string;
  mutationName?: string;
  mutationArgs?: string;
  mutationResult?: string;
  fresh?: boolean;
  dataOnly?: boolean;
  mutationIsFresh?: boolean;
}

export interface NativeDoc {
  read(table: string, id: string, merge?: readonly string[]): Promise<string | undefined | null>;
  localFieldsRead(table: string, id: string): Promise<string>;
  versionRead(table: string, id: string): Promise<number | bigint | undefined | null>;
  pageRead(spec: ReadSpecShape): Promise<BindingPage>;
  keysRead(spec: ReadSpecShape): Promise<BindingPage>;
  countRead(spec: CountSpecShape): Promise<number | bigint | null>;
  baseRead(table: string, id: string): Promise<string | undefined | null>;
  commit(commit: BindingDocCommit): Promise<bigint | number>;
}

export interface NativeMerge {
  manifestRead(field: FieldRef): Promise<BindingMergeManifest | null | undefined>;
  checkpointRead(
    field: FieldRef & { epoch: number },
  ): Promise<BindingMergeCheckpoint | null | undefined>;
  effectRead(
    field: FieldRef & { effectId: string },
  ): Promise<BindingMergeEffect | null | undefined>;
  effectPageRead(
    request: FieldRef & { epoch: number; cursor?: MergeEffectCursorShape; limit: number },
  ): Promise<BindingMergeEffectPage>;
  changeCursor(field: FieldRef): Promise<string>;
  changeList(field: FieldRef & { limit: number; cursor?: string }): Promise<BindingChangePage>;
  materializationRead(
    table: string,
    rowId: string,
    ops?: MergeOpShape[],
  ): Promise<BindingMergeRevisionSnapshot[]>;
  valueRead(field: FieldRef, ops?: MergeOpShape[]): Promise<string | null | undefined>;
  observationRead(field: FieldRef): Promise<string | null | undefined>;
  fieldHas(field: FieldRef): Promise<boolean>;
  fieldRead(field: FieldRef, requestJson: string): Promise<string | null | undefined>;
  fieldAuthor(
    request: BindingFieldAuthorRequest,
    plan: MergeAuthorPlan,
  ): BindingFieldExecution | Promise<BindingFieldExecution>;
  fieldVisibility(
    request: BindingFieldAuthorRequest,
    targetGroupId: MergeToken,
    visible: boolean,
  ): Promise<BindingVisibilityGroup>;
}

export interface NativeLedger {
  delete(upToSeq: number): Promise<{
    commitsDeleted: bigint | number;
    mutationsDeleted: bigint | number;
  }>;
}

export interface NativeWal {
  write(): Promise<void> | void;
  checkpointDue(): boolean;
}

export interface NativeBlob {
  read(key: string): Promise<Uint8Array | null>;
  write(key: string, bytes: Uint8Array): Promise<void>;
  delete(key: string): Promise<void>;
}

export interface NativeResult {
  read(key: string): Promise<BindingResultEntry | null | undefined>;
  write(entry: BindingResultEntry): Promise<boolean>;
  delete(key: string): Promise<void>;
}

export interface NativeId {
  write(mapping: IdMappingShape): Promise<void>;
  read(table: string, localId: string): Promise<IdMappingShape | null | undefined>;
  list(table: string): Promise<IdMappingShape[]>;
  delete(table: string, localId: string): Promise<void>;
}

export interface NativeFile {
  write(input: { bytes: Uint8Array; metadata: FileMetadataShape }): Promise<void>;
  metaWrite(metadata: FileMetadataShape): Promise<void>;
  read(storageId: string): Promise<FileMetadataShape | null | undefined>;
  delete(storageId: string): Promise<void>;
}

export interface NativeUpload {
  write(upload: PendingUploadShape): Promise<void>;
  list(): Promise<PendingUploadShape[]>;
  leaseWrite(args: UploadLeaseWrite): Promise<PendingUploadShape | null | undefined>;
  complete(
    localStorageId: string,
    owner: string,
    convexId: string,
    nowMs: number,
  ): Promise<boolean>;
  delete(localStorageId: string): Promise<void>;
}

export interface NativeSchedule {
  write(job: ScheduledJobShape): Promise<void>;
  list(): Promise<ScheduledJobShape[]>;
  wakeRead(): Promise<number | null | undefined>;
  leaseWrite(nowMs: number): Promise<ScheduledJobShape | null | undefined>;
  complete(jobId: string, nowMs: number): Promise<ScheduledJobShape | null | undefined>;
  fail(jobId: string, nowMs: number): Promise<ScheduledJobShape | null | undefined>;
  cancel(jobId: string, nowMs: number): Promise<ScheduledJobShape | null | undefined>;
}

export interface NativeRemote {
  start(options: BindingRemoteStartOptions): Promise<void> | void;
  close(): Promise<void>;
  pull(localProgress: boolean): Promise<RemoteTick>;
  identity(): Promise<string>;
  docPush(): Promise<BindingRemoteDocPush>;
  scopeWrite(scopeJson: string): Promise<void> | void;
}

export interface NativeFence {
  write(): Promise<string>;
}

export interface NativeDebug {
  headsRead(): Promise<BindingDirtyHeadDebug[]>;
  docRead(table: string, localId: string): Promise<BindingRemoteDocDebug | null | undefined>;
  cursorRead(subscription: string): Promise<string | null | undefined>;
  memberRead(subscription: string): Promise<string>;
}

export interface NativeArtifactStore {
  open(name: string, selectorKey?: string, defaultIdentityKey?: string): Promise<NativeBinding>;
}

/** The port over a Node or WASM artifact: composition over its receivers, each decoded once. */
export class NativeStore implements StoreBinding {
  readonly clock: StoreBinding["clock"];
  readonly identity: StoreBinding["identity"];
  readonly migration: StoreBinding["migration"];
  readonly origin: StoreBinding["origin"];
  readonly mutation: StoreBinding["mutation"];
  readonly doc: StoreBinding["doc"];
  readonly local: StoreBinding["local"];
  readonly key: StoreBinding["key"];
  readonly merge: StoreBinding["merge"];
  readonly ledger: StoreBinding["ledger"];
  readonly wal: StoreBinding["wal"];
  readonly blob: StoreBinding["blob"];
  readonly result: StoreBinding["result"];
  readonly id: StoreBinding["id"];
  readonly file: StoreBinding["file"];
  readonly upload: StoreBinding["upload"];
  readonly schedule: StoreBinding["schedule"];
  readonly remote: StoreBinding["remote"];
  readonly leader: StoreBinding["leader"];
  readonly debug: StoreBinding["debug"];

  constructor(protected readonly native: NativeBinding) {
    const clock = native.clock();
    const identity = native.identity();
    const migration = native.migration();
    const origin = native.origin();
    const mutation = native.mutation();
    const doc = native.doc();
    const merge = native.merge();
    const ledger = native.ledger();
    const wal = native.wal();
    const blob = native.blob();
    const result = native.result();
    const id = native.id();
    const file = native.file();
    const upload = native.upload();
    const schedule = native.schedule();
    const remote = native.remote();
    const fence = native.fence();
    const debug = native.debug();

    this.clock = { read: () => clock.read() };
    this.identity = {
      read: async () => Identity.decode(await identity.read()),
      write: async (identityKey) => identity.write(identityKey),
    };
    this.migration = {
      prepare: async (schema) => Candidate.decode(await migration.prepare(schema)),
      copy: async (generation) => Step.decode(await migration.copy(generation)),
      bind: async (schema, generation) => migration.bind(schema, generation),
      materialize: async (generation) => Step.decode(await migration.materialize(generation)),
      unbind: async () => migration.unbind(),
      complete: async (generation) => migration.complete(generation),
      finalize: async (schema, generation) => migration.finalize(schema, generation),
      cutover: async (schema, generation) => migration.cutover(schema, generation),
      delete: async (generation) => Step.decode(await migration.delete(generation)),
      policy: {
        read: async (generation) => migration.policyRead(generation),
        write: async (generation, policyJson) => migration.policyWrite(generation, policyJson),
      },
      disposition: {
        write: async (generation, identityKey, kind, recordKey, migrationId, reason, discard) =>
          migration.dispositionWrite({
            generation,
            identityKey,
            kind,
            recordKey,
            migrationId,
            reason,
            discard,
          }),
      },
    };
    this.origin = {
      page: {
        read: async (generation, cursorJson, pageSize) =>
          origin.pageRead(generation, cursorJson, pageSize),
      },
    };
    this.mutation = {
      write: async (call, options) =>
        Mutation.decode(
          options?.fresh ? await mutation.cacheWrite(call) : await mutation.cacheRead(call),
        ),
      fail: async (mutationId, error) => mutation.fail(mutationId, error),
    };
    this.doc = {
      read: async (table, id, merge) => Doc.decode(await doc.read(table, id, merge)),
      version: {
        read: async (table, id) =>
          Count.maybe(await doc.versionRead(table, id), "document version"),
      },
      page: { read: async (spec) => Page.decode(await doc.pageRead(Spec.encode(spec))) },
      count: {
        read: async (spec) =>
          Count.maybe(await doc.countRead(Spec.count(spec)), "document count") ?? null,
      },
      base: { read: async (table, id) => Doc.decode(await doc.baseRead(table, id)) },
      commit: (commit, options) => this.commitOne(doc, commit, options),
    };
    this.local = {
      fields: {
        read: async (table, id) => DeviceFields.decode(await doc.localFieldsRead(table, id)),
      },
    };
    this.key = {
      page: { read: async (spec) => Keys.decode(await doc.keysRead(Spec.encode(spec))) },
    };
    this.merge = {
      manifest: { read: async (at) => Manifest.decode(await merge.manifestRead(at)) },
      checkpoint: {
        read: async (at, epoch) => Checkpoint.decode(await merge.checkpointRead({ ...at, epoch })),
      },
      effect: {
        read: async (at, effectId) => Effect.decode(await merge.effectRead({ ...at, effectId })),
        page: { read: async (request) => Effect.page(await merge.effectPageRead(request)) },
      },
      materialize: {
        read: async (table, rowId, ops) =>
          Materialization.decode(
            await merge.materializationRead(
              table,
              rowId,
              ops?.map((op) => Op.encode(op)),
            ),
          ),
      },
      observation: { read: async (at) => Observation.decode(await merge.observationRead(at)) },
      value: {
        read: async (at, ops) =>
          Value.decode(
            await merge.valueRead(
              at,
              ops?.map((op) => Op.encode(op)),
            ),
          ),
      },
      field: (at) => new NativeMergeField(merge, at),
      change: {
        list: async (at, page) => Changes.decode(await merge.changeList({ ...at, ...page })),
        cursor: (at) => merge.changeCursor(at),
      },
    };
    this.ledger = {
      delete: async (upToSeq) => Deleted.decode(await ledger.delete(upToSeq)),
    };
    this.wal = {
      write: async () => wal.write(),
      checkpointDue: () => wal.checkpointDue(),
    };
    this.blob = {
      read: async (key) => Bytes.maybe(await blob.read(key), "blob"),
      write: async (key, bytes) => blob.write(key, bytes),
      delete: async (key) => blob.delete(key),
    };
    this.result = {
      read: async (key) => Result.decode(await result.read(key)),
      write: async (entry) => result.write(entry),
      delete: async (key) => result.delete(key),
    };
    this.id = {
      write: async (mapping) => id.write(Mapping.encode(mapping)),
      read: async (table, localId) => Mapping.maybe(await id.read(table, localId)),
      page: { read: async (table) => Mappings.decode(await id.list(table)) },
      delete: async (table, localId) => id.delete(table, localId),
    };
    this.file = {
      write: async (input) => file.write(File.store(input)),
      meta: { write: async (metadata) => file.metaWrite(File.encode(metadata)) },
      read: async (storageId) => File.decode(await file.read(storageId)),
      delete: async (storageId) => file.delete(storageId),
    };
    this.upload = {
      write: async (pending) => upload.write(Upload.encode(pending)),
      read: async () => Upload.list(await upload.list()),
      lease: { write: async (args) => Upload.decode(await upload.leaseWrite(args)) },
      complete: async (localStorageId, owner, convexId, nowMs) =>
        upload.complete(localStorageId, owner, convexId, nowMs),
      delete: async (localStorageId) => upload.delete(localStorageId),
    };
    this.schedule = {
      write: async (job) => schedule.write(Job.encode(job)),
      read: async () => Job.list(await schedule.list()),
      wake: { read: async () => Count.maybe(await schedule.wakeRead(), "schedule wake") },
      lease: { write: async (nowMs) => Job.decode(await schedule.leaseWrite(nowMs)) },
      complete: async (jobId, nowMs) => Job.decode(await schedule.complete(jobId, nowMs)),
      fail: async (jobId, nowMs) => Job.decode(await schedule.fail(jobId, nowMs)),
      cancel: async (jobId, nowMs) => Job.decode(await schedule.cancel(jobId, nowMs)),
    };
    this.remote = {
      start: (options) => {
        const { auth, notify, storeChanged: _storeChanged, ...rest } = options;
        return Promise.resolve(
          remote.start({
            ...rest,
            auth: auth ? (args) => Promise.resolve(auth(args) ?? null) : undefined,
            notify: notify ? (tick) => notify(Tick.decode(tick)) : undefined,
          }),
        );
      },
      close: async () => remote.close(),
      pull: async (localProgress) => Tick.decode(await remote.pull(localProgress)),
      identity: async () => Identity.remote(await remote.identity()),
      doc: { push: async () => Tick.push(await remote.docPush()) },
      scope: { write: (scope) => Promise.resolve(remote.scopeWrite(JSON.stringify(scope))) },
    };
    this.leader = { fence: { write: async () => fence.write() } };
    this.debug = {
      heads: { read: async () => Head.list(await debug.headsRead()) },
      doc: {
        read: async (table, localId) => Projection.decode(await debug.docRead(table, localId)),
      },
      cursor: {
        read: async (subscription) =>
          Text.maybe(await debug.cursorRead(subscription), "remote cursor"),
      },
      member: {
        read: async (subscription) => Members.decode(await debug.memberRead(subscription)),
      },
    };
  }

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

  async setup(schema: StoreSchema): Promise<void> {
    await this.native.setup(schema);
  }

  async commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult> {
    const { shape, pendingCommitTs } = Batch.encode(batch);
    return Commit.decode(await this.native.commit(shape, Options.encode(options, pendingCommitTs)));
  }

  async clear(): Promise<void> {
    await this.native.clear();
  }

  async close(): Promise<void> {
    await this.native.close();
  }

  /**
   * The one-document fast path: encoded column keys and no change list. A write that awaits its
   * commit timestamp, or a caller that wants one, takes the batch commit instead.
   */
  private async commitOne(
    doc: NativeDoc,
    commit: OneDocWriteCommit,
    options?: CommitOptions,
  ): Promise<CommitResult> {
    const { docWrite } = commit;
    const pendingCommitTs =
      docWrite.pendingCommitTs === true || RuntimeValue.pending(docWrite.data);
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
    const commitSeq = await doc.commit({
      table: docWrite.table,
      id: docWrite.id,
      data: Doc.data(docWrite.data),
      encodedCols,
      creationTime: docWrite.creationTime,
      source: options.source,
      mutationId: mutation.mutationId,
      mutationName: mutation.mutationName,
      mutationArgs: mutation.mutationArgs,
      mutationResult: mutation.mutationResult,
      fresh: commit.fresh,
      dataOnly: commit.dataOnly,
      mutationIsFresh: mutation.mutationIsFresh,
    });
    return { changedTables: [docWrite.table], changes: [], commitSeq: Commit.seq(commitSeq) };
  }
}

/** One field's engine on a native artifact; the field travels as the request's address. */
export class NativeMergeField implements MergeField {
  constructor(
    private readonly merge: NativeMerge,
    private readonly at: FieldRef,
  ) {}

  has(): Promise<boolean> {
    return this.merge.fieldHas(this.at);
  }

  async read(request: string): Promise<string | undefined> {
    return Text.maybe(await this.merge.fieldRead(this.at, request), "materialized read");
  }

  async author(kind: MergeFieldKind, plan: MergeAuthorPlan) {
    return Execution.decode(await this.merge.fieldAuthor({ ...this.at, kind }, plan));
  }

  async visibility(kind: MergeFieldKind, targetGroupId: MergeToken, visible: boolean) {
    return Visibility.decode(
      await this.merge.fieldVisibility({ ...this.at, kind }, targetGroupId, visible),
    );
  }
}
