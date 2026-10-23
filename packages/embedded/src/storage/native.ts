import { storageError } from "../lib/error";
import { getTimerTime, getWallTime } from "../lib/time";
import type { StoreBinding } from "./binding";
import { CallBinding, type Transport } from "./call";
import { Loop, type CoreAddon } from "./loop";
import { Lifecycle } from "./lifecycle";
import { CoreScope } from "./scope";
import { CoreRemote } from "./remote";
import { CoreCalls } from "./calls";
import { CoreFiles } from "./files";
import { CoreIdentity } from "./identity";
import { CoreWatches } from "./watches";
import { CoreSchedule } from "./schedule";
import { CoreFunctions } from "./functions";
import { type RowDecoder, ScriptDecoder } from "./decoder";
import { Shapes } from "./shapes";
import { StoreReads } from "./reads";
import { Host } from "./host";
import type { Performer } from "./performer";
import { type Dialer, SocketTransport } from "./socket";
import type { Transfer } from "./transfer";
import { decodeRows, decodeIdentity, decodeMapping, decodePage, encodeSpec } from "./shape";
import { WebBlobs } from "./blobs";
import type { BlobSurface, RemoteStartOptions, RemoteTransportIngress } from "./types";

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

/** A store's loop, with the client that performs the effects each of its turns leaves. */
export interface CoreTransport extends Transport {
  readonly client: Performer;
}

/** The port over any artifact: the nested receiver tree composed once over the call table. */
export class NativeStore implements StoreBinding {
  readonly identity: StoreBinding["identity"];
  readonly doc: StoreBinding["doc"];
  readonly blob: StoreBinding["blob"];
  readonly field: StoreBinding["field"];
  readonly id: StoreBinding["id"];
  readonly file: StoreBinding["file"];
  readonly upload: StoreBinding["upload"];
  readonly transfer: StoreBinding["transfer"];
  readonly schedule: StoreBinding["schedule"];
  readonly remote: StoreBinding["remote"];
  readonly watch: StoreBinding["watch"];
  readonly calls: StoreBinding["calls"];
  readonly functions: StoreBinding["functions"];
  readonly scope: StoreBinding["scope"];
  /**
   * Where a host that drives the replication client's socket itself (a worker host's remote)
   * hands it the socket's frames, closes and the clock's retries.
   */
  readonly remoteIngress: RemoteTransportIngress;
  /** The socket the replication client runs over, when this store opened it. */
  private socket?: SocketTransport;
  private readonly native: CallBinding;
  private readonly lifecycle: Lifecycle;
  private readonly client: Performer;

  /**
   * @param transport The store's loop, and the client that performs the effects of each of its
   * turns.
   * @param network How the host moves a file's bytes between the store and the deployment, and
   * opens the socket replication runs over; none where the store's platform performs them itself.
   * @param decoder How the host's engine turns a page's rows into documents.
   * @param blob How the host's `Blob` reads and writes the store's files, and where a file's
   * local URL comes from: the File API's and object URLs, unless the host has its own.
   */
  constructor(
    transport: CoreTransport,
    readonly host: Host,
    private readonly network: { mover: Transfer; dialer: Dialer } | undefined,
    decoder: RowDecoder,
    blob?: BlobSurface,
  ) {
    const native = new CallBinding(transport);
    this.native = native;
    const { client } = transport;
    this.client = client;
    const remote = new CoreRemote(client);
    const lifecycle = new Lifecycle(client);
    this.lifecycle = lifecycle;
    const watches = new CoreWatches(client, host);
    const calls = new CoreCalls(client, new StoreReads(native), host);
    const schedule = new CoreSchedule(client, new StoreReads(native));
    const functions = new CoreFunctions(client, new StoreReads(native), host);
    const files = new CoreFiles(client);
    const installs = new CoreIdentity(client, host);
    const identity = native.identity();
    const reads = new StoreReads(native);
    const shapes = new Shapes(decoder, reads);
    const id = native.id();
    const transfer = native.transfer();

    this.identity = {
      read: async () => {
        const state = await identity.read();
        return {
          identityKey: state.identityKey,
          identity: decodeIdentity(state.identity),
        };
      },
      arrive: (hosted) => installs.arrive(hosted),
      set: (provider, source, fresh) => installs.set(provider, source, fresh),
      retire: (provider) => installs.retire(provider),
      held: (listener) => host.held(listener),
    };
    this.doc = {
      read: async (table, ids, merge, early) =>
        decodeRows(
          shapes,
          (
            await reads.one(
              {
                kind: "doc",
                table,
                ids: [...ids],
                ...(merge === undefined ? {} : { merge: [...merge] }),
                ...(early === undefined ? {} : { early }),
              },
              "page",
            )
          ).page,
          ids,
        ),
      counts: async () => (await reads.one({ kind: "counts" }, "counts")).counts,
      page: {
        read: async (spec) =>
          decodePage(
            shapes,
            (await reads.one({ kind: "page", spec: encodeSpec(spec) }, "page")).page,
          ),
      },
    };
    this.field = {
      ahead: async (places) =>
        (await reads.one({ kind: "ahead", places: places.map((place) => ({ ...place })) }, "flag"))
          .flag,
    };
    this.id = {
      read: async (table, localId) => {
        const mapping = await id.read(table, localId);
        return mapping === null ? undefined : decodeMapping(mapping);
      },
      pending: async (table, localId) => id.pending(table, localId),
      page: {
        read: async (table, after, limit) =>
          (await id.list(table, after ?? undefined, limit)).map((entry) => decodeMapping(entry)),
      },
    };
    this.file = {
      stage: (url) => files.stage(url),
      write: (op, input) => files.write(op, input),
      open: async (sha256) => files.open(sha256),
      release: (op) => files.release(op),
      read: async (storageId) => (await reads.one({ kind: "file", storageId }, "file")).file,
      readMany: async (storageIds) =>
        (await reads.many(storageIds.map((storageId) => ({ kind: "file", storageId })))).map(
          (answer) => StoreReads.kind(answer, "file").file,
        ),
    };
    this.upload = {
      read: async (after, limit) =>
        (
          await reads.one(
            { kind: "uploads", ...(after === null ? {} : { after }), limit },
            "uploads",
          )
        ).uploads,
    };
    this.transfer = {
      chunk: async (op, index) => maybe(await transfer.chunk(op, index)),
      append: async (op, piece) => transfer.append(op, piece),
    };
    this.schedule = schedule;
    this.blob = blob ?? new WebBlobs(this.file, this.transfer);
    this.remote = {
      start: async (options) => {
        // An open socket is held from outside the garbage collector, so its ingress reaches the
        // client weakly.
        const held = new WeakRef(remote);
        this.socket ??=
          options.transport === undefined && this.network !== undefined
            ? new SocketTransport(
                {
                  frame: async (socket, message) =>
                    (await held.deref()?.frame(socket, message)) ??
                    "the client this socket fed is gone",
                  closed: (socket, reason) => held.deref()?.closed(socket, reason),
                },
                this.transfer,
                this.network.mover,
                this.network.dialer,
              )
            : undefined;
        this.host.start({ ...options, transport: options.transport ?? this.socket });
        await remote.start(this.startOptions(options));
      },
      close: async () => {
        try {
          await remote.close();
        } finally {
          this.stopRemote();
        }
      },
      reported: (listener) => this.host.reported(listener),
      turned: (listener) => this.host.turned(listener),
      network: async (online) => remote.network(online),
    };
    this.watch = watches;
    this.calls = calls;
    this.functions = functions;
    this.scope = new CoreScope(client, host, lifecycle);
    this.remoteIngress = {
      frame: (socket, message) => remote.frame(socket, message),
      closed: (socket, reason) => remote.closed(socket, reason),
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
      return new NativeStore(loop, host, { mover: transfer, dialer }, new ScriptDecoder());
    } catch (error) {
      throw storageError(error);
    }
  }

  private startOptions(options: RemoteStartOptions) {
    return {
      url: options.url,
      schemaHash: options.schemaHash,
      moduleGraphHash: options.moduleGraphHash,
      contractId: options.contractId,
      ...(options.convexClientHeader === undefined
        ? {}
        : { convexClientHeader: options.convexClientHeader }),
    };
  }

  private stopRemote(): void {
    this.host.stop();
    this.socket?.stop();
    this.socket = undefined;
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

  /** Ends the core under its host: what broke is outside it, as a trap of the module it runs in. */
  fail(error: Error): void {
    this.client.fail(error);
  }
}
