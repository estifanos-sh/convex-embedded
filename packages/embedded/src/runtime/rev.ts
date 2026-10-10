import type { Runner } from "./runner";
import type {
  ChangedRow,
  RemotePending,
  RemoteQueryRefusal,
  RemoteTick,
  RemoteTickEvent,
} from "../storage/types";

export const REMOTE_PULL_DIAGNOSTIC_ERROR =
  "Remote pull result could not be applied. Replication is blocked until the authoritative result changes.";

/**
 * Applies a tick's events in the order the actor's turns produced them: each run of row changes
 * and retained revisions invalidates once, and each run of result changes and refusals reruns
 * once, so a later run never overtakes an earlier one.
 */
export function consumeRemoteTick(tick: RemoteTick, runner: Runner): void {
  runner.turns.write(runner.turns.get() + 1);
  let tables = new Set<string>();
  let rows: ChangedRow[] = [];
  let keys: string[] = [];
  let refusals: RemoteQueryRefusal[] = [];
  const invalidate = (): void => {
    if (tables.size || rows.length) runner.invalidate([...tables], "remote", rows);
    tables = new Set();
    rows = [];
  };
  const rerun = (): void => {
    if (keys.length || refusals.length) runner.rerun(keys, refusals);
    keys = [];
    refusals = [];
  };
  for (const event of tick.events) {
    switch (event.kind) {
      case "row":
        rerun();
        rows.push(event.row);
        break;
      case "revision":
        rerun();
        tables.add(event.reroot.table);
        break;
      case "result":
        invalidate();
        keys.push(event.key);
        break;
      case "refusal":
        invalidate();
        refusals.push(event.refusal);
        break;
      default:
        break;
    }
  }
  invalidate();
  rerun();
}

/** Whether `tick` carries an event of one of `kinds`. */
function carries(tick: RemoteTick, kinds: readonly RemoteTickEvent["kind"][]): boolean {
  return tick.events.some((event) => kinds.includes(event.kind));
}

export function remoteTickChangesStore(tick: RemoteTick): boolean {
  return (
    tick.pullSnapshots > 0 ||
    tick.pullChangesApplied > 0 ||
    tick.rowsApplied > 0 ||
    tick.pushAccepted > 0 ||
    tick.pushed > 0 ||
    carries(tick, ["settlement", "result", "refusal", "revision"])
  );
}

export function remoteTickHasLiveness(tick: RemoteTick): boolean {
  return (
    tick.received > 0 ||
    tick.pullSnapshots > 0 ||
    tick.rowsApplied > 0 ||
    tick.pullChangesApplied > 0 ||
    tick.pushAccepted > 0 ||
    carries(tick, ["settlement", "result", "revision"]) ||
    tick.connected !== undefined ||
    tick.reconnected
  );
}

/** The diagnostics `tick` reports, in order, those a later turn already cleared included. */
export function remoteDiagnostics(tick: RemoteTick): string[] {
  return tick.events.flatMap((event) => (event.kind === "diagnostic" ? [event.error] : []));
}

/** The diagnostic the latest turn of `tick` holds the connection in, if any. */
export function remotePullError(tick: RemoteTick): string | undefined {
  if (tick.pullDiagnostics === 0) return undefined;
  return remoteDiagnostics(tick).at(-1) ?? REMOTE_PULL_DIAGNOSTIC_ERROR;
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
