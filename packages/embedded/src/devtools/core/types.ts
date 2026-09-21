import type { EmbeddedConnectionState } from "../../runtime/connection";
import type {
  RunnerDevtoolsFunction,
  RunnerDevtoolsSchemaTable,
  RunnerDevtoolsScheduler,
  RunnerDevtoolsStorage,
  RunnerDevtoolsTable,
} from "../../runtime/runner";
import type { Span } from "../../runtime/trace";
import type { EmbeddedDevtoolsMerge } from "./merge";
import type { EmbeddedDevtoolsReplication } from "./replication";
import type { EmbeddedDevtoolsPerformance } from "./performance";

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
export type { EmbeddedDevtoolsPerformance } from "./performance";

export type EmbeddedDevtoolsTable = RunnerDevtoolsTable;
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
  /** Retained spans in arrival order; a span that closes replaces its open copy. */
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
