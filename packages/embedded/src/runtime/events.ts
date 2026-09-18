export type EmbeddedOperationKind = "query" | "mutation" | "action" | "upload" | "devtools";

export type EmbeddedOperationPhase = "start" | "finish";

export type EmbeddedSpanPhase = "start" | "finish";

export interface EmbeddedMutationTiming {
  argsEncodeMs: number;
  batchMs: number;
  beginMs: number;
  commitMs: number;
  handlerMs: number;
  mutationId: boolean;
  notifyMs: number;
  prepareMs: number;
  resultEncodeMs: number;
  totalMs: number;
}

export type EmbeddedRemoteStatus =
  | "starting"
  | "started"
  | "connected"
  | "tick"
  | "idle"
  | "offline"
  | "error"
  | "closed";

export type EmbeddedRuntimePhase =
  | "opfs-register"
  | "wasm-load"
  | "store-open"
  | "store-setup"
  | "store-wal-write"
  | "remote-attach"
  | "ready";

export type EmbeddedRuntimeDegradation =
  | "deployment-mismatch"
  | "opfs-acquire-retry"
  | "opfs-acquire-reclaimed"
  | "temporary-storage"
  | "slow-open"
  | "corrupt"
  | "failed";

export interface EmbeddedDataWrite {
  id: string;
  row: Record<string, unknown>;
  table: string;
}

export interface EmbeddedDataDelete {
  id: string;
  table: string;
}

export interface EmbeddedOperationEvent {
  args?: unknown;
  at: number;
  durationMs?: number;
  error?: string;
  id: number;
  kind: EmbeddedOperationKind;
  name: string;
  phase: EmbeddedOperationPhase;
  result?: unknown;
  resultSize?: number;
  status: "pending" | "success" | "error";
  timing?: EmbeddedMutationTiming;
  type: "operation";
}

export interface EmbeddedSpanEvent {
  at: number;
  durationMs?: number;
  error?: string;
  id: string;
  name: string;
  phase: EmbeddedSpanPhase;
  type: "span";
}

export interface EmbeddedDataEvent {
  at: number;
  changedTables: string[];
  commitSeq?: number;
  deletes: EmbeddedDataDelete[];
  source?: "local" | "remote" | "cache";
  type: "data";
  docWrites: EmbeddedDataWrite[];
}

export interface EmbeddedStorageEvent {
  at: number;
  deletes: EmbeddedDataDelete[];
  type: "storage";
  docWrites: EmbeddedDataWrite[];
}

export interface EmbeddedRemoteEvent {
  at: number;
  attempt: number;
  wakeCount?: number;
  localProgressWakeCount?: number;
  leaderFence?: string;
  incarnation?: string;
  generation?: number;
  durationMs?: number;
  error?: string;
  foreground?: {
    actorQueueDepth: number;
    actorQueueMs: number;
  };
  nextRunAt?: number;
  status: EmbeddedRemoteStatus;
  sequence?: number;
  tick?: {
    connected?: boolean;
    changedTables: string[];
    changedResults?: string[];
    rowsApplied: number;
    pullDiagnostics?: number;
    pullError?: string;
    pushError?: string;
    pullAttempted: number;
    pullChangesApplied?: number;
    pullSnapshots?: number;
    /**
     * Settlements accepted this turn. A push dispatched on an earlier turn can settle here, so a
     * tick may accept more than it attempts.
     */
    pushAccepted: number;
    pushAttempted: number;
    pushConflicts: number;
    pushRebases: number;
    received: number;
    reconnected: boolean;
    pushed: number;
    pushFailed: number;
    retainedRevisions: number;
    sent: number;
    storeJobs: number;
    storeWrites?: number;
    storeWaitMs?: number;
    turnMs?: number;
    pushHostedMsMax?: number;
    receiveMs?: number;
    settleMs?: number;
    dispatchMs?: number;
    planMs?: number;
    pageWriteMs?: number;
    hostedWaitMs?: number;
    pending?: {
      inflight: number;
      mutations: number;
      scope: number;
      settlements: number;
      uploads: number;
    };
  };
  type: "remote";
  storageBindingId?: string;
}

export interface EmbeddedRuntimeEvent {
  at: number;
  attempt?: number;
  error?: string;
  degradation?: EmbeddedRuntimeDegradation;
  phase?: EmbeddedRuntimePhase;
  type: "runtime";
  waitedMs?: number;
}

export interface EmbeddedConflict {
  id: string;
  revId: string;
  table: string;
}

export interface EmbeddedConflictEvent {
  at: number;
  conflicts: EmbeddedConflict[];
  type: "conflict";
}

export interface EmbeddedSchedulerEvent {
  at: number;
  deletes: EmbeddedDataDelete[];
  type: "scheduler";
  docWrites: EmbeddedDataWrite[];
}

export type DiagnosticEvent =
  | EmbeddedConflictEvent
  | EmbeddedDataEvent
  | EmbeddedOperationEvent
  | EmbeddedRemoteEvent
  | EmbeddedRuntimeEvent
  | EmbeddedSchedulerEvent
  | EmbeddedSpanEvent
  | EmbeddedStorageEvent;

export type DiagnosticEventListener = (event: DiagnosticEvent) => void;
