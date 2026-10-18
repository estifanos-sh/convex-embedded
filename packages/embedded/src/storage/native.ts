import { storageError } from "../lib/error";
import { getTimerTime, getWallTime } from "../lib/time";
import type { StoreBinding } from "./binding";
import { CallBinding, type NativeBinding, type NativeRemote } from "./call";
import { Loop, type CoreAddon } from "./loop";
import { CoreRemote } from "./remote";
import { type RowDecoder, ScriptDecoder } from "./decoder";
import { Shapes } from "./shapes";
import { Host } from "./host";
import { type Dialer, SocketTransport } from "./socket";
import type { Transfer } from "./transfer";
import {
  decodeCandidate,
  decodeDoc,
  decodeRow,
  decodeDocAnswers,
  decodeRows,
  decodeDeployment,
  decodeIdentity,
  decodeMapping,
  decodePage,
  decodePlan,
  decodeTick,
  encodeCountSpec,
  encodeDocRead,
  encodeMapping,
  encodeSchema,
  encodeScope,
  encodeSearchSpec,
  encodeDocData,
  encodeFilter,
  encodePlanSpec,
  encodeSpec,
} from "./shape";
import { WebBlobs } from "./blobs";
import type { BlobSurface, RemoteTransportIngress, StoreSchema } from "./types";

export type * from "./call";

export interface NativeArtifactStore {
  open(
    name: string,
    entropy: Uint8Array,
    monoMs: number,
    wallMs: number,
    selectorKey?: string,
    defaultIdentityKey?: string,
  ): Promise<CoreAddon> | CoreAddon;
  /** Absent from the browser artifact, whose page deletes its OPFS files itself. */
  delete?(name: string): Promise<void> | void;
}

const maybe = <T>(value: T | null): T | undefined => value ?? undefined;

/** The port over any artifact: the nested receiver tree composed once over the call table. */
export class NativeStore implements StoreBinding {
  readonly clock: StoreBinding["clock"];
  readonly deployment: StoreBinding["deployment"];
  readonly identity: StoreBinding["identity"];
  readonly migration: StoreBinding["migration"];
  readonly origin: StoreBinding["origin"];
  readonly mutation: StoreBinding["mutation"];
  readonly doc: StoreBinding["doc"];
  readonly wal: StoreBinding["wal"];
  readonly run: StoreBinding["run"];
  readonly blob: StoreBinding["blob"];
  readonly result: StoreBinding["result"];
  readonly field: StoreBinding["field"];
  readonly id: StoreBinding["id"];
  readonly file: StoreBinding["file"];
  readonly upload: StoreBinding["upload"];
  readonly schedule: StoreBinding["schedule"];
  readonly remote: StoreBinding["remote"];
  readonly leader: StoreBinding["leader"];
  /**
   * Where a host that drives the replication client's socket itself (a worker host's remote)
   * hands it the socket's frames, closes and the clock's retries. A close and a retry go one at a
   * time, in the order they happened, since the addon answers its calls concurrently.
   */
  readonly remoteIngress: RemoteTransportIngress;
  /**
   * Settles once the replication client the last start started has ended, with the error it
   * ended with, for an artifact whose core runs it.
   */
  readonly remoteEnded?: () => Promise<void>;
  /** The socket the replication client runs over, when this store opened it. */
  private socket?: SocketTransport;
  private ingressTail: Promise<void> = Promise.resolve();

  /**
   * @param transfer How the host moves a file's bytes between the store and the deployment.
   * @param dialer How the host opens the socket replication runs over.
   * @param decoder How the host's engine turns a page's rows into documents.
   * @param blob How the host's `Blob` reads and writes the store's files, and where a file's
   * local URL comes from: the File API's and object URLs, unless the host has its own.
   * @param client The replication client's receiver, when the artifact's core runs it.
   */
  constructor(
    protected readonly native: NativeBinding,
    readonly host: Host,
    private readonly transfer: Transfer,
    private readonly dialer: Dialer,
    decoder: RowDecoder,
    blob?: BlobSurface,
    client?: CoreRemote,
  ) {
    const identity = native.identity();
    const migration = native.migration();
    const origin = native.origin();
    const mutation = native.mutation();
    const doc = native.doc();
    const shapes = new Shapes(decoder, doc);
    const filter = native.filter();
    const wal = native.wal();
    const result = native.result();
    const field = native.field();
    const id = native.id();
    const file = native.file();
    const upload = native.upload();
    const schedule = native.schedule();
    const remote: NativeRemote = client ?? native.remote();
    if (client !== undefined) this.remoteEnded = () => client.ended();
    const clock = native.clock();

    this.clock = { read: () => clock.read(), commit: { read: () => clock.commitRead() } };
    const deployment = native.deployment();
    this.deployment = { read: async () => decodeDeployment(await deployment.read()) };
    this.identity = {
      read: async () => {
        const state = await identity.read();
        return {
          identityKey: state.identityKey,
          identity: decodeIdentity(state.identity),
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
      finalize: async (schema, generation) => migration.finalize(encodeSchema(schema), generation),
      cutover: async (schema, generation) => migration.cutover(encodeSchema(schema), generation),
      delete: async (generation) => migration.delete(generation),
      policy: {
        read: async (generation) => migration.policyRead(generation),
        write: async (generation, policy) => migration.policyWrite(generation, policy),
      },
      disposition: { write: async (write) => migration.dispositionWrite(write) },
    };
    this.origin = {
      page: {
        read: async (generation, cursor, pageSize) => origin.pageRead(generation, cursor, pageSize),
      },
    };
    this.mutation = {
      receipt: {
        delete: async (owner, mutationIds) => mutation.receiptDelete(owner, mutationIds),
        clear: async (owner) => mutation.receiptClear(owner),
        owners: { read: async () => mutation.ownersRead() },
      },
    };
    this.doc = {
      // A point read and a plan read are answered on the calling thread under the store's lock:
      // a sequential run of gets or pages never waits on the store thread's queue.
      read: (table, ids, merge, early) =>
        decodeRows(shapes, doc.read(table, ids, merge, early), ids),
      held: (table, ids, fields) => doc.held(table, ids, fields),
      rows: {
        read: (table, ids, times, fields) =>
          decodePage(shapes, doc.rowsRead(table, ids, times, fields)).docs,
      },
      step: () => doc.step(),
      batch: {
        read: (requests) =>
          doc
            .readBatch(requests.map(encodeDocRead))
            .then((answers) => decodeDocAnswers(shapes, answers)),
      },
      version: { read: async (table, id) => maybe(await doc.versionRead(table, id)) },
      page: { read: async (spec) => decodePage(shapes, await doc.pageRead(encodeSpec(spec))) },
      plan: { read: async (spec) => decodePlan(shapes, doc.planRead(encodePlanSpec(spec))) },
      filter: {
        read: (filters, rows) => filter.read(filters.map(encodeFilter), rows.map(encodeDocData)),
      },
      count: { read: async (spec) => doc.countRead(encodeCountSpec(spec)) },
      search: {
        read: async (spec, rows, merge) => {
          const ranked = await doc.searchRead(encodeSearchSpec(spec), rows, merge);
          return { ...ranked, page: decodePage(shapes, ranked.page) };
        },
        rows: {
          read: async (table, ids, times, version, merge) => {
            const page = await doc.searchRowsRead(table, ids, times, version, merge);
            return page === null ? undefined : decodePage(shapes, page);
          },
        },
      },
      base: { read: async (table, id) => decodeDoc(await doc.baseRead(table, id)) },
    };
    this.wal = {
      fence: { write: async () => wal.fenceWrite() },
    };
    const run = native.run();
    this.run = {
      start: (start) => run.start(start),
      read: (table, id, tracked) => {
        const read = run.read(table, id, tracked);
        if (read === null) return undefined;
        const row = decodeRow(shapes, read.row);
        return row === undefined ? undefined : { row, size: read.size };
      },
      write: (write, room, value) => run.write(write, room, value),
      mark: () => run.mark(),
      rewind: (mark) => run.rewind(mark),
      finish: (finish) => run.finish(finish),
    };
    this.field = {
      read: async (table, id, name, seq) => await field.read(table, id, name, seq),
      ahead: async (places) => await field.ahead([...places]),
    };
    this.result = {
      read: async (key) => maybe(await result.read(key)),
      since: async (key, known) => maybe(await result.since(key, known)),
      delete: async (key) => result.delete(key),
    };
    this.id = {
      write: async (mapping) => id.write(encodeMapping(mapping)),
      read: async (table, localId) => {
        const mapping = await id.read(table, localId);
        return mapping === null ? undefined : decodeMapping(mapping);
      },
      pending: async (table, localId) => id.pending(table, localId),
      hosted: {
        read: async (table, convexId) => {
          const mapping = await id.hostedRead(table, convexId);
          return mapping === null ? undefined : decodeMapping(mapping);
        },
        peek: (table, convexId) => {
          const mapping = id.hostedPeek(table, convexId);
          return mapping === null ? undefined : decodeMapping(mapping);
        },
        any: (table) => maybe(id.hostedAny(table)),
        length: (table) => id.hostedLength(table),
      },
      page: {
        read: async (table, after, limit) =>
          (await id.list(table, after ?? undefined, limit)).map((entry) => decodeMapping(entry)),
      },
    };
    this.file = {
      stage: async () => file.stage(),
      append: async (stage, piece) => file.append(stage, piece),
      discard: async (stage) => file.discard(stage),
      write: async (stage, input) => file.write(stage, input),
      body: async (sha256) => maybe(await file.body(sha256)),
      chunk: async (content, index) => maybe(await file.chunk(content, index)),
      read: async (storageId) => maybe(file.read(storageId)),
      delete: async (storageId) => file.delete(storageId),
      page: { read: async (walk) => file.list(walk) },
      waiting: { read: async () => file.waiting() },
    };
    this.blob = blob ?? new WebBlobs(this.file);
    this.upload = { read: async (after, limit) => upload.list(after ?? undefined, limit) };
    this.schedule = {
      write: async (job) => schedule.write(job),
      read: async (walk) => schedule.list(walk),
      job: { read: async (jobId) => maybe(await schedule.jobRead(jobId)) },
      wake: { read: async (local) => maybe(await schedule.wakeRead(local)) },
      lease: { write: async (nowMs, local) => maybe(await schedule.leaseWrite(nowMs, local)) },
      complete: async (jobId, nowMs) => maybe(await schedule.complete(jobId, nowMs)),
      fail: async (jobId, nowMs, error) => maybe(await schedule.fail(jobId, nowMs, error)),
      cancel: async (jobId, nowMs, local) => maybe(await schedule.cancel(jobId, nowMs, local)),
    };
    this.remote = {
      start: async (options) => {
        // An open socket and its clock are held from outside the garbage collector, so its
        // ingress reaches the client weakly, for the reason the addon's host function does.
        const held = new WeakRef(remote);
        const socket =
          options.transport === undefined
            ? new SocketTransport(
                {
                  frame: async (socket, message) =>
                    (await held.deref()?.frame(socket, message)) ?? false,
                  closed: async (socket, reason) => held.deref()?.closed(socket, reason),
                  retry: async () => held.deref()?.retry(),
                },
                this.file,
                this.transfer,
                this.dialer,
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
          ...(options.auth === undefined ? {} : { auth: true }),
        });
      },
      close: async () => {
        await remote.close();
        this.host.stop();
        this.socket?.stop();
        this.socket = undefined;
      },
      pull: async (localProgress) => decodeTick(await remote.pull(localProgress)),
      identity: async () => {
        const accepted = await remote.identity();
        return { ...accepted, identity: decodeIdentity(accepted.identity) };
      },
      scope: { write: async (scope) => remote.scopeWrite(encodeScope(scope)) },
      network: async (online) => remote.network(online),
      token: { read: () => this.host.token },
    };
    this.leader = { fence: native.fence() };
    const deliver = (call: () => Promise<void>): void => {
      this.ingressTail = this.ingressTail.then(call).catch(() => undefined);
    };
    this.remoteIngress = {
      frame: (socket, message) => remote.frame(socket, message),
      closed: (socket, reason) => deliver(() => remote.closed(socket, reason)),
      retry: () => deliver(() => remote.retry()),
      settled: () => this.ingressTail,
    };
  }

  static async open(
    Store: NativeArtifactStore,
    transfer: Transfer,
    dialer: Dialer,
    name: string,
    selectorKey?: string,
    defaultIdentityKey?: string,
  ): Promise<NativeStore> {
    try {
      const host = new Host();
      const entropy = crypto.getRandomValues(new Uint8Array(32));
      const loop = new Loop(
        await Store.open(
          name,
          entropy,
          getTimerTime(),
          getWallTime(),
          selectorKey,
          defaultIdentityKey,
        ),
        host,
      );
      return new NativeStore(
        new CallBinding(loop),
        host,
        transfer,
        dialer,
        new ScriptDecoder(),
        undefined,
        new CoreRemote(loop),
      );
    } catch (error) {
      throw storageError(error);
    }
  }

  async setup(schema: StoreSchema): Promise<void> {
    await this.native.setup(encodeSchema(schema));
  }

  async clear(): Promise<void> {
    await this.native.clear();
  }

  async close(): Promise<void> {
    await this.native.close();
  }
}
