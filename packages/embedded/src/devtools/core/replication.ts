import type {
  EmbeddedConflict,
  EmbeddedConflictEvent,
  EmbeddedRemoteEvent,
  EmbeddedRemoteStatus,
} from "../../runtime/events";

/** Counters collected during one hosted-replication tick. */
export type EmbeddedDevtoolsReplicationTick = NonNullable<EmbeddedRemoteEvent["tick"]>;

/** One replication lifecycle event retained by devtools. */
export interface EmbeddedDevtoolsReplicationEvent {
  at: number;
  attempt: number;
  durationMs?: number;
  error?: string;
  wakeCount?: number;
  localProgressWakeCount?: number;
  generation?: number;
  incarnation?: string;
  leaderFence?: string;
  nextRunAt?: number;
  ordinal: number;
  sequence?: number;
  status: EmbeddedRemoteStatus;
  storageBindingId?: string;
  tick?: EmbeddedDevtoolsReplicationTick;
}

/** Aggregate replication counters across retained events. */
export interface EmbeddedDevtoolsReplicationTotals {
  pullAttempted: number;
  pullChangesApplied: number;
  pullDiagnostics: number;
  pullSnapshots: number;
  pushAccepted: number;
  pushAttempted: number;
  pushConflicts: number;
  pushFailed: number;
  pushRebases: number;
  pushed: number;
  received: number;
  retainedRevisions: number;
  rowsApplied: number;
  sent: number;
  storeJobs: number;
  storeWaitMs: number;
  turnMs: number;
  receiveMs: number;
  settleMs: number;
  dispatchMs: number;
  planMs: number;
  pageWriteMs: number;
  hostedWaitMs: number;
  pushHostedMsMax: number;
  ticks: number;
}

/** Classification for a replication condition requiring operator attention. */
export type EmbeddedDevtoolsReplicationAlertKind =
  | "push-accepted-then-failed"
  | "push-rebasing"
  | "retained-revisions"
  | "pull-blocked"
  | "remote-error";

/** Actionable replication condition presented by devtools. */
export interface EmbeddedDevtoolsReplicationAlert {
  at: number;
  count: number;
  detail?: string;
  kind: EmbeddedDevtoolsReplicationAlertKind;
  severity: "alarm" | "warn";
  title: string;
}

/** Replication history, totals, conflicts, and derived alerts for devtools. */
export interface EmbeddedDevtoolsReplication {
  alerts: EmbeddedDevtoolsReplicationAlert[];
  conflicts: Array<EmbeddedConflict & { at: number }>;
  events: EmbeddedDevtoolsReplicationEvent[];
  latest?: EmbeddedDevtoolsReplicationEvent;
  totals: EmbeddedDevtoolsReplicationTotals;
}

const RETAINED_EVENTS = 200;
const RETAINED_CONFLICTS = 100;

/** @internal */
export class ReplicationLog {
  private readonly events: EmbeddedDevtoolsReplicationEvent[] = [];
  private readonly conflicts: Array<EmbeddedConflict & { at: number }> = [];
  private ordinal = 0;
  private view: EmbeddedDevtoolsReplication | undefined;

  record(event: EmbeddedRemoteEvent): void {
    this.events.unshift({
      at: event.at,
      attempt: event.attempt,
      ordinal: ++this.ordinal,
      status: event.status,
      ...(event.durationMs === undefined ? {} : { durationMs: event.durationMs }),
      ...(event.error === undefined ? {} : { error: event.error }),
      ...(event.wakeCount === undefined ? {} : { wakeCount: event.wakeCount }),
      ...(event.localProgressWakeCount === undefined
        ? {}
        : { localProgressWakeCount: event.localProgressWakeCount }),
      ...(event.generation === undefined ? {} : { generation: event.generation }),
      ...(event.incarnation === undefined ? {} : { incarnation: event.incarnation }),
      ...(event.leaderFence === undefined ? {} : { leaderFence: event.leaderFence }),
      ...(event.nextRunAt === undefined ? {} : { nextRunAt: event.nextRunAt }),
      ...(event.sequence === undefined ? {} : { sequence: event.sequence }),
      ...(event.storageBindingId === undefined ? {} : { storageBindingId: event.storageBindingId }),
      ...(event.tick === undefined ? {} : { tick: event.tick }),
    });
    this.events.length = Math.min(this.events.length, RETAINED_EVENTS);
    this.view = undefined;
  }

  recordConflict(event: EmbeddedConflictEvent): void {
    for (const conflict of event.conflicts) this.conflicts.unshift({ ...conflict, at: event.at });
    this.conflicts.length = Math.min(this.conflicts.length, RETAINED_CONFLICTS);
    this.view = undefined;
  }

  clear(): void {
    this.events.length = 0;
    this.conflicts.length = 0;
    this.view = undefined;
  }

  read(): EmbeddedDevtoolsReplication {
    this.view ??= {
      alerts: replicationAlerts(this.events),
      conflicts: [...this.conflicts],
      events: [...this.events],
      totals: replicationTotals(this.events),
      ...(this.events[0] === undefined ? {} : { latest: this.events[0] }),
    };
    return this.view;
  }
}

/** @internal */
export function emptyReplication(): EmbeddedDevtoolsReplication {
  return { alerts: [], conflicts: [], events: [], totals: emptyTotals() };
}

function emptyTotals(): EmbeddedDevtoolsReplicationTotals {
  return {
    pullAttempted: 0,
    pullChangesApplied: 0,
    pullDiagnostics: 0,
    pullSnapshots: 0,
    pushAccepted: 0,
    pushAttempted: 0,
    pushConflicts: 0,
    pushFailed: 0,
    pushRebases: 0,
    pushed: 0,
    received: 0,
    retainedRevisions: 0,
    rowsApplied: 0,
    sent: 0,
    storeJobs: 0,
    storeWaitMs: 0,
    turnMs: 0,
    receiveMs: 0,
    settleMs: 0,
    dispatchMs: 0,
    planMs: 0,
    pageWriteMs: 0,
    hostedWaitMs: 0,
    pushHostedMsMax: 0,
    ticks: 0,
  };
}

/** @internal */
export function replicationTotals(
  events: readonly EmbeddedDevtoolsReplicationEvent[],
): EmbeddedDevtoolsReplicationTotals {
  const totals = emptyTotals();
  for (const event of events) {
    const tick = event.tick;
    if (!tick) continue;
    totals.ticks += 1;
    totals.pullAttempted += tick.pullAttempted;
    totals.pullChangesApplied += tick.pullChangesApplied ?? 0;
    totals.pullDiagnostics += tick.pullDiagnostics ?? 0;
    totals.pullSnapshots += tick.pullSnapshots ?? 0;
    totals.pushAccepted += tick.pushAccepted;
    totals.pushAttempted += tick.pushAttempted;
    totals.pushConflicts += tick.pushConflicts;
    totals.pushFailed += tick.pushFailed;
    totals.pushRebases += tick.pushRebases;
    totals.pushed += tick.pushed;
    totals.received += tick.received;
    totals.retainedRevisions += tick.retainedRevisions;
    totals.rowsApplied += tick.rowsApplied;
    totals.sent += tick.sent;
    totals.storeJobs += tick.storeJobs;
    totals.storeWaitMs += tick.storeWaitMs ?? 0;
    totals.turnMs += tick.turnMs ?? 0;
    totals.receiveMs += tick.receiveMs ?? 0;
    totals.settleMs += tick.settleMs ?? 0;
    totals.dispatchMs += tick.dispatchMs ?? 0;
    totals.planMs += tick.planMs ?? 0;
    totals.pageWriteMs += tick.pageWriteMs ?? 0;
    totals.hostedWaitMs += tick.hostedWaitMs ?? 0;
    totals.pushHostedMsMax = Math.max(totals.pushHostedMsMax, tick.pushHostedMsMax ?? 0);
  }
  return totals;
}

/** @internal */
export function replicationAlerts(
  events: readonly EmbeddedDevtoolsReplicationEvent[],
): EmbeddedDevtoolsReplicationAlert[] {
  const alerts: EmbeddedDevtoolsReplicationAlert[] = [];
  const totals = replicationTotals(events);

  let accepted = false;
  for (let index = events.length - 1; index >= 0; index -= 1) {
    const event = events[index];
    const tick = event?.tick;
    if (!event || !tick) continue;
    if (accepted && tick.pushFailed > 0) {
      const detail = tick.pushError ?? event.error;
      alerts.push({
        at: event.at,
        count: tick.pushFailed,
        kind: "push-accepted-then-failed",
        severity: "alarm",
        title: "Push accepted, then failed",
        ...(detail === undefined ? {} : { detail }),
      });
      break;
    }
    if (tick.pushAccepted > 0) accepted = true;
  }

  if (totals.retainedRevisions > 0) {
    const at = events.find((event) => (event.tick?.retainedRevisions ?? 0) > 0)?.at ?? 0;
    alerts.push({
      at,
      count: totals.retainedRevisions,
      detail:
        "A local edit lost its compare-and-swap and was demoted to a retained revision. The document no longer shows it; read it back through rev.list.",
      kind: "retained-revisions",
      severity: "alarm",
      title:
        totals.retainedRevisions === 1
          ? "1 local edit demoted to a revision"
          : `${totals.retainedRevisions} local edits demoted to revisions`,
    });
  }

  if (totals.pullDiagnostics > 0) {
    const blocked = events.find((event) => (event.tick?.pullDiagnostics ?? 0) > 0);
    alerts.push({
      at: blocked?.at ?? 0,
      count: totals.pullDiagnostics,
      kind: "pull-blocked",
      severity: "alarm",
      title: "Pull permanently blocked",
      ...(blocked?.tick?.pullError === undefined
        ? blocked?.error === undefined
          ? {}
          : { detail: blocked.error }
        : { detail: blocked.tick.pullError }),
    });
  }

  if (totals.pushRebases > 0) {
    const at = events.find((event) => (event.tick?.pushRebases ?? 0) > 0)?.at ?? 0;
    alerts.push({
      at,
      count: totals.pushRebases,
      detail:
        "The server re-based a replay against a newer authority. Repeated rebases mean the lane is losing races rather than converging.",
      kind: "push-rebasing",
      severity: "warn",
      title: `${totals.pushRebases} push rebase${totals.pushRebases === 1 ? "" : "s"}`,
    });
  }

  const failureIndex = events.findIndex(
    (event) => event.status === "error" && (event.tick?.pullDiagnostics ?? 0) === 0,
  );
  const healthyIndex = events.findIndex(
    (event) => event.status === "tick" || event.status === "connected" || event.status === "idle",
  );
  const failure = failureIndex < 0 ? undefined : events[failureIndex];
  if (failure && (healthyIndex < 0 || healthyIndex > failureIndex)) {
    alerts.push({
      at: failure.at,
      count: failure.attempt,
      kind: "remote-error",
      severity: "alarm",
      title: "Remote replication error",
      ...(failure.error === undefined ? {} : { detail: failure.error }),
    });
  }

  return alerts;
}
