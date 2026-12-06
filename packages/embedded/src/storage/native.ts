import { EmbeddedError, storageError } from "../lib/error";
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
import { type Decoder, ScriptDecoder } from "./decoder";
import { Shapes } from "./shapes";
import { StoreReads } from "./reads";
import { Host } from "./host";
import { storeSlot, type Slot } from "./slot";
import type { Performer } from "./performer";
import type { NativeEndpoints } from "./peer";
import { decodeRows, decodeIdentity, decodeMapping, decodePage, encodeSpec } from "./shape";
import { WebBlobs } from "./blobs";
import type { BlobSurface, RemoteStartOptions, RemoteTransportIngress } from "./types";
import type { Edges } from "../../../../docs/spec/storage/durability.md";
import type { Key } from "../../../../docs/spec/storage/cipher.md";

export type * from "./call";

export interface NativeArtifactStore {
  open(
    name: string,
    entropy: Uint8Array,
    key: Uint8Array,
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
  /** Runs a queued turn in the caller's task, where the loop runs on its thread. */
  step?(): void;
}

/** The port over any artifact: the nested receiver tree composed once over the call table. */
export class NativeStore implements StoreBinding {
  readonly identity: StoreBinding["identity"];
  readonly doc: StoreBinding["doc"];
  readonly blob: StoreBinding["blob"];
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
  readonly session: StoreBinding["session"];
  /**
   * Where a host that drives the replication client's socket itself (a worker host's remote)
   * hands it the socket's frames, closes and the clock's retries.
   */
  readonly remoteIngress: RemoteTransportIngress;
  private readonly native: CallBinding;
  private readonly lifecycle: Lifecycle;
  private readonly client: Performer;
  private readonly transport: CoreTransport;

  /**
   * @param transport The store's loop, and the client that performs the effects of each of its
   * turns.
   * @param decoder How the host's engine turns a page's rows and a call's values into JavaScript.
   * @param blob How the host's `Blob` reads and writes the store's files, and where a file's
   * local URL comes from: the File API's and object URLs, unless the host has its own.
   */
  constructor(
    transport: CoreTransport,
    readonly host: Host,
    readonly decoder: Decoder,
    blob?: BlobSurface,
  ) {
    const native = new CallBinding(transport);
    this.native = native;
    this.transport = transport;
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
      show: (provider, visible) => installs.show(provider, visible),
      held: (listener) => host.held(listener),
    };
    this.doc = {
      read: async (table, ids) =>
        decodeRows(
          shapes,
          (await reads.one({ kind: "doc", table, ids: [...ids] }, "page")).page,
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
      open: async (storageId) => files.open(storageId),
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
        this.host.start(options);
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
    this.session = {
      share: async (open) => {
        await client.ask({ kind: "session", open });
      },
      shared: host.shared,
      observe: (peers, keys) => client.give({ kind: "observe", peers, keys }),
      peers: host.peers,
      keys: host.keys,
      invites: host.invites,
    };
    this.functions = functions;
    this.scope = new CoreScope(client, host, lifecycle);
    this.remoteIngress = {
      frame: (socket, message) => remote.frame(socket, message),
      closed: (socket, reason, code) => remote.closed(socket, reason, code),
    };
  }

  /** Opens the store `name`, its key and its device keys kept in `slot`, the device `label`led. */
  static async open(
    Store: NativeArtifactStore,
    name: string,
    slot: Slot,
    label: string,
    selectorKey?: string,
    defaultIdentityKey?: string,
    endpoints?: NativeEndpoints,
  ): Promise<NativeStore> {
    try {
      const host = new Host(label, slot, endpoints);
      const entropy = crypto.getRandomValues(new Uint8Array(32));
      const key = await NativeStore.key(slot, name);
      try {
        const loop = new Loop(
          await Store.open(
            name,
            entropy,
            key,
            getTimerTime(),
            getWallTime(),
            selectorKey,
            defaultIdentityKey,
          ),
          host,
        );
        return new NativeStore(loop, host, new ScriptDecoder());
      } finally {
        key.fill(0);
      }
    } catch (error) {
      throw storageError(error);
    }
  }

  /**
   * The key of the store `name`, read from its slot before the open reads any byte ({@link Key}):
   * a slot that reads empty is filled, durably, with a key drawn for it before the store opens. A
   * slot the host cannot read refuses the open with the slot's typed code, and nothing is written.
   */
  static async key(slot: Slot, name: string): Promise<Uint8Array> {
    const named = storeSlot(name);
    const held = await slot.read(named);
    if (held !== undefined) return held;
    const drawn = crypto.getRandomValues(new Uint8Array(32));
    try {
      await slot.fill(named, drawn);
    } catch (error) {
      drawn.fill(0);
      throw error instanceof EmbeddedError
        ? error
        : new EmbeddedError("EMBEDDED_STORAGE", "the store's slot could not be filled", {
            cause: error,
          });
    }
    return drawn;
  }

  private startOptions(options: RemoteStartOptions) {
    return {
      url: options.url,
      schemaHash: options.schemaHash,
      moduleGraphHash: options.moduleGraphHash,
      contractId: options.contractId,
      label: this.host.label,
      ...(options.convexClientHeader === undefined
        ? {}
        : { convexClientHeader: options.convexClientHeader }),
    };
  }

  private stopRemote(): void {
    this.host.stop();
  }

  async clear(): Promise<void> {
    await this.lifecycle.reset();
  }

  async flush(): Promise<void> {
    await this.lifecycle.flush();
  }

  /**
   * Fences in this task, for a host about to let go of the store's files without its close: the
   * turn that serves the fence runs before any task queued behind it ({@link Edges}).
   */
  fence(): void {
    this.flush().catch(() => undefined);
    this.transport.step?.();
  }

  async close(): Promise<void> {
    await this.native.close();
  }

  /** Ends the core under its host: what broke is outside it, as a trap of the module it runs in. */
  fail(error: Error): void {
    this.client.fail(error);
  }
}
