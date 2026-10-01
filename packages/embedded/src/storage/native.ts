import { Value as RuntimeValue } from "../runtime/value";
import { EmbeddedInvariantError, storageError } from "../lib/error";
import type { StoreBinding } from "./binding";
import {
  CallBinding,
  HostCalls,
  type NativeBinding,
  type NativeDoc,
  type NativeMerge,
} from "./call";
import { Host } from "./host";
import { SocketTransport } from "./socket";
import { encodeColKeys } from "./keys";
import {
  decodeCandidate,
  decodeCommit,
  decodeDoc,
  decodeDocAnswers,
  decodeDocFields,
  decodeRow,
  decodeJson,
  decodeJsonValue,
  decodeMapping,
  decodeMaterialization,
  decodeOriginCursor,
  decodePage,
  decodeSearchPage,
  decodeTick,
  encodeBatch,
  encodeCountSpec,
  encodeDocRead,
  encodeDocData,
  encodeMapping,
  encodeOp,
  encodeOptions,
  encodeOriginPage,
  encodeSchema,
  encodeSearchSpec,
  encodeSpec,
  mutationOptions,
} from "./shape";
import type {
  CommitOptions,
  CommitResult,
  FieldRef,
  MergeField,
  MergeReadAnswer,
  OneDocWriteCommit,
  StoreSchema,
  WriteBatch,
} from "./types";

export type * from "./call";

/**
 * A loaded addon's store: the one call its table answers every operation through, the sync call
 * for the operations that never touch the database, and the one function it calls its host back
 * through. The Node, Bun and browser artifacts all export it.
 */
export interface Addon {
  call(request: Uint8Array): Promise<Uint8Array> | Uint8Array;
  callSync(request: Uint8Array): Uint8Array;
  close(): Promise<void> | void;
  host(handler: (request: Uint8Array) => Promise<Uint8Array>): void;
}

export interface NativeArtifactStore {
  open(name: string, selectorKey?: string, defaultIdentityKey?: string): Promise<Addon> | Addon;
  /** Absent from the browser artifact, whose page deletes its OPFS files itself. */
  delete?(name: string): Promise<void>;
}

/** The call table over an addon's store, and its host answered in this process. */
export class AddonTransport {
  constructor(private readonly addon: Addon) {}

  static open(addon: Addon, host: Host): CallBinding {
    const calls = new HostCalls(host);
    addon.host((request) => calls.answer(request));
    return new CallBinding(new AddonTransport(addon));
  }

  // An addon answers with a Node `Buffer`; the reply is viewed as a plain `Uint8Array` without a
  // copy, so the byte fields decoded from it are plain views too.
  async call(request: Uint8Array): Promise<Uint8Array> {
    return plain(await this.addon.call(request));
  }

  callSync(request: Uint8Array): Uint8Array {
    return plain(this.addon.callSync(request));
  }

  async close(): Promise<void> {
    await this.addon.close();
  }
}

const maybe = <T>(value: T | null): T | undefined => value ?? undefined;

const plain = (bytes: Uint8Array): Uint8Array =>
  new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength);

/** The port over any artifact: the nested receiver tree composed once over the call table. */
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
  /** The socket the replication client runs over, when this store opened it. */
  private socket?: SocketTransport;

  constructor(
    protected readonly native: NativeBinding,
    readonly host: Host = new Host(),
  ) {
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
    const clock = native.clock();

    this.clock = { read: () => clock.read() };
    this.identity = {
      read: async () => {
        const state = await identity.read();
        return {
          identityKey: state.identityKey,
          identity: state.identity === undefined ? null : decodeJson(state.identity),
        };
      },
      write: async (identityKey) => identity.write(identityKey),
    };
    this.migration = {
      prepare: async (schema) => decodeCandidate(await migration.prepare(encodeSchema(schema))),
      copy: async (generation) => migration.copy(generation),
      bind: async (schema, generation) => migration.bind(encodeSchema(schema), generation),
      materialize: async (generation) => migration.materialize(generation),
      unbind: async () => migration.unbind(),
      complete: async (generation) => migration.complete(generation),
      finalize: async (schema, generation) => migration.finalize(encodeSchema(schema), generation),
      cutover: async (schema, generation) => migration.cutover(encodeSchema(schema), generation),
      delete: async (generation) => migration.delete(generation),
      policy: {
        read: async (generation) => migration.policyRead(generation),
        write: async (generation, policyJson) => migration.policyWrite(generation, policyJson),
      },
      disposition: { write: async (write) => migration.dispositionWrite(write) },
    };
    this.origin = {
      page: {
        read: async (generation, cursorJson, pageSize) =>
          encodeOriginPage(
            await origin.pageRead(
              generation,
              cursorJson === undefined ? undefined : decodeOriginCursor(cursorJson),
              pageSize,
            ),
          ),
      },
    };
    this.mutation = {
      write: async (call, options) =>
        options?.fresh ? mutation.cacheWrite(call) : mutation.cacheRead(call),
      fail: async (mutationId, error) => mutation.fail(mutationId, error),
    };
    this.doc = {
      read: async (table, id, merge) => decodeRow(await doc.read(table, id, merge)),
      batch: {
        read: (requests) => doc.readBatch(requests.map(encodeDocRead)).then(decodeDocAnswers),
      },
      version: { read: async (table, id) => maybe(await doc.versionRead(table, id)) },
      page: { read: async (spec) => decodePage(await doc.pageRead(encodeSpec(spec))) },
      count: { read: async (spec) => doc.countRead(encodeCountSpec(spec)) },
      search: {
        read: async (spec) => decodeSearchPage(await doc.searchRead(encodeSearchSpec(spec))),
      },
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
              (ops ?? []).map((op) => encodeOp(op)),
            ),
          ),
      },
      value: {
        read: async (at, ops) =>
          decodeJsonValue(
            await merge.valueRead(
              at,
              (ops ?? []).map((op) => encodeOp(op)),
            ),
          ),
      },
      writer: {
        read: async (at, kind) => {
          const writer = await merge.fieldWriter({ ...at, kind });
          return {
            group: Uint8Array.from(writer.group),
            lineage: Uint8Array.from(writer.lineage),
            epoch: writer.epoch,
          };
        },
      },
      field: (at) => new NativeMergeField(merge, at),
      wal: this.wal,
      change: {
        list: async (at, page) => {
          const changes = await merge.changeList({ ...at, ...page });
          return { ...changes, page: changes.page.map((item) => decodeJson(item)) };
        },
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
      hosted: {
        read: async (table, convexId) => {
          const mapping = await id.hostedRead(table, convexId);
          return mapping === null ? undefined : decodeMapping(mapping);
        },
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
      start: async (options) => {
        const socket =
          options.transport === undefined
            ? new SocketTransport(
                {
                  frame: (message) => remote.frame(message),
                  closed: (reason) => remote.closed(reason),
                  wake: () => remote.wake(),
                },
                options,
              )
            : undefined;
        this.socket = socket;
        this.host.start({ ...options, transport: options.transport ?? socket });
        await remote.start({
          url: options.url,
          schemaHash: options.schemaHash,
          moduleGraphHash: options.moduleGraphHash,
          contractId: options.contractId,
          ...(options.convexClientHeader === undefined
            ? {}
            : { convexClientHeader: options.convexClientHeader }),
          ...(options.receiveTimeoutMs === undefined
            ? {}
            : { receiveTimeoutMs: options.receiveTimeoutMs }),
          ...(options.operationTimeoutMs === undefined
            ? {}
            : { operationTimeoutMs: options.operationTimeoutMs }),
          ...(options.auth === undefined ? {} : { auth: true }),
        });
      },
      close: async () => {
        await remote.close();
        this.host.stop();
        await this.socket?.close();
        this.socket = undefined;
      },
      pull: async (localProgress) => decodeTick(await remote.pull(localProgress)),
      identity: async () => decodeJson(await remote.identity()),
      scope: { write: async (scope) => remote.scopeWrite(JSON.stringify(scope)) },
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
      const host = new Host();
      const addon = await Store.open(name, selectorKey, defaultIdentityKey);
      return new NativeStore(AddonTransport.open(addon, host), host);
    } catch (error) {
      throw storageError(error);
    }
  }

  async setup(schema: StoreSchema): Promise<void> {
    await this.native.setup(encodeSchema(schema));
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
    if (options?.changes !== "omit")
      throw new EmbeddedInvariantError("one-doc commit requires changes: omit");
    const commitSeq = await doc.commit({
      table: docWrite.table,
      id: docWrite.id,
      data: encodeDocData(docWrite.data),
      encodedCols: commit.dataOnly ? [] : encodeColKeys(docWrite.cols),
      creationTime: docWrite.creationTime,
      ...(options.source === undefined ? {} : { source: options.source }),
      ...mutationOptions(options),
      ...(commit.fresh ? { fresh: true } : {}),
      ...(commit.dataOnly ? { dataOnly: true } : {}),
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
    const answers = await this.merge.fieldReadBatch(this.at, requests);
    return answers.map((answer) =>
      answer.kind === "error" ? { error: answer.error } : { value: answer.value },
    );
  }
}
