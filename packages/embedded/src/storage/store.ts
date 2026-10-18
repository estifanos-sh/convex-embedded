import { Batch } from "./batch";
import type { StoreBinding } from "./binding";
import type { RemoteStartOptions, RemoteTick, StoreSchema } from "./types";

/**
 * The runtime's store: the port plus what only this process holds. A turn's concurrent reads
 * cross into the store together (`Batch`). It keeps no decoded copy of what it read: the engine's block cache keeps
 * the bytes, and a watch's answer the rows it serves.
 */
export class Store<B extends StoreBinding = StoreBinding> implements StoreBinding {
  private readonly batch: Batch;
  private remoteStoreChanged: (() => void) | undefined;

  readonly identity: StoreBinding["identity"];
  readonly doc: StoreBinding["doc"];
  readonly remote: StoreBinding["remote"];

  constructor(readonly binding: B) {
    this.batch = new Batch(binding.doc);
    this.identity = {
      read: () => binding.identity.read(),
      write: (identityKey) => binding.identity.write(identityKey),
    };
    this.doc = {
      read: (table, ids, merge, early) => binding.doc.read(table, ids, merge, early),
      held: (table, id, fields) => binding.doc.held(table, id, fields),
      rows: binding.doc.rows,
      batch: binding.doc.batch,
      step: () => binding.doc.step(),
      version: binding.doc.version,
      page: {
        read: (spec) => this.batch.read({ kind: "page", spec }).then(Batch.page),
      },
      plan: binding.doc.plan,
      filter: binding.doc.filter,
      count: binding.doc.count,
      search: binding.doc.search,
      base: binding.doc.base,
    };
    this.remote = {
      start: (options) => this.startRemote(options),
      close: async () => {
        try {
          await binding.remote.close();
        } finally {
          this.remoteStoreChanged = undefined;
        }
      },
      pull: async (localProgress) => this.observe(await binding.remote.pull(localProgress)),
      identity: () => binding.remote.identity(),
      scope: binding.remote.scope,
      network: (online) => binding.remote.network(online),
      token: binding.remote.token,
    };
    this.clock = binding.clock;
    this.deployment = binding.deployment;
    this.migration = binding.migration;
    this.origin = binding.origin;
    this.mutation = binding.mutation;
    this.wal = binding.wal;
    this.run = binding.run;
    this.maintenance = binding.maintenance;
    this.blob = binding.blob;
    this.result = binding.result;
    this.field = binding.field;
    this.id = binding.id;
    this.file = binding.file;
    this.upload = binding.upload;
    this.schedule = binding.schedule;
    this.leader = binding.leader;
  }

  readonly clock: StoreBinding["clock"];
  readonly deployment: StoreBinding["deployment"];
  readonly migration: StoreBinding["migration"];
  readonly origin: StoreBinding["origin"];
  readonly mutation: StoreBinding["mutation"];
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
  readonly leader: StoreBinding["leader"];

  setup(schema: StoreSchema): Promise<void> {
    return this.binding.setup(schema);
  }

  clear(): Promise<void> {
    return this.binding.clear();
  }

  close(): Promise<void> {
    return this.binding.close();
  }

  private startRemote(options: RemoteStartOptions): Promise<void> {
    const { notify, storeChanged, ...rest } = options;
    this.remoteStoreChanged = storeChanged;
    return this.binding.remote.start({
      ...rest,
      notify: (tick) => notify?.(this.observe(tick)),
    });
  }

  /** A tick the store produced: one that wrote rows wakes the observer. */
  private observe(tick: RemoteTick): RemoteTick {
    if ((tick.storeWrites ?? 0) > 0) this.remoteStoreChanged?.();
    const { storeWrites: _storeWrites, ...observed } = tick;
    return observed;
  }
}
