import { EmbeddedClosedError, EmbeddedInvariantError, storageError } from "../lib/error";
import { Writer } from "../lib/writer";
import type { StoreBinding } from "./binding";
import { CallBinding, HostCalls, type NativeBinding } from "./call";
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

/**
 * A loaded addon's store: the one call its table answers every operation through, on the calling
 * thread for the operations that never touch the database, and the one function it calls its
 * host back through. The Node, Bun and browser artifacts all export it.
 */
export interface Addon {
  /**
   * The call's reply: its bytes when answered on the calling thread, a promise of them, or the
   * ticket of the reply `settle`'s handler is handed once it settles.
   */
  call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> | Uint8Array | number;
  close(): Promise<void> | void;
  host(handler: (request: Uint8Array) => Promise<Uint8Array>): void;
  /** Installs the one function every reply answered by ticket reaches. */
  settle(handler: (ticket: number, reply: Uint8Array) => void): void;
}

export interface NativeArtifactStore {
  open(name: string, selectorKey?: string, defaultIdentityKey?: string): Promise<Addon> | Addon;
  /** Absent from the browser artifact, whose page deletes its OPFS files itself. */
  delete?(name: string): Promise<void>;
}

/**
 * The call table over an addon's store, and its host answered in this process.
 *
 * The addon holds its host function for as long as its replication client runs, and that holds
 * it from outside the garbage collector. So the function reaches the host only weakly, and the
 * transport holds it: a store the application drops without `close` is collected, and its addon
 * closes, rather than the client keeping the whole store alive.
 */
export class AddonTransport {
  private constructor(
    private readonly addon: Addon,
    readonly calls: HostCalls,
    private readonly waiting: Map<number, (reply: Uint8Array) => void>,
  ) {}

  static open(addon: Addon, host: Host): CallBinding {
    const calls = new HostCalls(host);
    const held = new WeakRef(calls);
    addon.host(
      (request) =>
        held.deref()?.answer(request) ??
        Promise.resolve(Writer.failure(new EmbeddedClosedError("the store was released"))),
    );
    // The handler holds the waiting calls alone, never the addon, for the same reason.
    const waiting = new Map<number, (reply: Uint8Array) => void>();
    addon.settle((ticket, reply) => {
      const settle = waiting.get(ticket);
      waiting.delete(ticket);
      settle?.(reply);
    });
    return new CallBinding(new AddonTransport(addon, calls, waiting));
  }

  async call(request: Uint8Array, tail?: Uint8Array): Promise<Uint8Array> {
    const reply = this.addon.call(request, tail);
    if (typeof reply !== "number") return reply;
    return new Promise((resolve) => this.waiting.set(reply, resolve));
  }

  callSync(request: Uint8Array, tail?: Uint8Array): Uint8Array {
    const reply = this.addon.call(request, tail);
    if (typeof reply === "number" || reply instanceof Promise)
      throw new EmbeddedInvariantError("a synchronous store call was answered later");
    return reply;
  }

  async close(): Promise<void> {
    await this.addon.close();
  }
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
  readonly maintenance: StoreBinding["maintenance"];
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
   * hands it the socket's frames, closes and wakes. A close and a wake go one at a time, in the
   * order they happened, since the addon answers its calls concurrently.
   */
  readonly remoteIngress: RemoteTransportIngress;
  /** Runs the replication actor on the caller's turns, for an artifact whose actor has no thread. */
  readonly remoteRun?: () => Promise<void>;
  /** The socket the replication client runs over, when this store opened it. */
  private socket?: SocketTransport;
  private ingressTail: Promise<void> = Promise.resolve();

  /**
   * @param transfer How the host moves a file's bytes between the store and the deployment.
   * @param dialer How the host opens the socket replication runs over.
   * @param decoder How the host's engine turns a page's rows into documents.
   * @param blob How the host's `Blob` reads and writes the store's files, and where a file's
   * local URL comes from: the File API's and object URLs, unless the host has its own.
   */
  constructor(
    protected readonly native: NativeBinding,
    readonly host: Host,
    private readonly transfer: Transfer,
    private readonly dialer: Dialer,
    decoder: RowDecoder,
    blob?: BlobSurface,
  ) {
    const identity = native.identity();
    const migration = native.migration();
    const origin = native.origin();
    const mutation = native.mutation();
    const doc = native.doc();
    const shapes = new Shapes(decoder, doc);
    const filter = native.filter();
    const wal = native.wal();
    const maintenance = native.maintenance();
    const result = native.result();
    const field = native.field();
    const id = native.id();
    const file = native.file();
    const upload = native.upload();
    const schedule = native.schedule();
    const remote = native.remote();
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
    this.maintenance = {
      wake: async (reason) => maintenance.wake(reason),
      step: async (frames) => maintenance.step(frames),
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
        // An open socket and its timers are held from outside the garbage collector, so its
        // ingress reaches the client weakly, for the reason the addon's host function does.
        const held = new WeakRef(remote);
        const socket =
          options.transport === undefined
            ? new SocketTransport(
                {
                  frame: async (message) => (await held.deref()?.frame(message)) ?? false,
                  closed: async (reason) => held.deref()?.closed(reason),
                  wake: async () => held.deref()?.wake(),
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
      identity: async () => {
        const accepted = await remote.identity();
        return { ...accepted, identity: decodeIdentity(accepted.identity) };
      },
      scope: { write: async (scope) => remote.scopeWrite(encodeScope(scope)) },
      online: async () => remote.online(),
      token: { read: () => this.host.token },
    };
    this.leader = { fence: native.fence() };
    const deliver = (call: () => Promise<void>): void => {
      this.ingressTail = this.ingressTail.then(call).catch(() => undefined);
    };
    this.remoteIngress = {
      frame: (message) => remote.frame(message),
      closed: (reason) => deliver(() => remote.closed(reason)),
      wake: () => deliver(() => remote.wake()),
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
      const addon = await Store.open(name, selectorKey, defaultIdentityKey);
      return new NativeStore(
        AddonTransport.open(addon, host),
        host,
        transfer,
        dialer,
        new ScriptDecoder(),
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
