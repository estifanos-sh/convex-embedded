import { Signal } from "../lib/signal";
import type { Attributes, Span } from "../client/trace";
import type { Panel } from "../../../../docs/spec/runtime/client.yaml";

const RETAINED = 500;

/** {@link Panel} */
export class Spans {
  readonly signal = new Signal<readonly Span[]>([], true);
  private readonly byId = new Map<string, Span>();
  private readonly stop: () => void;

  constructor(trace: { subscribe(listener: (span: Span) => void): () => void }) {
    this.stop = trace.subscribe((span) => {
      this.byId.delete(span.id);
      this.byId.set(span.id, span);
      while (this.byId.size > RETAINED) {
        const oldest = this.byId.keys().next().value;
        if (oldest === undefined) break;
        this.byId.delete(oldest);
      }
      this.signal.write([...this.byId.values()]);
    });
  }

  clear(): void {
    this.byId.clear();
    this.signal.write([]);
  }

  close(): void {
    this.stop();
  }
}

export function count(attributes: Attributes, name: string): number {
  const value = attributes[name];
  return typeof value === "number" ? value : 0;
}

export function text(attributes: Attributes | undefined, name: string): string {
  const value = attributes?.[name];
  return typeof value === "string" ? value : "";
}

export function strings(attributes: Attributes, name: string): string[] {
  const value = attributes[name];
  if (typeof value !== "object" || value === null) return [];
  return value.filter((entry): entry is string => typeof entry === "string");
}

export interface RetainedRevision {
  at: number;
  id: string;
  rev: string;
  table: string;
}

export interface Alert {
  at: number;
  detail?: string;
  kind: string;
  severity: "alarm" | "warn";
  title: string;
}

export function tick(span: Span): boolean {
  return span.name === "remote.tick";
}

/** {@link Panel} */
export function failed(span: Span): string | undefined {
  const { failure } = span;
  if (failure === undefined) return undefined;
  return failure.code === undefined ? failure.message : `${failure.code}: ${failure.message}`;
}

/** {@link Panel} */
export function troubled(span: Span): boolean {
  if (span.failure !== undefined) return true;
  if (!tick(span)) return false;
  return (
    count(span.attributes, "push.failed") > 0 ||
    count(span.attributes, "push.rebases") > 0 ||
    count(span.attributes, "pull.diagnostics") > 0 ||
    retainedRevisions(span).length > 0
  );
}

function sum(ticks: readonly Span[], key: string): number {
  return ticks.reduce((total, span) => total + count(span.attributes, key), 0);
}

export function retainedRevisions(span: Span): RetainedRevision[] {
  return span.events.flatMap((event) => {
    if (event.name !== "retained") return [];
    const table = text(event.attributes, "table");
    const id = text(event.attributes, "id");
    const rev = text(event.attributes, "rev");
    return table && id && rev ? [{ at: event.at, id, rev, table }] : [];
  });
}

/** {@link Panel} */
export function alerts(events: readonly Span[]): Alert[] {
  const found: Alert[] = [];
  const ticks = events.filter(tick);
  const first = (name: string) => ticks.find((span) => count(span.attributes, name) > 0);

  let accepted = false;
  for (const span of [...ticks].reverse()) {
    if (accepted && count(span.attributes, "push.failed") > 0) {
      found.push({
        at: span.start,
        kind: "push-accepted-then-failed",
        severity: "alarm",
        title: "Push accepted, then failed",
        ...(span.failure === undefined ? {} : { detail: failed(span) }),
      });
      break;
    }
    if (count(span.attributes, "push.accepted") > 0) accepted = true;
  }

  const retained = ticks.flatMap(retainedRevisions).length;
  if (retained > 0) {
    found.push({
      at: ticks.find((span) => retainedRevisions(span).length > 0)?.start ?? 0,
      detail:
        "The deployment refused a local edit, which was kept as a rejected revision. The document no longer shows it; read it back through the list helper of revisions(table).",
      kind: "retained-revisions",
      severity: "alarm",
      title:
        retained === 1
          ? "1 refused edit kept as a revision"
          : `${retained} refused edits kept as revisions`,
    });
  }

  const blocked = first("pull.diagnostics");
  if (blocked) {
    found.push({
      at: blocked.start,
      kind: "pull-blocked",
      severity: "alarm",
      title: "Pull permanently blocked",
      ...(blocked.failure === undefined ? {} : { detail: failed(blocked) }),
    });
  }

  const rebases = sum(ticks, "push.rebases");
  if (rebases > 0) {
    found.push({
      at: first("push.rebases")?.start ?? 0,
      detail:
        "The server re-based a replay against a newer authority. Repeated rebases mean the lane is losing races rather than converging.",
      kind: "push-rebasing",
      severity: "warn",
      title: `${rebases} push rebase${rebases === 1 ? "" : "s"}`,
    });
  }

  const failureIndex = events.findIndex(
    (span) => span.failure !== undefined && count(span.attributes, "pull.diagnostics") === 0,
  );
  const healthyIndex = events.findIndex((span) => span.failure === undefined);
  const failure = events[failureIndex];
  if (failure && (healthyIndex < 0 || healthyIndex > failureIndex)) {
    found.push({
      at: failure.start,
      kind: "remote-error",
      severity: "alarm",
      title: "Remote replication error",
      ...(failure.failure === undefined ? {} : { detail: failed(failure) }),
    });
  }
  return found;
}
