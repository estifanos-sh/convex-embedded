import { errorMessage } from "../../lib/error";
import { deferred, type Deferred } from "../../lib/promise";
import { Signal } from "../../lib/signal";
import { getWallTime } from "../../lib/time";
import type { ClientDevtools } from "../../runtime/bridge";
import type { EmbeddedConnectionState } from "../../runtime/client";
import type { RunnerDevtoolsRows, RunnerDevtoolsSnapshot } from "../../runtime/runner";
import type { Span, SpanListener } from "../../runtime/trace";
import { mergeView } from "./merge";
import { PerformanceWindow } from "./performance";
import { count, ReplicationLog, strings } from "./replication";
import { runtimeFailureRecovery } from "./runtime-failure";
import type {
  EmbeddedDevtoolsRunFunctionInput,
  EmbeddedDevtoolsSnapshot,
  EmbeddedDevtoolsView,
} from "./types";

export type DevtoolsRuntime = Pick<
  ClientDevtools,
  | "resettable"
  | "resetLocalStore"
  | "run"
  | "snapshot"
  | "counts"
  | "rows"
  | "patch"
  | "remove"
  | "clear"
>;

/** What devtools reads from a client: its trace, its connection cell, and the runtime bridge. */
export interface DevtoolsClient {
  readonly trace: { subscribe(listener: SpanListener): () => void };
  readonly connection: {
    get(): EmbeddedConnectionState;
    subscribe(listener: (state: EmbeddedConnectionState) => void): () => void;
  };
  readonly devtools: DevtoolsRuntime;
}

type Runtime =
  | { status: "pending"; snapshot: RunnerDevtoolsSnapshot | undefined }
  | { status: "ready"; snapshot: RunnerDevtoolsSnapshot }
  | { status: "error"; error: string; snapshot: RunnerDevtoolsSnapshot | undefined };

const RETAINED_SPANS = 500;
const STORAGE_TABLES = new Set(["_storage", "_pending_uploads", "_id_mappings"]);
const SCHEDULER_TABLE = "_scheduled_jobs";
const EMPTY_RUNTIME: RunnerDevtoolsSnapshot = {
  merge: [],
  data: [],
  functions: [],
  runtime: { role: "unknown", tableCount: 0 },
  scheduler: { jobs: [] },
  schema: [],
  storage: { dirtyHeads: [], files: [], idMappings: [], projections: [], uploads: [] },
};

/**
 * Live devtools data and control surface for one open embedded client. Each view's signal carries
 * the snapshot current when that view last changed; operations that alter or fetch runtime state
 * resolve asynchronously.
 */
export class DevtoolsSource {
  readonly views: Readonly<Record<EmbeddedDevtoolsView, Signal<EmbeddedDevtoolsSnapshot>>>;
  private readonly devtools: DevtoolsRuntime;
  private readonly stops: Array<() => void>;
  private readonly spans = new Map<string, Span>();
  private readonly log = new ReplicationLog();
  private readonly performance = new PerformanceWindow();
  private readonly pendingTables = new Set<string>();
  private activity: readonly Span[] = [];
  private connection: EmbeddedConnectionState;
  private runtime: Runtime = { status: "pending", snapshot: undefined };
  private merge = mergeView([]);
  private generation = 0;
  private closed = false;
  private reading: Promise<void> | undefined;
  private trailing: Deferred<void> | undefined;
  private counting: Promise<void> | undefined;
  private refreshTimer: ReturnType<typeof setTimeout> | undefined;
  private countsTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(client: DevtoolsClient) {
    this.devtools = client.devtools;
    this.connection = client.connection.get();
    const snapshot = this.build();
    this.views = {
      activity: new Signal(snapshot, true),
      data: new Signal(snapshot, true),
      functions: new Signal(snapshot, true),
      merge: new Signal(snapshot, true),
      replication: new Signal(snapshot, true),
      scheduler: new Signal(snapshot, true),
      storage: new Signal(snapshot, true),
    };
    this.stops = [
      client.trace.subscribe((span) => this.observe(span)),
      client.connection.subscribe((state) => {
        this.connection = state;
        this.publish(["replication"]);
      }),
    ];
    void this.read();
  }

  /** Whether the local store can be reset: only after a recoverable local-store failure. */
  get resettable(): boolean {
    return (
      this.runtime.status === "error" &&
      runtimeFailureRecovery(this.runtime.error).reset &&
      this.devtools.resettable
    );
  }

  /** Reads the runtime again, after any read already in flight. */
  refresh(): Promise<void> {
    if (this.closed || this.reading === undefined) return this.read();
    this.trailing ??= deferred();
    return this.trailing.promise;
  }

  listTableRows(
    table: string,
    options: { cursor?: string | null; limit?: number } = {},
  ): Promise<RunnerDevtoolsRows> {
    return this.devtools.rows(table, options.cursor ?? null, options.limit);
  }

  async runFunction(input: EmbeddedDevtoolsRunFunctionInput): Promise<unknown> {
    await this.read();
    let fn = this.runtime.snapshot?.functions.find((entry) => entry.path === input.path);
    if (!fn) {
      await this.refresh();
      fn = this.runtime.snapshot?.functions.find((entry) => entry.path === input.path);
    }
    if (!fn) throw new Error(`Unknown embedded function: ${input.path}`);
    return this.devtools.run({ ...input, kind: fn.kind });
  }

  async patchDocument(table: string, id: string, fields: Record<string, unknown>): Promise<void> {
    await this.devtools.patch(table, id, fields);
    this.scheduleCounts([table]);
  }

  async deleteDocument(table: string, id: string): Promise<void> {
    await this.devtools.remove(table, id);
    this.scheduleCounts([table]);
  }

  async clearLocalData(): Promise<void> {
    await this.devtools.clear();
    this.generation += 1;
    this.pendingTables.clear();
    clearTimeout(this.countsTimer);
    this.countsTimer = undefined;
    const { snapshot } = this.runtime;
    if (snapshot === undefined) {
      void this.refresh();
      return;
    }
    this.runtime = {
      status: "ready",
      snapshot: {
        ...snapshot,
        merge: [],
        data: snapshot.data.map((table) => ({ ...table, rowCount: 0 })),
        scheduler: EMPTY_RUNTIME.scheduler,
        storage: EMPTY_RUNTIME.storage,
      },
    };
    this.merge = mergeView([]);
    this.publishAll();
  }

  async resetFailedLocalStore(): Promise<void> {
    if (!this.resettable) {
      throw new Error(
        "Local-store reset is available only after a recoverable local-store failure.",
      );
    }
    try {
      await this.devtools.resetLocalStore();
      this.generation += 1;
      this.pendingTables.clear();
    } catch (error) {
      this.runtime = { status: "error", error: errorMessage(error), snapshot: undefined };
      this.publishAll();
      throw error;
    }
    await this.refresh();
  }

  /** Drops retained spans, replication history, and performance buckets. */
  clear(): void {
    this.spans.clear();
    this.activity = [];
    this.log.clear();
    this.performance.clear();
    this.publish(["activity", "replication"]);
  }

  close(): void {
    if (this.closed) return;
    this.closed = true;
    this.generation += 1;
    clearTimeout(this.refreshTimer);
    clearTimeout(this.countsTimer);
    this.pendingTables.clear();
    this.trailing?.resolve(undefined);
    this.trailing = undefined;
    for (const stop of this.stops) stop();
  }

  async [Symbol.asyncDispose](): Promise<void> {
    this.close();
  }

  private read(): Promise<void> {
    if (this.closed) return Promise.resolve();
    if (this.reading) return this.reading;
    const generation = this.generation;
    this.runtime = { status: "pending", snapshot: this.runtime.snapshot };
    this.publishAll();
    const reading = this.devtools
      .snapshot()
      .then(
        (snapshot) => {
          if (generation !== this.generation) return;
          this.runtime = { status: "ready", snapshot };
          this.merge = mergeView(snapshot.merge);
          this.publishAll();
        },
        (error: unknown) => {
          if (generation !== this.generation) return;
          this.runtime = {
            status: "error",
            error: errorMessage(error),
            snapshot: this.runtime.snapshot,
          };
          this.publishAll();
        },
      )
      .finally(() => {
        if (this.reading !== reading) return;
        this.reading = undefined;
        const trailing = this.trailing;
        this.trailing = undefined;
        if (!trailing) return;
        this.read().then(
          () => trailing.resolve(undefined),
          (error: unknown) => trailing.reject(error),
        );
      });
    this.reading = reading;
    return reading;
  }

  private scheduleRefresh(): void {
    if (this.closed || this.refreshTimer) return;
    this.refreshTimer = setTimeout(() => {
      this.refreshTimer = undefined;
      void this.refresh();
    }, 100);
  }

  private scheduleCounts(tables: readonly string[]): void {
    for (const table of tables) {
      if (!table.startsWith("_")) this.pendingTables.add(table);
    }
    if (this.closed || this.pendingTables.size === 0 || this.countsTimer || this.counting) return;
    this.countsTimer = setTimeout(() => {
      this.countsTimer = undefined;
      void this.readCounts();
    }, 100);
  }

  private readCounts(): Promise<void> {
    if (this.closed || this.counting) return Promise.resolve();
    const generation = this.generation;
    const tables = [...this.pendingTables];
    this.pendingTables.clear();
    if (!tables.length) return Promise.resolve();
    const counting = this.devtools
      .counts(tables)
      .then(
        (counts) => {
          if (this.closed || generation !== this.generation) return;
          const { snapshot } = this.runtime;
          if (snapshot) {
            this.runtime = {
              ...this.runtime,
              snapshot: {
                ...snapshot,
                data: snapshot.data.map((table) => {
                  const rowCount = counts[table.name];
                  return typeof rowCount === "number" ? { ...table, rowCount } : table;
                }),
              },
            };
          }
          this.publish(["data"]);
        },
        () => {
          if (!this.closed && generation === this.generation) this.publish(["data"]);
        },
      )
      .finally(() => {
        if (this.counting !== counting) return;
        this.counting = undefined;
        if (this.pendingTables.size > 0) this.scheduleCounts([]);
      });
    this.counting = counting;
    return counting;
  }

  private build(): EmbeddedDevtoolsSnapshot {
    const runtime = this.runtime.snapshot ?? EMPTY_RUNTIME;
    return {
      activity: this.activity,
      connection: this.connection,
      merge: this.merge,
      data: runtime.data,
      functions: runtime.functions,
      performance: this.performance.read(getWallTime()),
      replication: this.log.read(),
      runtime: {
        error: this.runtime.status === "error" ? this.runtime.error : null,
        role: runtime.runtime.role,
        status: this.runtime.status,
        tableCount: runtime.runtime.tableCount,
      },
      scheduler: runtime.scheduler,
      schema: runtime.schema,
      storage: runtime.storage,
    };
  }

  private publish(views: readonly EmbeddedDevtoolsView[]): void {
    const snapshot = this.build();
    for (const view of views) this.views[view].write(snapshot);
  }

  private publishAll(): void {
    const snapshot = this.build();
    for (const view of Object.values(this.views)) view.write(snapshot);
  }

  /** A span arrives twice, open then closed; the retained copy is always the latest. */
  private observe(span: Span): void {
    this.spans.delete(span.id);
    this.spans.set(span.id, span);
    while (this.spans.size > RETAINED_SPANS) {
      const oldest = this.spans.keys().next().value;
      if (oldest === undefined) break;
      this.spans.delete(oldest);
    }
    this.activity = [...this.spans.values()];
    if (span.end === undefined) return this.publish(["activity"]);
    let replication = this.performance.record(span, span.end);
    if (span.name.startsWith("remote.")) {
      this.log.record(span);
      replication = true;
      if (this.views.merge.observed && count(span.attributes, "rows_applied") > 0) {
        this.scheduleRefresh();
      }
    }
    this.publish(replication ? ["activity", "replication"] : ["activity"]);
    if (span.name === "store.commit") this.committed(span);
  }

  private committed(span: Span): void {
    const names = strings(span.attributes, "tables");
    if (this.views.data.observed) this.scheduleCounts(names);
    const storage = this.views.storage.observed && names.some((name) => STORAGE_TABLES.has(name));
    const scheduler = this.views.scheduler.observed && names.includes(SCHEDULER_TABLE);
    if (storage || scheduler) this.scheduleRefresh();
  }
}
