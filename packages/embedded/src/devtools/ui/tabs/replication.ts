/// <reference lib="dom" />

import { handle } from "../../../client/handle";
import type { Span } from "../../../client/trace";
import type { PanelClient } from "../../panel";
import {
  alerts,
  count,
  retainedRevisions,
  text,
  tick,
  troubled,
  type RetainedRevision,
  type Spans,
} from "../../spans";
import { badge, button, el, empty, replace, segmented, time } from "../dom";
import { jsonViewer } from "../json";
import type { Tab } from "../app";

const FILTERS = ["all", "ticks", "errors"];
const RETAINED = 200;

/** The `remote.tick` counters the totals sum; each is a number attribute on the span. */
const COUNTERS: Array<[label: string, key: string]> = [
  ["Push attempted", "push.attempted"],
  ["Push accepted", "push.accepted"],
  ["Push failed", "push.failed"],
  ["Push rebases", "push.rebases"],
  ["Pull attempted", "pull.attempted"],
  ["Pull applied", "pull.changes"],
  ["Pull snapshots", "pull.snapshots"],
  ["Rows applied", "rows_applied"],
  ["Store jobs", "store.jobs"],
  ["Stale completions", "stale"],
  ["Push RTT max ms", "hosted.push_ms_max"],
];

/** The hosted replication loop as its closed `remote.*` spans and the connection cell tell it. */
export class ReplicationTab implements Tab {
  readonly id = "replication";
  readonly label = "Replication";
  private filter = "all";
  private selected: string | null = null;
  private active = false;
  private stops: Array<() => void> = [];
  private readonly toolbar = el("div", { className: "ce-toolbar" });
  private readonly summary = el("div", {});
  private readonly main = el("main", { className: "ce-admin-main" });
  private readonly detail = el("aside", { className: "ce-admin-detail" });
  private readonly grid = el("div", { className: "ce-admin-grid" }, this.main, this.detail);
  private readonly retained = el("div", {});

  constructor(
    private readonly client: Pick<PanelClient, typeof handle>,
    private readonly spans: Spans,
  ) {}

  open(host: HTMLElement): void {
    host.replaceChildren(
      el(
        "section",
        { className: "ce-page" },
        this.toolbar,
        this.summary,
        el("div", { className: "ce-page-body" }, this.grid),
        this.retained,
      ),
    );
    this.stops = [
      this.spans.signal.subscribe(() => this.render()),
      this.client[handle].connection.subscribe(() => this.render()),
    ];
  }

  close(): void {
    for (const stop of this.stops) stop();
    this.stops = [];
  }

  show(active: boolean): void {
    this.active = active;
    if (active) this.render();
  }

  private render(): void {
    if (!this.active) return;
    const all = this.spans.signal
      .get()
      .filter((span) => span.name.startsWith("remote.") && span.end !== undefined)
      .slice(-RETAINED)
      .reverse();
    const events = all.filter(
      (span) => this.filter === "all" || (this.filter === "ticks" ? tick(span) : troubled(span)),
    );
    if (!events.some((span) => span.id === this.selected)) {
      this.selected = events[0]?.id ?? null;
    }
    const selected = events.find((span) => span.id === this.selected);
    const ticks = all.filter(tick);
    const { status } = this.client[handle].connection.get().replication;
    const paused = text(ticks[0]?.attributes, "queued.paused");
    this.toolbar.replaceChildren(
      segmented(
        FILTERS,
        this.filter,
        (filter) => {
          this.filter = filter;
          this.render();
        },
        (filter) =>
          `${filter} ${filter === "all" ? all.length : all.filter(filter === "ticks" ? tick : troubled).length}`,
      ),
      el("div", { className: "ce-toolbar-spacer" }),
      el(
        "span",
        { className: "ce-status" },
        badge(status, connectionTone(status)),
        paused === "" ? null : badge(`waiting to sign in: ${paused}`, "pending"),
        ` ${ticks.length} tick${ticks.length === 1 ? "" : "s"} retained`,
      ),
    );
    const found = alerts(all);
    const retained = all.flatMap(retainedRevisions);
    replace(
      this.summary,
      found.length === 0
        ? null
        : el(
            "div",
            { className: "ce-alerts" },
            ...found.map((alert) =>
              el(
                "div",
                { className: "ce-alert", dataset: { severity: alert.severity, kind: alert.kind } },
                el(
                  "div",
                  { className: "ce-alert-head" },
                  el("strong", { text: alert.title }),
                  el("span", { text: time(alert.at) }),
                ),
                alert.detail === undefined
                  ? null
                  : el("p", { className: "ce-alert-body", text: alert.detail }),
              ),
            ),
          ),
      el(
        "div",
        { className: "ce-metrics" },
        ...COUNTERS.map(([label, key]) => {
          const value =
            key === "hosted.push_ms_max"
              ? Math.max(0, ...ticks.map((span) => count(span.attributes, key)))
              : ticks.reduce((total, span) => total + count(span.attributes, key), 0);
          return el(
            "div",
            {
              className: "ce-metric",
              dataset: { warn: (key === "push.failed" || key === "push.rebases") && value > 0 },
            },
            el("span", { text: label }),
            el("strong", { text: value }),
          );
        }),
        el(
          "div",
          { className: "ce-metric", dataset: { alarm: retained.length > 0 } },
          el("span", { text: "Retained revisions" }),
          el("strong", { text: retained.length }),
        ),
      ),
    );
    this.grid.dataset.detail = String(selected !== undefined);
    replace(
      this.main,
      events.length === 0
        ? empty("No remote replication spans yet. Replication may be disabled for this client.")
        : this.table(events),
    );
    replace(this.detail, selected && detail(selected));
    replace(this.retained, retained.length > 0 && retainedStrip(retained));
  }

  private table(events: Span[]): HTMLElement {
    const headings = [
      "At",
      "Span",
      "Push a/acc/fail",
      "Rebase",
      "Retained",
      "Pull a/snap",
      "Rows",
      "Pending m/i/u",
      "Detail",
    ];
    return el(
      "table",
      { className: "ce-table" },
      el("thead", {}, el("tr", {}, ...headings.map((heading) => el("th", { text: heading })))),
      el(
        "tbody",
        {},
        ...events.map((span) => {
          const a = span.attributes;
          const ticked = tick(span);
          const retained = retainedRevisions(span).length;
          const cell = (value: number) => (ticked ? String(value) : "");
          const paused = text(a, "queued.paused");
          return el(
            "tr",
            {
              className: "ce-row",
              dataset: { active: span.id === this.selected, alarm: retained > 0 },
              on: {
                click: () => {
                  this.selected = span.id;
                  this.render();
                },
              },
            },
            el("td", { text: time(span.start) }),
            el("td", {}, badge(span.name.slice("remote.".length), tone(span))),
            el("td", {
              text: ticked
                ? `${count(a, "push.attempted")}/${count(a, "push.accepted")}/${count(a, "push.failed")}`
                : "",
            }),
            el("td", { text: cell(count(a, "push.rebases")) }),
            el("td", { className: retained > 0 ? "ce-cell-alarm" : "", text: cell(retained) }),
            el("td", {
              text: ticked ? `${count(a, "pull.attempted")}/${count(a, "pull.snapshots")}` : "",
            }),
            el("td", { text: cell(count(a, "rows_applied")) }),
            el("td", {
              className: count(a, "queued.mutations") > 0 || paused !== "" ? "ce-cell-warn" : "",
              text: ticked
                ? `${count(a, "queued.mutations")}/${count(a, "queued.inflight")}/${count(a, "queued.uploads")}${paused === "" ? "" : ` · ${paused}`}`
                : "",
            }),
            el("td", {
              className: span.error === undefined ? "ce-cell-dim" : "ce-cell-alarm",
              text: span.error ?? "",
            }),
          );
        }),
      ),
    );
  }
}

function tone(span: Span): string {
  if (span.error !== undefined) return "error";
  return span.name === "remote.retry" ? "neutral" : "success";
}

function connectionTone(status: string): string {
  if (status === "online") return "success";
  if (status === "error") return "error";
  if (status === "offline" || status === "closed" || status === "disabled") return "neutral";
  return "pending";
}

function detail(span: Span): HTMLElement {
  return el(
    "div",
    {},
    el(
      "div",
      { className: "ce-detail-head" },
      el("span", { text: span.name }),
      el("code", { text: time(span.start) }),
      el(
        "div",
        {},
        button(
          "Copy span",
          () => void navigator.clipboard?.writeText(JSON.stringify(span, null, 2)),
        ),
      ),
    ),
    span.error === undefined
      ? null
      : el("div", { className: "ce-section ce-error", text: span.error }),
    el("div", { className: "ce-section" }, jsonViewer(span)),
  );
}

function retainedStrip(retained: RetainedRevision[]): HTMLElement {
  return el(
    "div",
    { className: "ce-section ce-retained" },
    el("h3", { text: "Retained revisions" }),
    el(
      "table",
      { className: "ce-table" },
      el(
        "thead",
        {},
        el(
          "tr",
          {},
          ...["At", "Table", "Row", "Revision"].map((heading) => el("th", { text: heading })),
        ),
      ),
      el(
        "tbody",
        {},
        ...retained.map((revision) =>
          el(
            "tr",
            {},
            el("td", { text: time(revision.at) }),
            el("td", { text: revision.table }),
            el("td", { text: revision.id }),
            el("td", { text: revision.rev }),
          ),
        ),
      ),
    ),
  );
}
