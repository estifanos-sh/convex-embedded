import { errorMessage, reportListenerError } from "../../lib/error";
import type { EmbeddedClient } from "../../runtime/client";
import type { DiagnosticEvent } from "../../runtime/events";
import {
  readDevtoolsBridge,
  type DevtoolsBridge,
  type DevtoolsClientSnapshot,
} from "../../runtime/bridge";
import type { RunnerDevtoolsRows, RunnerDevtoolsSnapshot } from "../../runtime/runner";
import type {
  EmbeddedDevtoolsCrdt,
  EmbeddedDevtoolsRuntime,
  EmbeddedDevtoolsRunFunctionInput,
  EmbeddedDevtoolsSnapshot,
  EmbeddedDevtoolsSource,
  EmbeddedDevtoolsView,
} from "./types";
import { emptyCrdt, emptySnapshot, mergeSnapshots } from "./types";
import { crdtView } from "./crdt";
import { ReplicationLog } from "./replication";
import { runtimeFailureRecovery } from "./runtime-failure";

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
  private refreshRequestId = 0;
  private refreshTimer: ReturnType<typeof setTimeout> | undefined;
  private eventTimer: ReturnType<typeof setTimeout> | undefined;
  private pendingSnapshotRebuild = false;
  private pendingClientRead = false;
  private clientSnapshotDirty = false;
  private readonly pendingViews = new Set<EmbeddedDevtoolsView>();
  private readonly unsubscribe: () => void;
  private readonly replicationLog = new ReplicationLog();
  private crdt: EmbeddedDevtoolsCrdt = emptyCrdt();

  constructor(private readonly bridge: DevtoolsBridge) {
    this.unsubscribe = bridge.subscribe((event) => this.queueDiagnostic(event));
    this.rebuild();
    void this.readRuntime();
  }

  getSnapshot(_view: EmbeddedDevtoolsView): EmbeddedDevtoolsSnapshot {
    if (!this.disposed && !this.runtime && !this.refreshPromise && this.runtimeStatus !== "error") {
      void this.readRuntime();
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
    return (await this.bridge.runtime({
      cursor: options.cursor ?? null,
      kind: "listRows",
      limit: options.limit,
      table,
    })) as RunnerDevtoolsRows;
  }

  async runFunction(input: EmbeddedDevtoolsRunFunctionInput): Promise<unknown> {
    const fn = await this.readFunction(input.path);
    return this.bridge.runFunction({ ...input, kind: fn.kind });
  }

  async patchDocument(table: string, id: string, fields: Record<string, unknown>): Promise<void> {
    await this.bridge.runtime({ fields, id, kind: "patchDocument", table });
    await this.refresh();
    this.emit("data");
  }

  async deleteDocument(table: string, id: string): Promise<void> {
    await this.bridge.runtime({ id, kind: "deleteDocument", table });
    await this.refresh();
    this.emit("data");
  }

  async clearLocalData(): Promise<void> {
    await this.bridge.runtime({ kind: "clearData" });
    await this.refresh();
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
    this.crdt = emptyCrdt();
    this.rebuild(true);
    this.emit("activity");
    this.emit("replication");
    this.emit("crdt");
  }

  dispose(): void {
    this.disposed = true;
    if (this.refreshTimer) clearTimeout(this.refreshTimer);
    this.refreshTimer = undefined;
    if (this.eventTimer) clearTimeout(this.eventTimer);
    this.eventTimer = undefined;
    this.pendingViews.clear();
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
    if (this.refreshPromise && !force) return this.refreshPromise;
    const requestId = ++this.refreshRequestId;
    this.runtimeError = null;
    this.runtimeStatus = "loading";
    this.rebuild();
    this.emitAll();
    const refresh = this.bridge
      .runtime({ kind: "snapshot" })
      .then((snapshot) => {
        if (requestId !== this.refreshRequestId) return;
        this.runtime = snapshot as RunnerDevtoolsSnapshot;
        this.crdt = crdtView(this.runtime.crdt);
        this.runtimeError = null;
        this.runtimeStatus = "ready";
        this.rebuild();
        this.emitAll();
      })
      .catch((error) => {
        if (requestId !== this.refreshRequestId) return;
        this.runtimeError = errorMessage(error);
        this.runtimeStatus = "error";
        this.rebuild();
        this.emitAll();
      })
      .catch((error: unknown) => {
        if (requestId !== this.refreshRequestId) return;
        this.runtime = undefined;
        this.runtimeError = errorMessage(error);
        this.runtimeStatus = "error";
      })
      .finally(() => {
        if (this.refreshPromise === refresh) this.refreshPromise = undefined;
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
    this.snapshot = mergeSnapshots(
      this.clientSnapshot,
      this.runtime,
      this.crdt,
      replication,
      this.runtimeStatus,
      this.runtimeError,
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
    if (event.type === "operation") this.queueView("activity", true);
    if (event.type === "span") this.queueView("activity");
    if (event.type === "operation" && event.kind === "upload") this.queueView("storage");
    if (event.type === "data") {
      this.queueView("activity", true);
      this.queueView("data");
      if (this.hasViewListeners("data")) this.scheduleRuntimeRefresh();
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
      if (this.hasViewListeners("crdt") && (event.tick?.rowsApplied ?? 0) > 0) {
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
