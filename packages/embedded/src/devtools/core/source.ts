import { record } from "../../lib/record";
import { errorMessage, reportListenerError } from "../../lib/error";
import { deferred, type Deferred } from "../../lib/promise";
import { getWallTime } from "../../lib/time";
import type { EmbeddedClient, EmbeddedConnectionState } from "../../runtime/client";
import { readDevtoolsBridge, type DevtoolsBridge } from "../../runtime/bridge";
import type { RunnerDevtoolsRows, RunnerDevtoolsSnapshot } from "../../runtime/runner";
import type { Span, SpanListener } from "../../runtime/trace";
import type {
  EmbeddedDevtoolsMerge,
  EmbeddedDevtoolsRuntime,
  EmbeddedDevtoolsRunFunctionInput,
  EmbeddedDevtoolsSnapshot,
  EmbeddedDevtoolsSource,
  EmbeddedDevtoolsView,
} from "./types";
import { emptyMerge, emptySnapshot, mergeSnapshots } from "./types";
import { mergeView } from "./merge";
import { count, ReplicationLog, strings } from "./replication";
import { runtimeFailureRecovery } from "./runtime-failure";
import { PerformanceWindow } from "./performance";

/** What devtools reads from a client: its trace, its connection cell, and the runtime bridge. */
export interface DevtoolsClient {
  readonly trace: { subscribe(listener: SpanListener): () => void };
  readonly connection: {
    get(): EmbeddedConnectionState;
    subscribe(listener: (state: EmbeddedConnectionState) => void): () => void;
  };
}

export type DevtoolsRuntime = Pick<
  DevtoolsBridge,
  "canResetLocalStore" | "resetLocalStore" | "runFunction" | "runtime"
>;

const RETAINED_SPANS = 500;
const STORAGE_TABLES = new Set(["_storage", "_pending_uploads", "_id_mappings"]);
const SCHEDULER_TABLE = "_scheduled_jobs";

/**
 * Creates the panel's source for an open client.
 *
 * @param client The client whose trace, connection cell, and runtime bridge are read.
 * @returns A source that must be disposed when it is no longer rendered.
 */
export function createEmbeddedDevtoolsSource(client: EmbeddedClient): EmbeddedDevtoolsSource {
  return new DevtoolsSource(client, readDevtoolsBridge(client));
}

export class DevtoolsSource implements EmbeddedDevtoolsSource {
  private readonly listeners = new Map<EmbeddedDevtoolsView, Set<() => void>>();
  private runtime: RunnerDevtoolsSnapshot | undefined;
  private runtimeError: string | null = null;
  private runtimeStatus: EmbeddedDevtoolsRuntime["status"] = "pending";
  private snapshot: EmbeddedDevtoolsSnapshot = emptySnapshot();
  private connection: EmbeddedConnectionState;
  private disposed = false;
  private dirty = false;
  private refreshPromise: Promise<void> | undefined;
  private refreshQueued: Deferred<void> | undefined;
  private runtimeGeneration = 0;
  private refreshTimer: ReturnType<typeof setTimeout> | undefined;
  private dataRefreshPromise: Promise<void> | undefined;
  private dataRefreshTimer: ReturnType<typeof setTimeout> | undefined;
  private readonly pendingDataTables = new Set<string>();
  private eventTimer: ReturnType<typeof setTimeout> | undefined;
  private readonly pendingViews = new Set<EmbeddedDevtoolsView>();
  private readonly stops: Array<() => void>;
  private readonly spans = new Map<string, Span>();
  private activity: readonly Span[] = [];
  private readonly replicationLog = new ReplicationLog();
  private readonly performance = new PerformanceWindow();
  private merge: EmbeddedDevtoolsMerge = emptyMerge();

  constructor(
    client: DevtoolsClient,
    private readonly bridge: DevtoolsRuntime,
  ) {
    this.connection = client.connection.get();
    this.stops = [
      client.trace.subscribe((span) => this.observe(span)),
      client.connection.subscribe((state) => {
        this.connection = state;
        this.dirty = true;
        this.queueView("replication");
      }),
    ];
    this.rebuild();
    void this.readRuntime();
  }

  getSnapshot(_view: EmbeddedDevtoolsView): EmbeddedDevtoolsSnapshot {
    if (!this.disposed && !this.runtime && !this.refreshPromise && this.runtimeStatus !== "error") {
      void this.readRuntime();
    }
    if (this.dirty || this.performance.read(getWallTime()) !== this.snapshot.performance) {
      this.rebuild();
    }
    return this.snapshot;
  }

  subscribe(view: EmbeddedDevtoolsView, callback: () => void): () => void {
    let callbacks = this.listeners.get(view);
    if (!callbacks) {
      callbacks = new Set();
      this.listeners.set(view, callbacks);
    }
    callbacks.add(callback);
    void this.readRuntime();
    let active = true;
    return () => {
      if (!active) return;
      active = false;
      callbacks?.delete(callback);
    };
  }

  async refresh(): Promise<void> {
    return this.readRuntime(true);
  }

  async listTableRows(
    table: string,
    options: { cursor?: string | null; limit?: number } = {},
  ): Promise<RunnerDevtoolsRows> {
    const rows = await this.bridge.runtime({
      cursor: options.cursor ?? null,
      kind: "listRows",
      limit: options.limit,
      table,
    });
    // The bridge answers across the worker boundary as `unknown`; the runner built this shape.
    return rows as RunnerDevtoolsRows;
  }

  async runFunction(input: EmbeddedDevtoolsRunFunctionInput): Promise<unknown> {
    const fn = await this.readFunction(input.path);
    return this.bridge.runFunction({ ...input, kind: fn.kind });
  }

  async patchDocument(table: string, id: string, fields: Record<string, unknown>): Promise<void> {
    await this.bridge.runtime({ fields, id, kind: "patchDocument", table });
    this.scheduleDataRefresh([table]);
  }

  async deleteDocument(table: string, id: string): Promise<void> {
    await this.bridge.runtime({ id, kind: "deleteDocument", table });
    this.scheduleDataRefresh([table]);
  }

  async clearLocalData(): Promise<void> {
    await this.bridge.runtime({ kind: "clearData" });
    this.runtimeGeneration += 1;
    this.pendingDataTables.clear();
    if (this.dataRefreshTimer) clearTimeout(this.dataRefreshTimer);
    this.dataRefreshTimer = undefined;
    if (this.runtime) {
      this.runtime = {
        ...this.runtime,
        merge: [],
        data: this.runtime.data.map((table) => ({ ...table, rowCount: 0 })),
        scheduler: { jobs: [] },
        storage: { dirtyHeads: [], files: [], idMappings: [], projections: [], uploads: [] },
      };
      this.merge = emptyMerge();
      this.runtimeError = null;
      this.runtimeStatus = "ready";
      this.rebuild();
    } else {
      void this.refresh();
    }
    this.emitAll();
  }

  async resetFailedLocalStore(): Promise<void> {
    if (!this.canResetFailedLocalStore()) {
      throw new Error(
        "Local-store reset is available only after a recoverable local-store failure.",
      );
    }
    try {
      await this.bridge.resetLocalStore();
      this.runtimeGeneration += 1;
      this.pendingDataTables.clear();
    } catch (error) {
      this.runtime = undefined;
      this.runtimeError = errorMessage(error);
      this.runtimeStatus = "error";
      this.rebuild();
      this.emitAll();
      throw error;
    }
    await this.refresh();
    this.emitAll();
  }

  canResetFailedLocalStore(): boolean {
    return (
      this.runtimeStatus === "error" &&
      runtimeFailureRecovery(this.runtimeError).reset &&
      this.bridge.canResetLocalStore()
    );
  }

  clear(): void {
    this.spans.clear();
    this.activity = [];
    this.replicationLog.clear();
    this.performance.clear();
    this.rebuild();
    this.emit("activity");
    this.emit("replication");
  }

  dispose(): void {
    this.disposed = true;
    this.runtimeGeneration += 1;
    if (this.refreshTimer) clearTimeout(this.refreshTimer);
    this.refreshTimer = undefined;
    if (this.dataRefreshTimer) clearTimeout(this.dataRefreshTimer);
    this.dataRefreshTimer = undefined;
    this.pendingDataTables.clear();
    if (this.eventTimer) clearTimeout(this.eventTimer);
    this.eventTimer = undefined;
    this.pendingViews.clear();
    this.refreshQueued?.resolve(undefined);
    this.refreshQueued = undefined;
    for (const stop of this.stops) stop();
    this.listeners.clear();
  }

  private async readFunction(path: string) {
    await this.readRuntime();
    let fn = this.snapshot.functions.find((entry) => entry.path === path);
    if (!fn) {
      await this.refresh();
      fn = this.snapshot.functions.find((entry) => entry.path === path);
    }
    if (!fn) throw new Error(`Unknown embedded function: ${path}`);
    return fn;
  }

  private async readRuntime(force = false): Promise<void> {
    if (this.disposed) return;
    if (this.refreshPromise) {
      if (!force) return this.refreshPromise;
      this.refreshQueued ??= deferred();
      return this.refreshQueued.promise;
    }
    const generation = this.runtimeGeneration;
    this.runtimeError = null;
    this.runtimeStatus = "pending";
    this.rebuild();
    this.emitAll();
    const refresh = this.bridge
      .runtime({ kind: "snapshot" })
      .then((snapshot) => {
        if (generation !== this.runtimeGeneration) return;
        // As above: the runner built the snapshot the bridge relays.
        this.runtime = snapshot as RunnerDevtoolsSnapshot;
        this.merge = mergeView(this.runtime.merge);
        this.runtimeError = null;
        this.runtimeStatus = "ready";
        this.rebuild();
        this.emitAll();
      })
      .catch((error) => {
        if (generation !== this.runtimeGeneration) return;
        this.runtimeError = errorMessage(error);
        this.runtimeStatus = "error";
        this.rebuild();
        this.emitAll();
      })
      .catch((error: unknown) => {
        if (generation !== this.runtimeGeneration) return;
        this.runtime = undefined;
        this.runtimeError = errorMessage(error);
        this.runtimeStatus = "error";
      })
      .finally(() => {
        if (this.refreshPromise !== refresh) return;
        this.refreshPromise = undefined;
        const queued = this.refreshQueued;
        this.refreshQueued = undefined;
        if (!queued) return;
        if (this.disposed) {
          queued.resolve(undefined);
          return;
        }
        void this.readRuntime().then(
          () => queued.resolve(undefined),
          (error: unknown) => queued.reject(error),
        );
      });
    this.refreshPromise = refresh;
    return refresh;
  }

  private scheduleRuntimeRefresh(): void {
    if (this.disposed || this.refreshTimer) return;
    this.refreshTimer = setTimeout(() => {
      this.refreshTimer = undefined;
      void this.refresh();
    }, 100);
  }

  private scheduleDataRefresh(tables: readonly string[]): void {
    for (const table of tables) {
      if (!table.startsWith("_")) this.pendingDataTables.add(table);
    }
    if (
      this.disposed ||
      this.pendingDataTables.size === 0 ||
      this.dataRefreshTimer ||
      this.dataRefreshPromise
    )
      return;
    this.dataRefreshTimer = setTimeout(() => {
      this.dataRefreshTimer = undefined;
      void this.refreshData();
    }, 100);
  }

  private async refreshData(): Promise<void> {
    if (this.disposed || this.dataRefreshPromise) return;
    const generation = this.runtimeGeneration;
    const tables = [...this.pendingDataTables];
    this.pendingDataTables.clear();
    if (!tables.length) return;
    const refresh = this.bridge
      .runtime({ kind: "tableCounts", tables })
      .then((result) => {
        if (this.disposed || generation !== this.runtimeGeneration) return;
        const counts = record(result) ?? {};
        if (this.runtime) {
          this.runtime = {
            ...this.runtime,
            data: this.runtime.data.map((table) => {
              const rowCount = counts[table.name];
              return typeof rowCount === "number" ? { ...table, rowCount } : table;
            }),
          };
        }
        this.queueView("data");
      })
      .catch(() => {
        if (!this.disposed && generation === this.runtimeGeneration) this.queueView("data");
      })
      .finally(() => {
        if (this.dataRefreshPromise !== refresh) return;
        this.dataRefreshPromise = undefined;
        if (this.pendingDataTables.size > 0) this.scheduleDataRefresh([]);
      });
    this.dataRefreshPromise = refresh;
    return refresh;
  }

  private queueView(view: EmbeddedDevtoolsView): void {
    if (this.disposed || !this.hasViewListeners(view)) return;
    this.pendingViews.add(view);
    this.eventTimer ??= setTimeout(() => {
      this.eventTimer = undefined;
      this.rebuild();
      const views = [...this.pendingViews];
      this.pendingViews.clear();
      for (const pending of views) this.emit(pending);
    }, 0);
  }

  private rebuild(): void {
    this.dirty = false;
    this.snapshot = mergeSnapshots({
      activity: this.activity,
      connection: this.connection,
      error: this.runtimeError,
      merge: this.merge,
      performance: this.performance.read(getWallTime()),
      replication: this.replicationLog.read(),
      runtime: this.runtime,
      status: this.runtimeStatus,
    });
  }

  private emit(view: EmbeddedDevtoolsView): void {
    for (const callback of Array.from(this.listeners.get(view) ?? [])) {
      try {
        callback();
      } catch (error) {
        reportListenerError(error);
      }
    }
  }

  private emitAll(): void {
    for (const view of this.listeners.keys()) this.emit(view);
  }

  /** A span arrives twice, open then closed; the retained copy is always the latest. */
  private observe(span: Span): void {
    if (this.disposed) return;
    this.spans.delete(span.id);
    this.spans.set(span.id, span);
    while (this.spans.size > RETAINED_SPANS) {
      const oldest = this.spans.keys().next().value;
      if (oldest === undefined) break;
      this.spans.delete(oldest);
    }
    this.activity = [...this.spans.values()];
    this.dirty = true;
    this.queueView("activity");
    if (span.end === undefined) return;
    this.performance.record(span, span.end);
    if (span.name === "client.upload") this.queueView("storage");
    if (span.name.startsWith("remote.")) {
      this.replicationLog.record(span);
      this.queueView("replication");
      if (this.hasViewListeners("merge") && count(span.attributes, "rows_applied") > 0) {
        this.scheduleRuntimeRefresh();
      }
    }
    if (span.name === "store.commit") this.committed(span);
  }

  private committed(span: Span): void {
    const names = strings(span.attributes, "tables");
    if (names.some((table) => !table.startsWith("_"))) {
      this.queueView("activity");
      if (this.hasViewListeners("data")) this.scheduleDataRefresh(names);
    }
    for (const view of ["storage", "scheduler"] as const) {
      const touched = names.some((table) =>
        view === "storage" ? STORAGE_TABLES.has(table) : table === SCHEDULER_TABLE,
      );
      if (!touched || !this.hasViewListeners(view)) continue;
      this.queueView(view);
      this.scheduleRuntimeRefresh();
    }
  }

  private hasViewListeners(view: EmbeddedDevtoolsView): boolean {
    return (this.listeners.get(view)?.size ?? 0) > 0;
  }
}
