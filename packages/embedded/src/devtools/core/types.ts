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

export type EmbeddedDevtoolsView =
  | "activity"
  | "crdt"
  | "data"
  | "functions"
  | "replication"
  | "scheduler"
  | "storage";

export type EmbeddedDevtoolsOperation = DevtoolsOperation;

export type EmbeddedDevtoolsQuery = DevtoolsQuery;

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

export type EmbeddedDevtoolsTable = RunnerDevtoolsTable;

export type EmbeddedDevtoolsRows = RunnerDevtoolsRows;

export type EmbeddedDevtoolsSchemaTable = RunnerDevtoolsSchemaTable;

export interface EmbeddedDevtoolsStorage {
  dirtyHeads: RunnerDevtoolsStorage["dirtyHeads"];
  files: Record<string, unknown>[];
  idMappings: Record<string, unknown>[];
  projections: Record<string, unknown>[];
  uploads: Record<string, unknown>[];
}

export interface EmbeddedDevtoolsScheduler {
  jobs: ScheduledJob[];
}

export type EmbeddedDevtoolsFunction = RunnerDevtoolsFunction;

export interface EmbeddedDevtoolsRuntime {
  clientId: string;
  closed: boolean;
  error: string | null;
  role: string;
  status: "error" | "loading" | "ready";
  tableCount: number;
}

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

export interface EmbeddedDevtoolsRunFunctionInput {
  args: Record<string, unknown>;
  path: string;
}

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
  subscribe(view: EmbeddedDevtoolsView, callback: () => void): () => void;
}

export function emptySnapshot(): EmbeddedDevtoolsSnapshot {
  return mergeSnapshots(
    emptyClientSnapshot(),
    emptyRuntimeSnapshot(),
    emptyCrdt(),
    emptyReplication(),
    "loading",
  );
}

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
