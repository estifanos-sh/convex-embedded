import { causeError } from "../lib/error";
import type { RemoteTick } from "../storage/types";
import type { Attributes, Live, Trace } from "./trace";

/** One closed `remote.tick` span for a replication turn the core reported. */
export function describe(trace: Trace, tick: RemoteTick): void {
  const observed = trace.observed;
  const live = trace.open("remote.tick", observed ? attributes(tick) : {});
  if (observed) events(tick, live);
  trace.close(live);
}

function attributes(tick: RemoteTick): Attributes {
  const events = tick.events;
  const diagnostic =
    tick.pullDiagnostics === 0
      ? undefined
      : events.flatMap((event) => (event.kind === "diagnostic" ? [event.cause] : [])).at(-1);
  return {
    // The pull outcome's own error, kept as an attribute: the span itself completed.
    error: diagnostic === undefined ? undefined : causeError(diagnostic).message,
    "pull.attempted": tick.pullAttempted,
    "pull.changes": tick.pullChangesApplied,
    "pull.snapshots": tick.pullSnapshots,
    "pull.diagnostics": tick.pullDiagnostics,
    "push.attempted": tick.pushAttempted,
    "push.accepted": tick.pushAccepted,
    "push.rebases": tick.pushRebases,
    "push.failed": tick.pushFailed,
    "push.error": events.find((event) => event.kind === "pushError")?.cause,
    rows_applied: tick.rowsApplied,
    changed_tables: tick.tables,
    rows_changed: tick.rowsChanged,
    received: tick.received,
    sent: tick.sent,
    pushed: tick.pushed,
    retained_revisions: events.filter((event) => event.kind === "revision").length,
    "store.jobs": tick.storeJobs,
    stale: tick.stale,
    "hosted.push_ms_max": tick.pushHostedMsMax,
    "queued.inflight": tick.pending?.inflight,
    "queued.mutations": tick.pending?.mutations,
    "queued.settlements": tick.pending?.settlements,
    "queued.uploads": tick.pending?.uploads,
    "queued.scope": tick.pending?.scope,
    "queued.paused": tick.pending?.paused ?? undefined,
  };
}

function events(tick: RemoteTick, live: Live): void {
  for (const event of tick.events) {
    switch (event.kind) {
      case "refusal":
        live.event("refused", {
          result: event.refusal.resultCacheKey,
          cause: event.refusal.message,
        });
        break;
      case "revision":
        live.event("retained", {
          table: event.reroot.table,
          id: event.reroot.id,
          rev: event.reroot.revId,
        });
        break;
      case "settlement": {
        const settlement = event.settlement;
        live.event("settled", {
          mutation: settlement.mutationId,
          function: settlement.functionName,
          outcome: settlement.outcome,
          hosted_ms: settlement.hostedMs,
          rows: settlement.rows,
          revisions: settlement.retainedRevisions.map((reroot) => reroot.revId),
          ...(settlement.outcome === "applied"
            ? {}
            : { code: settlement.code, cause: settlement.cause?.message }),
          ...("refusal" in settlement ? { refusal: settlement.refusal } : {}),
        });
        break;
      }
      default:
        break;
    }
  }
}
