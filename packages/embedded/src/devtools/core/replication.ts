import type { Attributes, Span } from "../../runtime/trace";

/** The `remote.tick` counters devtools sums; each is a number attribute on the span. */
export const TICK_COUNTERS = [
  "push.attempted",
  "push.accepted",
  "push.failed",
  "push.rebases",
  "push.conflicts",
  "pull.attempted",
  "pull.changes",
  "pull.snapshots",
  "pull.diagnostics",
  "rows_applied",
  "store.jobs",
  "store.writes",
  "store.wait_ms",
  "turn_ms",
  "receive_ms",
  "settle_ms",
  "dispatch_ms",
  "plan_ms",
  "page_write_ms",
  "hosted.wait_ms",
  "hosted.push_ms_max",
] as const;

export type TickCounter = (typeof TICK_COUNTERS)[number];

/** One retained `remote.*` span with its arrival order. */
export interface EmbeddedDevtoolsReplicationEvent {
  ordinal: number;
  span: Span;
}

export type EmbeddedDevtoolsReplicationTotals = Record<TickCounter | "conflicts" | "ticks", number>;

export type EmbeddedDevtoolsReplicationAlertKind =
  | "push-accepted-then-failed"
  | "push-rebasing"
  | "retained-revisions"
  | "pull-blocked"
  | "remote-error";

export interface EmbeddedDevtoolsReplicationAlert {
  at: number;
  count: number;
  detail?: string;
  kind: EmbeddedDevtoolsReplicationAlertKind;
  severity: "alarm" | "warn";
  title: string;
}

export interface EmbeddedDevtoolsConflict {
  at: number;
  id: string;
  rev: string;
  table: string;
}

/** Replication history, totals, conflicts, and derived alerts for devtools. */
export interface EmbeddedDevtoolsReplication {
  alerts: EmbeddedDevtoolsReplicationAlert[];
  conflicts: EmbeddedDevtoolsConflict[];
  events: EmbeddedDevtoolsReplicationEvent[];
  latest?: EmbeddedDevtoolsReplicationEvent;
  totals: EmbeddedDevtoolsReplicationTotals;
}

const RETAINED_EVENTS = 200;
const RETAINED_CONFLICTS = 100;

export function count(attributes: Attributes, name: string): number {
  const value = attributes[name];
  return typeof value === "number" ? value : 0;
}

export function text(attributes: Attributes | undefined, name: string): string | undefined {
  const value = attributes?.[name];
  return typeof value === "string" ? value : undefined;
}

export function strings(attributes: Attributes, name: string): string[] {
  const value = attributes[name];
  if (typeof value !== "object" || value === null) return [];
  const found: string[] = [];
  for (const entry of value) if (typeof entry === "string") found.push(entry);
  return found;
}

export function tick(span: Span): boolean {
  return span.name === "remote.tick";
}

export function conflicts(span: Span): EmbeddedDevtoolsConflict[] {
  const found: EmbeddedDevtoolsConflict[] = [];
  for (const event of span.events) {
    if (event.name !== "conflict") continue;
    const table = text(event.attributes, "table");
    const id = text(event.attributes, "id");
    const rev = text(event.attributes, "rev");
    if (table !== undefined && id !== undefined && rev !== undefined) {
      found.push({ at: event.at, id, rev, table });
    }
  }
  return found;
}

/** Newest first; a closed `remote.*` span is one event. */
export class ReplicationLog {
  private readonly events: EmbeddedDevtoolsReplicationEvent[] = [];
  private readonly conflicts: EmbeddedDevtoolsConflict[] = [];
  private ordinal = 0;
  private view: EmbeddedDevtoolsReplication | undefined;

  record(span: Span): void {
    this.events.unshift({ ordinal: ++this.ordinal, span });
    this.events.length = Math.min(this.events.length, RETAINED_EVENTS);
    this.conflicts.unshift(...conflicts(span).reverse());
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

export function emptyReplication(): EmbeddedDevtoolsReplication {
  return { alerts: [], conflicts: [], events: [], totals: emptyTotals() };
}

function emptyTotals(): EmbeddedDevtoolsReplicationTotals {
  return {
    "push.attempted": 0,
    "push.accepted": 0,
    "push.failed": 0,
    "push.rebases": 0,
    "push.conflicts": 0,
    "pull.attempted": 0,
    "pull.changes": 0,
    "pull.snapshots": 0,
    "pull.diagnostics": 0,
    rows_applied: 0,
    "store.jobs": 0,
    "store.writes": 0,
    "store.wait_ms": 0,
    turn_ms: 0,
    receive_ms: 0,
    settle_ms: 0,
    dispatch_ms: 0,
    plan_ms: 0,
    page_write_ms: 0,
    "hosted.wait_ms": 0,
    "hosted.push_ms_max": 0,
    conflicts: 0,
    ticks: 0,
  };
}

export function replicationTotals(
  events: readonly EmbeddedDevtoolsReplicationEvent[],
): EmbeddedDevtoolsReplicationTotals {
  const totals = emptyTotals();
  for (const { span } of events) {
    if (!tick(span)) continue;
    totals.ticks += 1;
    totals.conflicts += conflicts(span).length;
    for (const counter of TICK_COUNTERS) {
      totals[counter] =
        counter === "hosted.push_ms_max"
          ? Math.max(totals[counter], count(span.attributes, counter))
          : totals[counter] + count(span.attributes, counter);
    }
  }
  return totals;
}

export function replicationAlerts(
  events: readonly EmbeddedDevtoolsReplicationEvent[],
): EmbeddedDevtoolsReplicationAlert[] {
  const alerts: EmbeddedDevtoolsReplicationAlert[] = [];
  const totals = replicationTotals(events);
  const first = (name: TickCounter) =>
    events.find(({ span }) => tick(span) && count(span.attributes, name) > 0)?.span;

  let accepted = false;
  for (let index = events.length - 1; index >= 0; index -= 1) {
    const span = events[index]?.span;
    if (!span || !tick(span)) continue;
    const failed = count(span.attributes, "push.failed");
    if (accepted && failed > 0) {
      alerts.push({
        at: span.start,
        count: failed,
        kind: "push-accepted-then-failed",
        severity: "alarm",
        title: "Push accepted, then failed",
        ...(span.error === undefined ? {} : { detail: span.error }),
      });
      break;
    }
    if (count(span.attributes, "push.accepted") > 0) accepted = true;
  }

  if (totals.conflicts > 0) {
    alerts.push({
      at: events.find(({ span }) => conflicts(span).length > 0)?.span.start ?? 0,
      count: totals.conflicts,
      detail:
        "A local edit lost its compare-and-swap and was demoted to a retained revision. The document no longer shows it; read it back through rev.list.",
      kind: "retained-revisions",
      severity: "alarm",
      title:
        totals.conflicts === 1
          ? "1 local edit demoted to a revision"
          : `${totals.conflicts} local edits demoted to revisions`,
    });
  }

  if (totals["pull.diagnostics"] > 0) {
    const blocked = first("pull.diagnostics");
    alerts.push({
      at: blocked?.start ?? 0,
      count: totals["pull.diagnostics"],
      kind: "pull-blocked",
      severity: "alarm",
      title: "Pull permanently blocked",
      ...(blocked?.error === undefined ? {} : { detail: blocked.error }),
    });
  }

  if (totals["push.rebases"] > 0) {
    alerts.push({
      at: first("push.rebases")?.start ?? 0,
      count: totals["push.rebases"],
      detail:
        "The server re-based a replay against a newer authority. Repeated rebases mean the lane is losing races rather than converging.",
      kind: "push-rebasing",
      severity: "warn",
      title: `${totals["push.rebases"]} push rebase${totals["push.rebases"] === 1 ? "" : "s"}`,
    });
  }

  const failureIndex = events.findIndex(
    ({ span }) => span.error !== undefined && count(span.attributes, "pull.diagnostics") === 0,
  );
  const healthyIndex = events.findIndex(({ span }) => span.error === undefined);
  const failure = failureIndex < 0 ? undefined : events[failureIndex]?.span;
  if (failure && (healthyIndex < 0 || healthyIndex > failureIndex)) {
    alerts.push({
      at: failure.start,
      count: count(failure.attributes, "attempt"),
      kind: "remote-error",
      severity: "alarm",
      title: "Remote replication error",
      ...(failure.error === undefined ? {} : { detail: failure.error }),
    });
  }

  return alerts;
}
