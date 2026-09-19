import type {
  DevtoolsClientSnapshot,
  DevtoolsOperation,
  DevtoolsQuery,
  DevtoolsUpload,
} from "../../runtime/bridge";
import type {
  RunnerDevtoolsFunction,
  RunnerDevtoolsRows,
  RunnerDevtoolsSchemaTable,
  RunnerDevtoolsScheduler,
  RunnerDevtoolsSnapshot,
  RunnerDevtoolsStorage,
  RunnerDevtoolsTable,
} from "../../runtime/runner";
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

/** A recorded query, mutation, action, or local operation. */
export type EmbeddedDevtoolsOperation = DevtoolsOperation;

/** A currently observed query and its latest local result. */
export type EmbeddedDevtoolsQuery = DevtoolsQuery;

/** A locally handled file-upload operation. */
export type EmbeddedDevtoolsUpload = DevtoolsUpload;

export type { EmbeddedDevtoolsMerge, EmbeddedDevtoolsMergeField } from "./merge";
export type {
  EmbeddedDevtoolsReplication,
  EmbeddedDevtoolsReplicationAlert,
  EmbeddedDevtoolsReplicationEvent,
  EmbeddedDevtoolsReplicationTotals,
} from "./replication";
export type { EmbeddedDevtoolsPerformance, EmbeddedDevtoolsPerformanceBucket } from "./performance";

/** A table available to devtools data inspection. */
export type EmbeddedDevtoolsTable = RunnerDevtoolsTable;

/** A bounded page of rows returned by devtools data inspection. */
export type EmbeddedDevtoolsRows = RunnerDevtoolsRows;

/** A schema table visible to the device runtime. */
export type EmbeddedDevtoolsSchemaTable = RunnerDevtoolsSchemaTable;

/** Device storage diagnostics exposed to the devtools panel. */
export type EmbeddedDevtoolsStorage = RunnerDevtoolsStorage;

/** Scheduled work visible to the device runtime. */
export type EmbeddedDevtoolsScheduler = RunnerDevtoolsScheduler;

/** A device-callable function available from devtools. */
export type EmbeddedDevtoolsFunction = RunnerDevtoolsFunction;

/** Current runtime identity, role, and availability reported to devtools. */
export interface EmbeddedDevtoolsRuntime {
  runnerId: string;
  closed: boolean;
  error: string | null;
  role: string;
  status: "error" | "loading" | "ready";
  tableCount: number;
}

/** A consistent read model for every embedded devtools panel. */
export interface EmbeddedDevtoolsSnapshot {
  activity: {
    operations: EmbeddedDevtoolsOperation[];
    queries: EmbeddedDevtoolsQuery[];
    uploads: EmbeddedDevtoolsUpload[];
  };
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

/** Arguments for invoking a device-callable function through devtools. */
export interface EmbeddedDevtoolsRunFunctionInput {
  args: Record<string, unknown>;
  path: string;
}

/**
 * Live devtools data and control surface for one open embedded client.
 *
 * @remarks Call {@link dispose} when the source is no longer rendered. Snapshot reads are
 * synchronous; operations that alter or fetch runtime state resolve asynchronously.
 */
export interface EmbeddedDevtoolsSource {
  /** Removes accumulated activity, replication, and merge records from this source. */
  clearActivity(): void;
  /** Whether a failed local runtime can be safely reset. */
  canResetFailedLocalStore(): boolean;
  /** Deletes all device-local runtime data without changing hosted data. */
  clearLocalData(): Promise<void>;
  /** Deletes the failed device-local store and opens a fresh local runtime without changing hosted data. */
  resetFailedLocalStore(): Promise<void>;
  /** Deletes one device-local document and refreshes the data view. */
  deleteDocument(table: string, id: string): Promise<void>;
  /** Releases subscriptions and prevents this source from refreshing again. */
  dispose(): void;
  /** Refreshes runtime state before resolving. */
  refresh(): Promise<void>;
  /** Returns the current synchronously readable snapshot for one panel view. */
  getSnapshot(view: EmbeddedDevtoolsView): EmbeddedDevtoolsSnapshot;
  /** Reads one bounded device-local table page. */
  listTableRows(
    table: string,
    options?: { cursor?: string | null; limit?: number },
  ): Promise<EmbeddedDevtoolsRows>;
  /** Patches one device-local document and refreshes the data view. */
  patchDocument(table: string, id: string, fields: Record<string, unknown>): Promise<void>;
  /** Executes one device-callable function through the inspected runtime. */
  runFunction(input: EmbeddedDevtoolsRunFunctionInput): Promise<unknown>;
  /** Observes invalidation for one panel view and returns an idempotent unsubscriber. */
  subscribe(view: EmbeddedDevtoolsView, callback: () => void): () => void;
}

/** @internal */
export function emptySnapshot(): EmbeddedDevtoolsSnapshot {
  return mergeSnapshots(
    emptyClientSnapshot(),
    emptyRuntimeSnapshot(),
    emptyMerge(),
    emptyReplication(),
    "loading",
  );
}

/** @internal */
export function mergeSnapshots(
  client: DevtoolsClientSnapshot,
  runtime: RunnerDevtoolsSnapshot = emptyRuntimeSnapshot(),
  merge: EmbeddedDevtoolsMerge,
  replication: EmbeddedDevtoolsReplication,
  status: EmbeddedDevtoolsRuntime["status"] = "ready",
  error: string | null = null,
  performance: EmbeddedDevtoolsPerformance = emptyPerformance(),
): EmbeddedDevtoolsSnapshot {
  return {
    activity: {
      operations: client.operations,
      queries: client.queries,
      uploads: client.uploads,
    },
    merge,
    data: runtime.data,
    functions: runtime.functions,
    performance,
    replication,
    runtime: {
      runnerId: client.runnerId,
      closed: client.closed,
      error,
      role: runtime.runtime.role,
      status,
      tableCount: runtime.runtime.tableCount,
    },
    scheduler: runtime.scheduler,
    schema: runtime.schema,
    storage: runtime.storage,
  };
}

/** @internal */
export function emptyMerge(): EmbeddedDevtoolsMerge {
  return mergeView([]);
}

function emptyClientSnapshot(): DevtoolsClientSnapshot {
  return {
    runnerId: "unknown",
    closed: false,
    operations: [],
    queries: [],
    uploads: [],
  };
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
