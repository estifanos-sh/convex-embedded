import { storageError } from "../lib/error";
import { getTimerTime, getWallTime } from "../lib/time";
import type { StoreBinding } from "./binding";
import { CallBinding, type NativeBinding } from "./call";
import { Loop, type CoreAddon } from "./loop";
import { Lifecycle } from "./lifecycle";
import { CoreRemote } from "./remote";
import { CoreCalls } from "./calls";
import { CoreWatches } from "./watches";
import { type RowDecoder, ScriptDecoder } from "./decoder";
import { Shapes } from "./shapes";
import { StoreReads } from "./reads";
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
  readonly run: StoreBinding["run"];
  readonly blob: StoreBinding["blob"];
  readonly result: StoreBinding["result"];
  readonly field: StoreBinding["field"];
  readonly id: StoreBinding["id"];
  readonly file: StoreBinding["file"];
  readonly upload: StoreBinding["upload"];
  readonly transfer: StoreBinding["transfer"];
  readonly schedule: StoreBinding["schedule"];
  readonly remote: StoreBinding["remote"];
  readonly watch: StoreBinding["watch"];
  readonly calls: StoreBinding["calls"];
  readonly leader: StoreBinding["leader"];
  /**
   * Where a host that drives the replication client's socket itself (a worker host's remote)
   * hands it the socket's frames, closes and the clock's retries.
   */
  readonly remoteIngress: RemoteTransportIngress;
  /**
   * Settles once the replication client the last start started has ended, with the error it
   * ended with, for an artifact whose core runs it.
   */
  get remoteEnded(): Promise<void> {
    return this.client.ended;
  }
  /** The socket the replication client runs over, when this store opened it. */
  private socket?: SocketTransport;

  /**
   * @param client The replication client over the store's loop.
   * @param mover How the host moves a file's bytes between the store and the deployment.
   * @param dialer How the host opens the socket replication runs over.
   * @param decoder How the host's engine turns a page's rows into documents.
   * @param blob How the host's `Blob` reads and writes the store's files, and where a file's
   * local URL comes from: the File API's and object URLs, unless the host has its own.
   */
  constructor(
    protected readonly native: NativeBinding,
    readonly host: Host,
    private readonly mover: Transfer,
    private readonly dialer: Dialer,
    decoder: RowDecoder,
    private readonly client: CoreRemote,
    private readonly lifecycle: Lifecycle,
    watches: CoreWatches,
    calls: CoreCalls,
    blob?: BlobSurface,
  ) {
    const identity = native.identity();
    const migration = native.migration();
    const origin = native.origin();
    const mutation = native.mutation();
    const reads = new StoreReads(native);
    const shapes = new Shapes(decoder, reads);
    const result = native.result();
    const id = native.id();
    const file = native.file();
    const upload = native.upload();
    const transfer = native.transfer();
    const schedule = native.schedule();
    const remote = client;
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
      read: (table, ids, merge, early) =>
        decodeRows(
          shapes,
          reads.one(
            {
              kind: "doc",
              table,
              ids: [...ids],
              ...(merge === undefined ? {} : { merge: [...merge] }),
              ...(early === undefined ? {} : { early }),
            },
            "page",
          ).page,
          ids,
        ),
      held: (table, ids, fields) =>
        reads.one({ kind: "held", table, ids: [...ids], fields: [...fields] }, "flags").flags,
      rows: {
        read: (table, ids, times, fields) =>
          decodePage(
            shapes,
            reads.one(
              { kind: "rows", table, ids: [...ids], times: [...times], merge: [...fields] },
              "page",
            ).page,
          ).docs,
      },
      point: {
        read: async (table, id, merge, early) =>
          decodeRows(
            shapes,
            StoreReads.kind(
              await reads.turn({
                kind: "doc",
                table,
                ids: [id],
                ...(merge === undefined ? {} : { merge: [...merge] }),
                ...(early === undefined ? {} : { early }),
              }),
              "page",
            ).page,
            [id],
          )[0],
      },
      step: () => reads.one({ kind: "step" }, "number").value ?? 0,
      counts: () => reads.one({ kind: "counts" }, "counts").counts,
      batch: {
        read: async (requests) =>
          decodeDocAnswers(shapes, reads.many(requests.map(encodeDocRead)), requests),
      },
      version: {
        read: async (table, id) => reads.one({ kind: "version", table, id }, "number").value,
      },
      page: {
        read: async (spec) =>
          decodePage(shapes, reads.one({ kind: "page", spec: encodeSpec(spec) }, "page").page),
      },
      plan: {
        read: async (spec) =>
          decodePlan(shapes, reads.one({ kind: "plan", spec: encodePlanSpec(spec) }, "plan").plan),
      },
      filter: {
        read: (filters, rows) =>
          reads.one(
            { kind: "filter", filters: filters.map(encodeFilter), rows: rows.map(encodeDocData) },
            "flags",
          ).flags,
      },
      count: {
        read: async (spec) =>
          reads.one({ kind: "count", spec: encodeCountSpec(spec) }, "number").value ?? null,
      },
      search: {
        read: async (spec, rows, merge) => {
          const { ranked } = reads.one(
            {
              kind: "search",
              spec: encodeSearchSpec(spec),
              rows,
              ...(merge === undefined ? {} : { merge: [...merge] }),
            },
            "ranked",
          );
          return { ...ranked, page: decodePage(shapes, ranked.page) };
        },
        rows: {
          read: async (table, ids, times, version, merge) => {
            const { page } = reads.one(
              {
                kind: "searchRows",
                table,
                ids: [...ids],
                times: [...times],
                version,
                ...(merge === undefined ? {} : { merge: [...merge] }),
              },
              "rows",
            );
            return page === undefined ? undefined : decodePage(shapes, page);
          },
        },
      },
      base: {
        read: async (table, id) => decodeDoc(reads.one({ kind: "base", table, id }, "value").value),
      },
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
      read: async (table, id, name, seq) =>
        reads.one({ kind: "field", table, id, field: name, seq }, "value").value,
      ahead: async (places) =>
        reads.one({ kind: "ahead", places: places.map((place) => ({ ...place })) }, "flag").flag,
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
      body: async (sha256) => reads.one({ kind: "body", sha256 }, "body").body,
      chunk: async (content, index) => maybe(await file.chunk(content, index)),
      read: async (storageId) => reads.one({ kind: "file", storageId }, "file").file,
      delete: async (storageId) => file.delete(storageId),
      page: { read: async (walk) => reads.one({ kind: "files", walk }, "files").files },
      waiting: { read: async () => reads.one({ kind: "waiting" }, "flag").flag },
    };
    this.blob = blob ?? new WebBlobs(this.file);
    this.upload = { read: async (after, limit) => upload.list(after ?? undefined, limit) };
    this.transfer = {
      chunk: async (op, index) => maybe(await transfer.chunk(op, index)),
      append: async (op, piece) => transfer.append(op, piece),
    };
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
        // ingress reaches the client weakly.
        const held = new WeakRef(remote);
        const socket =
          options.transport === undefined
            ? new SocketTransport(
                {
                  frame: async (socket, message) =>
                    (await held.deref()?.frame(socket, message)) ?? false,
                  closed: (socket, reason) => held.deref()?.closed(socket, reason),
                  retry: () => held.deref()?.retry(),
                },
                this.transfer,
                this.mover,
                this.dialer,
              )
            : undefined;
        this.socket = socket;
        this.host.start({ ...options, transport: options.transport ?? socket });
        try {
          await remote.start({
            url: options.url,
            schemaHash: options.schemaHash,
            moduleGraphHash: options.moduleGraphHash,
            contractId: options.contractId,
            ...(options.convexClientHeader === undefined
              ? {}
              : { convexClientHeader: options.convexClientHeader }),
            ...(options.auth === undefined || options.provider === undefined
              ? {}
              : { provider: options.provider }),
          });
        } catch (error) {
          this.stopRemote();
          throw error;
        }
      },
      close: async () => {
        try {
          await remote.close();
        } finally {
          this.stopRemote();
        }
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
    this.watch = watches;
    this.calls = calls;
    this.leader = { fence: { write: (floor) => lifecycle.fence(floor) } };
    this.remoteIngress = {
      frame: (socket, message) => remote.frame(socket, message),
      closed: (socket, reason) => remote.closed(socket, reason),
      retry: () => remote.retry(),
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
      const binding = new CallBinding(loop);
      return new NativeStore(
        binding,
        host,
        transfer,
        dialer,
        new ScriptDecoder(),
        new CoreRemote(loop.client),
        new Lifecycle(loop.client),
        new CoreWatches(loop.client, host),
        new CoreCalls(loop.client, new StoreReads(binding)),
      );
    } catch (error) {
      throw storageError(error);
    }
  }

  private stopRemote(): void {
    this.host.stop();
    this.socket?.stop();
    this.socket = undefined;
  }

  async setup(schema: StoreSchema): Promise<void> {
    await this.native.setup(encodeSchema(schema));
  }

  async clear(): Promise<void> {
    await this.lifecycle.reset();
  }

  async flush(): Promise<void> {
    await this.lifecycle.flush();
  }

  async close(): Promise<void> {
    await this.native.close();
  }
}
