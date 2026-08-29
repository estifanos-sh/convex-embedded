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
  RunnerDevtoolsSnapshot,
  RunnerDevtoolsStorage,
  RunnerDevtoolsTable,
} from "../../runtime/runner";
import type { ScheduledJob } from "../../storage/types";
import { CRDT_UNAVAILABLE, type EmbeddedDevtoolsCrdt } from "./crdt";
import { emptyReplication, type EmbeddedDevtoolsReplication } from "./replication";

/** Devtools pane that can emit source updates. @public */
export type EmbeddedDevtoolsView =
  | "activity"
  | "crdt"
  | "data"
  | "functions"
  | "replication"
  | "scheduler"
  | "storage";

/** Client activity entry rendered by the Activity tab. @public */
export type EmbeddedDevtoolsOperation = DevtoolsOperation;

/** Watched query entry rendered by the Activity/Data tabs. @public */
export type EmbeddedDevtoolsQuery = DevtoolsQuery;

/** Upload activity entry rendered by the Storage tab. @public */
export type EmbeddedDevtoolsUpload = DevtoolsUpload;

export type {
  EmbeddedDevtoolsCrdt,
  EmbeddedDevtoolsCrdtField,
  EmbeddedDevtoolsCrdtFold,
} from "./crdt";
export type {
  EmbeddedDevtoolsReplication,
  EmbeddedDevtoolsReplicationAlert,
  EmbeddedDevtoolsReplicationEvent,
  EmbeddedDevtoolsReplicationTotals,
} from "./replication";

/** Table summary rendered by the Data tab sidebar. @public */
export type EmbeddedDevtoolsTable = RunnerDevtoolsTable;

/** Table row page returned by {@link EmbeddedDevtoolsSource.listTableRows}. @public */
export type EmbeddedDevtoolsRows = RunnerDevtoolsRows;

/** Schema table metadata rendered by the Data tab. @public */
export type EmbeddedDevtoolsSchemaTable = RunnerDevtoolsSchemaTable;

/** Storage metadata rendered by the Storage tab. @public */
export interface EmbeddedDevtoolsStorage {
  dirtyHeads: RunnerDevtoolsStorage["dirtyHeads"];
  files: Record<string, unknown>[];
  idMappings: Record<string, unknown>[];
  projections: Record<string, unknown>[];
  uploads: Record<string, unknown>[];
}

/** Scheduler metadata rendered by the Scheduler tab. @public */
export interface EmbeddedDevtoolsScheduler {
  jobs: ScheduledJob[];
}

/** Function metadata rendered by the Functions tab. @public */
export type EmbeddedDevtoolsFunction = RunnerDevtoolsFunction;

/** Runtime metadata included in the devtools snapshot. @public */
export interface EmbeddedDevtoolsRuntime {
  clientId: string;
  closed: boolean;
  error: string | null;
  role: string;
  status: "error" | "loading" | "ready";
  tableCount: number;
}

/** Full devtools snapshot. @public */
export interface EmbeddedDevtoolsSnapshot {
  activity: {
    operations: EmbeddedDevtoolsOperation[];
    queries: EmbeddedDevtoolsQuery[];
    uploads: EmbeddedDevtoolsUpload[];
  };
  crdt: EmbeddedDevtoolsCrdt;
  data: EmbeddedDevtoolsTable[];
  functions: EmbeddedDevtoolsFunction[];
  replication: EmbeddedDevtoolsReplication;
  runtime: EmbeddedDevtoolsRuntime;
  scheduler: EmbeddedDevtoolsScheduler;
  schema: EmbeddedDevtoolsSchemaTable[];
  storage: EmbeddedDevtoolsStorage;
}

/** Function invocation issued from the Functions tab. @public */
export interface EmbeddedDevtoolsRunFunctionInput {
  args: Record<string, unknown>;
  path: string;
}

/** Devtools data/control source. @public */
export interface EmbeddedDevtoolsSource {
  clearActivity(): void;
  clearLocalData(): Promise<void>;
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
  /** Invalidates this view; snapshots are read separately with {@link getSnapshot}. */
  subscribe(view: EmbeddedDevtoolsView, callback: () => void): () => void;
}

/** Empty snapshot used before the runtime has answered. @internal */
export function emptySnapshot(): EmbeddedDevtoolsSnapshot {
  return mergeSnapshots(
    emptyClientSnapshot(),
    emptyRuntimeSnapshot(),
    emptyCrdt(),
    emptyReplication(),
    "loading",
  );
}

/** Merge client-side activity with runtime-backed storage state. @internal */
export function mergeSnapshots(
  client: DevtoolsClientSnapshot,
  runtime: RunnerDevtoolsSnapshot,
  crdt: EmbeddedDevtoolsCrdt,
  replication: EmbeddedDevtoolsReplication,
  status: EmbeddedDevtoolsRuntime["status"] = "ready",
  error: string | null = null,
): EmbeddedDevtoolsSnapshot {
  return {
    activity: {
      operations: client.operations,
      queries: client.queries,
      uploads: client.uploads,
    },
    crdt,
    data: runtime.data,
    functions: runtime.functions,
    replication,
    runtime: {
      clientId: client.clientId,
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

/** Empty CRDT state used before the runtime has answered. @internal */
export function emptyCrdt(): EmbeddedDevtoolsCrdt {
  return { fields: [], folds: [], unavailable: CRDT_UNAVAILABLE };
}

function emptyClientSnapshot(): DevtoolsClientSnapshot {
  return {
    clientId: "unknown",
    closed: false,
    operations: [],
    queries: [],
    uploads: [],
  };
}

function emptyRuntimeSnapshot(): RunnerDevtoolsSnapshot {
  return {
    crdt: [],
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
