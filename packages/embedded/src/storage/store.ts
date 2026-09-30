import { EmbeddedUnsupportedError } from "../lib/error";
import { Change } from "../runtime/change";
import { Value } from "../runtime/value";
import { remoteTickTables } from "../runtime/rev";
import { Batch } from "./batch";
import type { StorageBackend, StoreBinding } from "./binding";
import { ReadCache, type ReadCacheStats } from "./cache";
import type {
  CommitOptions,
  CommitResult,
  OneDocWriteCommit,
  RemoteStartOptions,
  RemoteTick,
  StoreSchema,
  WriteBatch,
} from "./types";
import { pendingColumn } from "./types";

/**
 * The runtime's store: the port plus what only this process holds. A read cache answers repeated
 * reads until a commit, a replication tick, or a bound schema changes what they read, and a
 * commit resolves the batch's pending commit timestamp in place.
 */
export class Store<B extends StoreBinding = StoreBinding> implements StorageBackend {
  private readonly readCache = new ReadCache();
  private readonly batch: Batch;
  private remoteStoreChanged: (() => void) | undefined;
  readonly capabilities = { hasExactBounds: true };

  readonly identity: StoreBinding["identity"];
  readonly doc: StoreBinding["doc"];
  readonly remote: StoreBinding["remote"];

  constructor(readonly binding: B) {
    this.batch = new Batch(binding.doc);
    this.identity = {
      read: () => binding.identity.read(),
      write: async (identityKey) => {
        await binding.identity.write(identityKey);
        this.readCache.clear();
      },
    };
    this.doc = {
      read: (table, id, merge) => {
        // A disclosed point read can return fewer merge fields than the cached row holds, so it
        // reads through instead of sharing the disclosure-agnostic document cache slot.
        if (merge !== undefined) return binding.doc.read(table, id, merge);
        const slot = this.readCache.docSlot(table, id);
        const cached = this.readCache.readDoc(slot);
        if (cached.found) return Promise.resolve(cached.value);
        return this.batch
          .read({ kind: "doc", table, id })
          .then((answer) => this.readCache.writeDoc(slot, Batch.doc(answer)));
      },
      batch: binding.doc.batch,
      version: binding.doc.version,
      page: {
        read: (spec) => {
          const slot = this.readCache.pageSlot(spec);
          const cached = this.readCache.readPage(slot);
          if (cached) return Promise.resolve(cached);
          return this.batch
            .read({ kind: "page", spec })
            .then((answer) => this.readCache.writePage(slot, Batch.page(answer), spec));
        },
      },
      count: {
        read: async (spec) => {
          const slot = this.readCache.countSlot(spec);
          const cached = this.readCache.readCount(slot);
          if (cached.found) return cached.value;
          return this.readCache.writeCount(slot, await binding.doc.count.read(spec));
        },
      },
      search: {
        read: (spec) => {
          const search = binding.doc.search;
          if (search === undefined)
            throw new EmbeddedUnsupportedError("this store cannot answer a search query");
          return search.read(spec);
        },
      },
      base: binding.doc.base,
      commit: async (commit: OneDocWriteCommit, options?: CommitOptions) => {
        const { docWrite } = commit;
        if (docWrite.pendingCommitTs === true || Value.pending(docWrite.data)) {
          const row = { table: docWrite.table, id: docWrite.id };
          return this.commit(
            {
              docWrites: [docWrite],
              deletes: [],
              freshIds: commit.fresh ? [row] : [],
              dataOnlyIds: commit.dataOnly ? [row] : [],
              pendingCommitTs: true,
            },
            options,
          );
        }
        const result = await binding.doc.commit(commit, options);
        this.readCache.apply(
          this.change(result.changedTables, { docWrites: [docWrite], deletes: [] }),
        );
        return result;
      },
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
      identity: async () => {
        const accepted = await binding.remote.identity();
        this.readCache.clear();
        return accepted;
      },
      scope: binding.remote.scope,
    };
    this.clock = binding.clock;
    this.migration = {
      ...binding.migration,
      // A preparation that needs no candidate has set the store up for `schema` itself.
      prepare: async (schema) => {
        const prepared = await binding.migration.prepare(schema);
        if (!prepared.required && prepared.cleanupGeneration === undefined) {
          this.readCache.adoptSchema(schema);
        }
        return prepared;
      },
      bind: async (schema, generation) => {
        await binding.migration.bind(schema, generation);
        this.readCache.adoptSchema(schema);
      },
      cutover: async (schema, generation) => {
        await binding.migration.cutover(schema, generation);
        this.readCache.adoptSchema(schema);
      },
    };
    this.origin = binding.origin;
    this.mutation = binding.mutation;
    this.local = binding.local;
    this.merge = binding.merge;
    this.ledger = binding.ledger;
    this.wal = binding.wal;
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
  readonly leader: StoreBinding["leader"];

  async setup(schema: StoreSchema): Promise<void> {
    await this.binding.setup(schema);
    this.readCache.adoptSchema(schema);
  }

  async commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult> {
    const commit = await this.binding.commit(batch, options);
    if (commit.commitTs !== undefined) resolveBatchCommitTs(batch, commit.commitTs);
    this.readCache.apply(this.change(commit.changedTables, batch));
    return commit;
  }

  async clear(): Promise<void> {
    await this.binding.clear();
    this.readCache.clear();
  }

  close(): Promise<void> {
    this.readCache.clear();
    return this.binding.close();
  }

  readCacheStats(): ReadCacheStats {
    return this.readCache.stats();
  }

  clearReadCacheForBench(): void {
    this.readCache.clear();
  }

  private startRemote(options: RemoteStartOptions): Promise<void> {
    const { notify, storeChanged, ...rest } = options;
    this.remoteStoreChanged = storeChanged;
    return this.binding.remote.start({
      ...rest,
      notify: (tick) => notify?.(this.observe(tick)),
    });
  }

  /** A tick the store produced: its written rows invalidate the cache and wake the observer. */
  private observe(tick: RemoteTick): RemoteTick {
    if ((tick.storeWrites ?? 0) > 0) this.remoteStoreChanged?.();
    const { storeWrites: _storeWrites, ...observed } = tick;
    this.readCache.apply(Change.wholesale(remoteTickTables(observed)));
    return observed;
  }

  /** The batch's rows, and wholesale any table the store reports changed beyond them. */
  private change(changedTables: string[], batch: WriteBatch): Change {
    const change = Change.batch(batch);
    change.add(Change.wholesale(changedTables.filter((table) => !change.rows.has(table))));
    return change;
  }
}

function resolveBatchCommitTs(batch: WriteBatch, timestamp: bigint): void {
  for (const write of batch.docWrites) {
    if (write.pendingCommitTs !== true && !Value.pending(write.data)) continue;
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
  for (const write of batch.localFieldWrites ?? []) {
    if (write.pendingCommitTs !== true && !Value.pending(write.value)) continue;
    write.value = Value.resolve(write.value, timestamp);
    delete write.pendingCommitTs;
  }
  delete batch.pendingCommitTs;
}
