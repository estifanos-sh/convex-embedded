/**
 * Retained replication telemetry for the devtools Replication tab.
 *
 * The runtime emits `type: "remote"` diagnostics continuously and keeps no history; a panel that
 * only rendered the latest event would show the steady state and hide every transition worth
 * debugging. This module retains a bounded window of those events and derives the states that
 * actually diagnose a replication defect.
 *
 * @packageDocumentation
 */
import type {
  EmbeddedConflict,
  EmbeddedConflictEvent,
  EmbeddedRemoteEvent,
  EmbeddedRemoteStatus,
} from "../../runtime/events";

/** Per-tick counters carried by a remote event. @public */
export type EmbeddedDevtoolsReplicationTick = NonNullable<EmbeddedRemoteEvent["tick"]>;

/** One retained remote replication event. @public */
export interface EmbeddedDevtoolsReplicationEvent {
  at: number;
  attempt: number;
  durationMs?: number;
  error?: string;
  generation?: number;
  incarnation?: string;
  leaderFence?: string;
  nextRunAt?: number;
  /** Monotonic devtools-local ordinal; the runtime `sequence` resets per generation. */
  ordinal: number;
  sequence?: number;
  status: EmbeddedRemoteStatus;
  storageBindingId?: string;
  tick?: EmbeddedDevtoolsReplicationTick;
}

/** Tick counters summed across the retained window. @public */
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
  receiptsPushed: number;
  retainedRevisions: number;
  rowsApplied: number;
  sent: number;
  storeJobs: number;
  ticks: number;
}

/** A diagnosed replication state, not a raw counter. @public */
export type EmbeddedDevtoolsReplicationAlertKind =
  | "push-accepted-then-failed"
  | "push-rebasing"
  | "retained-revisions"
  | "pending-pinned"
  | "pull-blocked"
  | "remote-error";

/** One diagnosed replication state derived from the retained window. @public */
export interface EmbeddedDevtoolsReplicationAlert {
  /** When the evidence for this alert was last observed. */
  at: number;
  /** Supporting count: retained revisions, rebases, pinned mutations, or pinned tick runs. */
  count: number;
  /** Verbatim error text the event carried, when it carried one. */
  detail?: string;
  kind: EmbeddedDevtoolsReplicationAlertKind;
  severity: "alarm" | "warn";
  title: string;
}

/** Replication state rendered by the Replication tab. @public */
export interface EmbeddedDevtoolsReplication {
  alerts: EmbeddedDevtoolsReplicationAlert[];
  /** Retained revisions reported by `conflict` events, newest first. */
  conflicts: Array<EmbeddedConflict & { at: number }>;
  /** Retained remote events, newest first. */
  events: EmbeddedDevtoolsReplicationEvent[];
  /** The most recent event carrying tick counters, if any. */
  latest?: EmbeddedDevtoolsReplicationEvent;
  totals: EmbeddedDevtoolsReplicationTotals;
}

const RETAINED_EVENTS = 200;
const RETAINED_CONFLICTS = 100;
/** A lane is "pinned" once this many consecutive pending reports still carry queued mutations. */
const PINNED_TICKS = 3;

/** Bounded retention over the remote diagnostics channel. @internal */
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

/** Replication state before any remote event has arrived. @internal */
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
    receiptsPushed: 0,
    retainedRevisions: 0,
    rowsApplied: 0,
    sent: 0,
    storeJobs: 0,
    ticks: 0,
  };
}

/** Sum every tick counter across the retained window. @internal */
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
    totals.receiptsPushed += tick.receiptsPushed;
    totals.retainedRevisions += tick.retainedRevisions;
    totals.rowsApplied += tick.rowsApplied;
    totals.sent += tick.sent;
    totals.storeJobs += tick.storeJobs;
  }
  return totals;
}

/**
 * Diagnose the retained window.
 *
 * @remarks
 * `events` is newest-first. Every alert below stands for a defect shape that was read out of raw
 * telemetry dumps by hand before this panel existed; the counters they derive from are individually
 * unalarming, which is exactly why they need naming.
 *
 * @internal
 */
export function replicationAlerts(
  events: readonly EmbeddedDevtoolsReplicationEvent[],
): EmbeddedDevtoolsReplicationAlert[] {
  const alerts: EmbeddedDevtoolsReplicationAlert[] = [];
  const totals = replicationTotals(events);

  // A push the server accepted and a later push that failed is not two independent counters: the
  // accepted work is already durable upstream while the lane behind it is now stalled.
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

  const pinned = pinnedLane(events);
  if (pinned) alerts.push(pinned);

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

  // A newer healthy tick means the driver recovered; only an unrecovered failure is an alert. A
  // pull-diagnostic failure already reported itself above under its own cause.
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

/** A durable mutation lane that never drains across consecutive pending reports. */
function pinnedLane(
  events: readonly EmbeddedDevtoolsReplicationEvent[],
): EmbeddedDevtoolsReplicationAlert | undefined {
  const reports = events.flatMap((event) => {
    const pending = event.tick?.pending;
    return pending === undefined ? [] : [{ at: event.at, pending }];
  });
  if (reports.length < PINNED_TICKS) return undefined;
  let run = 0;
  for (const report of reports) {
    if (report.pending.mutations <= 0) break;
    run += 1;
  }
  if (run < PINNED_TICKS) return undefined;
  const head = reports[0];
  if (!head) return undefined;
  return {
    at: head.at,
    count: head.pending.mutations,
    detail: `${head.pending.mutations} durable mutation${head.pending.mutations === 1 ? "" : "s"} stayed queued across ${run} consecutive ticks. The lane is pinned: nothing behind it can settle.`,
    kind: "pending-pinned",
    severity: "alarm",
    title: "Mutation lane pinned",
  };
}
