import type { DiagnosticEvent, EmbeddedConflictEvent } from "./events";
import type { Runner } from "./runner";
import type { RemotePending, RemoteReroot, RemoteTick } from "../storage/types";
import { getTimerTime } from "../lib/time";

export const REMOTE_PULL_DIAGNOSTIC_ERROR =
  "Remote pull result could not be applied. Replication is blocked until the authoritative result changes.";

export function consumeRemoteTick(
  tick: RemoteTick,
  runner: Runner,
  emit: (event: DiagnosticEvent) => void,
): void {
  if (tick.settlements.length) {
    runner.field?.settled(tick.settlements.some((settlement) => settlement.outcome !== "applied"));
  }
  const changedTables = remoteTickTables(tick);
  if (changedTables.length) runner.invalidate(changedTables, "remote");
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

export function remoteTickHasLiveness(tick: RemoteTick): boolean {
  return (
    tick.received > 0 ||
    tick.pullSnapshots > 0 ||
    tick.rowsApplied > 0 ||
    tick.pullChangesApplied > 0 ||
    tick.pushAccepted > 0 ||
    tick.settlements.length > 0 ||
    tick.changedResults.length > 0 ||
    tick.retainedRevisions.length > 0 ||
    tick.connected !== undefined ||
    tick.reconnected
  );
}

export function remotePendingOwesPull(
  pending: RemotePending | undefined,
  diagnostic: string | undefined,
): boolean {
  return diagnostic === undefined && (pending?.scope ?? 0) > 0;
}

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
