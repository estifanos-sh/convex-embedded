import type { EmbeddedConnectionState } from "../../runtime/client";
import type {
  RunnerDevtoolsFunction,
  RunnerDevtoolsRows,
  RunnerDevtoolsSchemaTable,
  RunnerDevtoolsScheduler,
  RunnerDevtoolsSnapshot,
  RunnerDevtoolsStorage,
  RunnerDevtoolsTable,
} from "../../runtime/runner";
import type { Span } from "../../runtime/trace";
import { mergeView, type EmbeddedDevtoolsMerge } from "./merge";
import { emptyReplication, type EmbeddedDevtoolsReplication } from "./replication";
import { emptyPerformance, type EmbeddedDevtoolsPerformance } from "./performance";

/** A devtools panel whose snapshot updates may be observed independently. */
export type EmbeddedDevtoolsView =
  | "activity"
  | "merge"
  | "data"
  | "functions"
  | "replication"
  | "scheduler"
  | "storage";

export type { EmbeddedDevtoolsMerge, EmbeddedDevtoolsMergeField } from "./merge";
export type {
  EmbeddedDevtoolsReplication,
  EmbeddedDevtoolsReplicationAlert,
  EmbeddedDevtoolsReplicationEvent,
  EmbeddedDevtoolsReplicationTotals,
} from "./replication";
export type { EmbeddedDevtoolsPerformance, EmbeddedDevtoolsPerformanceBucket } from "./performance";

export type EmbeddedDevtoolsTable = RunnerDevtoolsTable;
export type EmbeddedDevtoolsRows = RunnerDevtoolsRows;
export type EmbeddedDevtoolsSchemaTable = RunnerDevtoolsSchemaTable;
export type EmbeddedDevtoolsStorage = RunnerDevtoolsStorage;
export type EmbeddedDevtoolsScheduler = RunnerDevtoolsScheduler;
export type EmbeddedDevtoolsFunction = RunnerDevtoolsFunction;

/** The device runtime's availability as seen through the devtools bridge. */
export interface EmbeddedDevtoolsRuntime {
  error: string | null;
  role: string;
  status: "error" | "pending" | "ready";
  tableCount: number;
}

/** A consistent read model for every embedded devtools panel. */
export interface EmbeddedDevtoolsSnapshot {
  /** Retained spans, oldest first; an open span is replaced in place when it closes. */
  activity: readonly Span[];
  connection: EmbeddedConnectionState;
  merge: EmbeddedDevtoolsMerge;
  data: EmbeddedDevtoolsTable[];
  functions: EmbeddedDevtoolsFunction[];
  performance: EmbeddedDevtoolsPerformance;
  replication: EmbeddedDevtoolsReplication;
  runtime: EmbeddedDevtoolsRuntime;
  scheduler: EmbeddedDevtoolsScheduler;
  schema: EmbeddedDevtoolsSchemaTable[];
  storage: EmbeddedDevtoolsStorage;
}

export interface EmbeddedDevtoolsRunFunctionInput {
  args: Record<string, unknown>;
  path: string;
}

/**
 * Live devtools data and control surface for one open embedded client. Snapshot reads are
 * synchronous; operations that alter or fetch runtime state resolve asynchronously.
 */
export interface EmbeddedDevtoolsSource {
  /** Drops retained spans, replication history, and performance buckets. */
  clear(): void;
  canResetFailedLocalStore(): boolean;
  clearLocalData(): Promise<void>;
  resetFailedLocalStore(): Promise<void>;
  deleteDocument(table: string, id: string): Promise<void>;
  dispose(): void;
  refresh(): Promise<void>;
  getSnapshot(view: EmbeddedDevtoolsView): EmbeddedDevtoolsSnapshot;
  listTableRows(
    table: string,
    options?: { cursor?: string | null; limit?: number },
  ): Promise<EmbeddedDevtoolsRows>;
  patchDocument(table: string, id: string, fields: Record<string, unknown>): Promise<void>;
  runFunction(input: EmbeddedDevtoolsRunFunctionInput): Promise<unknown>;
  subscribe(view: EmbeddedDevtoolsView, callback: () => void): () => void;
}

export const IDLE_CONNECTION: EmbeddedConnectionState = Object.freeze({
  local: Object.freeze({ status: "idle" } as const),
  replication: Object.freeze({ status: "disabled" } as const),
});

export function emptySnapshot(): EmbeddedDevtoolsSnapshot {
  return mergeSnapshots({
    activity: [],
    connection: IDLE_CONNECTION,
    merge: emptyMerge(),
    replication: emptyReplication(),
    status: "pending",
  });
}

export function mergeSnapshots(parts: {
  activity: readonly Span[];
  connection: EmbeddedConnectionState;
  error?: string | null;
  merge: EmbeddedDevtoolsMerge;
  performance?: EmbeddedDevtoolsPerformance;
  replication: EmbeddedDevtoolsReplication;
  runtime?: RunnerDevtoolsSnapshot;
  status?: EmbeddedDevtoolsRuntime["status"];
}): EmbeddedDevtoolsSnapshot {
  const runtime = parts.runtime ?? emptyRuntimeSnapshot();
  return {
    activity: parts.activity,
    connection: parts.connection,
    merge: parts.merge,
    data: runtime.data,
    functions: runtime.functions,
    performance: parts.performance ?? emptyPerformance(),
    replication: parts.replication,
    runtime: {
      error: parts.error ?? null,
      role: runtime.runtime.role,
      status: parts.status ?? "ready",
      tableCount: runtime.runtime.tableCount,
    },
    scheduler: runtime.scheduler,
    schema: runtime.schema,
    storage: runtime.storage,
  };
}

export function emptyMerge(): EmbeddedDevtoolsMerge {
  return mergeView([]);
}

function emptyRuntimeSnapshot(): RunnerDevtoolsSnapshot {
  return {
    merge: [],
    data: [],
    functions: [],
    runtime: { role: "unknown", tableCount: 0 },
    scheduler: { jobs: [] },
    schema: [],
    storage: {
      dirtyHeads: [],
      files: [],
      idMappings: [],
      projections: [],
      uploads: [],
    },
  };
}
