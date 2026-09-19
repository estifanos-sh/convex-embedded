import { record } from "../../lib/record";
import { errorMessage, reportListenerError } from "../../lib/error";
import { deferred, type Deferred } from "../../lib/promise";
import type { EmbeddedClient } from "../../runtime/client";
import type { DiagnosticEvent } from "../../runtime/events";
import {
  readDevtoolsBridge,
  type DevtoolsBridge,
  type DevtoolsClientSnapshot,
} from "../../runtime/bridge";
import type { RunnerDevtoolsRows, RunnerDevtoolsSnapshot } from "../../runtime/runner";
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
import { ReplicationLog } from "./replication";
import { runtimeFailureRecovery } from "./runtime-failure";
import { PerformanceWindow } from "./performance";
import { getTimerTime } from "../../lib/time";

/**
 * Creates a live devtools source for an open embedded client.
 *
 * @param client The client whose diagnostics and device state are inspected.
 * @returns A source that must be disposed when it is no longer rendered.
 */
export function createEmbeddedDevtoolsSource(client: EmbeddedClient): EmbeddedDevtoolsSource {
  return new ClientDevtoolsSource(readDevtoolsBridge(client));
}

class ClientDevtoolsSource implements EmbeddedDevtoolsSource {
  private readonly listeners = new Map<EmbeddedDevtoolsView, Set<() => void>>();
  private runtime: RunnerDevtoolsSnapshot | undefined;
  private runtimeError: string | null = null;
  private runtimeStatus: EmbeddedDevtoolsRuntime["status"] = "loading";
  private snapshot: EmbeddedDevtoolsSnapshot = emptySnapshot();
  private clientSnapshot: DevtoolsClientSnapshot | undefined;
  private disposed = false;
  private refreshPromise: Promise<void> | undefined;
  private refreshQueued: Deferred<void> | undefined;
  private runtimeGeneration = 0;
  private refreshTimer: ReturnType<typeof setTimeout> | undefined;
  private dataRefreshPromise: Promise<void> | undefined;
  private dataRefreshTimer: ReturnType<typeof setTimeout> | undefined;
  private readonly pendingDataTables = new Set<string>();
  private eventTimer: ReturnType<typeof setTimeout> | undefined;
  private pendingSnapshotRebuild = false;
  private pendingClientRead = false;
  private clientSnapshotDirty = false;
  private readonly pendingViews = new Set<EmbeddedDevtoolsView>();
  private readonly unsubscribe: () => void;
  private readonly replicationLog = new ReplicationLog();
  private readonly performance = new PerformanceWindow();
  private merge: EmbeddedDevtoolsMerge = emptyMerge();

  constructor(private readonly bridge: DevtoolsBridge) {
    this.unsubscribe = bridge.subscribe((event) => this.queueDiagnostic(event));
    this.rebuild();
    void this.readRuntime();
  }

  getSnapshot(_view: EmbeddedDevtoolsView): EmbeddedDevtoolsSnapshot {
    if (!this.disposed && !this.runtime && !this.refreshPromise && this.runtimeStatus !== "error") {
      void this.readRuntime();
    }
    if (!this.disposed && this.performance.read(getTimerTime()) !== this.snapshot.performance) {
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
    const refreshClient = view === "activity" && callbacks.size === 0 && this.clientSnapshotDirty;
    callbacks.add(callback);
    if (refreshClient) this.rebuild(true);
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

  clearActivity(): void {
    this.bridge.clearActivity();
    this.replicationLog.clear();
    this.performance.clear();
    this.merge = emptyMerge();
    this.rebuild(true);
    this.emit("activity");
    this.emit("replication");
    this.emit("merge");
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
    this.unsubscribe();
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
    this.runtimeStatus = "loading";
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

  private scheduleInvalidation(): void {
    if (this.disposed || this.eventTimer) return;
    this.eventTimer = setTimeout(() => {
      this.eventTimer = undefined;
      this.flushInvalidations();
    }, 0);
  }

  private queueView(view: EmbeddedDevtoolsView, readClient = false): void {
    if (readClient) this.clientSnapshotDirty = true;
    if (!this.hasViewListeners(view)) return;
    this.pendingSnapshotRebuild = true;
    this.pendingClientRead ||= readClient;
    this.pendingViews.add(view);
    this.scheduleInvalidation();
  }

  private flushInvalidations(): void {
    if (this.disposed) return;
    if (this.pendingSnapshotRebuild) {
      this.pendingSnapshotRebuild = false;
      const readClient = this.pendingClientRead;
      this.pendingClientRead = false;
      this.rebuild(readClient);
    }
    const views = [...this.pendingViews];
    this.pendingViews.clear();
    for (const view of views) this.emit(view);
  }

  private rebuild(readClient = false): void {
    if (readClient || this.clientSnapshot === undefined) {
      this.clientSnapshot = this.bridge.snapshot();
      this.clientSnapshotDirty = false;
    }
    const replication = this.replicationLog.read();
    const performance = this.performance.read(getTimerTime());
    this.snapshot = mergeSnapshots(
      this.clientSnapshot,
      this.runtime,
      this.merge,
      replication,
      this.runtimeStatus,
      this.runtimeError,
      performance,
    );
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

  private queueDiagnostic(event: DiagnosticEvent): void {
    if (event.type === "operation" || event.type === "remote") {
      this.performance.record(event, event.at);
    }
    if (event.type === "operation") this.queueView("activity", true);
    if (event.type === "span") this.queueView("activity");
    if (event.type === "operation" && event.kind === "upload") this.queueView("storage");
    if (event.type === "data") {
      this.queueView("activity", true);
      if (this.hasViewListeners("data")) this.scheduleDataRefresh(event.changedTables);
    }
    if (event.type === "storage") {
      this.queueView("storage");
      if (this.hasViewListeners("storage")) this.scheduleRuntimeRefresh();
    }
    if (event.type === "scheduler") {
      this.queueView("scheduler");
      if (this.hasViewListeners("scheduler")) this.scheduleRuntimeRefresh();
    }
    if (event.type === "remote") {
      this.replicationLog.record(event);
      this.queueView("replication");
      if (this.hasViewListeners("merge") && (event.tick?.rowsApplied ?? 0) > 0) {
        this.scheduleRuntimeRefresh();
      }
    }
    if (event.type === "conflict") {
      this.replicationLog.recordConflict(event);
      this.queueView("replication");
    }
  }

  private hasViewListeners(view: EmbeddedDevtoolsView): boolean {
    return (this.listeners.get(view)?.size ?? 0) > 0;
  }
}
