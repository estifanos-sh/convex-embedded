import { storageError } from "../lib/error";
import { hasPendingCommitTs, knownPendingCommitTsRead } from "../runtime/pending";
import { remoteTickTables } from "../runtime/rev";
import type { StorageBackend, StoreBinding } from "./binding";
import { ReadCache, type ReadCacheStats } from "./cache";
import type { CandidateSurface } from "./candidate";
import { applyQueuedMutationPolicyStep, validateStoreSetup } from "./migrations";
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
 * reads until a commit or a replication tick touches their tables, a commit resolves the batch's
 * pending commit timestamp in place, and the candidate surface drives a setup migration.
 */
export class Store<B extends StoreBinding = StoreBinding> implements StorageBackend {
  private readonly readCache = new ReadCache();
  private remoteStoreChanged: (() => void) | undefined;
  readonly capabilities = { hasExactBounds: true };

  readonly identity: StoreBinding["identity"];
  readonly doc: StoreBinding["doc"];
  readonly key: StoreBinding["key"];
  readonly remote: StoreBinding["remote"];

  constructor(readonly binding: B) {
    this.identity = {
      read: () => binding.identity.read(),
      write: async (identityKey) => {
        await binding.identity.write(identityKey);
        this.readCache.clear();
      },
    };
    this.doc = {
      read: async (table, id, merge) => {
        // A disclosed point read can return fewer merge fields than the cached row holds, so it
        // reads through instead of sharing the disclosure-agnostic document cache slot.
        if (merge !== undefined) return binding.doc.read(table, id, merge);
        const slot = this.readCache.docSlot(table, id);
        const cached = this.readCache.readDoc(slot);
        if (cached.found) return cached.value;
        return this.readCache.writeDoc(slot, await binding.doc.read(table, id));
      },
      version: binding.doc.version,
      page: {
        read: async (spec) => {
          const slot = this.readCache.pageSlot(spec);
          const cached = this.readCache.readPage(slot);
          if (cached) return cached;
          return this.readCache.writePage(slot, await binding.doc.page.read(spec), spec);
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
      base: binding.doc.base,
      commit: async (commit: OneDocWriteCommit, options?: CommitOptions) => {
        const { docWrite } = commit;
        if (docWrite.pendingCommitTs === true || hasPendingCommitTs(docWrite.data)) {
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
        this.readCache.applyOneDocWrite(result.changedTables, commit);
        return result;
      },
    };
    this.key = {
      page: {
        read: async (spec) => {
          const slot = this.readCache.keySlot(spec);
          const cached = this.readCache.readKey(slot);
          if (cached) return cached;
          return this.readCache.writeKey(slot, await binding.key.page.read(spec));
        },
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
      doc: {
        push: async () => {
          const pushed = await binding.remote.doc.push();
          return { ...pushed, tick: this.observe(pushed.tick) };
        },
      },
      scope: binding.remote.scope,
    };
    this.clock = binding.clock;
    this.migration = binding.migration;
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
    this.debug = binding.debug;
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
  readonly debug: StoreBinding["debug"];

  readonly candidate: CandidateSurface = {
    prepare: (schema) => this.guarded(() => this.binding.migration.prepare(schema)),
    copy: (generation) => this.guarded(() => this.binding.migration.copy(generation)),
    bind: async (schema, generation) => {
      await this.guarded(() => this.binding.migration.bind(schema, generation));
      this.readCache.adoptSchema(schema);
    },
    materialize: (generation) => this.guarded(() => this.binding.migration.materialize(generation)),
    unbind: () => this.guarded(() => this.binding.migration.unbind()),
    complete: (generation) => this.guarded(() => this.binding.migration.complete(generation)),
    policy: (schema, generation) =>
      this.guarded(() => applyQueuedMutationPolicyStep(this.binding, schema, generation)),
    validate: (schema, generation) =>
      this.guarded(() => validateStoreSetup(this, schema, this.binding, generation)),
    delete: (generation) => this.guarded(() => this.binding.migration.delete(generation)),
    finalizePrepare: (schema, generation) =>
      this.guarded(() => this.binding.migration.finalize(schema, generation)),
    finalize: async (schema, generation) => {
      await this.guarded(() => this.binding.migration.cutover(schema, generation));
      this.readCache.adoptSchema(schema);
    },
  };

  async setup(schema: StoreSchema): Promise<void> {
    await this.binding.setup(schema);
    this.readCache.adoptSchema(schema);
  }

  async commit(batch: WriteBatch, options?: CommitOptions): Promise<CommitResult> {
    const commit = await this.binding.commit(batch, options);
    if (commit.commitTs !== undefined) resolveBatchCommitTs(batch, commit.commitTs);
    this.readCache.applyCommit(commit.changedTables, batch);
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

  private async guarded<T>(run: () => Promise<T>): Promise<T> {
    try {
      return await run();
    } catch (error) {
      throw storageError(error);
    }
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
    this.readCache.invalidateTables(remoteTickTables(observed));
    return observed;
  }
}

function resolveBatchCommitTs(batch: WriteBatch, timestamp: bigint): void {
  for (const write of batch.docWrites) {
    if (write.pendingCommitTs !== true && !hasPendingCommitTs(write.data)) continue;
    write.data = knownPendingCommitTsRead(write.data, timestamp);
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
    if (write.pendingCommitTs !== true && !hasPendingCommitTs(write.value)) continue;
    write.value = knownPendingCommitTsRead(write.value, timestamp);
    delete write.pendingCommitTs;
  }
  delete batch.pendingCommitTs;
}
