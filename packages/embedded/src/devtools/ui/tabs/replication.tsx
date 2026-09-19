/// <reference lib="dom" />

import { createEffect, createMemo, createSignal, For, Show } from "solid-js";

import type {
  EmbeddedDevtoolsReplicationAlert,
  EmbeddedDevtoolsReplicationEvent,
  EmbeddedDevtoolsPerformance,
  EmbeddedDevtoolsReplicationTotals,
  EmbeddedDevtoolsSource,
} from "../../core/types";
import { copyButton } from "../components";
import { badge, time } from "../dom";
import { jsonViewer } from "../json";
import { createViewSnapshot } from "../signal";

const FILTERS = ["all", "ticks", "errors"] as const;
type Filter = (typeof FILTERS)[number];

export function ReplicationTab(props: { source: EmbeddedDevtoolsSource }) {
  const snapshot = createViewSnapshot(props.source, "replication");
  const [filter, setFilter] = createSignal<Filter>("all");
  const [selected, setSelected] = createSignal(0);
  const replication = createMemo(() => snapshot().replication);
  const events = createMemo(() => {
    const all = replication().events;
    if (filter() === "ticks") return all.filter((event) => event.tick !== undefined);
    if (filter() === "errors") return all.filter((event) => troubled(event));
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
                {item} {count(item, replication().events)}
              </button>
            )}
          </For>
        </div>
        <div class="ce-toolbar-spacer" />
        <span class="ce-status">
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
                  No remote replication events yet. Replication may be disabled for this client.
                </div>
              }
            >
              <TickTable events={events()} selected={selected()} onSelect={setSelected} />
            </Show>
          </main>
          <Show when={event()}>
            {(entry) => (
              <aside class="ce-admin-detail">
                <EventDetail event={entry()} />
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

/** A tick that carried no progress and no failure is noise; both halves of trouble count here. */
function troubled(event: EmbeddedDevtoolsReplicationEvent): boolean {
  if (event.status === "error" || event.error !== undefined) return true;
  const tick = event.tick;
  if (!tick) return false;
  return (
    tick.pushFailed > 0 ||
    tick.pushConflicts > 0 ||
    tick.pushRebases > 0 ||
    tick.retainedRevisions > 0 ||
    (tick.pullDiagnostics ?? 0) > 0
  );
}

function count(filter: Filter, events: readonly EmbeddedDevtoolsReplicationEvent[]): number {
  if (filter === "ticks") return events.filter((event) => event.tick !== undefined).length;
  if (filter === "errors") return events.filter((event) => troubled(event)).length;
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
  ["Push attempted", "pushAttempted"],
  ["Push accepted", "pushAccepted"],
  ["Push failed", "pushFailed"],
  ["Push rebases", "pushRebases"],
  ["Push conflicts", "pushConflicts"],
  ["Pushed", "pushed"],
  ["Pull attempted", "pullAttempted"],
  ["Pull applied", "pullChangesApplied"],
  ["Pull snapshots", "pullSnapshots"],
  ["Rows applied", "rowsApplied"],
  ["Sent", "sent"],
  ["Received", "received"],
  ["Store jobs", "storeJobs"],
  ["Store wait ms", "storeWaitMs"],
  ["Turn ms", "turnMs"],
  ["Receive ms", "receiveMs"],
  ["Settle ms", "settleMs"],
  ["Dispatch ms", "dispatchMs"],
  ["Plan ms", "planMs"],
  ["Page write ms", "pageWriteMs"],
  ["Hosted wait ms", "hostedWaitMs"],
  ["Push RTT max ms", "pushHostedMsMax"],
  ["Retained revisions", "retainedRevisions"],
];

function Totals(props: { totals: EmbeddedDevtoolsReplicationTotals }) {
  return (
    <div class="ce-metrics">
      <For each={counters}>
        {([label, key]) => (
          <div
            class="ce-metric"
            data-alarm={key === "retainedRevisions" && props.totals[key] > 0}
            data-warn={(key === "pushFailed" || key === "pushRebases") && props.totals[key] > 0}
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
            <strong>Start: {bucket.startedAt} ms</strong>
          </div>
          <PerformanceMetric
            label="Wake requests (count / local count)"
            value={`${bucket.wakeRequests} / ${bucket.localProgressWakeRequests}`}
          />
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
              "Status",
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
            const tick = event.tick;
            const pending = tick?.pending;
            return (
              <tr
                class="ce-row"
                data-active={event.ordinal === props.selected}
                data-alarm={(tick?.retainedRevisions ?? 0) > 0}
                onClick={() => props.onSelect(event.ordinal)}
              >
                <td>{time(event.at)}</td>
                <td>{badge(event.status, tone(event))}</td>
                <td>
                  {tick ? `${tick.pushAttempted}/${tick.pushAccepted}/${tick.pushFailed}` : ""}
                </td>
                <td>{cell(tick?.pushRebases)}</td>
                <td>{cell(tick?.pushConflicts)}</td>
                <td class={(tick?.retainedRevisions ?? 0) > 0 ? "ce-cell-alarm" : ""}>
                  {cell(tick?.retainedRevisions)}
                </td>
                <td>{tick ? `${tick.pullAttempted}/${tick.pullSnapshots ?? 0}` : ""}</td>
                <td>{cell(tick?.rowsApplied)}</td>
                <td class={(pending?.mutations ?? 0) > 0 ? "ce-cell-warn" : ""}>
                  {pending ? `${pending.mutations}/${pending.inflight}/${pending.uploads}` : ""}
                </td>
                <td class={event.error || tick?.pushError ? "ce-cell-alarm" : "ce-cell-dim"}>
                  {event.error ?? tick?.pushError ?? tick?.pullError ?? ""}
                </td>
              </tr>
            );
          }}
        </For>
      </tbody>
    </table>
  );
}

/** A zero is meaningful telemetry here; render it rather than blanking the cell. */
function cell(value: number | undefined): string {
  return value === undefined ? "" : String(value);
}

function tone(event: EmbeddedDevtoolsReplicationEvent): string {
  if (event.status === "error") return "error";
  if (event.status === "idle" || event.status === "connected") return "success";
  if (event.status === "offline" || event.status === "closed") return "neutral";
  return "pending";
}

function EventDetail(props: { event: EmbeddedDevtoolsReplicationEvent }) {
  return (
    <div>
      <div class="ce-detail-head">
        <span>{props.event.status}</span>
        <code>{time(props.event.at)}</code>
        <div>{copyButton("Copy event", JSON.stringify(props.event, null, 2))}</div>
      </div>
      <Show when={props.event.error}>
        {(error) => <div class="ce-section ce-error">{error()}</div>}
      </Show>
      <Show when={props.event.tick?.pushError}>
        {(error) => <div class="ce-section ce-error">{error()}</div>}
      </Show>
      <Show when={props.event.tick?.pullError}>
        {(error) => <div class="ce-section ce-error">{error()}</div>}
      </Show>
      <div class="ce-section">{jsonViewer(props.event)}</div>
    </div>
  );
}

function ConflictStrip(props: {
  conflicts: Array<{ at: number; id: string; revId: string; table: string }>;
}) {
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
                <td>{conflict.revId}</td>
              </tr>
            )}
          </For>
        </tbody>
      </table>
    </div>
  );
}
