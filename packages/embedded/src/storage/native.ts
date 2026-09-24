import { Value as RuntimeValue } from "../runtime/value";
import { storageError } from "../lib/error";
import type { StoreBinding } from "./binding";
import { EMPTY_COL_KEYS, encodeColKeys } from "./keys";
import {
  type CommitOptionsShape,
  type BindingIdMapping,
  type CountSpecShape,
  type MergeOpShape,
  type ReadSpecShape,
  type WriteBatchShape,
  decodeJson,
  decodeJsonValue,
  decodeDoc,
  decodeDocFields,
  encodeDocData,
  decodePage,
  encodeSpec,
  encodeCountSpec,
  encodeOp,
  encodeBatch,
  encodeOptions,
  decodeCommit,
  encodeMapping,
  decodeMapping,
  mutationOptions,
  decodeMaterialization,
  decodeExecution,
  decodeCandidate,
} from "./shape";
import type {
  CommitOptions,
  CommitResult,
  FieldRef,
  FileMetadata,
  FileStore,
  MergeAuthorPlan,
  MergeChangePage,
  MergeChangePageRequest,
  MergeField,
  MergeFieldKind,
  MergeManifest,
  MergeReadAnswer,
  MergeRevisionSnapshot,
  MergeToken,
  MergeVisibilityGroup,
  MutationCall,
  MutationRecord,
  OneDocWriteCommit,
  PendingUpload,
  RemoteStartOptions,
  RemoteTick,
  ResultEntry,
  ScheduledJob,
  StoreSchema,
  WriteBatch,
  WalWrite,
} from "./types";

/*
 * The flat receiver table every artifact exports: the Node and WASM artifacts as napi classes,
 * the mobile artifact as `invoke(path, args)` over the same table. Every value is the artifact's
 * own typed DTO; the storage-binding contract pins these declarations to the Rust that answers
 * them, so what arrives typed here is consumed typed, and only a lossy representation (a JSON
 * document, a timestamp beyond a double, bytes as a view) is converted.
 */

export interface BindingPage {
  text: string;
  cursor?: string | null;
  versions?: Record<string, number>;
  localFieldsJson?: string;
}

export interface BindingCommitResult {
  changedTables: string[];
  changes: BindingRowChange[];
  commitSeq: number;
  commitTs?: string;
  mergeOps?: CommitResult["mergeOps"];
}

export interface BindingRowChange {
  id: string;
  op: "write" | "delete";
  row?: string;
  table: string;
}

export interface BindingFieldExecution {
  groupId: MergeToken;
  result: string;
  update: Uint8Array;
}

export interface BindingRemoteStartOptions extends Omit<
  RemoteStartOptions,
  "auth" | "notify" | "storeChanged"
> {
  auth?: (args: { forceRefreshToken: boolean }) => Promise<string | null>;
  notify?: (tick: RemoteTick) => void;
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

export interface BindingDispositionWrite {
  generation: number;
  identityKey: string;
  kind: number;
  recordKey: Uint8Array;
  migrationId: string;
  reason: string;
  discard: boolean;
}

export interface BindingMaterialization extends Omit<MergeRevisionSnapshot, "bytes"> {
  bytes: Uint8Array;
}

/** One answer of a batched field read: the read's JSON, absent when the field is, or its failure. */
export interface BindingFieldReadAnswer {
  value?: string | null;
  error?: string | null;
}

/** The receiver table a Node, WASM, or mobile artifact exports: one receiver per port noun. */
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
  dispositionWrite(write: BindingDispositionWrite): Promise<void>;
}

export interface NativeOrigin {
  pageRead(generation: number, cursorJson: string | undefined, pageSize: number): Promise<string>;
}

export interface NativeMutation {
  cacheRead(call: MutationCall): Promise<MutationRecord>;
  cacheWrite(call: MutationCall): Promise<MutationRecord>;
  fail(mutationId: string, error: string): Promise<void>;
}

export interface NativeDoc {
  read(table: string, id: string, merge?: readonly string[]): Promise<string | null>;
  localFieldsRead(table: string, id: string): Promise<string>;
  versionRead(table: string, id: string): Promise<number | null>;
  pageRead(spec: ReadSpecShape): Promise<BindingPage>;
  countRead(spec: CountSpecShape): Promise<number | null>;
  baseRead(table: string, id: string): Promise<string | null>;
  /** The one-document fast path; an artifact without it commits the write as a batch. */
  commit?(commit: BindingDocCommit): Promise<number>;
}

export interface NativeMerge {
  manifestRead(field: FieldRef): Promise<MergeManifest | null>;
  changeCursor(field: FieldRef): Promise<string>;
  changeList(request: FieldRef & MergeChangePageRequest): Promise<MergeChangePage>;
  materializationRead(
    table: string,
    rowId: string,
    ops?: MergeOpShape[],
  ): Promise<BindingMaterialization[]>;
  valueRead(field: FieldRef, ops?: MergeOpShape[]): Promise<string | null>;
  fieldHas(field: FieldRef): Promise<boolean>;
  /** Reads of one field answered together, in request order; each answers or fails on its own. */
  fieldReadBatch(field: FieldRef, requestsJson: string[]): Promise<BindingFieldReadAnswer[]>;
  fieldAuthor(
    request: FieldRef & { kind: MergeFieldKind },
    plan: MergeAuthorPlan,
  ): Promise<BindingFieldExecution>;
  fieldVisibility(
    request: FieldRef & { kind: MergeFieldKind },
    targetGroupId: MergeToken,
    visible: boolean,
  ): Promise<MergeVisibilityGroup>;
}

export interface NativeLedger {
  delete(upToSeq: number): Promise<{ commitsDeleted: number; mutationsDeleted: number }>;
}

export interface NativeWal {
  fenceWrite(): Promise<void> | void;
  write(): Promise<void> | void;
  writeBounded(frames: number): Promise<WalWrite> | WalWrite;
  checkpointDue(): boolean;
}

export interface NativeBlob {
  read(key: string): Promise<Uint8Array | null>;
}

export interface NativeResult {
  read(key: string): Promise<ResultEntry | null>;
  write(entry: ResultEntry): Promise<boolean>;
  delete(key: string): Promise<void>;
}

export interface NativeId {
  write(mapping: BindingIdMapping): Promise<void>;
  read(table: string, localId: string): Promise<BindingIdMapping | null>;
  list(table: string): Promise<BindingIdMapping[]>;
}

export interface NativeFile {
  write(input: FileStore): Promise<void>;
  read(storageId: string): Promise<FileMetadata | null>;
  delete(storageId: string): Promise<void>;
}

export interface NativeUpload {
  list(): Promise<PendingUpload[]>;
}

export interface NativeSchedule {
  write(job: ScheduledJob): Promise<void>;
  list(): Promise<ScheduledJob[]>;
  wakeRead(): Promise<number | null>;
  leaseWrite(nowMs: number): Promise<ScheduledJob | null>;
  complete(jobId: string, nowMs: number): Promise<ScheduledJob | null>;
  fail(jobId: string, nowMs: number): Promise<ScheduledJob | null>;
  cancel(jobId: string, nowMs: number): Promise<ScheduledJob | null>;
}

export interface NativeRemote {
  start(options: BindingRemoteStartOptions): Promise<void> | void;
  close(): Promise<void>;
  pull(localProgress: boolean): Promise<RemoteTick>;
  identity(): Promise<string>;
  scopeWrite(scopeJson: string): Promise<void> | void;
}

export interface NativeFence {
  write(): Promise<string>;
}

export interface NativeArtifactStore {
  open(name: string, selectorKey?: string, defaultIdentityKey?: string): Promise<NativeBinding>;
}

const maybe = <T>(value: T | null): T | undefined => value ?? undefined;

/** The port over any artifact: the nested receiver tree composed once over the flat table. */
export class NativeStore implements StoreBinding {
  readonly clock: StoreBinding["clock"];
  readonly identity: StoreBinding["identity"];
  readonly migration: StoreBinding["migration"];
  readonly origin: StoreBinding["origin"];
  readonly mutation: StoreBinding["mutation"];
  readonly doc: StoreBinding["doc"];
  readonly local: StoreBinding["local"];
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

  constructor(protected readonly native: NativeBinding) {
    const identity = native.identity();
    const migration = native.migration();
    const origin = native.origin();
    const mutation = native.mutation();
    const doc = native.doc();
    const merge = native.merge();
    const wal = native.wal();
    const result = native.result();
    const id = native.id();
    const file = native.file();
    const upload = native.upload();
    const schedule = native.schedule();
    const remote = native.remote();

    this.clock = native.clock();
    this.identity = {
      read: async () => decodeJson(await identity.read()),
      write: async (identityKey) => identity.write(identityKey),
    };
    this.migration = {
      prepare: async (schema) => decodeCandidate(await migration.prepare(schema)),
      copy: async (generation) => decodeJson(await migration.copy(generation)),
      bind: async (schema, generation) => migration.bind(schema, generation),
      materialize: async (generation) => decodeJson(await migration.materialize(generation)),
      unbind: async () => migration.unbind(),
      complete: async (generation) => migration.complete(generation),
      finalize: async (schema, generation) => migration.finalize(schema, generation),
      cutover: async (schema, generation) => migration.cutover(schema, generation),
      delete: async (generation) => decodeJson(await migration.delete(generation)),
      policy: {
        read: async (generation) => migration.policyRead(generation),
        write: async (generation, policyJson) => migration.policyWrite(generation, policyJson),
      },
      disposition: { write: async (write) => migration.dispositionWrite(write) },
    };
    this.origin = {
      page: {
        read: async (generation, cursorJson, pageSize) =>
          origin.pageRead(generation, cursorJson, pageSize),
      },
    };
    this.mutation = {
      write: async (call, options) =>
        options?.fresh ? mutation.cacheWrite(call) : mutation.cacheRead(call),
      fail: async (mutationId, error) => mutation.fail(mutationId, error),
    };
    this.doc = {
      read: async (table, id, merge) => decodeDoc(await doc.read(table, id, merge)),
      version: { read: async (table, id) => maybe(await doc.versionRead(table, id)) },
      page: { read: async (spec) => decodePage(await doc.pageRead(encodeSpec(spec))) },
      count: { read: async (spec) => doc.countRead(encodeCountSpec(spec)) },
      base: { read: async (table, id) => decodeDoc(await doc.baseRead(table, id)) },
      commit: (commit, options) => this.commitOne(doc, commit, options),
    };
    this.local = {
      fields: { read: async (table, id) => decodeDocFields(await doc.localFieldsRead(table, id)) },
    };
    this.wal = {
      fence: { write: async () => wal.fenceWrite() },
      write: async () => wal.write(),
      bounded: { write: async (frames) => wal.writeBounded(frames) },
      checkpointDue: () => wal.checkpointDue(),
    };
    this.merge = {
      manifest: { read: async (at) => maybe(await merge.manifestRead(at)) },
      materialize: {
        read: async (table, rowId, ops) =>
          decodeMaterialization(
            await merge.materializationRead(
              table,
              rowId,
              ops?.map((op) => encodeOp(op)),
            ),
          ),
      },
      value: {
        read: async (at, ops) =>
          decodeJsonValue(
            await merge.valueRead(
              at,
              ops?.map((op) => encodeOp(op)),
            ),
          ),
      },
      field: (at) => new NativeMergeField(merge, at),
      wal: this.wal,
      change: {
        list: async (at, page) => merge.changeList({ ...at, ...page }),
        cursor: async (at) => merge.changeCursor(at),
      },
    };
    this.ledger = native.ledger();
    this.blob = native.blob();
    this.result = {
      read: async (key) => maybe(await result.read(key)),
      write: async (entry) => result.write(entry),
      delete: async (key) => result.delete(key),
    };
    this.id = {
      write: async (mapping) => id.write(encodeMapping(mapping)),
      read: async (table, localId) => {
        const mapping = await id.read(table, localId);
        return mapping === null ? undefined : decodeMapping(mapping);
      },
      page: { read: async (table) => (await id.list(table)).map((entry) => decodeMapping(entry)) },
    };
    this.file = {
      write: async (input) => file.write(input),
      read: async (storageId) => maybe(await file.read(storageId)),
      delete: async (storageId) => file.delete(storageId),
    };
    this.upload = { read: async () => upload.list() };
    this.schedule = {
      write: async (job) => schedule.write(job),
      read: async () => schedule.list(),
      wake: { read: async () => maybe(await schedule.wakeRead()) },
      lease: { write: async (nowMs) => maybe(await schedule.leaseWrite(nowMs)) },
      complete: async (jobId, nowMs) => maybe(await schedule.complete(jobId, nowMs)),
      fail: async (jobId, nowMs) => maybe(await schedule.fail(jobId, nowMs)),
      cancel: async (jobId, nowMs) => maybe(await schedule.cancel(jobId, nowMs)),
    };
    this.remote = {
      start: (options) => {
        const { auth, storeChanged: _storeChanged, ...rest } = options;
        return Promise.resolve(
          remote.start({
            ...rest,
            auth: auth ? (args) => Promise.resolve(auth(args) ?? null) : undefined,
          }),
        );
      },
      close: async () => remote.close(),
      pull: async (localProgress) => remote.pull(localProgress),
      identity: async () => decodeJson(await remote.identity()),
      scope: { write: (scope) => Promise.resolve(remote.scopeWrite(JSON.stringify(scope))) },
    };
    this.leader = { fence: native.fence() };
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
    const { shape, pendingCommitTs } = encodeBatch(batch);
    return decodeCommit(await this.native.commit(shape, encodeOptions(options, pendingCommitTs)));
  }

  async clear(): Promise<void> {
    await this.native.clear();
  }

  async close(): Promise<void> {
    await this.native.close();
  }

  /**
   * The one-document fast path: encoded column keys and no change list. A write that awaits its
   * commit timestamp, a caller that wants one, or an artifact without the path takes the batch
   * commit instead.
   */
  private async commitOne(
    doc: NativeDoc,
    commit: OneDocWriteCommit,
    options?: CommitOptions,
  ): Promise<CommitResult> {
    const { docWrite } = commit;
    const pendingCommitTs =
      docWrite.pendingCommitTs === true || RuntimeValue.pending(docWrite.data);
    if (pendingCommitTs || options?.commitTs === true || doc.commit === undefined) {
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
    const encodedCols = commit.dataOnly ? EMPTY_COL_KEYS : encodeColKeys(docWrite.cols);
    const commitSeq = await doc.commit({
      table: docWrite.table,
      id: docWrite.id,
      data: encodeDocData(docWrite.data),
      encodedCols,
      creationTime: docWrite.creationTime,
      source: options.source,
      ...mutationOptions(options),
      fresh: commit.fresh,
      dataOnly: commit.dataOnly,
    });
    return { changedTables: [docWrite.table], changes: [], commitSeq };
  }
}

/** One field's engine on any artifact; the field travels as the request's address. */
export class NativeMergeField implements MergeField {
  constructor(
    private readonly merge: NativeMerge,
    private readonly at: FieldRef,
  ) {}

  has(): Promise<boolean> {
    return this.merge.fieldHas(this.at);
  }

  async read(requests: readonly string[]): Promise<readonly MergeReadAnswer[]> {
    const answers = await this.merge.fieldReadBatch(this.at, [...requests]);
    return answers.map((answer) =>
      typeof answer.error === "string" ? { error: answer.error } : { value: answer.value ?? null },
    );
  }

  async author(kind: MergeFieldKind, plan: MergeAuthorPlan) {
    return decodeExecution(await this.merge.fieldAuthor({ ...this.at, kind }, plan));
  }

  visibility(kind: MergeFieldKind, targetGroupId: MergeToken, visible: boolean) {
    return this.merge.fieldVisibility({ ...this.at, kind }, targetGroupId, visible);
  }
}
