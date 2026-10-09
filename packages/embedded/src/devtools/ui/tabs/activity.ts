/// <reference lib="dom" />

import type { AttributeValue, Span } from "../../../runtime/trace";
import { text, type Spans } from "../../spans";
import { badge, button, el, empty, replace, segmented, time } from "../dom";
import { jsonViewer } from "../json";
import type { Tab } from "../app";

const KINDS = ["all", "query", "mutation", "action", "upload", "other"];

/** The application's calls and the runtime work under them: every retained span but the streams. */
export class ActivityTab implements Tab {
  readonly id = "activity";
  readonly label = "Activity";
  private filter = "";
  private kind = "all";
  private selected: string | null = null;
  private active = false;
  private stop: (() => void) | undefined;
  private readonly main = el("main", { className: "ce-admin-main" });
  private readonly detail = el("aside", { className: "ce-admin-detail" });
  private readonly grid = el("div", { className: "ce-admin-grid" }, this.main, this.detail);

  constructor(private readonly spans: Spans) {}

  open(host: HTMLElement): void {
    const input = el("input", { className: "ce-input" });
    input.placeholder = "Filter spans";
    input.addEventListener("input", () => {
      this.filter = input.value.toLowerCase();
      this.render();
    });
    host.replaceChildren(
      el(
        "section",
        { className: "ce-page" },
        el(
          "div",
          { className: "ce-toolbar" },
          input,
          segmented(KINDS, this.kind, (kind) => {
            this.kind = kind;
            this.selected = null;
            this.render();
          }),
          el("div", { className: "ce-toolbar-spacer" }),
          button("Clear", () => {
            this.selected = null;
            this.spans.clear();
          }),
        ),
        el("div", { className: "ce-page-body" }, this.grid),
      ),
    );
    this.stop = this.spans.signal.subscribe(() => this.render());
  }

  close(): void {
    this.stop?.();
    this.stop = undefined;
  }

  show(active: boolean): void {
    this.active = active;
    if (active) this.render();
  }

  private render(): void {
    if (!this.active) return;
    const spans = this.spans.signal.get();
    const retained = new Set(spans.map((span) => span.id));
    const roots = spans
      .filter((span) => span.parent === undefined || !retained.has(span.parent))
      .filter((span) => span.name !== "remote.tick" && span.name !== "store.commit")
      .filter((span) => this.kind === "all" || category(span) === this.kind)
      .filter((span) =>
        `${span.name} ${text(span.attributes, "function")} ${text(span.attributes, "args")}`
          .toLowerCase()
          .includes(this.filter),
      )
      .sort((left, right) => right.start - left.start);
    if (!roots.some((span) => span.id === this.selected)) this.selected = roots[0]?.id ?? null;
    const selected = roots.find((span) => span.id === this.selected);
    this.grid.dataset.detail = String(selected !== undefined);
    replace(this.main, roots.length === 0 ? empty("No activity yet.") : this.table(roots));
    replace(
      this.detail,
      selected &&
        detail(
          selected,
          spans.filter((span) => span.parent === selected.id),
        ),
    );
  }

  private table(roots: Span[]): HTMLElement {
    return el(
      "table",
      { className: "ce-table" },
      el(
        "thead",
        {},
        el(
          "tr",
          {},
          ...["Status", "Span", "Function", "Duration", "Started"].map((heading) =>
            el("th", { text: heading }),
          ),
        ),
      ),
      el(
        "tbody",
        {},
        ...roots.map((span) =>
          el(
            "tr",
            {
              className: "ce-row",
              dataset: { active: span.id === this.selected },
              on: {
                click: () => {
                  this.selected = span.id;
                  this.render();
                },
              },
            },
            el("td", {}, badge(status(span), status(span))),
            el("td", { text: span.name }),
            el("td", { text: text(span.attributes, "function") }),
            el("td", { text: duration(span) }),
            el("td", { text: time(span.start) }),
          ),
        ),
      ),
    );
  }
}

/** `client.<kind>` spans are the application's calls; everything else is runtime work. */
function category(span: Span): string {
  return span.name.startsWith("client.") ? span.name.slice("client.".length) : "other";
}

function status(span: Span): "pending" | "success" | "error" {
  if (span.error !== undefined) return "error";
  return span.end === undefined ? "pending" : "success";
}

function duration(span: Span): string {
  return span.end === undefined ? "" : formatMs(span.end - span.start);
}

function cell(name: string, value: AttributeValue | undefined): string {
  if (typeof value === "number" && name.endsWith("_ms")) return formatMs(value);
  if (typeof value === "object") return value.join(", ");
  return value === undefined ? "" : String(value);
}

function attributes(span: Span): HTMLElement[] {
  return Object.entries(span.attributes).flatMap(([name, value]) => [
    el("span", { text: name }),
    el("span", { text: cell(name, value) }),
  ]);
}

function detail(span: Span, children: Span[]): HTMLElement {
  return el(
    "div",
    {},
    el(
      "div",
      { className: "ce-detail-head" },
      el("span", { text: span.name }),
      el("code", { text: text(span.attributes, "function") || span.id }),
      badge(status(span), status(span)),
    ),
    el(
      "div",
      { className: "ce-section ce-kv" },
      el("span", { text: "Started" }),
      el("span", { text: time(span.start) }),
      el("span", { text: "Duration" }),
      el("span", { text: duration(span) }),
      ...attributes(span),
    ),
    span.error === undefined
      ? null
      : el(
          "div",
          { className: "ce-section" },
          el("h3", { text: "Error" }),
          el("pre", { className: "ce-error", text: span.error }),
        ),
    span.events.length === 0
      ? null
      : el(
          "div",
          { className: "ce-section" },
          el("h3", { text: "Events" }),
          jsonViewer(span.events),
        ),
    children.length === 0
      ? null
      : el(
          "div",
          { className: "ce-section" },
          el("h3", { text: "Nested spans" }),
          ...children.map((child) =>
            el(
              "div",
              { className: "ce-kv" },
              el("span", { text: child.name }),
              el("span", { text: duration(child) }),
              ...attributes(child),
            ),
          ),
        ),
  );
}

function formatMs(value: number): string {
  if (value < 1) return `${value.toFixed(2)}ms`;
  if (value < 10) return `${value.toFixed(1)}ms`;
  return `${Math.trunc(value)}ms`;
}
