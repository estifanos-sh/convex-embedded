import { Value } from "../runtime/value";
import { Batch } from "./batch";
import type { StoreBinding } from "./binding";
import type {
  CommitOptions,
  CommitResult,
  RemoteStartOptions,
  RemoteTick,
  StoreSchema,
  WriteBatch,
} from "./types";
import { pendingColumn } from "./types";

/**
 * The runtime's store: the port plus what only this process holds. A turn's concurrent reads
 * cross into the store together (`Batch`), and a commit resolves the batch's pending commit
 * timestamp in place. It keeps no decoded copy of what it read: the engine's block cache keeps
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
      read: (table, ids, merge) => binding.doc.read(table, ids, merge),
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
    };
    this.clock = binding.clock;
    this.migration = binding.migration;
    this.origin = binding.origin;
    this.mutation = binding.mutation;
    this.replica = binding.replica;
    this.wal = binding.wal;
    this.gate = binding.gate;
    this.maintenance = binding.maintenance;
    this.blob = binding.blob;
    this.result = binding.result;
    this.id = binding.id;
    this.file = binding.file;
    this.upload = binding.upload;
    this.schedule = binding.schedule;
    this.leader = binding.leader;
  }

  readonly clock: StoreBinding["clock"];
  readonly migration: StoreBinding["migration"];
  readonly origin: StoreBinding["origin"];
  readonly mutation: StoreBinding["mutation"];
  readonly replica: StoreBinding["replica"];
  readonly wal: StoreBinding["wal"];
  readonly gate: StoreBinding["gate"];
  readonly maintenance: StoreBinding["maintenance"];
  readonly blob: StoreBinding["blob"];
  readonly result: StoreBinding["result"];
  readonly id: StoreBinding["id"];
  readonly file: StoreBinding["file"];
  readonly upload: StoreBinding["upload"];
  readonly schedule: StoreBinding["schedule"];
  readonly leader: StoreBinding["leader"];

  setup(schema: StoreSchema): Promise<void> {
    return this.binding.setup(schema);
  }

  async commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult> {
    const commit = await this.binding.commit(batch, options);
    if (commit.commitTs !== undefined) resolveBatchCommitTs(batch, commit.commitTs);
    return commit;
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

function resolveBatchCommitTs(batch: WriteBatch, timestamp: bigint): void {
  for (const write of batch.docWrites) {
    if (write.pendingCommitTs !== true) continue;
    write.data = Value.resolve(write.data, timestamp);
    if (Array.isArray(write.cols)) {
      for (const entry of write.cols) {
        if (pendingColumn(entry[1])) entry[1] = timestamp;
      }
    } else {
      for (const [name, value] of Object.entries(write.cols)) {
        if (pendingColumn(value)) write.cols[name] = timestamp;
      }
    }
    delete write.pendingCommitTs;
  }
  delete batch.pendingCommitTs;
}
