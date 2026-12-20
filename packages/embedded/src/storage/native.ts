import { EmbeddedError, storageError } from "../lib/error";
import { getTimerTime, getWallTime } from "../lib/time";
import type { StorePort } from "./port";
import { CallPort, type Transport } from "./call";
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
import { StoreReads } from "./reads";
import { Host } from "./host";
import { storeSlot, type Slot } from "./slot";
import type { Performer } from "./performer";
import type { NativeEndpoints } from "./peer";
import { decodeIdentity, decodeMapping, decodePage, encodeSpec } from "./shape";
import { WebBlobs } from "./blobs";
import type { BlobSurface, RemoteStartOptions, RemoteTransportIngress } from "./types";
import type { Edges } from "../../../../docs/spec/storage/durability.md";
import type { Key } from "../../../../docs/spec/storage/cipher.md";
import type {
  Chunked,
  Crossed,
  Ended,
  Receivers,
  Slotted,
  Turned,
} from "../../../../docs/spec/runtime/port.yaml";
import type { Remote } from "../../../../docs/spec/runtime/calls.yaml";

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
  /** {@link Receivers} */
  delete?(name: string): Promise<void> | void;
}

const maybe = <T>(value: T | null): T | undefined => value ?? undefined;

/** {@link Turned} */
export interface CoreTransport extends Transport {
  readonly client: Performer;
  /** {@link Turned} */
  step?(): void;
}

/** {@link Receivers} */
export class NativeStore implements StorePort {
  readonly identity: StorePort["identity"];
  readonly doc: StorePort["doc"];
  readonly blob: StorePort["blob"];
  readonly id: StorePort["id"];
  readonly file: StorePort["file"];
  readonly upload: StorePort["upload"];
  readonly transfer: StorePort["transfer"];
  readonly schedule: StorePort["schedule"];
  readonly remote: StorePort["remote"];
  readonly watch: StorePort["watch"];
  readonly calls: StorePort["calls"];
  readonly functions: StorePort["functions"];
  readonly scope: StorePort["scope"];
  readonly session: StorePort["session"];
  /** {@link Remote} */
  readonly remoteIngress: RemoteTransportIngress;
  private readonly native: CallPort;
  private readonly lifecycle: Lifecycle;
  private readonly client: Performer;
  private readonly transport: CoreTransport;

  /** {@link Receivers} {@link Crossed} {@link Chunked} */
  constructor(
    transport: CoreTransport,
    readonly host: Host,
    readonly decoder: Decoder,
    blob?: BlobSurface,
  ) {
    const native = new CallPort(transport);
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
      counts: async () => (await reads.one({ kind: "counts" }, "counts")).counts,
      page: {
        read: async (spec) => {
          const { docs, next } = await reads.one({ kind: "page", spec: encodeSpec(spec) }, "page");
          return decodePage(docs, next);
        },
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
      observe: (peers, keys, spans) => client.give({ kind: "observe", peers, keys, spans }),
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

  /** {@link Receivers} */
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

  /** {@link Slotted} {@link Key} */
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
      ...(options.authRefreshTokenLeewaySeconds === undefined
        ? {}
        : { authRefreshTokenLeewaySeconds: options.authRefreshTokenLeewaySeconds }),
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

  /** {@link Turned} {@link Edges} */
  fence(): void {
    this.flush().catch(() => undefined);
    this.transport.step?.();
  }

  async close(): Promise<void> {
    await this.native.close();
  }

  /** {@link Ended} */
  fail(error: Error): void {
    this.client.fail(error);
  }
}
