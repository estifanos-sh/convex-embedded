/// <reference lib="dom" />

import { createEffect, createMemo, createSignal, For, Show } from "solid-js";
import { render } from "solid-js/web";

import type { DevtoolsSource } from "../../core/source";

import type {
  EmbeddedDevtoolsReplicationAlert,
  EmbeddedDevtoolsReplicationEvent,
  EmbeddedDevtoolsPerformance,
  EmbeddedDevtoolsReplicationTotals,
} from "../../core/types";
import { conflicts, count, tick, type EmbeddedDevtoolsConflict } from "../../core/replication";
import type { Span } from "../../../runtime/trace";
import { copyButton } from "../components";
import { badge, time } from "../dom";
import { jsonViewer } from "../json";
import { accessor } from "../solid";
import type { Tab } from "../tab";

const FILTERS = ["all", "ticks", "errors"] as const;
type Filter = (typeof FILTERS)[number];

export class ReplicationTab implements Tab {
  readonly id = "replication";
  readonly label = "Replication";
  private stop: (() => void) | undefined;

  constructor(private readonly source: DevtoolsSource) {}

  open(host: HTMLElement): void {
    this.stop = render(() => this.view(), host);
  }

  close(): void {
    this.stop?.();
    this.stop = undefined;
  }

  private view() {
    const { source } = this;
    const snapshot = accessor(source.views.replication);
    const [filter, setFilter] = createSignal<Filter>("all");
    const [selected, setSelected] = createSignal(0);
    const replication = createMemo(() => snapshot().replication);
    const events = createMemo(() => {
      const all = replication().events;
      if (filter() === "ticks") return all.filter((event) => tick(event.span));
      if (filter() === "errors") return all.filter((event) => troubled(event.span));
      return all;
    });
    const event = createMemo(() => events().find((entry) => entry.ordinal === selected()));

    createEffect(() => {
      if (!events().some((entry) => entry.ordinal === selected())) {
        setSelected(events()[0]?.ordinal ?? 0);
      }
    });

    return (
      <section class="ce-page">
        <div class="ce-toolbar">
          <div class="ce-segmented">
            <For each={FILTERS}>
              {(item) => (
                <button
                  class="ce-segment"
                  data-active={item === filter()}
                  type="button"
                  onClick={() => setFilter(item)}
                >
                  {item} {counted(item, replication().events)}
                </button>
              )}
            </For>
          </div>
          <div class="ce-toolbar-spacer" />
          <span class="ce-status">
            {badge(
              snapshot().connection.replication.status,
              connectionTone(snapshot().connection.replication.status),
            )}{" "}
            {replication().totals.ticks} tick{replication().totals.ticks === 1 ? "" : "s"} retained
          </span>
        </div>
        <Show when={replication().alerts.length > 0}>
          <div class="ce-alerts">
            <For each={replication().alerts}>{(alert) => <Alert alert={alert} />}</For>
          </div>
        </Show>
        <Totals totals={replication().totals} />
        <PerformanceTotals performance={snapshot().performance} />
        <div class="ce-page-body">
          <div class="ce-admin-grid" data-detail={Boolean(event())}>
            <main class="ce-admin-main">
              <Show
                when={events().length > 0}
                fallback={
                  <div class="ce-empty-state">
                    No remote replication spans yet. Replication may be disabled for this client.
                  </div>
                }
              >
                <TickTable events={events()} selected={selected()} onSelect={setSelected} />
              </Show>
            </main>
            <Show when={event()}>
              {(entry) => (
                <aside class="ce-admin-detail">
                  <EventDetail span={entry().span} />
                </aside>
              )}
            </Show>
          </div>
        </div>
        <Show when={replication().conflicts.length > 0}>
          <ConflictStrip conflicts={replication().conflicts} />
        </Show>
      </section>
    );
  }
}

/** A tick that carried no progress and no failure is noise; both halves of trouble count here. */
function troubled(span: Span): boolean {
  if (span.error !== undefined) return true;
  if (!tick(span)) return false;
  return (
    count(span.attributes, "push.failed") > 0 ||
    count(span.attributes, "push.conflicts") > 0 ||
    count(span.attributes, "push.rebases") > 0 ||
    count(span.attributes, "pull.diagnostics") > 0 ||
    conflicts(span).length > 0
  );
}

function counted(filter: Filter, events: readonly EmbeddedDevtoolsReplicationEvent[]): number {
  if (filter === "ticks") return events.filter((event) => tick(event.span)).length;
  if (filter === "errors") return events.filter((event) => troubled(event.span)).length;
  return events.length;
}

function Alert(props: { alert: EmbeddedDevtoolsReplicationAlert }) {
  return (
    <div class="ce-alert" data-severity={props.alert.severity} data-kind={props.alert.kind}>
      <div class="ce-alert-head">
        <strong>{props.alert.title}</strong>
        <span>{time(props.alert.at)}</span>
      </div>
      <Show when={props.alert.detail}>{(detail) => <p class="ce-alert-body">{detail()}</p>}</Show>
    </div>
  );
}

const counters: Array<[label: string, key: keyof EmbeddedDevtoolsReplicationTotals]> = [
  ["Push attempted", "push.attempted"],
  ["Push accepted", "push.accepted"],
  ["Push failed", "push.failed"],
  ["Push rebases", "push.rebases"],
  ["Push conflicts", "push.conflicts"],
  ["Pull attempted", "pull.attempted"],
  ["Pull applied", "pull.changes"],
  ["Pull snapshots", "pull.snapshots"],
  ["Rows applied", "rows_applied"],
  ["Store jobs", "store.jobs"],
  ["Store writes", "store.writes"],
  ["Store wait ms", "store.wait_ms"],
  ["Turn ms", "turn_ms"],
  ["Receive ms", "receive_ms"],
  ["Settle ms", "settle_ms"],
  ["Dispatch ms", "dispatch_ms"],
  ["Plan ms", "plan_ms"],
  ["Page write ms", "page_write_ms"],
  ["Hosted wait ms", "hosted.wait_ms"],
  ["Push RTT max ms", "hosted.push_ms_max"],
  ["Retained revisions", "conflicts"],
];

function Totals(props: { totals: EmbeddedDevtoolsReplicationTotals }) {
  return (
    <div class="ce-metrics">
      <For each={counters}>
        {([label, key]) => (
          <div
            class="ce-metric"
            data-alarm={key === "conflicts" && props.totals[key] > 0}
            data-warn={(key === "push.failed" || key === "push.rebases") && props.totals[key] > 0}
          >
            <span>{label}</span>
            <strong>{props.totals[key]}</strong>
          </div>
        )}
      </For>
    </div>
  );
}

function PerformanceTotals(props: { performance: EmbeddedDevtoolsPerformance }) {
  const performance = createMemo(() => props.performance);
  return (
    <For each={performance().buckets}>
      {(bucket, index) => (
        <section
          class="ce-metrics"
          data-performance-bucket={index() === 0 ? "current" : "previous"}
        >
          <div class="ce-metric ce-metric-wide">
            <span>
              {index() === 0 ? "Current 60-second bucket" : `Previous ${index()} 60-second bucket`}
            </span>
            <strong>Start: {time(bucket.startedAt)}</strong>
          </div>
          <PerformanceMetric label="Wake requests" value={String(bucket.wakeRequests)} />
          <PerformanceMetric
            label="Remote ticks (count / transport-only count)"
            value={`${bucket.ticks} / ${bucket.transportOnlyTicks}`}
          />
          <PerformanceMetric
            label="Queue depth (max / last; items)"
            value={`${bucket.queueDepthMax} / ${bucket.queueDepthLast}`}
          />
          <PerformanceMetric
            label="Mutations (count / error count)"
            value={`${bucket.mutationCount} / ${bucket.mutationErrors}`}
          />
          <PerformanceMetric
            label="Mutation duration (sum / max; ms)"
            value={`${bucket.mutationDurationSumMs} / ${bucket.mutationDurationMaxMs}`}
          />
        </section>
      )}
    </For>
  );
}

function PerformanceMetric(props: { label: string; value: string }) {
  return (
    <div class="ce-metric">
      <span>{props.label}</span>
      <strong>{props.value}</strong>
    </div>
  );
}

function TickTable(props: {
  events: readonly EmbeddedDevtoolsReplicationEvent[];
  onSelect: (ordinal: number) => void;
  selected: number;
}) {
  return (
    <table class="ce-table ce-data-table">
      <thead>
        <tr>
          <For
            each={[
              "At",
              "Span",
              "Push a/acc/fail",
              "Rebase",
              "Conflict",
              "Retained",
              "Pull a/snap",
              "Rows",
              "Pending m/i/u",
              "Detail",
            ]}
          >
            {(heading) => <th>{heading}</th>}
          </For>
        </tr>
      </thead>
      <tbody>
        <For each={props.events}>
          {(event) => {
            const span = event.span;
            const a = span.attributes;
            const ticked = tick(span);
            const retained = conflicts(span).length;
            return (
              <tr
                class="ce-row"
                data-active={event.ordinal === props.selected}
                data-alarm={retained > 0}
                onClick={() => props.onSelect(event.ordinal)}
              >
                <td>{time(span.start)}</td>
                <td>{badge(span.name.slice("remote.".length), tone(span))}</td>
                <td>
                  {ticked
                    ? `${count(a, "push.attempted")}/${count(a, "push.accepted")}/${count(a, "push.failed")}`
                    : ""}
                </td>
                <td>{cell(ticked, count(a, "push.rebases"))}</td>
                <td>{cell(ticked, count(a, "push.conflicts"))}</td>
                <td class={retained > 0 ? "ce-cell-alarm" : ""}>{cell(ticked, retained)}</td>
                <td>
                  {ticked ? `${count(a, "pull.attempted")}/${count(a, "pull.snapshots")}` : ""}
                </td>
                <td>{cell(ticked, count(a, "rows_applied"))}</td>
                <td class={count(a, "queued.mutations") > 0 ? "ce-cell-warn" : ""}>
                  {ticked
                    ? `${count(a, "queued.mutations")}/${count(a, "queued.inflight")}/${count(a, "queued.uploads")}`
                    : ""}
                </td>
                <td class={span.error ? "ce-cell-alarm" : "ce-cell-dim"}>{span.error ?? ""}</td>
              </tr>
            );
          }}
        </For>
      </tbody>
    </table>
  );
}

/** A zero is meaningful telemetry on a tick; render it rather than blanking the cell. */
function cell(ticked: boolean, value: number): string {
  return ticked ? String(value) : "";
}

function tone(span: Span): string {
  if (span.error !== undefined) return "error";
  if (span.end === undefined) return "pending";
  return span.name === "remote.retry" ? "neutral" : "success";
}

function connectionTone(status: string): string {
  if (status === "online") return "success";
  if (status === "error") return "error";
  if (status === "offline" || status === "closed" || status === "disabled") return "neutral";
  return "pending";
}

function EventDetail(props: { span: Span }) {
  return (
    <div>
      <div class="ce-detail-head">
        <span>{props.span.name}</span>
        <code>{time(props.span.start)}</code>
        <div>{copyButton("Copy span", JSON.stringify(props.span, null, 2))}</div>
      </div>
      <Show when={props.span.error}>
        {(error) => <div class="ce-section ce-error">{error()}</div>}
      </Show>
      <div class="ce-section">{jsonViewer(props.span)}</div>
    </div>
  );
}

function ConflictStrip(props: { conflicts: readonly EmbeddedDevtoolsConflict[] }) {
  return (
    <div class="ce-section ce-conflicts">
      <h3>Retained revisions</h3>
      <table class="ce-table ce-data-table">
        <thead>
          <tr>
            <For each={["At", "Table", "Row", "Revision"]}>{(heading) => <th>{heading}</th>}</For>
          </tr>
        </thead>
        <tbody>
          <For each={props.conflicts}>
            {(conflict) => (
              <tr>
                <td>{time(conflict.at)}</td>
                <td>{conflict.table}</td>
                <td>{conflict.id}</td>
                <td>{conflict.rev}</td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
    </div>
  );
}
