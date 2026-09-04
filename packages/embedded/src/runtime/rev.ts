import type { DiagnosticEvent, EmbeddedConflictEvent } from "./events";
import type { Runner } from "./runner";
import type { RemotePending, RemoteReroot, RemoteTick } from "../storage/types";
import { getTimerTime } from "../lib/time";

/** A permanent authoritative result failure blocks convergence until that result changes. */
export const REMOTE_PULL_DIAGNOSTIC_ERROR =
  "Remote pull result could not be applied. Replication is blocked until the authoritative result changes.";

export function consumeRemoteTick(
  tick: RemoteTick,
  runner: Runner,
  emit: (event: DiagnosticEvent) => void,
): void {
  const changedTables = remoteTickTables(tick);
  if (changedTables.length) runner.invalidate(changedTables, "remote");
  // Cut 7 §5: a membership-free result change (scalar/aggregate/transformed) touches no table, so it
  // reruns its table-invisible watch by key — never routed through changedTables.
  if (tick.changedResults.length) runner.rerunResults(tick.changedResults);
  if (tick.retainedRevisions.length) emit(conflictEvent(tick.retainedRevisions));
}

export function remoteTickTables(tick: RemoteTick): string[] {
  return [
    ...new Set([
      ...tick.changedTables,
      ...tick.retainedRevisions.map((revision) => revision.table),
    ]),
  ];
}

/**
 * Whether a completed remote turn is evidence the peer or the store is alive.
 *
 * @remarks
 * Ingress is the primary evidence a peer is alive; a durable commit or a connection transition is
 * evidence the store advanced. Outbound bytes, store jobs, an attempted pull, and the bare fact
 * that the turn resolved are none of those — a turn that keeps returning having done only those is
 * exactly the wedge the pull watchdog exists to catch. This is deliberately not
 * `RemoteTick::has_observable_progress`, which answers whether the application should be told and
 * so excludes `received`.
 *
 * @internal
 */
export function remoteTickHasLiveness(tick: RemoteTick): boolean {
  return (
    tick.received > 0 ||
    tick.pullSnapshots > 0 ||
    tick.rowsApplied > 0 ||
    tick.pullChangesApplied > 0 ||
    tick.pushAccepted > 0 ||
    tick.receiptsPushed > 0 ||
    tick.settlements.length > 0 ||
    tick.changedResults.length > 0 ||
    tick.retainedRevisions.length > 0 ||
    tick.connected !== undefined ||
    tick.reconnected
  );
}

/**
 * Deferred pull work the remote loop still owes itself after a turn returns.
 *
 * @remarks
 * The scope lane is what the actor holds — subscriptions not yet applied plus staged pull pages —
 * and is the same predicate as `has_deferred_pull_work` in the driver. A blocked durable replay is
 * deliberately not this: it owns `pending.mutations`, waits on transport ingress, and driving it
 * from the loop is an unbounded poll. Nor is a parked permanent diagnostic, which the actor holds
 * without re-attempt until the live manifest changes.
 */
export function remotePendingOwesPull(
  pending: RemotePending | undefined,
  diagnostic: string | undefined,
): boolean {
  return diagnostic === undefined && (pending?.scope ?? 0) > 0;
}

/** True only for an authoritative actor snapshot with no durable or in-flight work. */
export function remotePendingIsEmpty(pending: RemotePending | undefined): boolean {
  return (
    pending !== undefined &&
    pending.inflight === 0 &&
    pending.mutations === 0 &&
    pending.scope === 0 &&
    pending.settlements === 0 &&
    pending.uploads === 0
  );
}

function conflictEvent(reroots: RemoteReroot[]): EmbeddedConflictEvent {
  return {
    at: getTimerTime(),
    conflicts: reroots.map((reroot) => ({
      id: reroot.id,
      revId: reroot.revId,
      table: reroot.table,
    })),
    type: "conflict",
  };
}
