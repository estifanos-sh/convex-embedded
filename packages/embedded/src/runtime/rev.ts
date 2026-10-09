import type { Runner } from "./runner";
import type { RemotePending, RemoteTick } from "../storage/types";

export const REMOTE_PULL_DIAGNOSTIC_ERROR =
  "Remote pull result could not be applied. Replication is blocked until the authoritative result changes.";

export function consumeRemoteTick(tick: RemoteTick, runner: Runner): void {
  runner.turns.write(runner.turns.get() + 1);
  const revised = tick.retainedRevisions.map((revision) => revision.table);
  if (revised.length || tick.changedRows.length)
    runner.invalidate([...new Set(revised)], "remote", tick.changedRows);
  if (tick.changedResults.length || tick.refusals.length) {
    runner.rerun(tick.changedResults, tick.refusals);
  }
}

export function remoteTickTables(tick: RemoteTick): string[] {
  return [
    ...new Set([
      ...tick.changedRows.map((row) => row.table),
      ...tick.retainedRevisions.map((revision) => revision.table),
    ]),
  ];
}

export function remoteTickChangesStore(tick: RemoteTick): boolean {
  return (
    tick.pullSnapshots > 0 ||
    tick.pullChangesApplied > 0 ||
    tick.rowsApplied > 0 ||
    tick.pushAccepted > 0 ||
    tick.pushed > 0 ||
    tick.settlements.length > 0 ||
    tick.changedResults.length > 0 ||
    tick.refusals.length > 0 ||
    tick.retainedRevisions.length > 0
  );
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

export function remotePendingOwesPull(pending: RemotePending | undefined): boolean {
  return (pending?.scope ?? 0) > 0;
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
